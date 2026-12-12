//! How much gold an answer earns:
//!
//! `floor(accuracy × speed × heat × difficulty × value)`
//!
//! An answer's value adapts to the student, so that answering at their own pace earns
//! [`GOLD_PER_MINUTE`] before the other factors. Each factor is worked out by its
//! own function here, so each can be tuned alone.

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

/// Gold for an answer worth `value`, with `digits` digits, typed in `elapsed_ms`
/// milliseconds after `errors` wrong keys, by a student with `heat`. A failed question
/// earns none, which is up to the caller.
pub fn gold_for(value: f64, elapsed_ms: f64, digits: usize, errors: u32, heat: f64) -> u32 {
    let digits = digits.max(1);
    let gold = accuracy_factor(errors, digits)
        * speed_factor(elapsed_ms / digits as f64)
        * heat
        * difficulty_factor()
        * value;
    gold.floor() as u32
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

/// 1 for an answer without wrong keys, 0.8 for fewer wrong keys than it has digits, and
/// 0 otherwise.
fn accuracy_factor(errors: u32, digits: usize) -> f64 {
    match errors {
        0 => 1.0,
        errors if (errors as usize) < digits => 0.8,
        _ => 0.0,
    }
}

/// By the time an answer took for each digit, in milliseconds: 0.8 over 3 seconds, and 1
/// otherwise. Faster answers earn no more, since an answer's value already follows the
/// student's pace.
fn speed_factor(ms_per_digit: f64) -> f64 {
    if ms_per_digit > 3000.0 { 0.8 } else { 1.0 }
}

/// How hard the question is for the student. Always 1 for now; later, harder exercises
/// for the student's level will earn more.
fn difficulty_factor() -> f64 {
    1.0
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
        assert_eq!(accuracy_factor(0, 2), 1.0);
        assert_eq!(accuracy_factor(1, 2), 0.8);
        assert_eq!(accuracy_factor(2, 2), 0.0);
        assert_eq!(accuracy_factor(1, 1), 0.0);
        assert_eq!(accuracy_factor(2, 3), 0.8);
    }

    #[test]
    fn only_slow_answers_earn_less() {
        assert_eq!(speed_factor(3500.0), 0.8);
        assert_eq!(speed_factor(3000.0), 1.0);
        assert_eq!(speed_factor(1100.0), 1.0);
        assert_eq!(speed_factor(100.0), 1.0);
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
        assert_eq!(gold_for(25.5, 2500.0, 1, 0, 1.0), 25);
        assert_eq!(gold_for(25.5, 4000.0, 1, 0, 1.0), 20);
        assert_eq!(gold_for(50.5, 2250.0, 2, 1, 1.0), 40);
        assert_eq!(gold_for(50.5, 2250.0, 2, 0, 1.5), 75);
        // As many wrong keys as digits earns nothing.
        assert_eq!(gold_for(50.5, 2250.0, 2, 2, 1.5), 0);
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
