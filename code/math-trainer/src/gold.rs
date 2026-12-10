//! How much gold an answer earns:
//!
//! `floor(accuracy × speed × heat × difficulty × (BASE + PER_DIGIT × digits))`
//!
//! Each factor is worked out by its own function here, so each can be tuned alone.

/// Gold an answer earns before its factors, whatever its length.
const BASE: f64 = 0.5;

/// Gold an answer earns before its factors for each digit it has.
const PER_DIGIT: f64 = 25.0;

/// Practice in a day, in milliseconds, that heats a student up: 12 minutes.
const HEAT_PRACTICE_MS: f64 = 12.0 * 60_000.0;

/// Heat added once a student has practiced [`HEAT_PRACTICE_MS`] in a day.
const HEAT_FOR_PRACTICE: f64 = 0.5;

/// Gold for an answer with `digits` digits, typed in `elapsed_ms` milliseconds after
/// `errors` wrong keys, by a student with `heat`. A failed question earns none, which is up
/// to the caller.
pub fn gold_for(elapsed_ms: f64, digits: usize, errors: u32, heat: f64) -> u32 {
    let digits = digits.max(1);
    let gold = accuracy_factor(errors, digits)
        * speed_factor(elapsed_ms / digits as f64)
        * heat
        * difficulty_factor()
        * (BASE + PER_DIGIT * digits as f64);
    gold.floor() as u32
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

/// By the time an answer took for each digit, in milliseconds: 0.8 over 3 seconds, 1 from
/// 3 down to 2 seconds, then rising steadily to 2 at 0.25 seconds, and 2.5 for anything
/// faster.
fn speed_factor(ms_per_digit: f64) -> f64 {
    let seconds = ms_per_digit / 1000.0;
    if seconds > 3.0 {
        0.8
    } else if seconds >= 2.0 {
        1.0
    } else if seconds >= 0.25 {
        1.0 + (2.0 - seconds) / (2.0 - 0.25)
    } else {
        2.5
    }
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
    fn faster_answers_earn_more() {
        assert_eq!(speed_factor(3500.0), 0.8);
        assert_eq!(speed_factor(3000.0), 1.0);
        assert_eq!(speed_factor(2000.0), 1.0);
        assert!((speed_factor(1125.0) - 1.5).abs() < 1e-9);
        assert!((speed_factor(250.0) - 2.0).abs() < 1e-9);
        assert_eq!(speed_factor(200.0), 2.5);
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
        // One digit is worth 25.5 before its factors.
        assert_eq!(gold_for(2500.0, 1, 0, 1.0), 25);
        assert_eq!(gold_for(4000.0, 1, 0, 1.0), 20);
        assert_eq!(gold_for(100.0, 1, 0, 1.0), 63);
        // Two digits are worth 50.5: at 1.125 s a digit, 1.5 × 50.5.
        assert_eq!(gold_for(2250.0, 2, 0, 1.0), 75);
        assert_eq!(gold_for(2250.0, 2, 1, 1.0), 60);
        assert_eq!(gold_for(2250.0, 2, 0, 1.5), 113);
        // As many wrong keys as digits earns nothing.
        assert_eq!(gold_for(2250.0, 2, 2, 1.5), 0);
    }
}
