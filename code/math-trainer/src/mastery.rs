//! How well a student knows each exercise, judged against fixed goals rather than against
//! the student's own average, so that an exercise can be achieved.
//!
//! Levels belong to exercises. A fact, such as 7 × 8, has no level, only statistics from
//! the last [`RECENT_ANSWERS`] answers that tested it, whichever exercise asked them: its
//! [`accuracy`], which can be worked out from any number of answers, though fewer than that
//! many count against it, and its median time for each digit.
//!
//! An exercise whose questions each test one fact is accurate once nearly all of its facts
//! have an accuracy of at least [`FACT_ACCURACY`], and fluent at a [`Speed`] once nearly all
//! are also answered within that speed's time for each digit. An exercise whose questions
//! test several facts, such as two-digit addition, asks too many different questions to
//! judge one by one, so it is judged the same way from its last [`WINDOW_ANSWERS`] answers,
//! each accurate if it had no mistake.
//!
//! Each student has a speed goal: the speed for their age, raised one speed at a time as
//! they reach it on most of the exercises they have practiced.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::facts::Fact;
use crate::{ALL_EXERCISES, Exercise, db};

/// Answers that test each fact that judge it, most recent first.
pub const RECENT_ANSWERS: u32 = 5;

/// Accuracy a fact needs to count toward an exercise being accurate or fluent: at most 1
/// mistake in [`RECENT_ANSWERS`] answers.
const FACT_ACCURACY: f64 = 0.8;

/// Share of an exercise's facts that must be accurate, and within a speed's time, for the
/// exercise to reach that level.
const FACT_SHARE: f64 = 0.9;

/// Most recent answers that judge an exercise whose questions test several facts.
pub const WINDOW_ANSWERS: u32 = 50;

/// Share of an exercise's recent answers that must be accurate, and within a speed's time,
/// for the exercise to reach that level, when it is judged from them. Lower than [`FACT_SHARE`], since one answer says less
/// than several answers to a fact do.
const WINDOW_SHARE: f64 = 0.8;

/// Days without practice after which an accurate or fluent exercise is due for review.
const REVIEW_AFTER_DAYS: i64 = 21;

/// Exercises a student must have practiced before their speed goal can be raised.
const MIN_PRACTICED_TO_ADVANCE: usize = 3;

/// Share of the exercises a student has practiced that must reach their speed goal before
/// it is raised.
const ADVANCE_SHARE: f64 = 0.75;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// How quickly answers come, from slowest to fastest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Speed {
    Bronze,
    Silver,
    Gold,
    Platinum,
}

impl Speed {
    /// The speeds, from slowest to fastest.
    pub const ALL: [Speed; 4] = [Speed::Bronze, Speed::Silver, Speed::Gold, Speed::Platinum];

    pub fn name(self) -> &'static str {
        match self {
            Speed::Bronze => "Bronze",
            Speed::Silver => "Silver",
            Speed::Gold => "Gold",
            Speed::Platinum => "Platinum",
        }
    }

    /// The most time for each digit of an answer, in milliseconds, at this speed.
    pub fn ms_per_digit(self) -> f64 {
        match self {
            Speed::Bronze => 2000.0,
            Speed::Silver => 1500.0,
            Speed::Gold => 1000.0,
            Speed::Platinum => 750.0,
        }
    }

    fn faster(self) -> Option<Speed> {
        Speed::ALL.into_iter().find(|speed| *speed > self)
    }

    /// The speed goal a student starts with at an age in years: the youngest students,
    /// and those whose age is not known, start at the slowest. Faster speeds are reached
    /// only by advancing.
    pub fn for_age(age: Option<u32>) -> Speed {
        match age {
            Some(age) if age >= 10 => Speed::Gold,
            Some(8..) => Speed::Silver,
            _ => Speed::Bronze,
        }
    }
}

/// How well an exercise is known, from least to best.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    NotStarted,
    /// Answered, but not yet accurately enough.
    Learning,
    /// Answered accurately, but slower than every speed.
    Accurate,
    /// Answered accurately at a speed.
    Fluent(Speed),
}

impl Level {
    /// The levels an exercise can reach beyond learning, from best to least.
    fn achievements() -> impl Iterator<Item = Level> {
        Speed::ALL
            .into_iter()
            .rev()
            .map(Level::Fluent)
            .chain([Level::Accurate])
    }

    /// The levels an exercise can reach beyond learning, from least to best, up to and
    /// including this level: none for a level below accurate.
    pub fn achievements_up_to(self) -> impl Iterator<Item = Level> {
        let mut achievements: Vec<Level> = Level::achievements().collect();
        achievements.reverse();
        achievements.into_iter().filter(move |level| *level <= self)
    }

    /// The level with the class `class`, as [`Level::class`] gives it.
    pub fn from_class(class: &str) -> Option<Level> {
        [Level::NotStarted, Level::Learning]
            .into_iter()
            .chain(Level::achievements())
            .find(|level| level.class() == class)
    }

    /// The class that styles the level's badge, which also names the level in the database.
    pub fn class(self) -> &'static str {
        match self {
            Level::NotStarted => "not-started",
            Level::Learning => "learning",
            Level::Accurate => "accurate",
            Level::Fluent(Speed::Bronze) => "bronze",
            Level::Fluent(Speed::Silver) => "silver",
            Level::Fluent(Speed::Gold) => "gold",
            Level::Fluent(Speed::Platinum) => "platinum",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::NotStarted => "Not started",
            Level::Learning => "Learning",
            Level::Accurate => "Accurate",
            Level::Fluent(speed) => speed.name(),
        }
    }
}

/// One of a student's recent answers to a fact or in an exercise.
#[derive(Clone, Copy, Debug)]
struct Answer {
    ms_per_digit: f64,
    mistake: bool,
    answered_at: i64,
}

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

/// What a student's recent answers to a fact show.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FactStats {
    /// The share of the answers without a mistake; see [`accuracy`].
    accuracy: f64,
    /// The median time for each digit of the answers, in milliseconds, mistakes included,
    /// so that one slow answer does not set it.
    ms_per_digit: f64,
}

impl FactStats {
    /// The statistics of a fact from its recent answers, if it has any.
    fn of(answers: &[Answer]) -> Option<FactStats> {
        if answers.is_empty() {
            return None;
        }
        let mistakes = answers.iter().filter(|answer| answer.mistake).count();
        let mut times: Vec<f64> = answers.iter().map(|answer| answer.ms_per_digit).collect();
        times.sort_by(f64::total_cmp);
        let middle = times.len() / 2;
        let median = if times.len().is_multiple_of(2) {
            (times[middle - 1] + times[middle]) / 2.0
        } else {
            times[middle]
        };
        Some(FactStats {
            accuracy: accuracy(answers.len(), mistakes, RECENT_ANSWERS as usize),
            ms_per_digit: median,
        })
    }

    /// Whether the fact is accurate enough to count toward an exercise's level.
    fn accurate(&self) -> bool {
        // A little leeway, so that 4 right of 5 is not lost to rounding.
        self.accuracy + 1e-9 >= FACT_ACCURACY
    }
}

/// How well a student knows an exercise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExerciseProgress {
    pub level: Level,
    /// The best level the exercise has ever been at: its level now, or a better one
    /// reached before, if it has since slipped back.
    pub best: Level,
    /// How close the exercise is to the student's speed goal, from 0 to 1, which is reached.
    pub toward_goal: f64,
    /// Whether the exercise is accurate or better but has not been practiced for
    /// [`REVIEW_AFTER_DAYS`] days.
    pub review_due: bool,
}

impl ExerciseProgress {
    pub fn at_goal(&self) -> bool {
        self.toward_goal >= 1.0
    }
}

/// The judgements of an exercise: for each of its facts, or of its recent answers, the
/// time for each digit it was answered in if it was accurate, or nothing if it was not,
/// with the share of them that must be accurate, and within a speed's time, for the
/// exercise to reach that level.
struct Judged {
    accurate_ms: Vec<Option<f64>>,
    share: f64,
    last_answered: Option<i64>,
}

impl Judged {
    /// Judges an exercise with the facts `facts` from the recent answers to each fact.
    fn of_facts(facts: &[Fact], answers: &HashMap<Fact, Vec<Answer>>) -> Self {
        let last_answered = facts
            .iter()
            .filter_map(|fact| answers.get(fact))
            .flatten()
            .map(|answer| answer.answered_at)
            .max();
        let accurate_ms = facts
            .iter()
            .map(|fact| {
                answers
                    .get(fact)
                    .and_then(|answers| FactStats::of(answers))
                    .filter(FactStats::accurate)
                    .map(|stats| stats.ms_per_digit)
            })
            .collect();
        Judged {
            accurate_ms,
            share: FACT_SHARE,
            last_answered,
        }
    }

    /// Judges an exercise from its recent answers, as a whole rather than fact by fact.
    fn of_window(answers: &[Answer]) -> Self {
        let mut accurate_ms: Vec<Option<f64>> = answers
            .iter()
            .map(|answer| (!answer.mistake).then_some(answer.ms_per_digit))
            .collect();
        // As with the accuracy of a fact, too few answers count one more, not yet given.
        if accurate_ms.len() < WINDOW_ANSWERS as usize {
            accurate_ms.push(None);
        }
        Judged {
            accurate_ms,
            share: WINDOW_SHARE,
            last_answered: answers.iter().map(|answer| answer.answered_at).max(),
        }
    }

    /// How close the exercise is to `level`, accurate or fluent at a speed, from 0 to 1,
    /// which is reached: the share of the judgements that are accurate, and for a speed
    /// also within its time, over the share needed, up to 1.
    fn toward(&self, level: Level) -> f64 {
        let reached = self
            .accurate_ms
            .iter()
            .flatten()
            .filter(|&&ms_per_digit| match level {
                Level::Fluent(speed) => ms_per_digit <= speed.ms_per_digit(),
                _ => true,
            })
            .count();
        (reached as f64 / self.accurate_ms.len().max(1) as f64 / self.share).min(1.0)
    }

    fn level(&self) -> Level {
        Level::achievements()
            .find(|level| self.toward(*level) >= 1.0)
            .unwrap_or(if self.last_answered.is_some() {
                Level::Learning
            } else {
                Level::NotStarted
            })
    }
}

/// A student's progress through every exercise, and their speed goal.
pub struct Progress {
    pub goal: Speed,
    /// Progress on each exercise, in the order of [`ALL_EXERCISES`].
    exercises: Vec<ExerciseProgress>,
}

impl Progress {
    /// Progress on an exercise.
    pub fn of(&self, exercise: &Exercise) -> ExerciseProgress {
        let index = ALL_EXERCISES
            .iter()
            .position(|other| other.slug == exercise.slug)
            .expect("every exercise is in ALL_EXERCISES");
        self.exercises[index]
    }

    /// Notes that an exercise has been at `level` before, for its best level.
    pub fn reached(&mut self, exercise_slug: &str, level: Level) {
        if let Some(index) = ALL_EXERCISES
            .iter()
            .position(|other| other.slug == exercise_slug)
        {
            let progress = &mut self.exercises[index];
            progress.best = progress.best.max(level);
        }
    }
}

/// Works out a student's progress from their [`RECENT_ANSWERS`] most recent answers that
/// tested each fact, their [`WINDOW_ANSWERS`] most recent answers in each exercise, the slugs
/// of the exercises they have practiced, their age in years if known, and the time now in
/// Unix milliseconds.
pub fn progress(
    fact_answers: Vec<db::RecentFactAnswer>,
    exercise_answers: Vec<db::RecentExerciseAnswer>,
    practiced: &[String],
    age: Option<u32>,
    now_ms: i64,
) -> Progress {
    let mut by_fact: HashMap<Fact, Vec<Answer>> = HashMap::new();
    for answer in fact_answers {
        if let Some(fact) = Fact::from_slug(&answer.fact) {
            by_fact.entry(fact).or_default().push(Answer {
                ms_per_digit: answer.ms_per_digit,
                mistake: answer.mistake,
                answered_at: answer.answered_at,
            });
        }
    }
    let mut by_exercise: HashMap<String, Vec<Answer>> = HashMap::new();
    for answer in exercise_answers {
        by_exercise
            .entry(answer.exercise_slug)
            .or_default()
            .push(Answer {
                ms_per_digit: answer.ms_per_digit,
                mistake: answer.mistake,
                answered_at: answer.answered_at,
            });
    }
    let judged: Vec<Judged> = ALL_EXERCISES
        .iter()
        .zip(FACTS.iter())
        .map(|(exercise, facts)| {
            if exercise.tests_several_facts() {
                let answers = by_exercise
                    .get(exercise.slug)
                    .map_or(&[][..], Vec::as_slice);
                Judged::of_window(answers)
            } else {
                Judged::of_facts(facts, &by_fact)
            }
        })
        .collect();
    let levels: Vec<Level> = judged.iter().map(Judged::level).collect();
    // Practicing one exercise answers the facts of others, so an exercise only counts
    // toward the goal once it has been practiced itself.
    let practiced_levels: Vec<Level> = ALL_EXERCISES
        .iter()
        .zip(&levels)
        .filter(|(exercise, _)| practiced.iter().any(|slug| slug == exercise.slug))
        .map(|(_, level)| *level)
        .collect();
    let goal = goal(age, &practiced_levels);
    let exercises = judged
        .iter()
        .zip(levels)
        .map(|(judged, level)| ExerciseProgress {
            level,
            best: level,
            toward_goal: judged.toward(Level::Fluent(goal)),
            review_due: level >= Level::Accurate
                && judged
                    .last_answered
                    .is_some_and(|at| now_ms - at >= REVIEW_AFTER_DAYS * DAY_MS),
        })
        .collect();
    Progress { goal, exercises }
}

/// The facts each exercise tests, in the order of [`ALL_EXERCISES`]. They never change, so
/// they are worked out once.
static FACTS: LazyLock<Vec<Vec<Fact>>> =
    LazyLock::new(|| ALL_EXERCISES.iter().map(Exercise::facts).collect());

/// The different facts an exercise tests, each once, in order.
pub fn facts_of(exercise: &Exercise) -> &'static [Fact] {
    let index = ALL_EXERCISES
        .iter()
        .position(|other| other.slug == exercise.slug)
        .expect("every exercise is in ALL_EXERCISES");
    &FACTS[index]
}

/// A student's speed goal: the speed for their age, raised one speed at a time while
/// they have reached it on most of the exercises they have practiced, given their levels.
fn goal(age: Option<u32>, practiced: &[Level]) -> Speed {
    let mut goal = Speed::for_age(age);
    if practiced.len() < MIN_PRACTICED_TO_ADVANCE {
        return goal;
    }
    while let Some(faster) = goal.faster() {
        let reached = practiced
            .iter()
            .filter(|level| **level >= Level::Fluent(goal))
            .count();
        if (reached as f64) < ADVANCE_SHARE * practiced.len() as f64 {
            break;
        }
        goal = faster;
    }
    goal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find_exercise;

    #[test]
    fn levels_are_named_by_their_class() {
        for level in [Level::NotStarted, Level::Learning]
            .into_iter()
            .chain(Level::achievements())
        {
            assert_eq!(Level::from_class(level.class()), Some(level));
        }
        assert_eq!(Level::from_class("tin"), None);
    }

    #[test]
    fn achievements_go_up_to_a_level() {
        let up_to = |level: Level| level.achievements_up_to().collect::<Vec<_>>();
        assert!(up_to(Level::Learning).is_empty());
        assert_eq!(up_to(Level::Accurate), [Level::Accurate]);
        assert_eq!(
            up_to(Level::Fluent(Speed::Silver)),
            [
                Level::Accurate,
                Level::Fluent(Speed::Bronze),
                Level::Fluent(Speed::Silver)
            ]
        );
    }

    const NOW: i64 = 1_000 * DAY_MS;

    fn answer(fact: Fact, ms_per_digit: f64, mistake: bool) -> db::RecentFactAnswer {
        db::RecentFactAnswer {
            fact: fact.slug(),
            ms_per_digit,
            mistake,
            answered_at: NOW - DAY_MS,
        }
    }

    /// Five answers to every fact of an exercise, at a time per digit, with no mistakes.
    fn practiced(slug: &str, ms_per_digit: f64) -> Vec<db::RecentFactAnswer> {
        facts_of(find_exercise(slug).unwrap())
            .iter()
            .flat_map(|&fact| (0..5).map(move |_| answer(fact, ms_per_digit, false)))
            .collect()
    }

    fn slugs(slugs: &[&str]) -> Vec<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    fn level(progress: &Progress, slug: &str) -> Level {
        progress.of(find_exercise(slug).unwrap()).level
    }

    /// Progress from answers to facts alone, for a 10-year-old.
    fn from_facts(answers: Vec<db::RecentFactAnswer>) -> Progress {
        progress(answers, Vec::new(), &[], Some(10), NOW)
    }

    /// Five answers to each fact of the times `n` table.
    fn times(n: u8, ms_per_digit: f64) -> Vec<db::RecentFactAnswer> {
        (2..=9)
            .flat_map(|y| (0..5).map(move |_| answer(Fact::multiply(n, y), ms_per_digit, false)))
            .collect()
    }

    #[test]
    fn older_students_start_with_faster_goals() {
        assert_eq!(Speed::for_age(None), Speed::Bronze);
        assert_eq!(Speed::for_age(Some(6)), Speed::Bronze);
        assert_eq!(Speed::for_age(Some(8)), Speed::Silver);
        assert_eq!(Speed::for_age(Some(14)), Speed::Gold);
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
    fn a_fact_has_an_accuracy_and_a_median_time() {
        let at = |ms_per_digit, mistake| Answer {
            ms_per_digit,
            mistake,
            answered_at: 0,
        };
        assert_eq!(FactStats::of(&[]), None);
        let three = FactStats::of(&[at(500.0, false); 3]).unwrap();
        assert_eq!(
            three,
            FactStats {
                accuracy: 0.75,
                ms_per_digit: 500.0
            }
        );
        assert!(!three.accurate());
        assert!(FactStats::of(&[at(500.0, false); 4]).unwrap().accurate());
        let one_wrong_of_four = [
            at(500.0, true),
            at(500.0, false),
            at(500.0, false),
            at(500.0, false),
        ];
        assert!(!FactStats::of(&one_wrong_of_four).unwrap().accurate());
        // One slow answer does not set the time: the median does.
        let one_slow = FactStats::of(&[
            at(900.0, true),
            at(5000.0, false),
            at(950.0, false),
            at(900.0, false),
            at(980.0, false),
        ])
        .unwrap();
        assert!(one_slow.accurate());
        assert_eq!(one_slow.ms_per_digit, 950.0);
        let even = [
            at(800.0, false),
            at(1000.0, false),
            at(3000.0, false),
            at(900.0, false),
        ];
        assert_eq!(FactStats::of(&even).unwrap().ms_per_digit, 950.0);
    }

    #[test]
    fn an_exercise_whose_facts_are_accurate_but_slow_is_accurate() {
        assert_eq!(
            level(&from_facts(times(7, 3000.0)), "mul-times-7"),
            Level::Accurate
        );
    }

    #[test]
    fn facts_count_toward_every_exercise_that_tests_them() {
        let progress = from_facts(times(7, 900.0));
        assert_eq!(level(&progress, "mul-times-7"), Level::Fluent(Speed::Gold));
        // Times 8 tests 8 × 7 among 7 facts not yet answered.
        assert_eq!(level(&progress, "mul-times-8"), Level::Learning);
        assert_eq!(level(&progress, "mul-random"), Level::Learning);
        assert_eq!(level(&progress, "add-single-no-carry"), Level::NotStarted);
    }

    #[test]
    fn an_exercise_reaches_a_level_once_nearly_all_its_facts_have() {
        let mut answers = times(7, 900.0);
        // 9 × 7 is slow: 1 fact of 8 is too many to leave out.
        let slow = Fact::multiply(9, 7).slug();
        for answer in answers.iter_mut().filter(|answer| answer.fact == slow) {
            answer.ms_per_digit = 1800.0;
        }
        let progress = from_facts(answers);
        assert_eq!(
            level(&progress, "mul-times-7"),
            Level::Fluent(Speed::Bronze)
        );
        let times_7 = progress.of(find_exercise("mul-times-7").unwrap());
        assert!(!times_7.at_goal());
        assert!((times_7.toward_goal - 7.0 / 8.0 / FACT_SHARE).abs() < 1e-9);
    }

    #[test]
    fn exercises_testing_several_facts_are_judged_from_their_recent_answers() {
        let exercise = find_exercise("add-double-single-carry").unwrap();
        assert!(exercise.tests_several_facts());
        assert!(
            !find_exercise("add-single-no-carry")
                .unwrap()
                .tests_several_facts()
        );
        let answers = |count| {
            (0..count)
                .map(|_| db::RecentExerciseAnswer {
                    exercise_slug: exercise.slug.to_string(),
                    ms_per_digit: 900.0,
                    mistake: false,
                    answered_at: NOW - DAY_MS,
                })
                .collect()
        };
        let judged = progress(Vec::new(), answers(3), &[], None, NOW);
        assert_eq!(level(&judged, exercise.slug), Level::Learning);
        let judged = progress(Vec::new(), answers(40), &[], None, NOW);
        assert_eq!(level(&judged, exercise.slug), Level::Fluent(Speed::Gold));
        // Its facts are still tracked: knowing every fact of single-digit addition does
        // not make two-digit addition known.
        let judged = progress(
            practiced("add-single-no-carry", 900.0),
            Vec::new(),
            &[],
            None,
            NOW,
        );
        assert_eq!(
            level(&judged, "add-single-no-carry"),
            Level::Fluent(Speed::Gold)
        );
        assert_eq!(level(&judged, exercise.slug), Level::NotStarted);
    }

    #[test]
    fn goals_rise_as_most_practiced_exercises_reach_them() {
        let mut answers = practiced("mul-times-2", 1200.0);
        answers.extend(practiced("mul-times-3", 1200.0));
        answers.extend(practiced("mul-times-4", 1200.0));
        answers.push(answer(Fact::add(2, 3, false), 1200.0, false));
        answers.push(answer(
            Fact::Subtract {
                a: 9,
                b: 3,
                borrow: false,
            },
            1200.0,
            false,
        ));
        let mut exercises = slugs(&["mul-times-2", "mul-times-3", "mul-times-4"]);
        // At Silver on all three, so an 8-year-old moves on to Gold. Times 5 to 9 share
        // some of their facts, but were never practiced, so they do not hold it back.
        assert_eq!(
            progress(answers.clone(), Vec::new(), &exercises, Some(8), NOW).goal,
            Speed::Gold
        );
        // Another exercise only started leaves 3 of 4 at Silver: still enough.
        exercises.push("add-single-no-carry".to_string());
        assert_eq!(
            progress(answers.clone(), Vec::new(), &exercises, Some(8), NOW).goal,
            Speed::Gold
        );
        // Two exercises only started leave 3 of 5: not enough.
        exercises.push("sub-single-no-neg".to_string());
        assert_eq!(
            progress(answers, Vec::new(), &exercises, Some(8), NOW).goal,
            Speed::Silver
        );
    }

    #[test]
    fn goals_do_not_rise_with_too_few_exercises_practiced() {
        let answers = practiced("mul-times-2", 500.0);
        let exercises = slugs(&["mul-times-2"]);
        assert_eq!(
            progress(answers, Vec::new(), &exercises, Some(6), NOW).goal,
            Speed::Bronze
        );
    }

    #[test]
    fn exercises_not_practiced_for_weeks_are_due_for_review() {
        let answers = times(7, 900.0);
        let exercise = find_exercise("mul-times-7").unwrap();
        assert!(!from_facts(answers.clone()).of(exercise).review_due);
        let later = NOW + REVIEW_AFTER_DAYS * DAY_MS;
        let times_7 = progress(answers, Vec::new(), &[], Some(10), later).of(exercise);
        assert!(times_7.review_due);
        // Review keeps the level reached.
        assert_eq!(times_7.level, Level::Fluent(Speed::Gold));
    }
}
