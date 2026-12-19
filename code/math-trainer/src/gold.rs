//! How much gold an answer earns:
//!
//! `floor(accuracy × heat × rate × value)`
//!
//! An answer's value adapts to the student, so that answering at their own pace earns
//! [`GOLD_PER_MINUTE`] before the other factors. Each factor is worked out by its own
//! function here, so each can be tuned alone.
//!
//! Gold is also paid for bonuses, which the coach hands out to exercises each day and of
//! which completing an exercise uses up one (see [`bonus_gold`]), and once for reaching an
//! exercise's accuracy goal (see [`goal_award`]) and for completing a skill (see
//! [`SKILL_AWARD`]).

/// Gold a minute of practice earns before the factors other than value.
const GOLD_PER_MINUTE: f64 = 1000.0;

/// The most answers a student's pace averages: until they have this many in an exercise,
/// their pace is the average of all of them, and after, each answer replaces a tenth of it.
const PACE_WINDOW: u32 = 10;

/// Practice in a day, in milliseconds, that heats a student up: 12 minutes.
const HEAT_PRACTICE_MS: f64 = 12.0 * 60_000.0;

/// Heat added once a student has practiced [`HEAT_PRACTICE_MS`] in a day.
const HEAT_FOR_PRACTICE: f64 = 0.5;

/// The rate answers pay at in an exercise already at its accuracy goal, which students may
/// still practice.
const AT_GOAL_RATE: f64 = 0.5;

/// Gold awarded once, the first time an exercise reaches its accuracy goal.
const GOAL_AWARD: u32 = 1000;

/// Gold awarded once, the first time every exercise of a skill is at its accuracy goal.
pub const SKILL_AWARD: u32 = 500;

/// Gold awarded instead of [`GOAL_AWARD`] for the goal of an exercise that mixes a skill's
/// facts at random, which takes mastering the whole skill.
const RANDOM_GOAL_AWARD: u32 = 2000;

/// The bonus factors the coach hands out to a student each day, to the exercises they
/// most need, in that order. They last only that day.
pub const COACH_BONUSES: [f64; 4] = [1.5, 1.5, 1.25, 1.25];

/// Gold for an answer worth `value`, with `digits` digits, typed after `errors` wrong
/// keys, by a student with `heat`, in an exercise that has a `bonus` waiting and is
/// `at_goal` before the answer. How long the answer took plays no part beyond the
/// student's pace, which sets `value`. A failed question earns none, which is up to the
/// caller.
pub fn gold_for(
    value: f64,
    digits: usize,
    errors: u32,
    heat: f64,
    bonus: bool,
    at_goal: bool,
) -> u32 {
    let digits = digits.max(1);
    let gold = accuracy_factor(errors, digits, bonus) * heat * rate(at_goal) * value;
    gold.floor() as u32
}

/// The gold awarded once for first reaching the accuracy goal of an exercise, which is
/// `random` if it mixes a skill's facts at random.
pub fn goal_award(random: bool) -> u32 {
    if random {
        RANDOM_GOAL_AWARD
    } else {
        GOAL_AWARD
    }
}

/// The gold a bonus with `factor` pays on completing an exercise whose answers earned
/// `gold`: what the factor adds to it.
pub fn bonus_gold(gold: u32, factor: f64) -> u32 {
    (f64::from(gold) * (factor - 1.0)).floor().max(0.0) as u32
}

/// A bonus factor as it is shown, such as `×1.5`.
pub fn bonus_label(factor: f64) -> String {
    format!("×{factor}")
}

/// A student's pace in an exercise: a rolling average of the practice time of their
/// answers to it, over up to [`PACE_WINDOW`] answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pace {
    /// Milliseconds of practice an answer.
    pub practice_ms: f64,
    /// How many answers the average is over, up to [`PACE_WINDOW`].
    pub answers: u32,
}

/// The value of an answer with `practice_ms` of practice by a student with `pace` in its
/// exercise: the gold [`GOLD_PER_MINUTE`] pays for that pace. A student without a pace,
/// such as on their first answer or as the guest, is paced by the answer itself.
pub fn answer_value(pace: Option<Pace>, practice_ms: f64) -> f64 {
    let pace_ms = pace.map_or(practice_ms, |pace| pace.practice_ms);
    GOLD_PER_MINUTE * pace_ms / 60_000.0
}

/// A student's pace after an answer with `practice_ms` of practice: the average of their
/// answers so far and this one, while they have fewer than [`PACE_WINDOW`], and after that
/// their pace weighted `PACE_WINDOW - 1` to 1 against the answer.
pub fn next_pace(pace: Option<Pace>, practice_ms: f64) -> Pace {
    let Some(pace) = pace else {
        return Pace {
            practice_ms,
            answers: 1,
        };
    };
    let weight = f64::from(pace.answers.min(PACE_WINDOW - 1));
    Pace {
        practice_ms: (weight * pace.practice_ms + practice_ms) / (weight + 1.0),
        answers: (pace.answers + 1).min(PACE_WINDOW),
    }
}

/// 1 for an answer without wrong keys, 0.8 for fewer wrong keys than it has digits (0.9 in
/// an exercise with a bonus waiting, since the coach sends students to the exercises they
/// find hard), and 0 otherwise.
fn accuracy_factor(errors: u32, digits: usize, bonus: bool) -> f64 {
    match errors {
        0 => 1.0,
        errors if (errors as usize) < digits && bonus => 0.9,
        errors if (errors as usize) < digits => 0.8,
        _ => 0.0,
    }
}

/// [`AT_GOAL_RATE`] in an exercise already at its accuracy goal, and 1 otherwise.
fn rate(at_goal: bool) -> f64 {
    if at_goal { AT_GOAL_RATE } else { 1.0 }
}

/// A student's heat, which multiplies the gold they earn, from the milliseconds they have
/// practiced so far today. It starts each day at 1, and rises by [`HEAT_FOR_PRACTICE`]
/// once they have practiced for [`HEAT_PRACTICE_MS`].
pub fn heat(practice_ms_today: f64) -> f64 {
    let mut heat = 1.0;
    if practice_ms_today >= HEAT_PRACTICE_MS {
        heat += HEAT_FOR_PRACTICE;
    }
    heat
}

/// Whether a student's heat is above where each day starts, so they are shown a flame.
pub fn is_heated(heat: f64) -> bool {
    heat > 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_keys_cost_a_fifth_until_there_are_as_many_as_digits() {
        assert_eq!(accuracy_factor(0, 2, false), 1.0);
        assert_eq!(accuracy_factor(1, 2, false), 0.8);
        assert_eq!(accuracy_factor(2, 2, false), 0.0);
        assert_eq!(accuracy_factor(1, 1, false), 0.0);
        assert_eq!(accuracy_factor(2, 3, false), 0.8);
    }

    #[test]
    fn random_exercises_award_double_for_their_goal() {
        assert_eq!(goal_award(false), 1000);
        assert_eq!(goal_award(true), 2000);
    }

    #[test]
    fn bonuses_ease_the_penalty_for_wrong_keys() {
        assert_eq!(accuracy_factor(1, 2, true), 0.9);
        assert_eq!(accuracy_factor(2, 2, true), 0.0);
    }

    #[test]
    fn bonuses_multiply_the_gold_of_the_exercise() {
        assert_eq!(bonus_gold(400, 1.5), 200);
        assert_eq!(bonus_gold(401, 1.25), 100);
        assert_eq!(bonus_gold(0, 1.5), 0);
        assert_eq!(bonus_label(1.5), "×1.5");
        assert_eq!(bonus_label(1.25), "×1.25");
    }

    #[test]
    fn heat_rises_after_12_minutes_of_practice_in_a_day() {
        assert_eq!(heat(0.0), 1.0);
        assert_eq!(heat(11.9 * 60_000.0), 1.0);
        assert_eq!(heat(12.0 * 60_000.0), 1.5);
        assert!(!is_heated(heat(0.0)));
        assert!(is_heated(heat(12.0 * 60_000.0)));
    }

    #[test]
    fn gold_multiplies_the_factors_and_rounds_down() {
        assert_eq!(gold_for(25.5, 1, 0, 1.0, false, false), 25);
        // 0.8 for a wrong key, or 0.9 with a bonus waiting.
        assert_eq!(gold_for(50.5, 2, 1, 1.0, false, false), 40);
        assert_eq!(gold_for(50.5, 2, 1, 1.0, true, false), 45);
        assert_eq!(gold_for(50.5, 2, 0, 1.5, false, false), 75);
        // As many wrong keys as digits earns nothing.
        assert_eq!(gold_for(50.5, 2, 2, 1.5, true, false), 0);
    }

    #[test]
    fn exercises_at_their_goal_pay_half() {
        assert_eq!(gold_for(50.5, 2, 0, 1.0, false, true), 25);
        assert_eq!(gold_for(50.5, 2, 1, 1.5, false, true), 30);
    }

    #[test]
    fn a_first_answer_is_paced_by_itself() {
        // So it earns the gold for a minute of practice at its own speed.
        assert!((answer_value(None, 3000.0) - 50.0).abs() < 1e-9);
        let pace = Pace {
            practice_ms: 1500.0,
            answers: 4,
        };
        assert!((answer_value(Some(pace), 3000.0) - 25.0).abs() < 1e-9);
    }

    #[test]
    fn a_minute_at_a_pace_earns_the_gold_for_a_minute() {
        let pace = Pace {
            practice_ms: 1400.0,
            answers: PACE_WINDOW,
        };
        let per_minute = answer_value(Some(pace), 1400.0) * 60_000.0 / 1400.0;
        assert!((per_minute - GOLD_PER_MINUTE).abs() < 1e-9);
    }

    #[test]
    fn the_pace_averages_up_to_ten_answers() {
        let first = next_pace(None, 3000.0);
        assert_eq!(
            first,
            Pace {
                practice_ms: 3000.0,
                answers: 1
            }
        );
        // The second answer counts as much as the first.
        let second = next_pace(Some(first), 2000.0);
        assert_eq!(
            second,
            Pace {
                practice_ms: 2500.0,
                answers: 2
            }
        );
        // From the tenth answer on, each answer replaces a tenth of the pace.
        let full = Pace {
            practice_ms: 2000.0,
            answers: PACE_WINDOW,
        };
        let next = next_pace(Some(full), 1000.0);
        assert!((next.practice_ms - 1900.0).abs() < 1e-9);
        assert_eq!(next.answers, PACE_WINDOW);
        // The ten answers before it count alike, whichever came first.
        let pace = [
            1000.0, 2000.0, 3000.0, 4000.0, 5000.0, 1000.0, 2000.0, 3000.0, 4000.0, 5000.0,
        ]
        .into_iter()
        .fold(None, |pace, ms| Some(next_pace(pace, ms)))
        .unwrap();
        assert!((pace.practice_ms - 3000.0).abs() < 1e-9);
        assert_eq!(pace.answers, PACE_WINDOW);
    }
}
