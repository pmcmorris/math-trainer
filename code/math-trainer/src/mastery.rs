//! How close a student is to the accuracy goal of each exercise.
//!
//! A fact, such as 7 × 8, has an [`accuracy`] from the last [`RECENT_ANSWERS`] answers that
//! tested it, whichever exercise asked them. A student's goal in an exercise is
//! [`GOAL_ACCURACY`] or better on every fact it covers, and their progress toward it is
//! each fact's accuracy, up to the goal, summed over the exercise's facts and divided by
//! what that sum is once every fact is at the goal:
//!
//! `Σ min(accuracy, GOAL_ACCURACY) / (GOAL_ACCURACY × facts)`
//!
//! So a fact past the goal does not make up for one short of it, and the exercise is at
//! its goal only once every fact is.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::facts::Fact;
use crate::{ALL_EXERCISES, Exercise, db};

/// Answers that test each fact that judge it, most recent first.
pub const RECENT_ANSWERS: u32 = 5;

/// Accuracy a student aims for on every fact an exercise covers: at most 1 mistake in
/// [`RECENT_ANSWERS`] answers.
pub const GOAL_ACCURACY: f64 = 0.8;

/// The share of `answers` given without a mistake, out of the last `history` answers. While
/// there are fewer answers than that, one more is counted, as a mistake, so that too little
/// history counts against the accuracy: no answers are 0% accurate, one right answer 50%,
/// and four right answers of five 80%.
pub fn accuracy(answers: usize, mistakes: usize, history: usize) -> f64 {
    let counted = if answers < history {
        answers + 1
    } else {
        answers
    };
    answers.saturating_sub(mistakes) as f64 / counted as f64
}

/// How close a student is to the accuracy goal of an exercise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExerciseProgress {
    /// Progress toward the goal, from 0 to 1, which is reached.
    pub toward_goal: f64,
    /// Whether any of the exercise's facts has been answered, in any exercise.
    pub started: bool,
}

impl ExerciseProgress {
    pub fn at_goal(&self) -> bool {
        // A little leeway, so that a sum of accuracies at the goal is not lost to rounding.
        self.toward_goal + 1e-9 >= 1.0
    }
}

/// A student's progress through every exercise.
pub struct Progress {
    /// Progress on each exercise, in the order of [`ALL_EXERCISES`].
    exercises: Vec<ExerciseProgress>,
}

impl Progress {
    /// Progress on an exercise.
    pub fn of(&self, exercise: &Exercise) -> ExerciseProgress {
        self.exercises[index_of(exercise)]
    }
}

/// Works out a student's progress from their [`RECENT_ANSWERS`] most recent answers that
/// tested each fact.
pub fn progress(fact_answers: &[db::RecentFactAnswer]) -> Progress {
    // Answers and mistakes for each fact.
    let mut by_fact: HashMap<Fact, (usize, usize)> = HashMap::new();
    for answer in fact_answers {
        if let Some(fact) = Fact::from_slug(&answer.fact) {
            let (answers, mistakes) = by_fact.entry(fact).or_default();
            *answers += 1;
            *mistakes += usize::from(answer.mistake);
        }
    }
    let exercises = FACTS
        .iter()
        .map(|facts| {
            let capped: f64 = facts
                .iter()
                .map(|fact| {
                    let (answers, mistakes) = by_fact.get(fact).copied().unwrap_or_default();
                    accuracy(answers, mistakes, RECENT_ANSWERS as usize).min(GOAL_ACCURACY)
                })
                .sum();
            ExerciseProgress {
                toward_goal: capped / (GOAL_ACCURACY * facts.len().max(1) as f64),
                started: facts.iter().any(|fact| by_fact.contains_key(fact)),
            }
        })
        .collect();
    Progress { exercises }
}

/// The facts each exercise tests, in the order of [`ALL_EXERCISES`]. They never change, so
/// they are worked out once.
static FACTS: LazyLock<Vec<Vec<Fact>>> =
    LazyLock::new(|| ALL_EXERCISES.iter().map(Exercise::facts).collect());

/// The different facts an exercise tests, each once, in order.
pub fn facts_of(exercise: &Exercise) -> &'static [Fact] {
    &FACTS[index_of(exercise)]
}

fn index_of(exercise: &Exercise) -> usize {
    ALL_EXERCISES
        .iter()
        .position(|other| other.slug == exercise.slug)
        .expect("every exercise is in ALL_EXERCISES")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find_exercise;

    fn answer(fact: Fact, mistake: bool) -> db::RecentFactAnswer {
        db::RecentFactAnswer {
            fact: fact.slug(),
            ms_per_digit: 1000.0,
            mistake,
            answered_at: 0,
        }
    }

    /// `count` answers to each fact of the times `n` table, without mistakes.
    fn times(n: u8, count: usize) -> Vec<db::RecentFactAnswer> {
        (2..=9)
            .flat_map(|y| (0..count).map(move |_| answer(Fact::multiply(n, y), false)))
            .collect()
    }

    fn of(progress: &Progress, slug: &str) -> ExerciseProgress {
        progress.of(find_exercise(slug).unwrap())
    }

    #[test]
    fn too_few_answers_count_against_accuracy() {
        assert_eq!(accuracy(0, 0, 5), 0.0);
        assert_eq!(accuracy(1, 0, 5), 0.5);
        assert_eq!(accuracy(1, 1, 5), 0.0);
        assert_eq!(accuracy(3, 0, 5), 0.75);
        assert_eq!(accuracy(4, 0, 5), 0.8);
        assert_eq!(accuracy(5, 1, 5), 0.8);
        assert_eq!(accuracy(5, 0, 5), 1.0);
    }

    #[test]
    fn nothing_answered_is_no_progress() {
        let times_7 = of(&progress(&[]), "mul-times-7");
        assert_eq!(times_7.toward_goal, 0.0);
        assert!(!times_7.started);
    }

    #[test]
    fn every_fact_at_the_goal_reaches_it() {
        // Four right answers each is 80%, the goal.
        let times_7 = of(&progress(&times(7, 4)), "mul-times-7");
        assert!(times_7.at_goal());
        assert!(times_7.started);
    }

    #[test]
    fn progress_sums_each_facts_accuracy_up_to_the_goal() {
        // Seven facts answered perfectly count only up to 0.8 each; 9 × 7 answered once
        // right is 50%.
        let mut answers: Vec<_> = times(7, 5)
            .into_iter()
            .filter(|answer| answer.fact != Fact::multiply(9, 7).slug())
            .collect();
        answers.push(answer(Fact::multiply(9, 7), false));
        let times_7 = of(&progress(&answers), "mul-times-7");
        let expected = (7.0 * 0.8 + 0.5) / (0.8 * 8.0);
        assert!((times_7.toward_goal - expected).abs() < 1e-9);
        assert!(!times_7.at_goal());
    }

    #[test]
    fn facts_count_toward_every_exercise_that_tests_them() {
        let progress = progress(&times(7, 5));
        // Times 8 tests 8 × 7 among 7 facts not yet answered.
        let times_8 = of(&progress, "mul-times-8");
        assert!(times_8.started);
        assert!((times_8.toward_goal - 1.0 / 8.0).abs() < 1e-9);
        assert!(!of(&progress, "add-single-no-carry").started);
    }
}
