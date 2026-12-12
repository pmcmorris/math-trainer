//! How well a student knows each exercise, judged against fixed goals rather than against
//! the student's own average, so that an exercise can be achieved.
//!
//! A fact, such as 7 × 8, is judged for an exercise from its last [`RECENT_ANSWERS`] answers
//! given in that exercise, or in a broader exercise that asks every fact the exercise does.
//! Knowing 7 × 8 among the times 7 facts says little about recalling it among all the
//! times tables, so practice in times 7 does not count toward random multiplication, nor
//! toward times 8, but practice in random multiplication counts toward times 7. It is accurate once it has enough answers with few mistakes, and
//! fluent at a [`Speed`] once it is also answered within that speed's time for each digit.
//! An exercise reaches a level once nearly all of its facts have. Exercises with too many
//! facts to answer each one several times are judged instead from a sample: the newest
//! answer to each of the facts answered most recently.
//!
//! Each student has a speed goal: the speed for their age, raised one speed at a time as
//! they reach it on most of the exercises they have practiced.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::{ALL_EXERCISES, Exercise, Op, db};

/// Answers to each fact that judge it, most recent first.
pub const RECENT_ANSWERS: u32 = 5;

/// Answers a fact needs before it can be accurate.
const MIN_FACT_ANSWERS: usize = 3;

/// Mistakes a fact may have in its recent answers and still be accurate.
const MAX_FACT_MISTAKES: usize = 1;

/// Share of an exercise's facts that must reach a level for the exercise to reach it.
const FACT_SHARE: f64 = 0.9;

/// Exercises with more facts than this are judged from a sample of recent answers.
const MAX_JUDGED_FACTS: usize = 60;

/// Most recent answers that judge a sampled exercise, each to a different fact.
const SAMPLE_ANSWERS: usize = 50;

/// Answers to different facts a sampled exercise needs before it can reach a level beyond
/// learning.
const MIN_SAMPLE_ANSWERS: usize = 30;

/// Share of a sampled exercise's answers that must reach a level for the exercise to reach
/// it. Lower than [`FACT_SHARE`], since one answer says less than several answers to a
/// fact do.
const SAMPLE_SHARE: f64 = 0.8;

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

    /// The fastest speed that a time for each digit, in milliseconds, is within.
    fn of(ms_per_digit: f64) -> Option<Speed> {
        Speed::ALL
            .into_iter()
            .rev()
            .find(|speed| ms_per_digit <= speed.ms_per_digit())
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

/// How well a fact or an exercise is known, from least to best.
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

/// A fact as it is judged: the smaller number first for ops where order does not change
/// the answer, so 8 × 7 is the same fact as 7 × 8.
pub type FactKey = (Op, u8, u8);

pub fn fact_key(op: Op, x: u8, y: u8) -> FactKey {
    if matches!(op, Op::Add | Op::Multiply) {
        (op, x.min(y), x.max(y))
    } else {
        (op, x, y)
    }
}

/// One of a student's recent answers to a fact.
#[derive(Clone, Copy, Debug)]
struct Answer {
    ms_per_digit: f64,
    mistake: bool,
    answered_at: i64,
}

impl Answer {
    /// The level a single answer shows.
    fn level(&self) -> Level {
        if self.mistake {
            return Level::Learning;
        }
        Speed::of(self.ms_per_digit).map_or(Level::Accurate, Level::Fluent)
    }
}

/// The level of a fact from its recent answers.
fn fact_level(answers: &[Answer]) -> Level {
    if answers.is_empty() {
        return Level::NotStarted;
    }
    let mistakes = answers.iter().filter(|answer| answer.mistake).count();
    if answers.len() < MIN_FACT_ANSWERS || mistakes > MAX_FACT_MISTAKES {
        return Level::Learning;
    }
    let mut times: Vec<f64> = answers.iter().map(|answer| answer.ms_per_digit).collect();
    times.sort_by(f64::total_cmp);
    let middle = times.len() / 2;
    let median = if times.len().is_multiple_of(2) {
        (times[middle - 1] + times[middle]) / 2.0
    } else {
        times[middle]
    };
    Speed::of(median).map_or(Level::Accurate, Level::Fluent)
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

/// The judgements of an exercise: the levels of its facts, or of a sample of its answers,
/// with the share of them that must reach a level for the exercise to reach it.
struct Judged {
    levels: Vec<Level>,
    share: f64,
    last_answered: Option<i64>,
}

impl Judged {
    /// Judges an exercise with the facts `keys` from the recent answers to them that count
    /// toward it.
    fn of(keys: &[FactKey], facts: &HashMap<FactKey, Vec<Answer>>) -> Self {
        let last_answered = keys
            .iter()
            .filter_map(|key| facts.get(key))
            .flatten()
            .map(|answer| answer.answered_at)
            .max();
        if keys.len() <= MAX_JUDGED_FACTS {
            let levels = keys
                .iter()
                .map(|key| {
                    facts
                        .get(key)
                        .map_or(Level::NotStarted, |answers| fact_level(answers))
                })
                .collect();
            return Judged {
                levels,
                share: FACT_SHARE,
                last_answered,
            };
        }
        // Each fact's newest answer, so a sample covers many facts rather than a few facts
        // answered many times.
        let mut sample: Vec<&Answer> = keys
            .iter()
            .filter_map(|key| facts.get(key).and_then(|answers| answers.first()))
            .collect();
        sample.sort_by_key(|answer| Reverse(answer.answered_at));
        sample.truncate(SAMPLE_ANSWERS);
        let mut levels: Vec<Level> = sample.iter().map(|answer| answer.level()).collect();
        // Too few answers count as answers not yet given.
        if levels.len() < MIN_SAMPLE_ANSWERS {
            levels.resize(MIN_SAMPLE_ANSWERS, Level::NotStarted);
        }
        Judged {
            levels,
            share: SAMPLE_SHARE,
            last_answered,
        }
    }

    /// The share of the judgements at `level` or better, over the share needed, up to 1.
    fn toward(&self, level: Level) -> f64 {
        let reached = self.levels.iter().filter(|other| **other >= level).count();
        (reached as f64 / self.levels.len().max(1) as f64 / self.share).min(1.0)
    }

    fn level(&self) -> Level {
        Level::achievements()
            .find(|level| self.toward(*level) >= 1.0)
            .unwrap_or(
                if self.levels.iter().any(|level| *level > Level::NotStarted) {
                    Level::Learning
                } else {
                    Level::NotStarted
                },
            )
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

/// Works out a student's progress from their [`RECENT_ANSWERS`] most recent answers to
/// each fact in each exercise, the slugs of the exercises they have practiced, their age in years if known,
/// and the time now in Unix milliseconds.
pub fn progress(
    recent: Vec<db::RecentAnswer>,
    practiced: &[String],
    age: Option<u32>,
    now_ms: i64,
) -> Progress {
    // The answers given in each exercise, by fact.
    let mut given: HashMap<String, HashMap<FactKey, Vec<Answer>>> = HashMap::new();
    for answer in recent {
        let (Some(op), Ok(x), Ok(y)) = (
            Op::from_signal(&answer.op),
            u8::try_from(answer.x),
            u8::try_from(answer.y),
        ) else {
            continue;
        };
        given
            .entry(answer.exercise_slug)
            .or_default()
            .entry(fact_key(op, x, y))
            .or_default()
            .push(Answer {
                ms_per_digit: answer.ms_per_digit,
                mistake: answer.mistake,
                answered_at: answer.answered_at,
            });
    }
    let judged: Vec<Judged> = FACTS
        .iter()
        .zip(CONTEXTS.iter())
        .map(|(keys, contexts)| {
            let counted = counted_answers(keys, contexts, &given);
            Judged::of(keys, &counted)
        })
        .collect();
    let levels: Vec<Level> = judged.iter().map(Judged::level).collect();
    // Practicing a broad exercise answers the facts of narrower ones, so an exercise only
    // counts toward the goal once it has been practiced itself.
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

/// The facts of each exercise, in the order of [`ALL_EXERCISES`]. They never change, so
/// they are worked out once.
static FACTS: LazyLock<Vec<Vec<FactKey>>> =
    LazyLock::new(|| ALL_EXERCISES.iter().map(exercise_facts).collect());

/// For each exercise, in the order of [`ALL_EXERCISES`], the slugs of the exercises whose
/// answers count toward it: those whose facts include all of its own, itself among them.
/// Recalling a fact among more facts is at least as hard, so it counts; recalling it among
/// fewer, or other, facts does not.
static CONTEXTS: LazyLock<Vec<Vec<&'static str>>> = LazyLock::new(|| {
    FACTS
        .iter()
        .map(|keys| {
            ALL_EXERCISES
                .iter()
                .zip(FACTS.iter())
                .filter(|(_, other)| {
                    let other: HashSet<&FactKey> = other.iter().collect();
                    keys.iter().all(|key| other.contains(key))
                })
                .map(|(exercise, _)| exercise.slug)
                .collect()
        })
        .collect()
});

/// The answers that count toward an exercise with the facts `keys`, newest first and at most
/// [`RECENT_ANSWERS`] for each fact: those `given` in the exercises `contexts`, the
/// exercises whose answers count toward it (see [`CONTEXTS`]).
fn counted_answers(
    keys: &[FactKey],
    contexts: &[&str],
    given: &HashMap<String, HashMap<FactKey, Vec<Answer>>>,
) -> HashMap<FactKey, Vec<Answer>> {
    let contexts: Vec<&HashMap<FactKey, Vec<Answer>>> = contexts
        .iter()
        .filter_map(|slug| given.get(*slug))
        .collect();
    let mut counted = HashMap::new();
    for key in keys {
        let mut answers: Vec<Answer> = contexts
            .iter()
            .filter_map(|context| context.get(key))
            .flatten()
            .copied()
            .collect();
        if answers.is_empty() {
            continue;
        }
        answers.sort_by_key(|answer| Reverse(answer.answered_at));
        answers.truncate(RECENT_ANSWERS as usize);
        counted.insert(*key, answers);
    }
    counted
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

/// The different facts an exercise asks, each once.
fn exercise_facts(exercise: &Exercise) -> Vec<FactKey> {
    let mut keys: Vec<FactKey> = exercise
        .kinds
        .iter()
        .flat_map(|kind| {
            kind.x
                .clone()
                .flat_map(|x| kind.y.clone().map(move |y| (x, y)))
                .filter(|&(x, y)| kind.answer(kind.op, x, y).is_some())
                .map(|(x, y)| fact_key(kind.op, x, y))
        })
        .collect();
    keys.sort_by_key(|&(op, x, y)| (op.signal(), x, y));
    keys.dedup();
    keys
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

    fn answer(
        exercise: &str,
        op: &str,
        x: i64,
        y: i64,
        ms_per_digit: f64,
        mistake: bool,
    ) -> db::RecentAnswer {
        db::RecentAnswer {
            exercise_slug: exercise.to_string(),
            op: op.to_string(),
            x,
            y,
            ms_per_digit,
            mistake,
            answered_at: NOW - DAY_MS,
        }
    }

    /// Five answers to every fact of an exercise, at a time per digit, with no mistakes.
    fn practiced(slug: &str, ms_per_digit: f64) -> Vec<db::RecentAnswer> {
        exercise_facts(find_exercise(slug).unwrap())
            .into_iter()
            .flat_map(|(op, x, y)| {
                (0..5).map(move |_| {
                    answer(slug, op.signal(), x.into(), y.into(), ms_per_digit, false)
                })
            })
            .collect()
    }

    fn slugs(slugs: &[&str]) -> Vec<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    fn level(progress: &Progress, slug: &str) -> Level {
        progress.of(find_exercise(slug).unwrap()).level
    }

    /// Five answers to each fact of the times `n` table, given in `exercise`.
    fn times(exercise: &str, n: i64, ms_per_digit: f64) -> Vec<db::RecentAnswer> {
        (2..=9)
            .flat_map(|y| {
                (0..5).map(move |_| answer(exercise, "*", n.min(y), n.max(y), ms_per_digit, false))
            })
            .collect()
    }

    #[test]
    fn speeds_are_judged_by_their_time_per_digit() {
        assert_eq!(Speed::of(2500.0), None);
        assert_eq!(Speed::of(1800.0), Some(Speed::Bronze));
        assert_eq!(Speed::of(1000.0), Some(Speed::Gold));
        assert_eq!(Speed::of(100.0), Some(Speed::Platinum));
    }

    #[test]
    fn older_students_start_with_faster_goals() {
        assert_eq!(Speed::for_age(None), Speed::Bronze);
        assert_eq!(Speed::for_age(Some(6)), Speed::Bronze);
        assert_eq!(Speed::for_age(Some(8)), Speed::Silver);
        assert_eq!(Speed::for_age(Some(14)), Speed::Gold);
    }

    #[test]
    fn a_fact_needs_several_answers_with_few_mistakes() {
        let at = |ms_per_digit, mistake| Answer {
            ms_per_digit,
            mistake,
            answered_at: 0,
        };
        assert_eq!(fact_level(&[]), Level::NotStarted);
        assert_eq!(fact_level(&[at(500.0, false); 2]), Level::Learning);
        assert_eq!(
            fact_level(&[at(500.0, true), at(500.0, true), at(500.0, false)]),
            Level::Learning
        );
        // One slow answer does not set the speed: the median does.
        assert_eq!(
            fact_level(&[at(900.0, true), at(5000.0, false), at(950.0, false)]),
            Level::Fluent(Speed::Gold)
        );
        assert_eq!(fact_level(&[at(3000.0, false); 3]), Level::Accurate);
    }

    #[test]
    fn practice_in_an_exercise_does_not_count_toward_broader_or_other_exercises() {
        let progress = progress(times("mul-times-7", 7, 900.0), &[], Some(10), NOW);
        assert_eq!(level(&progress, "mul-times-7"), Level::Fluent(Speed::Gold));
        // Random multiplication asks 7 × 8 among many more facts.
        assert_eq!(level(&progress, "mul-random"), Level::NotStarted);
        // Times 8 asks 7 × 8 among other facts than times 7 does.
        assert_eq!(level(&progress, "mul-times-8"), Level::NotStarted);
    }

    #[test]
    fn practice_in_a_broader_exercise_counts_toward_the_exercises_within_it() {
        let multiplied = progress(times("mul-random", 7, 900.0), &[], Some(10), NOW);
        assert_eq!(
            level(&multiplied, "mul-times-7"),
            Level::Fluent(Speed::Gold)
        );
        // Times 8 is within random multiplication too, and 7 × 8 is one of its facts.
        assert_eq!(level(&multiplied, "mul-times-8"), Level::Learning);
        // A sample needs more facts than one times table, however often they are answered.
        assert_eq!(level(&multiplied, "mul-random"), Level::Learning);
        // The mixed exercise asks every single-digit addition fact, among others.
        let sums: Vec<_> = exercise_facts(find_exercise("add-single-no-carry").unwrap())
            .into_iter()
            .flat_map(|(_, x, y)| {
                (0..5).map(move |_| answer("random", "+", x.into(), y.into(), 900.0, false))
            })
            .collect();
        let mixed = progress(sums, &[], Some(10), NOW);
        assert_eq!(
            level(&mixed, "add-single-no-carry"),
            Level::Fluent(Speed::Gold)
        );
    }

    #[test]
    fn the_newest_answers_count_whichever_exercise_gave_them() {
        let mut answers = times("mul-random", 7, 3000.0);
        for answer in &mut answers {
            answer.answered_at -= DAY_MS;
        }
        answers.extend(times("mul-times-7", 7, 900.0));
        let progress = progress(answers, &[], Some(10), NOW);
        assert_eq!(level(&progress, "mul-times-7"), Level::Fluent(Speed::Gold));
    }

    #[test]
    fn an_exercise_reaches_a_level_once_nearly_all_its_facts_have() {
        let mut answers = times("mul-times-7", 7, 900.0);
        // 7 × 9 is slow: 1 fact of 8 is too many to leave out.
        for answer in answers.iter_mut().filter(|answer| answer.y == 9) {
            answer.ms_per_digit = 1800.0;
        }
        let progress = progress(answers, &[], Some(10), NOW);
        assert_eq!(
            level(&progress, "mul-times-7"),
            Level::Fluent(Speed::Bronze)
        );
        let times_7 = progress.of(find_exercise("mul-times-7").unwrap());
        assert!(!times_7.at_goal());
        assert!((times_7.toward_goal - 7.0 / 8.0 / FACT_SHARE).abs() < 1e-9);
    }

    #[test]
    fn large_exercises_are_judged_from_their_recent_answers() {
        assert!(
            exercise_facts(find_exercise("add-double-single-carry").unwrap()).len()
                > MAX_JUDGED_FACTS
        );
        let few: Vec<_> = (10..20)
            .map(|x| answer("add-double-single-carry", "+", 5, x, 900.0, false))
            .collect();
        let judged = progress(few, &[], None, NOW);
        assert_eq!(level(&judged, "add-double-single-carry"), Level::Learning);

        let many: Vec<_> = (10..50)
            .map(|x| answer("add-double-single-carry", "+", 5, x, 900.0, false))
            .collect();
        let judged = progress(many, &[], None, NOW);
        assert_eq!(
            level(&judged, "add-double-single-carry"),
            Level::Fluent(Speed::Gold)
        );
    }

    #[test]
    fn goals_rise_as_most_practiced_exercises_reach_them() {
        let mut answers = practiced("mul-times-2", 1200.0);
        answers.extend(practiced("mul-times-3", 1200.0));
        answers.extend(practiced("mul-times-4", 1200.0));
        answers.push(answer("add-single-no-carry", "+", 2, 3, 1200.0, false));
        answers.push(answer("sub-single-no-neg", "-", 9, 3, 1200.0, false));
        let mut exercises = slugs(&["mul-times-2", "mul-times-3", "mul-times-4"]);
        // At Silver on all three, so an 8-year-old moves on to Gold. Times 5 to 9 share
        // some of their facts, but were never practiced, so they do not hold it back.
        assert_eq!(
            progress(answers.clone(), &exercises, Some(8), NOW).goal,
            Speed::Gold
        );
        // Another exercise only started leaves 3 of 4 at Silver: still enough.
        exercises.push("add-single-no-carry".to_string());
        assert_eq!(
            progress(answers.clone(), &exercises, Some(8), NOW).goal,
            Speed::Gold
        );
        // Two exercises only started leave 3 of 5: not enough.
        exercises.push("sub-single-no-neg".to_string());
        assert_eq!(
            progress(answers, &exercises, Some(8), NOW).goal,
            Speed::Silver
        );
    }

    #[test]
    fn goals_do_not_rise_with_too_few_exercises_practiced() {
        let answers = practiced("mul-times-2", 500.0);
        let exercises = slugs(&["mul-times-2"]);
        assert_eq!(
            progress(answers, &exercises, Some(6), NOW).goal,
            Speed::Bronze
        );
    }

    #[test]
    fn exercises_not_practiced_for_weeks_are_due_for_review() {
        let answers = times("mul-times-7", 7, 900.0);
        let exercise = find_exercise("mul-times-7").unwrap();
        assert!(
            !progress(answers.clone(), &[], Some(10), NOW)
                .of(exercise)
                .review_due
        );
        let later = NOW + REVIEW_AFTER_DAYS * DAY_MS;
        let times_7 = progress(answers, &[], Some(10), later).of(exercise);
        assert!(times_7.review_due);
        // Review keeps the level reached.
        assert_eq!(times_7.level, Level::Fluent(Speed::Gold));
    }
}
