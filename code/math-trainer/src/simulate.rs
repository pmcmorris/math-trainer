//! Simulated practice, for trying out statistics without practicing by hand. A simulated
//! exercise is recorded exactly as if the student had practiced it on the site: the same
//! questions, scoring, practice time limits and recording are used.

use anyhow::{Context, bail};
use sqlx::SqlitePool;

use crate::{
    ALL_EXERCISES, EXERCISE_QUESTIONS, Exercise, Op, Question, SHOW_ANSWER_FOR, coach, db, facts,
    find_exercise, gold, mastery, practice_for, reach_goal, student_progress, typing_order,
    use_bonus,
};

/// The chance that the simulated student pauses on a question, to try out the limit on
/// the practice time a question credits.
const PAUSE_CHANCE: f64 = 0.05;

/// How many times longer a slow fact takes to answer than other facts.
const SLOW_FACT_FACTOR: f64 = 2.5;

/// How many times more likely a wrong key is on a missed fact than on other facts, up to
/// [`MAX_MISSED_FACT_RATE`].
const MISSED_FACT_FACTOR: f64 = 4.0;
const MAX_MISSED_FACT_RATE: f64 = 0.9;

/// Milliseconds in a minute and in a day.
const MINUTE_MS: i64 = 60 * 1000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;

/// How a simulated student practices an exercise.
pub struct Practice {
    /// Questions answered in the exercise. When none are given, the exercise runs until it is
    /// complete, as exercises on the site do.
    pub questions: Option<u32>,
    /// Whole days before now that the exercise ends.
    pub days_ago: u32,
    /// Minutes before that the exercise ends, to spread exercises through a day.
    pub minutes_ago: u32,
    /// The chance, from 0 to 1, that a wrong key is pressed while answering a question.
    pub mistake_rate: f64,
    /// Typical seconds to type each digit of an answer. Each question takes between half
    /// and one and a half times as long.
    pub seconds_per_digit: f64,
    /// Facts the student is slow at: they take [`SLOW_FACT_FACTOR`] times as long.
    pub slow_facts: Vec<HardFact>,
    /// Facts the student often gets wrong: a wrong key is [`MISSED_FACT_FACTOR`] times as
    /// likely.
    pub missed_facts: Vec<HardFact>,
}

/// A fact a simulated student finds hard, such as `7x8` or `56/7`, wherever a question
/// tests it: for addition and multiplication either way round, and in any column of a
/// longer addition or subtraction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HardFact(facts::Fact);

impl HardFact {
    /// The digits of a question's answer, in typing order, that show this fact; empty when
    /// the question does not test it.
    fn digits_in(self, question: Question) -> Vec<usize> {
        facts::tested(question.op, question.x, question.y)
            .into_iter()
            .filter(|tested| tested.fact == self.0)
            .flat_map(|tested| tested.digits)
            .collect()
    }
}

impl std::str::FromStr for HardFact {
    type Err = String;

    /// Reads a fact written as `x op y`, such as `7x8`, `7*8`, `3+4`, `9-4` or `56/7`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("`{text}` is not a fact such as 7x8, 3+4, 9-4 or 56/7");
        let (at, symbol) = text
            .char_indices()
            .find(|(_, c)| matches!(c, '+' | '-' | '*' | 'x' | '×' | '/' | '÷'))
            .ok_or_else(invalid)?;
        let op = match symbol {
            '+' => Op::Add,
            '-' => Op::Subtract,
            '*' | 'x' | '×' => Op::Multiply,
            _ => Op::Divide,
        };
        let number = |part: &str| part.trim().parse::<u8>().map_err(|_| invalid());
        let (x, y) = (
            number(&text[..at])?,
            number(&text[at + symbol.len_utf8()..])?,
        );
        match facts::tested(op, x, y).as_slice() {
            [tested] => Ok(HardFact(tested.fact)),
            _ => Err(invalid()),
        }
    }
}

/// What a simulated exercise recorded.
pub struct Simulated {
    pub exercise_name: &'static str,
    pub questions: u32,
    /// Questions with a wrong key.
    pub mistakes: u32,
    pub gold: u32,
    /// Gold awarded for reaching the exercise's goal and for the bonus it used up.
    pub awarded: u32,
}

/// A recording planned for a simulated exercise, at milliseconds from the exercise's start.
enum Planned {
    WrongKey {
        number: u32,
        question: Question,
        typed: String,
        key: String,
        elapsed_ms: f64,
        at: f64,
    },
    Answer {
        number: u32,
        question: Question,
        answer: u8,
        elapsed_ms: f64,
        mistake: bool,
        /// Digits in the answer, and wrong keys pressed while answering, which decide its
        /// gold.
        digits: usize,
        errors: u32,
        practice_ms: f64,
        at: f64,
    },
}

/// Records a simulated exercise for a registered student. The exercise is the one with
/// `exercise_slug`, or a random exercise when none is given.
pub async fn simulate_exercise(
    db: &SqlitePool,
    student_id: &str,
    exercise_slug: Option<&str>,
    practice: &Practice,
) -> anyhow::Result<Simulated> {
    if practice.questions == Some(0) {
        bail!("a simulated exercise needs at least one question");
    }
    if !(0.0..=1.0).contains(&practice.mistake_rate) {
        bail!("the mistake rate must be from 0 to 1");
    }
    if !(practice.seconds_per_digit.is_finite() && practice.seconds_per_digit > 0.0) {
        bail!("the seconds per digit must be more than 0");
    }
    if student_id == db::GUEST_ID {
        bail!("guest practice is not recorded");
    }
    if db::find_student(db, student_id).await?.is_none() {
        bail!("there is no student with the id `{student_id}`");
    }
    let exercise = match exercise_slug {
        Some(slug) => {
            find_exercise(slug).with_context(|| format!("there is no exercise `{slug}`"))?
        }
        None => &ALL_EXERCISES[rand::random_range(0..ALL_EXERCISES.len())],
    };

    // Questions choose their facts from the student's answers so far, as on the site.
    let mut weights = facts::Weights::new(
        &db::recent_fact_answers(db, student_id, mastery::RECENT_ANSWERS).await?,
        db::now_ms(),
    );
    let plan = plan_exercise(exercise, practice, &mut weights);
    // Whether the simulated exercise runs to its end, which uses up one of its bonuses.
    let completes = practice
        .questions
        .is_none_or(|questions| questions >= EXERCISE_QUESTIONS);
    // Place the exercise so its last answer is `days_ago` days and `minutes_ago` minutes
    // before now.
    let last_at = plan.iter().fold(0.0, |last, planned| match planned {
        Planned::Answer { at, .. } => at.max(last),
        Planned::WrongKey { .. } => last,
    });
    let start = db::now_ms()
        - i64::from(practice.days_ago) * DAY_MS
        - i64::from(practice.minutes_ago) * MINUTE_MS
        - last_at.round() as i64;
    let time = |at: f64| start + at.round() as i64;
    // The coach gives the student their bonuses for the day, if it has not yet, as on the
    // site.
    coach(
        db,
        student_id,
        &student_progress(db, student_id).await?,
        start,
    )
    .await?;

    // Practice earlier the same day sets the student's heat, which multiplies their gold.
    let mut practice_ms_today = db::practice_ms_on_day(db, student_id, start).await? as f64;
    let session_id = db::start_session(db, student_id, exercise.slug, start).await?;
    let asked = |question_number, question: Question| db::Asked {
        session_id,
        question_number,
        op: question.op.signal(),
        x: question.x,
        y: question.y,
    };
    let mut simulated = Simulated {
        exercise_name: exercise.name,
        questions: 0,
        mistakes: 0,
        gold: 0,
        awarded: 0,
    };
    for planned in plan {
        match planned {
            Planned::WrongKey {
                number,
                question,
                typed,
                key,
                elapsed_ms,
                at,
            } => {
                let asked = asked(number, question);
                db::record_wrong_key(db, &asked, &typed, &key, elapsed_ms, time(at)).await?;
            }
            Planned::Answer {
                number,
                question,
                answer,
                elapsed_ms,
                mistake,
                digits,
                errors,
                practice_ms,
                at,
            } => {
                let pace_ms = db::pace(db, student_id, exercise.slug)
                    .await?
                    .unwrap_or_else(|| gold::starting_pace(digits));
                let value = gold::answer_value(pace_ms);
                let heat = gold::heat(practice_ms_today);
                let bonus = db::waiting_bonuses(db, student_id, time(at))
                    .await?
                    .iter()
                    .any(|bonus| bonus.exercise_slug == exercise.slug);
                let at_goal = student_progress(db, student_id)
                    .await?
                    .of(exercise)
                    .at_goal();
                let gold = gold::gold_for(value, digits, errors, heat, bonus, at_goal);
                practice_ms_today += practice_ms;
                let answered = db::Answered {
                    question: asked(number, question),
                    answer,
                    elapsed_ms,
                    mistake,
                    failed: false,
                    gold,
                    practice_ms,
                    pace_ms: Some(gold::next_pace(pace_ms, practice_ms)),
                };
                db::record_answer(db, &answered, time(at)).await?;
                if let Some(gold) = reach_goal(db, student_id, exercise, time(at)).await? {
                    simulated.awarded += gold;
                }
                simulated.questions += 1;
                simulated.mistakes += u32::from(mistake);
                simulated.gold += gold;
            }
        }
    }
    if completes {
        let end = time(last_at);
        if let Some((_, gold)) = use_bonus(db, student_id, exercise, session_id, end).await? {
            simulated.awarded += gold;
        }
    }
    Ok(simulated)
}

/// Plans the questions of a simulated exercise, with their wrong keys and answers, timed
/// from the moment the exercise page is opened. Each question chooses its facts by their
/// `weights`, which each planned answer updates.
fn plan_exercise(
    exercise: &Exercise,
    practice: &Practice,
    weights: &mut facts::Weights,
) -> Vec<Planned> {
    let mut plan = Vec::new();
    // The first question appears a moment after the page is opened.
    let mut asked_at = 1000.0;
    let mut previous = None;
    let questions = practice.questions.unwrap_or(EXERCISE_QUESTIONS);
    let mut number = 0;
    while number < questions {
        number += 1;
        let question = exercise.next_question(previous, weights);
        previous = Some(question);
        let answer = exercise
            .answer(question.op, question.x, question.y)
            .expect("exercises ask questions of their own kinds");
        let expected = typing_order(question.op, answer);
        let digits = expected.len();

        // The digits of the answer that show the facts the student finds hard.
        let hard_digits = |facts: &[HardFact]| -> Vec<usize> {
            facts
                .iter()
                .flat_map(|fact| fact.digits_in(question))
                .collect()
        };
        let missed_digits = hard_digits(&practice.missed_facts);
        let is_among = |facts: &[HardFact]| !hard_digits(facts).is_empty();
        let mut elapsed_ms =
            digits as f64 * practice.seconds_per_digit * 1000.0 * rand::random_range(0.5..1.5);
        if is_among(&practice.slow_facts) {
            elapsed_ms *= SLOW_FACT_FACTOR;
        }
        if rand::random_bool(PAUSE_CHANCE) {
            elapsed_ms += rand::random_range(10_000.0..60_000.0);
        }
        let mistake_rate = if is_among(&practice.missed_facts) {
            (practice.mistake_rate * MISSED_FACT_FACTOR).min(MAX_MISSED_FACT_RATE)
        } else {
            practice.mistake_rate
        };
        let mistake = rand::random_bool(mistake_rate);
        let mut wrong_place = None;
        if mistake {
            // A wrong key in place of one of the digits, partway through answering: one
            // that shows a fact the student often gets wrong, if there is one.
            let place = if missed_digits.is_empty() {
                rand::random_range(0..digits)
            } else {
                missed_digits[rand::random_range(0..missed_digits.len())]
            };
            wrong_place = Some(place);
            let right = expected.as_bytes()[place];
            let key = loop {
                let key = b'0' + rand::random_range(0..10u8);
                if key != right {
                    break key;
                }
            };
            let wrong_elapsed_ms = elapsed_ms * rand::random_range(0.2..0.9);
            plan.push(Planned::WrongKey {
                number,
                question,
                typed: expected[..place].to_string(),
                key: char::from(key).to_string(),
                elapsed_ms: wrong_elapsed_ms,
                at: asked_at + wrong_elapsed_ms,
            });
        }
        let wrong: Vec<usize> = wrong_place.into_iter().collect();
        for (fact, missed) in
            facts::results(question.op, question.x, question.y, &wrong, mistake, None)
        {
            weights.record(fact, missed);
        }
        plan.push(Planned::Answer {
            number,
            question,
            answer,
            elapsed_ms,
            mistake,
            digits,
            errors: u32::from(mistake),
            practice_ms: practice_for(elapsed_ms, digits),
            at: asked_at + elapsed_ms,
        });
        // The answer is shown briefly before the next question appears.
        asked_at += elapsed_ms + SHOW_ANSWER_FOR.as_millis() as f64;
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn practice(questions: u32, days_ago: u32, mistake_rate: f64) -> Practice {
        Practice {
            questions: Some(questions),
            days_ago,
            minutes_ago: 0,
            mistake_rate,
            seconds_per_digit: 1.0,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        }
    }

    #[test]
    fn hard_facts_are_read_and_match_wherever_they_are_tested() {
        let fact = |text: &str| text.parse::<HardFact>().unwrap();
        let tests = |fact: HardFact, op, x, y| !fact.digits_in(Question { op, x, y }).is_empty();
        assert!(tests(fact("7x8"), Op::Multiply, 8, 7));
        assert!(tests(fact("7 × 8"), Op::Multiply, 7, 8));
        assert!(tests(fact("3+4"), Op::Add, 4, 3));
        // The ones column of 24 + 3 is 4 + 3.
        assert_eq!(
            fact("3+4").digits_in(Question {
                op: Op::Add,
                x: 24,
                y: 3
            }),
            [0]
        );
        assert!(tests(fact("56/7"), Op::Divide, 56, 7));
        assert!(!tests(fact("56/7"), Op::Divide, 56, 8));
        assert!(!tests(fact("7x8"), Op::Add, 7, 8));
        assert!("7x".parse::<HardFact>().is_err());
        assert!("78".parse::<HardFact>().is_err());
        assert!("300x2".parse::<HardFact>().is_err());
        // Not one fact: 4 − 9 is negative and 13 × 2 is beyond the times tables.
        assert!("4-9".parse::<HardFact>().is_err());
        assert!("13x2".parse::<HardFact>().is_err());
    }

    #[test]
    fn hard_facts_are_slower_and_missed_more() {
        let exercise = find_exercise("mul-times-7").unwrap();
        let practice = Practice {
            questions: Some(3000),
            slow_facts: vec!["7x8".parse().unwrap()],
            missed_facts: vec!["6x7".parse().unwrap()],
            ..practice(0, 0, 0.1)
        };
        // Each answer's time, and 1 for a mistake or 0, for each kind of fact.
        let (mut slow, mut missed, mut other) = (Vec::new(), Vec::new(), Vec::new());
        for planned in plan_exercise(exercise, &practice, &mut facts::Weights::default()) {
            if let Planned::Answer {
                question,
                elapsed_ms,
                mistake,
                ..
            } = planned
            {
                let answer = (elapsed_ms, f64::from(u8::from(mistake)));
                match (question.x.min(question.y), question.x.max(question.y)) {
                    (7, 8) => slow.push(answer),
                    (6, 7) => missed.push(answer),
                    _ => other.push(answer),
                }
            }
        }
        // The median time, which the occasional long pause does not move.
        let time = |answers: &[(f64, f64)]| {
            let mut times: Vec<f64> = answers.iter().map(|answer| answer.0).collect();
            times.sort_by(f64::total_cmp);
            times[times.len() / 2]
        };
        let mistakes = |answers: &[(f64, f64)]| {
            answers.iter().map(|answer| answer.1).sum::<f64>() / answers.len() as f64
        };
        assert!(
            time(&slow) > 2.0 * time(&other),
            "{} {}",
            time(&slow),
            time(&other)
        );
        assert!(time(&missed) < 1.3 * time(&other));
        assert!(mistakes(&missed) > 2.5 * mistakes(&other));
        assert!(mistakes(&slow) < 2.0 * mistakes(&other));
    }

    #[tokio::test]
    async fn simulated_exercises_show_in_statistics() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let simulated = simulate_exercise(&db, "erin", Some("mul-times-7"), &practice(30, 2, 0.5))
            .await
            .unwrap();
        assert_eq!(simulated.questions, 30);

        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, 30);
        assert_eq!(stats.totals.clean, i64::from(30 - simulated.mistakes));
        assert_eq!(stats.totals.gold, i64::from(simulated.gold));
        assert_eq!(stats.days, 1);
        assert_eq!(db::days_since_practice(&db, "erin").await.unwrap(), Some(2));
        // Answers to times 7 have at most 2 digits, so each credits at most 10 seconds,
        // plus the time the answer is shown.
        assert!(stats.practice_ms > 0 && stats.practice_ms <= 30 * 10_300);
        assert_eq!(stats.exercises.len(), 1);
        assert_eq!(stats.exercises[0].0, "mul-times-7");
    }

    #[tokio::test]
    async fn an_exercise_without_a_question_count_runs_until_complete() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let practice = Practice {
            questions: None,
            ..practice(1, 0, 0.1)
        };
        simulate_exercise(&db, "erin", Some("mul-times-7"), &practice)
            .await
            .unwrap();
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, i64::from(EXERCISE_QUESTIONS));
    }

    #[tokio::test]
    async fn a_random_exercise_is_simulated_when_none_is_given() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let simulated = simulate_exercise(&db, "erin", None, &practice(5, 0, 0.0))
            .await
            .unwrap();
        assert_eq!(simulated.mistakes, 0);
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, 5);
        assert_eq!(db::days_since_practice(&db, "erin").await.unwrap(), Some(0));
    }

    #[tokio::test]
    async fn only_registered_students_and_known_exercises_are_simulated() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let ok = practice(5, 0, 0.1);
        assert!(simulate_exercise(&db, "nobody", None, &ok).await.is_err());
        assert!(
            simulate_exercise(&db, db::GUEST_ID, None, &ok)
                .await
                .is_err()
        );
        assert!(
            simulate_exercise(&db, "erin", Some("no-such-exercise"), &ok)
                .await
                .is_err()
        );
        assert!(
            simulate_exercise(&db, "erin", None, &practice(0, 0, 0.1))
                .await
                .is_err()
        );
        assert!(
            simulate_exercise(&db, "erin", None, &practice(5, 0, 1.5))
                .await
                .is_err()
        );
        assert_eq!(
            db::student_stats(&db, "erin", 0).await.unwrap(),
            db::Stats::default()
        );
    }
}
