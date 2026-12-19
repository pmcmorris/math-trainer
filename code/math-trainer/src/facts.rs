//! Facts: the single steps of arithmetic a student recalls, such as 3 + 2 = 5 or
//! 7 × 8 = 56, tracked for each student whichever exercise asks them.
//!
//! A question tests one fact or several. Addition and subtraction are worked in columns,
//! ones first, so each digit of the answer tests the fact of its column: 15 + 26 tests
//! 6 + 5, then 2 + 1 with 1 carried. Multiplication and division up to the 12 × 12 table
//! test one fact for the whole answer. Questions are made by choosing the facts to test
//! first, favoring facts the student has yet to answer or has recently got wrong.

use std::collections::HashMap;

use crate::{Op, db};

/// The largest number in a multiplication fact, and in the divisor and answer of a
/// division fact.
pub const MAX_TABLE: u8 = 12;

/// A fact, in the form it is tracked in. Ops where order does not change the answer have
/// the larger number first, so 2 + 3 and 3 + 2 are the same fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fact {
    /// `a + b`, plus 1 more when `carry`, from the column to the right. Both are digits,
    /// `a` the larger.
    Add { a: u8, b: u8, carry: bool },
    /// `a − b`, less 1 more when `borrow`, by the column to the right. `b` is a digit and
    /// `a` is the column's digit, with ten more when the column borrows from the next, so
    /// 3 − 7 in a column is the fact 13 − 7.
    Subtract { a: u8, b: u8, borrow: bool },
    /// `a × b`, `a` the larger, both up to [`MAX_TABLE`].
    Multiply { a: u8, b: u8 },
    /// `a ÷ b`, with `b` and the answer from 1 and 0 up to [`MAX_TABLE`].
    Divide { a: u8, b: u8 },
}

impl Fact {
    pub fn add(x: u8, y: u8, carry: bool) -> Fact {
        Fact::Add {
            a: x.max(y),
            b: x.min(y),
            carry,
        }
    }

    pub fn multiply(x: u8, y: u8) -> Fact {
        Fact::Multiply {
            a: x.max(y),
            b: x.min(y),
        }
    }

    /// The fact's name, such as `add_3_2`, `add_carry_one_3_2` or `multiply_12_7`, which
    /// also names it in the database.
    pub fn slug(self) -> String {
        match self {
            Fact::Add { a, b, carry: false } => format!("add_{a}_{b}"),
            Fact::Add { a, b, carry: true } => format!("add_carry_one_{a}_{b}"),
            Fact::Subtract {
                a,
                b,
                borrow: false,
            } => format!("subtract_{a}_{b}"),
            Fact::Subtract { a, b, borrow: true } => format!("subtract_borrow_one_{a}_{b}"),
            Fact::Multiply { a, b } => format!("multiply_{a}_{b}"),
            Fact::Divide { a, b } => format!("divide_{a}_{b}"),
        }
    }

    /// The fact named `slug`, as [`Fact::slug`] gives it, if it is a valid fact.
    pub fn from_slug(slug: &str) -> Option<Fact> {
        let (name, numbers) = slug.rsplit_once('_')?;
        let (name, a) = name.rsplit_once('_')?;
        let (a, b): (u8, u8) = (a.parse().ok()?, numbers.parse().ok()?);
        let fact = match name {
            "add" => Fact::Add { a, b, carry: false },
            "add_carry_one" => Fact::Add { a, b, carry: true },
            "subtract" => Fact::Subtract {
                a,
                b,
                borrow: false,
            },
            "subtract_borrow_one" => Fact::Subtract { a, b, borrow: true },
            "multiply" => Fact::Multiply { a, b },
            "divide" => Fact::Divide { a, b },
            _ => return None,
        };
        fact.is_valid().then_some(fact)
    }

    fn is_valid(self) -> bool {
        match self {
            Fact::Add { a, b, .. } => a <= 9 && b <= a,
            Fact::Subtract { a, b, borrow } => {
                b <= 9 && a <= 18 && a >= b + u8::from(borrow) && a - b - u8::from(borrow) <= 9
            }
            Fact::Multiply { a, b } => a <= MAX_TABLE && b <= a,
            Fact::Divide { a, b } => {
                (1..=MAX_TABLE).contains(&b) && a.is_multiple_of(b) && a / b <= MAX_TABLE
            }
        }
    }

    /// The fact's answer, such as 6 for 3 + 2 + 1, whose last digit is a column's digit
    /// of the answer.
    pub fn value(self) -> u8 {
        match self {
            Fact::Add { a, b, carry } => a + b + u8::from(carry),
            Fact::Subtract { a, b, borrow } => a - b - u8::from(borrow),
            Fact::Multiply { a, b } => a * b,
            Fact::Divide { a, b } => a / b,
        }
    }

    /// The fact as written, such as `3 + 2`, `3 + 2 + 1` with 1 carried, `13 − 7 − 1` with
    /// 1 borrowed, or `12 × 7`.
    pub fn label(self) -> String {
        match self {
            Fact::Add { a, b, carry } => {
                format!("{a} + {b}{}", if carry { " + 1" } else { "" })
            }
            Fact::Subtract { a, b, borrow } => {
                format!(
                    "{a} \u{2212} {b}{}",
                    if borrow { " \u{2212} 1" } else { "" }
                )
            }
            Fact::Multiply { a, b } => format!("{a} \u{00D7} {b}"),
            Fact::Divide { a, b } => format!("{a} \u{00F7} {b}"),
        }
    }
}

/// A fact a question tests, with the digits of the answer that show it, as indexes in
/// typing order.
#[derive(Clone, Debug, PartialEq)]
pub struct Tested {
    pub fact: Fact,
    pub digits: Vec<usize>,
}

/// The facts the question `x op y` tests, in typing order of the digits that show them.
/// Each column of an addition or subtraction tests its own fact through its digit of the
/// answer, ones first as they are typed, and a carry out of the last column is written
/// as 1 + 0. A multiplication or division in the 12 × 12 table tests one fact through the
/// whole answer, and one beyond it tests none.
pub fn tested(op: Op, x: u8, y: u8) -> Vec<Tested> {
    match op {
        Op::Add => columns(op, x, y)
            .into_iter()
            .map(|(fact, _)| fact)
            .zip(0..)
            .map(one_digit)
            .collect(),
        Op::Subtract => {
            let Some(answer) = x.checked_sub(y) else {
                return Vec::new();
            };
            // A column whose digit would be a leading zero shows nothing.
            columns(op, x, y)
                .into_iter()
                .map(|(fact, _)| fact)
                .take(digit_count(answer))
                .zip(0..)
                .map(one_digit)
                .collect()
        }
        Op::Multiply if x <= MAX_TABLE && y <= MAX_TABLE => {
            whole(Fact::multiply(x, y), digit_count(x * y))
        }
        Op::Divide => {
            let fact = Fact::Divide { a: x, b: y };
            if fact.is_valid() {
                whole(fact, digit_count(x / y))
            } else {
                Vec::new()
            }
        }
        Op::Multiply => Vec::new(),
    }
}

fn one_digit((fact, digit): (Fact, usize)) -> Tested {
    Tested {
        fact,
        digits: vec![digit],
    }
}

fn whole(fact: Fact, digits: usize) -> Vec<Tested> {
    vec![Tested {
        fact,
        digits: (0..digits).collect(),
    }]
}

/// The digits in `n`.
pub fn digit_count(n: u8) -> usize {
    n.to_string().len()
}

/// The column facts of an addition or subtraction, ones first, each with whether the
/// column carries to, or borrows from, the next. An addition that carries out of its last
/// column has one more column, 1 + 0, for the carried 1.
pub fn columns(op: Op, x: u8, y: u8) -> Vec<(Fact, bool)> {
    let places = digit_count(x).max(digit_count(y));
    let mut facts = Vec::with_capacity(places + 1);
    let mut carry = false;
    for place in 0..places {
        let (fact, out) = column(op, digit(x, place), digit(y, place), carry);
        facts.push((fact, out));
        carry = out;
    }
    if carry && op == Op::Add {
        facts.push((Fact::add(1, 0, false), false));
    }
    facts
}

/// The fact of one column of an addition or subtraction, of the digits `xd` and `yd` with
/// `carry` from the column before, and whether it carries to, or borrows from, the next.
pub fn column(op: Op, xd: u8, yd: u8, carry: bool) -> (Fact, bool) {
    if op == Op::Subtract {
        let borrows = xd < yd + u8::from(carry);
        let a = if borrows { xd + 10 } else { xd };
        (
            Fact::Subtract {
                a,
                b: yd,
                borrow: carry,
            },
            borrows,
        )
    } else {
        (Fact::add(xd, yd, carry), xd + yd + u8::from(carry) >= 10)
    }
}

/// The digit of `n` at `place`, 0 for ones.
pub fn digit(n: u8, place: usize) -> u8 {
    (u32::from(n) / 10u32.pow(place as u32) % 10) as u8
}

/// Each fact a question tested, with whether a wrong key was pressed on any of its
/// digits, given the typing indexes `wrong` of the digits that had wrong keys. A question
/// that ended before its last digit, by being failed at the digit `reached`, tests only
/// the facts it got to. When a mistake was made but which digit is not known, every fact
/// counts it.
pub fn results(
    op: Op,
    x: u8,
    y: u8,
    wrong: &[usize],
    mistake: bool,
    reached: Option<usize>,
) -> Vec<(Fact, bool)> {
    let tested = tested(op, x, y);
    let unknown = mistake && wrong.is_empty();
    tested
        .into_iter()
        .filter(|tested| reached.is_none_or(|reached| tested.digits[0] <= reached))
        .map(|tested| {
            let missed = unknown || tested.digits.iter().any(|digit| wrong.contains(digit));
            (tested.fact, missed)
        })
        .collect()
}

/// Weight added to a fact, when choosing facts to test, for all of the accuracy it lacks
/// toward [`crate::mastery::GOAL_ACCURACY`], so a fact never answered, whose accuracy is 0,
/// is likeliest of all, and a fact at the goal gets none.
const INACCURACY_WEIGHT: f64 = 36.0;
/// Weight added to a fact for each day since it was last answered, up to
/// [`MAX_STALE_DAYS`].
const STALE_WEIGHT_PER_DAY: f64 = 0.25;
const MAX_STALE_DAYS: f64 = 8.0;
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// How a student has done on a fact lately.
#[derive(Clone, Debug, Default)]
struct Record {
    /// Whether each recent answer had a mistake, newest first, up to
    /// [`crate::mastery::RECENT_ANSWERS`].
    mistakes: Vec<bool>,
    last_answered: i64,
}

/// How likely each fact is to be chosen for a question, from a student's recent answers
/// to it: likeliest for facts never answered, then for those furthest from the accuracy
/// goal, whether from recent mistakes or too few answers, and for those not answered for
/// days. Facts at the goal are least likely, so questions go to the facts that progress
/// still needs.
#[derive(Default)]
pub struct Weights {
    records: HashMap<Fact, Record>,
    now_ms: i64,
}

impl Weights {
    /// Weights from a student's recent answers to each fact, newest first within each
    /// fact, at the time `now_ms`.
    pub fn new(recent: &[db::RecentFactAnswer], now_ms: i64) -> Self {
        let mut weights = Weights {
            records: HashMap::new(),
            now_ms,
        };
        for answer in recent {
            if let Some(fact) = Fact::from_slug(&answer.fact) {
                let record = weights.records.entry(fact).or_default();
                record.mistakes.push(answer.mistake);
                record.last_answered = record.last_answered.max(answer.answered_at);
            }
        }
        weights
    }

    /// Notes a new answer to a fact, just given: the newest of its recent answers.
    pub fn record(&mut self, fact: Fact, mistake: bool) {
        let record = self.records.entry(fact).or_default();
        record.mistakes.insert(0, mistake);
        record
            .mistakes
            .truncate(crate::mastery::RECENT_ANSWERS as usize);
        record.last_answered = self.now_ms;
    }

    pub fn weight(&self, fact: Fact) -> f64 {
        let Some(record) = self.records.get(&fact) else {
            return 1.0 + INACCURACY_WEIGHT;
        };
        let mistakes = record.mistakes.iter().filter(|mistake| **mistake).count();
        let accuracy = crate::mastery::accuracy(
            record.mistakes.len(),
            mistakes,
            crate::mastery::RECENT_ANSWERS as usize,
        );
        let toward_goal = (accuracy / crate::mastery::GOAL_ACCURACY).min(1.0);
        let stale_days =
            ((self.now_ms - record.last_answered) as f64 / DAY_MS).clamp(0.0, MAX_STALE_DAYS);
        1.0 + INACCURACY_WEIGHT * (1.0 - toward_goal) + STALE_WEIGHT_PER_DAY * stale_days
    }

    /// Chooses one of `options`, grouped by the fact each tests: a fact by its weight, then
    /// one of its options with equal chance. None when there are no options.
    pub fn choose<T: Copy>(&self, options: &[(Fact, T)]) -> Option<(Fact, T)> {
        let mut facts: Vec<Fact> = options.iter().map(|(fact, _)| *fact).collect();
        facts.sort();
        facts.dedup();
        let weights: Vec<f64> = facts.iter().map(|fact| self.weight(*fact)).collect();
        let total: f64 = weights.iter().sum();
        if facts.is_empty() {
            return None;
        }
        let mut pick = rand::random_range(0.0..total);
        let mut chosen = facts[facts.len() - 1];
        for (fact, weight) in facts.iter().zip(&weights) {
            if pick < *weight {
                chosen = *fact;
                break;
            }
            pick -= weight;
        }
        let of_fact: Vec<T> = options
            .iter()
            .filter(|(fact, _)| *fact == chosen)
            .map(|(_, option)| *option)
            .collect();
        Some((chosen, of_fact[rand::random_range(0..of_fact.len())]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slugs(tested: Vec<Tested>) -> Vec<(String, Vec<usize>)> {
        tested
            .into_iter()
            .map(|tested| (tested.fact.slug(), tested.digits))
            .collect()
    }

    #[test]
    fn facts_are_named_larger_number_first_where_order_does_not_matter() {
        assert_eq!(Fact::add(2, 3, false).slug(), "add_3_2");
        assert_eq!(Fact::add(3, 2, true).slug(), "add_carry_one_3_2");
        assert_eq!(Fact::multiply(7, 12).slug(), "multiply_12_7");
        for fact in [
            Fact::add(3, 2, true),
            Fact::Subtract {
                a: 13,
                b: 7,
                borrow: true,
            },
            Fact::multiply(7, 12),
            Fact::Divide { a: 56, b: 7 },
        ] {
            assert_eq!(Fact::from_slug(&fact.slug()), Some(fact));
        }
        assert_eq!(Fact::from_slug("add_2_3"), None);
        assert_eq!(Fact::from_slug("multiply_13_2"), None);
        assert_eq!(Fact::from_slug("divide_55_7"), None);
        assert_eq!(Fact::from_slug("cube_3_2"), None);
    }

    #[test]
    fn carrying_and_borrowing_are_facts_of_their_own() {
        assert_eq!(Fact::add(3, 2, true).label(), "3 + 2 + 1");
        assert_eq!(
            Fact::Subtract {
                a: 13,
                b: 7,
                borrow: false
            }
            .label(),
            "13 \u{2212} 7"
        );
    }

    #[test]
    fn each_column_of_an_addition_tests_a_fact() {
        assert_eq!(slugs(tested(Op::Add, 3, 2)), [("add_3_2".into(), vec![0])]);
        assert_eq!(
            slugs(tested(Op::Add, 15, 26)),
            [
                ("add_6_5".into(), vec![0]),
                ("add_carry_one_2_1".into(), vec![1]),
            ]
        );
        // A carry out of the last column is written as 1 + 0.
        assert_eq!(
            slugs(tested(Op::Add, 95, 26)),
            [
                ("add_6_5".into(), vec![0]),
                ("add_carry_one_9_2".into(), vec![1]),
                ("add_1_0".into(), vec![2]),
            ]
        );
        assert_eq!(
            slugs(tested(Op::Add, 47, 5)),
            [
                ("add_7_5".into(), vec![0]),
                ("add_carry_one_4_0".into(), vec![1]),
            ]
        );
    }

    #[test]
    fn each_column_of_a_subtraction_tests_a_fact() {
        assert_eq!(
            slugs(tested(Op::Subtract, 43, 7)),
            [
                ("subtract_13_7".into(), vec![0]),
                ("subtract_borrow_one_4_0".into(), vec![1]),
            ]
        );
        // A leading zero is not typed, so its column tests nothing.
        assert_eq!(
            slugs(tested(Op::Subtract, 12, 5)),
            [("subtract_12_5".into(), vec![0])]
        );
        assert_eq!(
            slugs(tested(Op::Subtract, 9, 4)),
            [("subtract_9_4".into(), vec![0])]
        );
    }

    #[test]
    fn a_times_table_question_tests_one_fact_with_every_digit() {
        assert_eq!(
            slugs(tested(Op::Multiply, 7, 12)),
            [("multiply_12_7".into(), vec![0, 1])]
        );
        assert_eq!(
            slugs(tested(Op::Divide, 84, 7)),
            [("divide_84_7".into(), vec![0, 1])]
        );
        assert!(tested(Op::Multiply, 13, 2).is_empty());
        assert!(tested(Op::Divide, 26, 2).is_empty());
    }

    #[test]
    fn a_wrong_key_counts_against_the_fact_of_its_digit() {
        let results = |op, x, y, wrong: &[usize], reached| {
            results(op, x, y, wrong, !wrong.is_empty(), reached)
                .into_iter()
                .map(|(fact, missed)| (fact.slug(), missed))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            results(Op::Add, 15, 26, &[1], None),
            [
                ("add_6_5".into(), false),
                ("add_carry_one_2_1".into(), true)
            ]
        );
        // Wrong keys on both digits of a times table answer count once, against its fact.
        assert_eq!(
            results(Op::Multiply, 7, 12, &[0, 1, 1], None),
            [("multiply_12_7".into(), true)]
        );
        // A question failed on its first digit did not get to the second.
        assert_eq!(
            results(Op::Add, 15, 26, &[0, 0, 0], Some(0)),
            [("add_6_5".into(), true)]
        );
    }

    #[test]
    fn facts_never_answered_or_recently_missed_are_likeliest() {
        let now = 100 * DAY_MS as i64;
        let answer = |fact: Fact, mistake| db::RecentFactAnswer {
            fact: fact.slug(),
            ms_per_digit: 1000.0,
            mistake,
            answered_at: now,
        };
        let (known, missed, few) = (
            Fact::add(2, 1, false),
            Fact::add(3, 1, false),
            Fact::add(4, 1, false),
        );
        let mut recent = vec![answer(known, false); 5];
        recent.extend(vec![answer(missed, false); 3]);
        recent.extend(vec![answer(missed, true); 2]);
        recent.push(answer(few, false));
        let weights = Weights::new(&recent, now);
        let new = weights.weight(Fact::add(5, 1, false));
        assert_eq!(weights.weight(known), 1.0);
        // Never answered is likeliest; recent mistakes and too few answers come next.
        assert_eq!(new, 37.0);
        assert!(new > weights.weight(few) && weights.weight(few) > weights.weight(missed));
        // 3 right of 5 is 60%, three quarters of the way to the goal; 1 right is 50%.
        assert!((weights.weight(missed) - 10.0).abs() < 1e-9);
        assert!((weights.weight(few) - 14.5).abs() < 1e-9);
        // A fact not answered for days is likelier than one answered today.
        let later = Weights::new(&recent, now + 4 * DAY_MS as i64);
        assert!(later.weight(known) > weights.weight(known));
    }

    #[test]
    fn facts_at_the_accuracy_goal_are_least_likely() {
        let now = 100 * DAY_MS as i64;
        let answers = |fact: Fact, mistakes: &[bool]| {
            mistakes
                .iter()
                .map(move |&mistake| db::RecentFactAnswer {
                    fact: fact.slug(),
                    ms_per_digit: 1000.0,
                    mistake,
                    answered_at: now,
                })
                .collect::<Vec<_>>()
        };
        let (four_right, one_missed, three_right) = (
            Fact::add(2, 1, false),
            Fact::add(3, 1, false),
            Fact::add(4, 1, false),
        );
        let mut recent = answers(four_right, &[false; 4]);
        recent.extend(answers(one_missed, &[false, false, true, false, false]));
        recent.extend(answers(three_right, &[false; 3]));
        let weights = Weights::new(&recent, now);
        // 4 right, or 4 right of 5, is at the goal of 80%, as much as 5 right.
        assert_eq!(weights.weight(four_right), 1.0);
        assert_eq!(weights.weight(one_missed), 1.0);
        // 3 right is 75%, short of it.
        assert!((weights.weight(three_right) - 3.25).abs() < 1e-9);
    }

    #[test]
    fn choices_follow_the_weights_of_their_facts() {
        let weights = Weights::new(
            &vec![
                db::RecentFactAnswer {
                    fact: Fact::add(2, 1, false).slug(),
                    ms_per_digit: 1000.0,
                    mistake: false,
                    answered_at: 0,
                };
                5
            ],
            0,
        );
        let options = [
            (Fact::add(2, 1, false), (2, 1)),
            (Fact::add(2, 1, false), (1, 2)),
            (Fact::add(3, 1, false), (3, 1)),
        ];
        let new = (0..1000)
            .filter(|_| weights.choose(&options).unwrap().0 == Fact::add(3, 1, false))
            .count();
        // A new fact is 37 times as likely as one known well.
        assert!((940..=1000).contains(&new), "{new}");
        assert!(weights.choose::<u8>(&[]).is_none());
    }
}
