//! How much gold an answer earns:
//!
//! `floor(accuracy × heat × challenge × value)`
//!
//! An answer's value adapts to the student, so that answering at their own pace earns
//! [`GOLD_PER_MINUTE`] before the other factors. The challenge pays more for exercises the
//! student has yet to master and less for those they have, to lead them on to harder ones.
//! Each factor is worked out by its own function here, so each can be tuned alone.
//!
//! Reaching a level in an exercise also awards gold once; see [`level_award`].

use crate::mastery::{Level, Speed};

/// Gold a minute of practice earns before the factors other than value.
const GOLD_PER_MINUTE: f64 = 1000.0;

/// How much a student's pace counts against each new answer's practice time when the
/// answer moves it: 60 to 1.
const PACE_WEIGHT: f64 = 60.0;

/// Starting value of an answer, before the student has a pace in the exercise, whatever its
/// length.
const BASE: f64 = 0.5;

/// Starting value of an answer for each digit it has.
const PER_DIGIT: f64 = 25.0;

/// Practice in a day, in milliseconds, that heats a student up: 12 minutes.
const HEAT_PRACTICE_MS: f64 = 12.0 * 60_000.0;

/// Heat added once a student has practiced [`HEAT_PRACTICE_MS`] in a day.
const HEAT_FOR_PRACTICE: f64 = 0.5;

/// Gold for an answer worth `value`, with `digits` digits, typed after `errors` wrong
/// keys, by a student with `heat`, in an exercise that is the `challenge` for them. How
/// long the answer took plays no part beyond the student's pace, which sets `value`. A
/// failed question earns none, which is up to the caller.
pub fn gold_for(value: f64, digits: usize, errors: u32, heat: f64, challenge: Challenge) -> u32 {
    let digits = digits.max(1);
    let gold = accuracy_factor(errors, digits, challenge) * heat * challenge.factor() * value;
    gold.floor() as u32
}

/// How much of a challenge an exercise is for a student, from the best level they have
/// reached in it against their speed goal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Challenge {
    /// Not started, or still learning: not yet accurate.
    New,
    /// Accurate, or fluent at a speed slower than their goal.
    Growing,
    /// Fluent at their goal.
    AtGoal,
    /// Fluent at a speed faster than their goal.
    PastGoal,
}

impl Challenge {
    /// The challenge of an exercise whose best level is `best`, for a student with the
    /// speed goal `goal`.
    pub fn of(best: Level, goal: Speed) -> Challenge {
        match best {
            Level::NotStarted | Level::Learning => Challenge::New,
            Level::Accurate => Challenge::Growing,
            Level::Fluent(speed) if speed < goal => Challenge::Growing,
            Level::Fluent(speed) if speed == goal => Challenge::AtGoal,
            Level::Fluent(_) => Challenge::PastGoal,
        }
    }

    /// What the challenge multiplies gold by.
    pub fn factor(self) -> f64 {
        match self {
            Challenge::New => 1.5,
            Challenge::Growing => 1.25,
            Challenge::AtGoal => 0.75,
            Challenge::PastGoal => 0.5,
        }
    }

    /// Whether the exercise pays more than usual, which also eases the penalty for wrong
    /// keys, since a challenge brings more of them.
    pub fn is_bonus(self) -> bool {
        self.factor() > 1.0
    }

    /// The factor as it is shown, such as `×1.5`.
    pub fn label(self) -> String {
        format!("×{}", self.factor())
    }

    /// Why the exercise pays what it does, for the student.
    pub fn explanation(self) -> &'static str {
        match self {
            Challenge::New => "You're still learning this one, so it pays 1.5× gold.",
            Challenge::Growing => {
                "You haven't reached your speed goal here yet, so it pays 1.25× gold."
            }
            Challenge::AtGoal => {
                "You've reached your speed goal here, so it pays 0.75× gold. Exercises you're still learning pay more."
            }
            Challenge::PastGoal => {
                "You're past your speed goal here, so it pays 0.5× gold. Exercises you're still learning pay more."
            }
        }
    }
}

/// Gold awarded once for an exercise reaching `level` for the first time: for becoming
/// accurate, and for becoming fluent, which is first at the slowest speed. Faster speeds
/// award nothing more, since the challenge already pays less for them.
pub fn level_award(level: Level) -> u32 {
    match level {
        Level::Accurate => 1000,
        Level::Fluent(Speed::Bronze) => 2000,
        _ => 0,
    }
}

/// The value of an answer by a student with a pace of `pace_ms`: the gold
/// [`GOLD_PER_MINUTE`] pays for that much practice.
pub fn answer_value(pace_ms: f64) -> f64 {
    GOLD_PER_MINUTE * pace_ms / 60_000.0
}

/// The pace, in milliseconds of practice an answer, of a student who has none yet in an
/// exercise, for an answer with `digits` digits: the practice the starting value pays for,
/// so their first answer is worth the starting value.
pub fn starting_pace(digits: usize) -> f64 {
    starting_value(digits) / GOLD_PER_MINUTE * 60_000.0
}

/// A student's pace after an answer with `practice_ms` of practice: a rolling average,
/// with their pace before it weighted [`PACE_WEIGHT`] to 1 against the answer.
pub fn next_pace(pace_ms: f64, practice_ms: f64) -> f64 {
    (PACE_WEIGHT * pace_ms + practice_ms) / (PACE_WEIGHT + 1.0)
}

/// The value of an answer with `digits` digits before the student has a pace of their own.
fn starting_value(digits: usize) -> f64 {
    BASE + PER_DIGIT * digits.max(1) as f64
}

/// 1 for an answer without wrong keys, 0.8 for fewer wrong keys than it has digits (0.9 in
/// a bonus challenge), and 0 otherwise.
fn accuracy_factor(errors: u32, digits: usize, challenge: Challenge) -> f64 {
    match errors {
        0 => 1.0,
        errors if (errors as usize) < digits && challenge.is_bonus() => 0.9,
        errors if (errors as usize) < digits => 0.8,
        _ => 0.0,
    }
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
        let at_goal = Challenge::AtGoal;
        assert_eq!(accuracy_factor(0, 2, at_goal), 1.0);
        assert_eq!(accuracy_factor(1, 2, at_goal), 0.8);
        assert_eq!(accuracy_factor(2, 2, at_goal), 0.0);
        assert_eq!(accuracy_factor(1, 1, at_goal), 0.0);
        assert_eq!(accuracy_factor(2, 3, at_goal), 0.8);
    }

    #[test]
    fn bonus_challenges_ease_the_penalty_for_wrong_keys() {
        assert_eq!(accuracy_factor(1, 2, Challenge::New), 0.9);
        assert_eq!(accuracy_factor(1, 2, Challenge::Growing), 0.9);
        assert_eq!(accuracy_factor(2, 2, Challenge::New), 0.0);
    }

    #[test]
    fn exercises_pay_more_until_the_speed_goal() {
        let silver = Speed::Silver;
        let of = |level| Challenge::of(level, silver);
        assert_eq!(of(Level::NotStarted), Challenge::New);
        assert_eq!(of(Level::Learning), Challenge::New);
        assert_eq!(of(Level::Accurate), Challenge::Growing);
        assert_eq!(of(Level::Fluent(Speed::Bronze)), Challenge::Growing);
        assert_eq!(of(Level::Fluent(Speed::Silver)), Challenge::AtGoal);
        assert_eq!(of(Level::Fluent(Speed::Gold)), Challenge::PastGoal);
        assert_eq!(Challenge::New.label(), "×1.5");
        assert_eq!(Challenge::PastGoal.label(), "×0.5");
    }

    #[test]
    fn becoming_accurate_and_fluent_award_gold_once() {
        assert_eq!(level_award(Level::Learning), 0);
        assert_eq!(level_award(Level::Accurate), 1000);
        assert_eq!(level_award(Level::Fluent(Speed::Bronze)), 2000);
        assert_eq!(level_award(Level::Fluent(Speed::Silver)), 0);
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
        let (new, at_goal, past_goal) = (Challenge::New, Challenge::AtGoal, Challenge::PastGoal);
        // 0.75 × 25.5, and 0.8 of that for a wrong key.
        assert_eq!(gold_for(25.5, 1, 0, 1.0, at_goal), 19);
        assert_eq!(gold_for(50.5, 2, 1, 1.0, at_goal), 30);
        assert_eq!(gold_for(50.5, 2, 0, 1.0, past_goal), 25);
        // 1.5 × 50.5, and 0.9 of that for a wrong key.
        assert_eq!(gold_for(50.5, 2, 0, 1.0, new), 75);
        assert_eq!(gold_for(50.5, 2, 1, 1.0, new), 68);
        assert_eq!(gold_for(50.5, 2, 0, 1.5, new), 113);
        // As many wrong keys as digits earns nothing.
        assert_eq!(gold_for(50.5, 2, 2, 1.5, new), 0);
    }

    #[test]
    fn answers_start_at_a_value_for_their_length() {
        assert!((answer_value(starting_pace(1)) - 25.5).abs() < 1e-9);
        assert!((answer_value(starting_pace(2)) - 50.5).abs() < 1e-9);
    }

    #[test]
    fn a_minute_at_a_pace_earns_the_gold_for_a_minute() {
        let pace_ms = 1400.0;
        let per_minute = answer_value(pace_ms) * 60_000.0 / pace_ms;
        assert!((per_minute - GOLD_PER_MINUTE).abs() < 1e-9);
    }

    #[test]
    fn each_answer_moves_the_pace_a_61st_of_the_way() {
        assert!((next_pace(1530.0, 1530.0) - 1530.0).abs() < 1e-9);
        assert!((next_pace(1530.0, 1469.0) - 1529.0).abs() < 1e-9);
        // Many answers at one pace bring the pace to it.
        let pace = (0..1000).fold(starting_pace(1), |pace, _| next_pace(pace, 900.0));
        assert!((pace - 900.0).abs() < 1.0, "{pace}");
    }
}
