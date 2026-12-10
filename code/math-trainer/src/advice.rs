//! Advice on what a student should practice next, from how they do on each fact: the
//! slowest facts, the facts with the most mistakes, and the exercise of a skill that best
//! practices them.
//!
//! A fact is slow for its time for each digit of its answer. A fact answered only a few
//! times says little, so mistakes, and the weakness that chooses exercises, are judged as if
//! the fact also had [`PRIOR_ANSWERS`] answers as good as the student's average: a fact
//! missed 2 times out of 3 ranks below one missed 15 times out of 29.

use crate::{ALL_EXERCISES, Exercise, Op, Skill, db};

/// Answers a fact needs before it is listed.
const MIN_ANSWERS: i64 = 3;

/// Typical answers each fact is judged as also having, at the student's average.
const PRIOR_ANSWERS: f64 = 5.0;

/// Facts in each list.
const LIST_LENGTH: usize = 5;

/// Exercises facts are grouped under at most.
const EXERCISES: usize = 3;

/// A fact, such as 7 × 8, with the student's totals for it and how it compares with
/// their average.
#[derive(Clone)]
pub struct Fact {
    pub op: Op,
    pub x: u8,
    pub y: u8,
    pub totals: db::FactTotals,
    /// The fact's time for each digit as a multiple of the student's average, judged with
    /// [`PRIOR_ANSWERS`].
    slowness: f64,
    /// The fact's mistake rate as a multiple of the student's average, judged with
    /// [`PRIOR_ANSWERS`]; 1 when they make no mistakes at all.
    missing: f64,
}

impl Fact {
    /// Reads a fact's totals, if they name a valid fact, and compares it with the
    /// student's average.
    fn new(totals: db::FactTotals, average: &Average) -> Option<Self> {
        let op = Op::from_signal(&totals.op)?;
        let answers = totals.answers as f64;
        let judged = |total: f64, average: f64| {
            (total + PRIOR_ANSWERS * average) / (answers + PRIOR_ANSWERS) / average
        };
        let slowness = judged(totals.mean_ms_per_digit * answers, average.ms_per_digit);
        let missing = if average.mistake_rate > 0.0 {
            judged(totals.mistakes as f64, average.mistake_rate)
        } else {
            1.0
        };
        Some(Fact {
            op,
            x: u8::try_from(totals.x).ok()?,
            y: u8::try_from(totals.y).ok()?,
            totals,
            slowness,
            missing,
        })
    }

    /// The fact as written, such as `7 × 8`.
    pub fn label(&self) -> String {
        format!("{} {} {}", self.x, self.op.symbol(), self.y)
    }

    /// How much worse than average the fact is, slower and missed more, for choosing
    /// exercises: 0 for a fact at or better than average.
    fn weakness(&self) -> f64 {
        (self.slowness - 1.0).max(0.0) + (self.missing - 1.0).max(0.0)
    }

    fn is(&self, other: &Fact) -> bool {
        (self.op, self.x, self.y) == (other.op, other.x, other.y)
    }
}

/// A student's average over all their answers.
struct Average {
    mistake_rate: f64,
    ms_per_digit: f64,
}

impl Average {
    fn of(facts: &[db::FactTotals]) -> Self {
        let answers: i64 = facts.iter().map(|fact| fact.answers).sum();
        let answers = answers.max(1) as f64;
        Average {
            mistake_rate: facts.iter().map(|fact| fact.mistakes).sum::<i64>() as f64 / answers,
            ms_per_digit: facts
                .iter()
                .map(|fact| fact.mean_ms_per_digit * fact.answers as f64)
                .sum::<f64>()
                / answers,
        }
    }
}

/// What a student should practice next.
pub struct Advice {
    /// The facts answered most slowly, for the length of their answers, slowest first.
    pub slowest: Vec<Fact>,
    /// The facts answered wrongly most often, most often first. Facts never answered
    /// wrongly are left out.
    pub most_missed: Vec<Fact>,
    /// The facts in either list worse than the student's average, each once, weakest first.
    weak: Vec<Fact>,
}

impl Advice {
    /// The exercise of a skill that practices the most weakness among the weak facts, with
    /// the weak facts it practices, weakest first. Each fact counts toward the most specific
    /// of the skill's exercises that ask it, so a weak 7 × 8 leads to times 7 or times 8
    /// rather than random multiplication; the first exercise listed wins a tie. None when
    /// none of the skill's exercises asks a weak fact.
    pub fn next_in(&self, skill: Skill) -> Option<(&'static Exercise, Vec<String>)> {
        let candidates: Vec<Vec<&'static Exercise>> = self
            .weak
            .iter()
            .map(|fact| most_specific_among(skill.exercises(), fact.op, fact.x, fact.y))
            .collect();
        let practiced = vec![false; self.weak.len()];
        let mut best: Option<(&'static Exercise, Vec<usize>, f64)> = None;
        for exercise in skill.exercises() {
            let facts = facts_for(exercise, &candidates, &practiced);
            let weakness: f64 = facts.iter().map(|&i| self.weak[i].weakness()).sum();
            if weakness > best.as_ref().map_or(0.0, |(.., most)| *most) {
                best = Some((exercise, facts, weakness));
            }
        }
        best.map(|(exercise, facts, _)| {
            (
                exercise,
                facts.iter().map(|&i| self.weak[i].label()).collect(),
            )
        })
    }
}

/// Advises a student from their totals for each fact.
pub fn advise(facts: Vec<db::FactTotals>) -> Advice {
    let average = Average::of(&facts);
    let judged = || {
        facts
            .iter()
            .filter(|totals| totals.answers >= MIN_ANSWERS)
            .cloned()
            .filter_map(|totals| Fact::new(totals, &average))
    };
    let mut slowest: Vec<Fact> = judged().collect();
    // By the time for each digit shown with them, so the list reads in order.
    slowest.sort_by(|a, b| {
        b.totals
            .mean_ms_per_digit
            .total_cmp(&a.totals.mean_ms_per_digit)
    });
    slowest.truncate(LIST_LENGTH);
    let mut most_missed: Vec<Fact> = judged().filter(|fact| fact.totals.mistakes > 0).collect();
    most_missed.sort_by(|a, b| b.missing.total_cmp(&a.missing));
    most_missed.truncate(LIST_LENGTH);

    // The weak facts in either list, each once, weakest first.
    let mut weak: Vec<Fact> = Vec::new();
    for fact in most_missed.iter().chain(&slowest) {
        if fact.weakness() > 0.0 && !weak.iter().any(|other| other.is(fact)) {
            weak.push(fact.clone());
        }
    }
    weak.sort_by(|a, b| b.weakness().total_cmp(&a.weakness()));
    Advice {
        slowest,
        most_missed,
        weak,
    }
}

/// The indexes of the facts an exercise practices that no exercise chosen so far does,
/// given each fact's `candidates` and whether it is `practiced` already.
fn facts_for(exercise: &Exercise, candidates: &[Vec<&Exercise>], practiced: &[bool]) -> Vec<usize> {
    (0..candidates.len())
        .filter(|&i| {
            !practiced[i]
                && candidates[i]
                    .iter()
                    .any(|other| other.slug == exercise.slug)
        })
        .collect()
}

/// Groups facts under the most specific exercises that practice them, for up to
/// [`EXERCISES`] exercises, given in order of how much each needs practice. Each exercise chosen
/// is the one that practices the most facts not yet grouped; the first exercise listed wins
/// a tie. Facts are written as they are given, and each exercise's facts keep their order.
pub fn exercises_for(facts: &[(Op, u8, u8)]) -> Vec<(&'static Exercise, Vec<String>)> {
    let candidates: Vec<Vec<&'static Exercise>> = facts
        .iter()
        .map(|&(op, x, y)| most_specific_exercises(op, x, y))
        .collect();
    let mut grouped = vec![false; facts.len()];
    let mut chosen = Vec::new();
    while chosen.len() < EXERCISES {
        let mut best: Option<(&'static Exercise, Vec<usize>)> = None;
        for exercise in ALL_EXERCISES {
            let indexes = facts_for(exercise, &candidates, &grouped);
            if indexes.len() > best.as_ref().map_or(0, |(_, most)| most.len()) {
                best = Some((exercise, indexes));
            }
        }
        let Some((exercise, indexes)) = best else {
            break;
        };
        for &i in &indexes {
            grouped[i] = true;
        }
        let labels = indexes
            .iter()
            .map(|&i| {
                let (op, x, y) = facts[i];
                format!("{x} {} {y}", op.symbol())
            })
            .collect();
        chosen.push((exercise, labels));
    }
    chosen
}

/// The most specific exercises that ask a fact, either way round for ops where that gives
/// the same answer: those with the fewest questions, such as times 7 and times 8 for
/// 7 × 8, rather than random multiplication.
fn most_specific_exercises(op: Op, x: u8, y: u8) -> Vec<&'static Exercise> {
    most_specific_among(ALL_EXERCISES.iter(), op, x, y)
}

/// The most specific of some exercises that ask a fact, as for
/// [`most_specific_exercises`].
fn most_specific_among(
    exercises: impl Iterator<Item = &'static Exercise>,
    op: Op,
    x: u8,
    y: u8,
) -> Vec<&'static Exercise> {
    let swaps = matches!(op, Op::Add | Op::Multiply);
    let asking: Vec<&'static Exercise> = exercises
        .filter(|exercise| {
            exercise.answer(op, x, y).is_some() || (swaps && exercise.answer(op, y, x).is_some())
        })
        .collect();
    let fewest = asking.iter().map(|exercise| question_count(exercise)).min();
    asking
        .into_iter()
        .filter(|exercise| Some(question_count(exercise)) == fewest)
        .collect()
}

/// How many different questions an exercise asks.
fn question_count(exercise: &Exercise) -> usize {
    exercise
        .kinds
        .iter()
        .map(|kind| {
            kind.x
                .clone()
                .flat_map(|x| kind.y.clone().map(move |y| (x, y)))
                .filter(|&(x, y)| kind.answer(kind.op, x, y).is_some())
                .count()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn totals(
        op: &str,
        x: i64,
        y: i64,
        answers: i64,
        mistakes: i64,
        ms_per_digit: f64,
    ) -> db::FactTotals {
        db::FactTotals {
            op: op.to_string(),
            x,
            y,
            answers,
            mistakes,
            mean_ms_per_digit: ms_per_digit,
        }
    }

    fn labels(facts: &[Fact]) -> Vec<String> {
        facts.iter().map(Fact::label).collect()
    }

    fn next_in(advice: &Advice, skill: Skill) -> Option<(&str, Vec<String>)> {
        advice
            .next_in(skill)
            .map(|(exercise, facts)| (exercise.slug, facts))
    }

    fn slugs(exercises: Vec<&Exercise>) -> Vec<&str> {
        exercises.iter().map(|exercise| exercise.slug).collect()
    }

    #[test]
    fn facts_are_found_in_their_most_specific_exercises() {
        let found = |op, x, y| slugs(most_specific_exercises(op, x, y));
        assert_eq!(found(Op::Multiply, 7, 8), ["mul-times-7", "mul-times-8"]);
        // Only the times 12 exercise asks 9 × 12; times 9 stops at 9 × 9.
        assert_eq!(found(Op::Multiply, 9, 12), ["mul-times-12"]);
        // Times 0 and 1 are only in random multiplication.
        assert_eq!(found(Op::Multiply, 1, 7), ["mul-random"]);
        assert_eq!(found(Op::Divide, 56, 7), ["div-by-7"]);
        assert_eq!(found(Op::Add, 3, 4), ["add-single-no-carry"]);
        assert!(found(Op::Subtract, 3, 4).is_empty());
    }

    #[test]
    fn the_slowest_and_most_missed_facts_are_listed() {
        let advice = advise(vec![
            totals("*", 7, 8, 5, 3, 2000.0),
            totals("*", 6, 7, 4, 1, 3000.0),
            totals("*", 6, 8, 4, 0, 900.0),
            // Too few answers to list, however slow and wrong.
            totals("*", 7, 9, 2, 2, 9000.0),
        ]);
        assert_eq!(labels(&advice.slowest), ["6 × 7", "7 × 8", "6 × 8"]);
        // Facts never answered wrongly are not listed as mistakes.
        assert_eq!(labels(&advice.most_missed), ["7 × 8", "6 × 7"]);
    }

    #[test]
    fn facts_answered_more_often_count_for_more() {
        let advice = advise(vec![
            totals("*", 7, 9, 29, 15, 1000.0),
            totals("-", 4, 3, 3, 2, 1000.0),
            totals("+", 2, 3, 100, 10, 1000.0),
        ]);
        // 2 of 3 is a higher rate than 15 of 29, but says much less.
        assert_eq!(labels(&advice.most_missed), ["7 × 9", "4 − 3", "2 + 3"]);
    }

    #[test]
    fn the_exercise_that_practices_the_most_weakness_is_next_in_its_skill() {
        let advice = advise(vec![
            totals("*", 7, 8, 5, 3, 2000.0),
            totals("*", 7, 9, 5, 0, 1800.0),
            totals("*", 2, 3, 5, 0, 1700.0),
            totals("/", 56, 7, 5, 2, 500.0),
        ]);
        assert_eq!(
            next_in(&advice, Skill::Multiplication),
            Some((
                "mul-times-7",
                vec!["7 × 8".to_string(), "7 × 9".to_string()]
            ))
        );
        assert_eq!(
            next_in(&advice, Skill::Division),
            Some(("div-by-7", vec!["56 ÷ 7".to_string()]))
        );
        // No weak facts are asked in addition.
        assert_eq!(next_in(&advice, Skill::Addition), None);
    }

    #[test]
    fn a_fact_in_two_exercises_goes_with_its_other_weak_facts() {
        // 6 × 7 is in times 6 and times 7; 7 × 9 is in times 7 and times 9, so times 7
        // practices both.
        let advice = advise(vec![
            totals("*", 6, 7, 10, 8, 1000.0),
            totals("*", 7, 9, 10, 6, 1000.0),
            totals("+", 2, 3, 100, 5, 1000.0),
        ]);
        assert_eq!(
            next_in(&advice, Skill::Multiplication),
            Some((
                "mul-times-7",
                vec!["6 × 7".to_string(), "7 × 9".to_string()]
            ))
        );
    }

    #[test]
    fn weak_facts_lead_to_a_mixed_exercise_in_the_mixed_skill() {
        // The fact's most specific exercise is in addition, but among the mixed skill's
        // exercises, random asks it.
        let advice = advise(vec![
            totals("+", 2, 3, 10, 8, 1000.0),
            totals("*", 6, 7, 100, 5, 1000.0),
        ]);
        assert_eq!(
            next_in(&advice, Skill::Mixed),
            Some(("random", vec!["2 + 3".to_string()]))
        );
    }

    #[test]
    fn facts_are_grouped_under_the_fewest_specific_exercises() {
        let grouped: Vec<(&str, Vec<String>)> = exercises_for(&[
            (Op::Multiply, 8, 7),
            (Op::Divide, 48, 6),
            (Op::Multiply, 6, 7),
        ])
        .into_iter()
        .map(|(exercise, facts)| (exercise.slug, facts))
        .collect();
        assert_eq!(
            grouped,
            [
                (
                    "mul-times-7",
                    vec!["8 × 7".to_string(), "6 × 7".to_string()]
                ),
                ("div-by-6", vec!["48 ÷ 6".to_string()]),
            ]
        );
    }

    #[test]
    fn no_advice_without_enough_answers() {
        let advice = advise(vec![totals("*", 7, 8, 2, 1, 2000.0)]);
        assert!(advice.slowest.is_empty() && advice.most_missed.is_empty());
        assert!(Skill::ALL.iter().all(|&skill| advice.next_in(skill).is_none()));
    }
}
