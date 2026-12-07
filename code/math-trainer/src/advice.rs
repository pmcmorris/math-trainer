//! Advice on what a student should practice next, from how they do on each fact: the
//! slowest facts, the facts with the most mistakes, and the lessons that practice them.

use crate::{ALL_LESSONS, Lesson, Op, db};

/// Answers a fact needs before it is judged, so one slow or wrong answer does not mark it.
const MIN_ANSWERS: i64 = 3;

/// Facts in each list.
const LIST_LENGTH: usize = 5;

/// Lessons recommended at most.
const LESSONS: usize = 3;

/// A fact, such as 7 × 8, with the student's totals for it.
pub struct Fact {
    pub op: Op,
    pub x: u8,
    pub y: u8,
    pub totals: db::FactTotals,
}

impl Fact {
    /// Reads a fact's totals, if they name a valid fact.
    fn new(totals: db::FactTotals) -> Option<Self> {
        let op = match totals.op.as_str() {
            "+" => Op::Add,
            "-" => Op::Subtract,
            "*" => Op::Multiply,
            "/" => Op::Divide,
            _ => return None,
        };
        Some(Fact {
            op,
            x: u8::try_from(totals.x).ok()?,
            y: u8::try_from(totals.y).ok()?,
            totals,
        })
    }

    /// The fact as written, such as `7 × 8`.
    pub fn label(&self) -> String {
        format!("{} {} {}", self.x, self.op.symbol(), self.y)
    }

    /// The share of answers with a wrong key.
    fn mistake_rate(&self) -> f64 {
        self.totals.mistakes as f64 / self.totals.answers as f64
    }

    fn is(&self, other: &Fact) -> bool {
        (self.op, self.x, self.y) == (other.op, other.x, other.y)
    }
}

/// What a student should practice next.
pub struct Advice {
    /// The facts answered most slowly, for the length of their answers, slowest first.
    pub slowest: Vec<Fact>,
    /// The facts answered wrongly most often, most often first. Facts never answered
    /// wrongly are left out.
    pub most_missed: Vec<Fact>,
    /// The lessons that practice the facts in either list, with those facts, the lesson
    /// with the most of them first.
    pub lessons: Vec<(&'static Lesson, Vec<String>)>,
}

/// Advises a student from their totals for each fact.
pub fn advise(facts: Vec<db::FactTotals>) -> Advice {
    let judged = || {
        facts
            .iter()
            .filter(|totals| totals.answers >= MIN_ANSWERS)
            .cloned()
            .filter_map(Fact::new)
    };
    let mut slowest: Vec<Fact> = judged().collect();
    slowest.sort_by(|a, b| {
        b.totals
            .mean_ms_per_digit
            .total_cmp(&a.totals.mean_ms_per_digit)
    });
    slowest.truncate(LIST_LENGTH);
    let mut most_missed: Vec<Fact> = judged().filter(|fact| fact.totals.mistakes > 0).collect();
    most_missed.sort_by(|a, b| {
        b.mistake_rate()
            .total_cmp(&a.mistake_rate())
            .then(b.totals.mistakes.cmp(&a.totals.mistakes))
    });
    most_missed.truncate(LIST_LENGTH);

    // Each fact in either list counts once, toward the most specific lesson that asks it.
    let mut lessons: Vec<(&'static Lesson, Vec<String>)> = Vec::new();
    let mut counted: Vec<&Fact> = Vec::new();
    for fact in most_missed.iter().chain(&slowest) {
        if counted.iter().any(|other| other.is(fact)) {
            continue;
        }
        counted.push(fact);
        let Some(lesson) = lesson_for(fact.op, fact.x, fact.y) else {
            continue;
        };
        match lessons
            .iter_mut()
            .find(|(other, _)| other.slug == lesson.slug)
        {
            Some((_, labels)) => labels.push(fact.label()),
            None => lessons.push((lesson, vec![fact.label()])),
        }
    }
    // The lessons with the most facts first; a stable sort keeps lessons with as many
    // in the order their facts were found, mistakes before slowness.
    lessons.sort_by_key(|(_, labels)| std::cmp::Reverse(labels.len()));
    lessons.truncate(LESSONS);
    Advice {
        slowest,
        most_missed,
        lessons,
    }
}

/// The most specific lesson that asks a fact, either way round for ops where that gives
/// the same answer: the lesson with the fewest questions, such as times 7 rather than
/// random multiplication.
fn lesson_for(op: Op, x: u8, y: u8) -> Option<&'static Lesson> {
    let swaps = matches!(op, Op::Add | Op::Multiply);
    ALL_LESSONS
        .iter()
        .filter(|lesson| {
            lesson.answer(op, x, y).is_some() || (swaps && lesson.answer(op, y, x).is_some())
        })
        .min_by_key(|lesson| question_count(lesson))
}

/// How many different questions a lesson asks.
fn question_count(lesson: &Lesson) -> usize {
    lesson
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
            mean_ms: ms_per_digit * 2.0,
            mean_ms_per_digit: ms_per_digit,
        }
    }

    fn labels(facts: &[Fact]) -> Vec<String> {
        facts.iter().map(Fact::label).collect()
    }

    #[test]
    fn facts_are_found_in_their_most_specific_lesson() {
        let slug = |op, x, y| lesson_for(op, x, y).map(|lesson| lesson.slug);
        assert_eq!(slug(Op::Multiply, 7, 8), Some("mul-times-7"));
        // Only the times 12 lesson asks 9 × 12; times 9 stops at 9 × 9.
        assert_eq!(slug(Op::Multiply, 9, 12), Some("mul-times-12"));
        // Times 0 and 1 are only in random multiplication.
        assert_eq!(slug(Op::Multiply, 1, 7), Some("mul-random"));
        assert_eq!(slug(Op::Divide, 56, 7), Some("div-by-7"));
        assert_eq!(slug(Op::Add, 3, 4), Some("add-single-no-carry"));
        assert_eq!(slug(Op::Subtract, 3, 4), None);
    }

    #[test]
    fn the_slowest_and_most_missed_facts_are_listed() {
        let advice = advise(vec![
            totals("*", 7, 8, 5, 3, 2000.0),
            totals("*", 6, 7, 4, 1, 3000.0),
            totals("*", 6, 8, 4, 0, 900.0),
            // Too few answers to judge, however slow and wrong.
            totals("*", 7, 9, 2, 2, 9000.0),
        ]);
        assert_eq!(labels(&advice.slowest), ["6 × 7", "7 × 8", "6 × 8"]);
        // Facts never answered wrongly are not listed as mistakes.
        assert_eq!(labels(&advice.most_missed), ["7 × 8", "6 × 7"]);
    }

    #[test]
    fn lessons_with_the_most_weak_facts_are_recommended_first() {
        let advice = advise(vec![
            totals("*", 7, 8, 5, 3, 2000.0),
            totals("*", 7, 9, 5, 0, 1800.0),
            totals("*", 2, 3, 5, 0, 1700.0),
            totals("/", 56, 7, 5, 2, 500.0),
        ]);
        let lessons: Vec<(&str, Vec<String>)> = advice
            .lessons
            .iter()
            .map(|(lesson, facts)| (lesson.slug, facts.clone()))
            .collect();
        assert_eq!(
            lessons,
            [
                (
                    "mul-times-7",
                    vec!["7 × 8".to_string(), "7 × 9".to_string()]
                ),
                ("div-by-7", vec!["56 ÷ 7".to_string()]),
                ("mul-times-2", vec!["2 × 3".to_string()]),
            ]
        );
    }

    #[test]
    fn no_advice_without_enough_answers() {
        let advice = advise(vec![totals("*", 7, 8, 2, 1, 2000.0)]);
        assert!(advice.slowest.is_empty() && advice.most_missed.is_empty());
        assert!(advice.lessons.is_empty());
    }
}
