//! The coach, which hands each student bonuses once a day on the exercises they most need,
//! so that gold leads them to those exercises and rewards practicing every day. Bonuses
//! last only the day they are given; completing an exercise uses up the lowest waiting on
//! it.
//!
//! For now the coach gives [`gold::COACH_BONUSES`] to the exercises furthest from their
//! accuracy goal among those the student has practiced, then those they have not, and only
//! then those already at their goal.
//!
//! First, so the student keeps practicing what they find hard, it clears their progress on
//! the slowest fact and the most missed fact of each op in the exercises that are not
//! random (see [`facts_to_clear`]), and on every random exercise at its goal.

use std::mem::discriminant;

use crate::facts::Fact;
use crate::{ALL_EXERCISES, Exercise, advice, db, gold, mastery};

/// The facts whose progress the coach clears, from a student's `totals` for each fact since
/// it was last cleared: for each op, the slowest fact and the fact missed most, as the
/// skills pages judge them. Ops the student has not practiced enough have none.
pub fn facts_to_clear(totals: Vec<db::FactTotals>) -> Vec<Fact> {
    let mut by_op: Vec<(Fact, Vec<db::FactTotals>)> = Vec::new();
    for totals in totals {
        let Some(fact) = Fact::from_slug(&totals.fact) else {
            continue;
        };
        match by_op
            .iter_mut()
            .find(|(other, _)| discriminant(other) == discriminant(&fact))
        {
            Some((_, op_totals)) => op_totals.push(totals),
            None => by_op.push((fact, vec![totals])),
        }
    }
    let mut facts = Vec::new();
    for (_, op_totals) in by_op {
        let advice = advice::advise(op_totals);
        for fact in advice
            .slowest
            .first()
            .into_iter()
            .chain(advice.most_missed.first())
        {
            if !facts.contains(&fact.fact) {
                facts.push(fact.fact);
            }
        }
    }
    facts.sort();
    facts
}

/// The bonuses the coach gives a student with `progress`, who has practiced the exercises
/// with the slugs `practiced`: the exercises they most need, each with its bonus factor.
pub fn choose(progress: &mastery::Progress, practiced: &[String]) -> Vec<(&'static Exercise, f64)> {
    let mut exercises: Vec<&'static Exercise> = ALL_EXERCISES.iter().collect();
    // A stable sort, so exercises that need it equally keep their order on the site.
    exercises.sort_by(|a, b| need(progress, practiced, a).total_cmp(&need(progress, practiced, b)));
    exercises.into_iter().zip(gold::COACH_BONUSES).collect()
}

/// How little a student needs an exercise, lowest for the one they need most: exercises at
/// their goal last, then those not yet practiced, and within each, those furthest from
/// their goal first.
fn need(progress: &mastery::Progress, practiced: &[String], exercise: &Exercise) -> f64 {
    let exercise_progress = progress.of(exercise);
    let group = if exercise_progress.at_goal() {
        2.0
    } else if practiced.iter().any(|slug| slug == exercise.slug) {
        0.0
    } else {
        1.0
    };
    group + exercise_progress.toward_goal.min(1.0) * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::facts::Fact;

    fn answers(facts: impl IntoIterator<Item = Fact>, count: usize) -> Vec<db::RecentFactAnswer> {
        facts
            .into_iter()
            .flat_map(|fact| {
                (0..count).map(move |_| db::RecentFactAnswer {
                    fact: fact.slug(),
                    ms_per_digit: 1000.0,
                    mistake: false,
                    answered_at: 0,
                })
            })
            .collect()
    }

    fn slugs(chosen: &[(&Exercise, f64)]) -> Vec<&'static str> {
        chosen.iter().map(|(exercise, _)| exercise.slug).collect()
    }

    #[test]
    fn bonuses_go_to_practiced_exercises_furthest_from_their_goal_first() {
        // Times 2 is at its goal, times 3 nearly there, and times 4 just started.
        let mut recent = answers((2..=9).map(|y| Fact::multiply(2, y)), 5);
        recent.extend(answers((2..=9).map(|y| Fact::multiply(3, y)), 3));
        recent.extend(answers([Fact::multiply(4, 5)], 5));
        let progress = mastery::progress(&recent, &mastery::Clears::default());
        let practiced: Vec<String> = ["mul-times-2", "mul-times-3", "mul-times-4"]
            .map(String::from)
            .to_vec();
        let chosen = choose(&progress, &practiced);
        assert_eq!(chosen.len(), gold::COACH_BONUSES.len());
        assert_eq!(&slugs(&chosen)[..2], ["mul-times-4", "mul-times-3"]);
        assert_eq!(chosen[0].1, 1.5);
        assert_eq!(chosen[3].1, 1.25);
        assert!(!slugs(&chosen).contains(&"mul-times-2"));
    }

    #[test]
    fn a_new_student_gets_bonuses_on_the_first_exercises() {
        let chosen = choose(&mastery::progress(&[], &mastery::Clears::default()), &[]);
        let first: Vec<&str> = ALL_EXERCISES
            .iter()
            .take(4)
            .map(|exercise| exercise.slug)
            .collect();
        assert_eq!(slugs(&chosen), first);
    }

    fn totals(fact: Fact, answers: i64, mistakes: i64, mean_ms_per_digit: f64) -> db::FactTotals {
        db::FactTotals {
            fact: fact.slug(),
            answers,
            mistakes,
            mean_ms_per_digit,
        }
    }

    #[test]
    fn the_coach_clears_the_slowest_and_most_missed_fact_of_each_op() {
        let cleared = facts_to_clear(vec![
            totals(Fact::add(3, 4, false), 10, 0, 900.0),
            totals(Fact::add(6, 2, false), 10, 4, 1000.0),
            totals(Fact::add(5, 5, false), 10, 0, 2500.0),
            totals(Fact::multiply(7, 8), 10, 3, 3000.0),
            totals(Fact::multiply(6, 7), 10, 0, 1500.0),
            // Too few answers to judge.
            totals(Fact::multiply(9, 9), 2, 2, 9000.0),
        ]);
        // Addition's slowest and most missed are different facts; multiplication's are
        // the same fact, cleared once.
        let mut expected = vec![
            Fact::add(5, 5, false),
            Fact::add(6, 2, false),
            Fact::multiply(7, 8),
        ];
        expected.sort();
        assert_eq!(cleared, expected);
    }

    #[test]
    fn without_mistakes_only_the_slowest_fact_is_cleared() {
        let cleared = facts_to_clear(vec![
            totals(Fact::add(3, 4, false), 10, 0, 900.0),
            totals(Fact::add(5, 5, false), 10, 0, 2500.0),
        ]);
        assert_eq!(cleared, [Fact::add(5, 5, false)]);
        assert!(facts_to_clear(Vec::new()).is_empty());
    }
}
