//! Persistent storage in a SQLite database, accessed through sqlx.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

/// Id of the guest, who practices without being a registered student.
pub const GUEST_ID: &str = "guest";

/// A student who can practice: a registered student or the guest.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct Student {
    pub id: String,
    pub name: String,
    pub hand: Hand,
}

/// The hand a student writes with, which decides which side of the question the number
/// pad goes on when it goes beside the question, on short landscape screens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
pub enum Hand {
    Left,
    #[default]
    Right,
}

impl Hand {
    /// The hand as stored and written on the command line, `left` or `right`.
    pub fn as_str(self) -> &'static str {
        match self {
            Hand::Left => "left",
            Hand::Right => "right",
        }
    }
}

impl std::str::FromStr for Hand {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s {
            "left" => Ok(Hand::Left),
            "right" => Ok(Hand::Right),
            _ => bail!("a hand is `left` or `right`"),
        }
    }
}

impl Student {
    /// Stands in for a student when practicing without a registered student.
    /// The guest is not stored in the database.
    pub fn guest() -> Self {
        Student {
            id: GUEST_ID.to_string(),
            name: "Guest".to_string(),
            hand: Hand::default(),
        }
    }
}

/// Opens the database file, creating it and its folder if they do not exist, and
/// brings its schema up to date.
pub async fn open(path: &Path) -> anyhow::Result<SqlitePool> {
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating database folder {}", folder.display()))?;
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let db = SqlitePoolOptions::new()
        .connect_with(options)
        .await
        .with_context(|| format!("opening database {}", path.display()))?;
    migrate(&db).await?;
    Ok(db)
}

/// Opens an empty database that lives only in memory, with an up to date schema.
/// Every connection to an in-memory database gets its own database, so the pool
/// holds a single connection that is never closed.
#[cfg(test)]
pub async fn open_in_memory() -> anyhow::Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await?;
    migrate(&db).await?;
    Ok(db)
}

/// Applies any migrations the database does not have yet.
async fn migrate(db: &SqlitePool) -> anyhow::Result<()> {
    sqlx::migrate!().run(db).await.context("migrating database")
}

/// The registered students, in order of name.
pub async fn students(db: &SqlitePool) -> sqlx::Result<Vec<Student>> {
    sqlx::query_as("SELECT id, name, hand FROM students ORDER BY name, id")
        .fetch_all(db)
        .await
}

/// Finds a registered student, or the guest, by id.
pub async fn find_student(db: &SqlitePool, id: &str) -> sqlx::Result<Option<Student>> {
    if id == GUEST_ID {
        return Ok(Some(Student::guest()));
    }
    sqlx::query_as("SELECT id, name, hand FROM students WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Registers a new student.
pub async fn add_student(db: &SqlitePool, id: &str, name: &str) -> anyhow::Result<()> {
    if id.trim().is_empty() || name.trim().is_empty() {
        bail!("a student needs an id and a name");
    }
    if id == GUEST_ID {
        bail!("the id `{GUEST_ID}` is reserved for the guest");
    }
    let result = sqlx::query("INSERT INTO students (id, name, created_at) VALUES (?, ?, ?)")
        .bind(id)
        .bind(name)
        .bind(now_ms())
        .execute(db)
        .await;
    match result {
        Ok(_) => Ok(()),
        Err(err)
            if err
                .as_database_error()
                .is_some_and(|err| err.is_unique_violation()) =>
        {
            bail!("a student with the id `{id}` already exists")
        }
        Err(err) => Err(err).context("adding student"),
    }
}

/// Records the year and month a student was born, which sets the speed goal they start
/// with.
pub async fn set_birth_month(
    db: &SqlitePool,
    id: &str,
    year: u16,
    month: u8,
) -> anyhow::Result<()> {
    if !(1..=12).contains(&month) {
        bail!("a month is from 1 to 12");
    }
    let updated = sqlx::query("UPDATE students SET birth_year = ?, birth_month = ? WHERE id = ?")
        .bind(year)
        .bind(month)
        .bind(id)
        .execute(db)
        .await
        .context("setting birth month")?
        .rows_affected();
    if updated == 0 {
        bail!("there is no student with the id `{id}`");
    }
    Ok(())
}

/// Records the hand a student writes with, which puts the number pad on that side.
pub async fn set_hand(db: &SqlitePool, id: &str, hand: Hand) -> anyhow::Result<()> {
    let updated = sqlx::query("UPDATE students SET hand = ? WHERE id = ?")
        .bind(hand)
        .bind(id)
        .execute(db)
        .await
        .context("setting hand")?
        .rows_affected();
    if updated == 0 {
        bail!("there is no student with the id `{id}`");
    }
    Ok(())
}

/// A student's age in whole years, in the server's time zone, if their birth month is
/// known. Ages are counted in months, so a student turns a year older at the start of
/// their birth month.
pub async fn student_age(db: &SqlitePool, id: &str) -> sqlx::Result<Option<u32>> {
    let months: Option<i64> = sqlx::query_scalar(
        "SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER) * 12 \
             + CAST(strftime('%m', 'now', 'localtime') AS INTEGER) \
             - (birth_year * 12 + birth_month) \
         FROM students WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .flatten();
    Ok(months.and_then(|months| u32::try_from(months / 12).ok()))
}

/// Starts a practice session for a student on an exercise at time `at`, returning its id.
pub async fn start_session(
    db: &SqlitePool,
    student_id: &str,
    exercise_slug: &str,
    at: i64,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO practice_sessions (student_id, exercise_slug, started_at, ended_at) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(student_id)
    .bind(exercise_slug)
    .bind(at)
    .bind(at)
    .fetch_one(db)
    .await
}

/// Whether a practice session exists and is the given student's, on the given exercise.
pub async fn owns_session(
    db: &SqlitePool,
    session_id: i64,
    student_id: &str,
    exercise_slug: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM practice_sessions \
         WHERE id = ? AND student_id = ? AND exercise_slug = ?)",
    )
    .bind(session_id)
    .bind(student_id)
    .bind(exercise_slug)
    .fetch_one(db)
    .await
}

/// A question asked in a practice session.
pub struct Asked<'a> {
    pub session_id: i64,
    /// Number of the question within the session, counting from 1.
    pub question_number: u32,
    /// The op's ASCII value: `+`, `-`, `*` or `/`.
    pub op: &'a str,
    pub x: u8,
    pub y: u8,
}

/// A question answered in full.
pub struct Answered<'a> {
    pub question: Asked<'a>,
    pub answer: u8,
    /// Milliseconds from the question appearing to its last digit.
    pub elapsed_ms: f64,
    /// Whether any wrong key was pressed for the question.
    pub mistake: bool,
    /// Whether the question was failed, by pressing more wrong keys than it allows, rather
    /// than answered. A failed question has a mistake, no gold and no practice time.
    pub failed: bool,
    pub gold: u32,
    /// Milliseconds of practice the question credits to its session: its elapsed time,
    /// up to the question's limit, plus the time its answer is shown.
    pub practice_ms: f64,
    /// The student's pace in the session's exercise after this answer, if it moves it.
    pub pace_ms: Option<f64>,
}

/// Records a question answered at time `at`, adds its practice time to its session, sets
/// the student's pace in the session's exercise if the answer moves it, and extends the
/// session to `at`. A question that is already recorded for the session, such as from a
/// resent request, is not recorded, credited or counted toward the pace again.
pub async fn record_answer(db: &SqlitePool, answered: &Answered<'_>, at: i64) -> sqlx::Result<()> {
    let Answered {
        question: asked,
        answer,
        elapsed_ms,
        mistake,
        failed,
        gold,
        practice_ms,
        pace_ms,
    } = answered;
    let mut tx = db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO answers \
         (session_id, question_number, op, x, y, answer, elapsed_ms, mistake, failed, gold, \
          answered_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (session_id, question_number) DO NOTHING",
    )
    .bind(asked.session_id)
    .bind(asked.question_number)
    .bind(asked.op)
    .bind(asked.x)
    .bind(asked.y)
    .bind(answer)
    .bind(elapsed_ms)
    .bind(mistake)
    .bind(failed)
    .bind(gold)
    .bind(at)
    .execute(&mut *tx)
    .await?;
    let inserted = inserted.rows_affected() == 1;
    let credited = if inserted {
        practice_ms.round() as i64
    } else {
        0
    };
    if let Some(pace_ms) = pace_ms.filter(|_| inserted) {
        sqlx::query(
            "INSERT INTO answer_paces (student_id, exercise_slug, practice_ms) \
             SELECT student_id, exercise_slug, ? FROM practice_sessions WHERE id = ? \
             ON CONFLICT (student_id, exercise_slug) \
             DO UPDATE SET practice_ms = excluded.practice_ms",
        )
        .bind(pace_ms)
        .bind(asked.session_id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE practice_sessions \
         SET ended_at = MAX(ended_at, ?), practice_ms = practice_ms + ? \
         WHERE id = ?",
    )
    .bind(at)
    .bind(credited)
    .bind(asked.session_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// Records a wrong key pressed at time `at` while answering a question.
pub async fn record_wrong_key(
    db: &SqlitePool,
    asked: &Asked<'_>,
    typed: &str,
    key: &str,
    elapsed_ms: f64,
    at: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO wrong_keys \
         (session_id, question_number, op, x, y, typed, key, elapsed_ms, pressed_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(asked.session_id)
    .bind(asked.question_number)
    .bind(asked.op)
    .bind(asked.x)
    .bind(asked.y)
    .bind(typed)
    .bind(key)
    .bind(elapsed_ms)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// Totals over a set of answered questions.
#[derive(Debug, Default, PartialEq, sqlx::FromRow)]
pub struct AnswerTotals {
    /// Questions answered in full.
    pub questions: i64,
    /// Questions answered without any wrong key.
    pub clean: i64,
    pub gold: i64,
    /// Mean milliseconds per question, if any were answered.
    pub mean_ms: Option<f64>,
}

/// A student's practice, over all time.
#[derive(Debug, Default, PartialEq)]
pub struct Stats {
    pub totals: AnswerTotals,
    /// Milliseconds of practice credited by answered questions, each up to its limit.
    pub practice_ms: i64,
    /// Sessions in which at least one question was answered.
    pub sessions: i64,
    /// Distinct days, in the server's time zone, with at least one such session.
    pub days: i64,
    /// Totals for each exercise practiced, by exercise slug.
    pub exercises: Vec<(String, AnswerTotals)>,
}

#[derive(sqlx::FromRow)]
struct SessionTotals {
    practice_ms: i64,
    sessions: i64,
    days: i64,
}

#[derive(sqlx::FromRow)]
struct ExerciseTotals {
    exercise_slug: String,
    #[sqlx(flatten)]
    totals: AnswerTotals,
}

/// Columns of `AnswerTotals`, over the rows of `answers a`. A macro rather than a
/// constant, so queries built from it with `concat!` stay static strings, as sqlx requires.
macro_rules! answer_totals {
    () => {
        "COUNT(a.id) AS questions, \
         COALESCE(SUM(a.mistake = 0), 0) AS clean, \
         COALESCE(SUM(a.gold), 0) AS gold, \
         AVG(CASE WHEN a.failed = 0 THEN a.elapsed_ms END) AS mean_ms"
    };
}

/// The start of the day `days_ago` days before today, in the server's time zone, in Unix
/// milliseconds. 0 is the start of today.
pub async fn start_of_day(db: &SqlitePool, days_ago: u32) -> sqlx::Result<i64> {
    // `date` gives the local date, and the 'utc' modifier reads its midnight as local time.
    sqlx::query_scalar(
        "SELECT CAST(strftime('%s', date('now', 'localtime', ?), 'utc') AS INTEGER) * 1000",
    )
    .bind(format!("-{days_ago} days"))
    .fetch_one(db)
    .await
}

/// A student's practice statistics over the sessions started at or after `since`, in
/// Unix milliseconds, worked out from their recorded sessions and answers. A `since` of
/// 0 covers all time.
pub async fn student_stats(db: &SqlitePool, student_id: &str, since: i64) -> sqlx::Result<Stats> {
    let totals: AnswerTotals = sqlx::query_as(concat!(
        "SELECT ",
        answer_totals!(),
        " FROM answers a \
         JOIN practice_sessions s ON s.id = a.session_id \
         WHERE s.student_id = ? AND s.started_at >= ?"
    ))
    .bind(student_id)
    .bind(since)
    .fetch_one(db)
    .await?;
    let sessions: SessionTotals = sqlx::query_as(
        "SELECT \
             COALESCE(SUM(s.practice_ms), 0) AS practice_ms, \
             COUNT(s.id) AS sessions, \
             COUNT(DISTINCT date(s.started_at / 1000, 'unixepoch', 'localtime')) AS days \
         FROM practice_sessions s \
         WHERE s.student_id = ? AND s.started_at >= ? \
             AND EXISTS (SELECT 1 FROM answers a WHERE a.session_id = s.id)",
    )
    .bind(student_id)
    .bind(since)
    .fetch_one(db)
    .await?;
    let exercises: Vec<ExerciseTotals> = sqlx::query_as(concat!(
        "SELECT s.exercise_slug, ",
        answer_totals!(),
        " FROM answers a \
         JOIN practice_sessions s ON s.id = a.session_id \
         WHERE s.student_id = ? AND s.started_at >= ? \
         GROUP BY s.exercise_slug"
    ))
    .bind(student_id)
    .bind(since)
    .fetch_all(db)
    .await?;
    Ok(Stats {
        totals,
        practice_ms: sessions.practice_ms,
        sessions: sessions.sessions,
        days: sessions.days,
        exercises: exercises
            .into_iter()
            .map(|exercise| (exercise.exercise_slug, exercise.totals))
            .collect(),
    })
}

/// A student's practice on one day, in the server's time zone.
#[derive(Debug, PartialEq, sqlx::FromRow)]
pub struct DayTotals {
    /// The date, as `YYYY-MM-DD`.
    pub date: String,
    /// The day of the week, from 0 for Sunday to 6 for Saturday.
    pub weekday: i64,
    /// Milliseconds of practice credited by the day's answers.
    pub practice_ms: i64,
    pub questions: i64,
    /// Questions answered without any wrong key.
    pub clean: i64,
    /// Digits in the answers to the day's questions.
    pub digits: i64,
    pub gold: i64,
}

/// A student's practice on each day from the first day they practiced on at or after
/// `since`, in Unix milliseconds, through today, newest first. Days without practice
/// are included, with nothing practiced; none are returned if they did not practice.
/// Practice counts toward the day its session started.
pub async fn daily_totals(
    db: &SqlitePool,
    student_id: &str,
    since: i64,
) -> sqlx::Result<Vec<DayTotals>> {
    sqlx::query_as(
        "WITH RECURSIVE \
         practiced AS ( \
             SELECT date(s.started_at / 1000, 'unixepoch', 'localtime') AS date, \
                 SUM(s.practice_ms) AS practice_ms, \
                 SUM(q.questions) AS questions, \
                 SUM(q.clean) AS clean, \
                 SUM(q.digits) AS digits, \
                 SUM(q.gold) AS gold \
             FROM practice_sessions s \
             JOIN (SELECT session_id, COUNT(*) AS questions, \
                       SUM(mistake = 0) AS clean, \
                       SUM(length(CAST(answer AS TEXT))) AS digits, \
                       SUM(gold) AS gold \
                   FROM answers GROUP BY session_id) q ON q.session_id = s.id \
             WHERE s.student_id = ?1 AND s.started_at >= ?2 \
             GROUP BY 1 \
         ), \
         days(date) AS ( \
             SELECT MIN(date) FROM practiced \
             UNION ALL \
             SELECT date(date, '+1 day') FROM days \
             WHERE date < date('now', 'localtime') \
         ) \
         SELECT d.date, \
             CAST(strftime('%w', d.date) AS INTEGER) AS weekday, \
             COALESCE(p.practice_ms, 0) AS practice_ms, \
             COALESCE(p.questions, 0) AS questions, \
             COALESCE(p.clean, 0) AS clean, \
             COALESCE(p.digits, 0) AS digits, \
             COALESCE(p.gold, 0) AS gold \
         FROM days d LEFT JOIN practiced p ON p.date = d.date \
         WHERE d.date IS NOT NULL \
         ORDER BY d.date DESC",
    )
    .bind(student_id)
    .bind(since)
    .fetch_all(db)
    .await
}

/// Whole days, in the server's time zone, since the student last answered a question,
/// over all time; 0 is today. None if they have never answered one.
pub async fn days_since_practice(db: &SqlitePool, student_id: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT CAST(julianday(date('now', 'localtime')) \
             - julianday(date(MAX(a.answered_at) / 1000, 'unixepoch', 'localtime')) \
             AS INTEGER) \
         FROM answers a JOIN practice_sessions s ON s.id = a.session_id \
         WHERE s.student_id = ?",
    )
    .bind(student_id)
    .fetch_one(db)
    .await
}

/// SQL for a student's gold balance: the gold earned over all their answers, plus the gold
/// awarded to them by hand and for reaching levels, less the gold spent in the store. `$student` is the SQL naming the
/// student's id.
macro_rules! gold_balance_sql {
    ($student:literal) => {
        concat!(
            "(SELECT COALESCE(SUM(a.gold), 0) \
              FROM answers a JOIN practice_sessions s ON s.id = a.session_id \
              WHERE s.student_id = ",
            $student,
            ") + (SELECT COALESCE(SUM(g.gold), 0) FROM gold_awards g WHERE g.student_id = ",
            $student,
            ") + (SELECT COALESCE(SUM(l.gold), 0) FROM levels_reached l WHERE l.student_id = ",
            $student,
            ") - (SELECT COALESCE(SUM(p.price), 0) FROM purchases p WHERE p.student_id = ",
            $student,
            ")"
        )
    };
}

/// The gold a student has to spend: all the gold their answers have earned, over all
/// time, and all that has been awarded to them, by hand or for reaching levels, less what
/// they have spent in the store.
pub async fn gold_balance(db: &SqlitePool, student_id: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(concat!("SELECT ", gold_balance_sql!("?1")))
        .bind(student_id)
        .fetch_one(db)
        .await
}

/// Awards a registered student `gold` at time `at`, in Unix milliseconds, adding it to
/// their balance, with an optional `note` of why.
pub async fn award_gold(
    db: &SqlitePool,
    id: &str,
    gold: u32,
    note: Option<&str>,
    at: i64,
) -> anyhow::Result<()> {
    if gold == 0 {
        bail!("an award is at least 1 gold");
    }
    if id == GUEST_ID {
        bail!("the guest's practice is not recorded, so the guest has no gold");
    }
    let inserted = sqlx::query(
        "INSERT INTO gold_awards (student_id, gold, note, awarded_at) \
         SELECT id, ?, ?, ? FROM students WHERE id = ?",
    )
    .bind(gold)
    .bind(note)
    .bind(at)
    .bind(id)
    .execute(db)
    .await
    .context("awarding gold")?
    .rows_affected();
    if inserted == 0 {
        bail!("there is no student with the id `{id}`");
    }
    Ok(())
}

/// Records that a student bought an item for `price` gold at time `at`, in Unix
/// milliseconds, if their balance covers it. Returns whether it was bought. The balance
/// is checked in the same statement that records the purchase, so two purchases at once
/// cannot spend the same gold.
pub async fn buy(
    db: &SqlitePool,
    student_id: &str,
    item_slug: &str,
    item_name: &str,
    price: i64,
    at: i64,
) -> sqlx::Result<bool> {
    let result = sqlx::query(concat!(
        "INSERT INTO purchases (student_id, item_slug, item_name, price, purchased_at) \
         SELECT ?1, ?2, ?3, ?4, ?5 WHERE ",
        gold_balance_sql!("?1"),
        " >= ?4"
    ))
    .bind(student_id)
    .bind(item_slug)
    .bind(item_name)
    .bind(price)
    .bind(at)
    .execute(db)
    .await?;
    Ok(result.rows_affected() == 1)
}

/// An item a student bought in the store.
#[derive(Debug, PartialEq, sqlx::FromRow)]
pub struct Purchase {
    /// The date it was bought, in the server's time zone, as `YYYY-MM-DD`.
    pub date: String,
    /// The day of the week it was bought, from 0 for Sunday to 6 for Saturday.
    pub weekday: i64,
    pub item_name: String,
    pub price: i64,
}

/// The items a student bought at or after `since`, in Unix milliseconds, newest first.
pub async fn purchases(
    db: &SqlitePool,
    student_id: &str,
    since: i64,
) -> sqlx::Result<Vec<Purchase>> {
    sqlx::query_as(
        "SELECT date(purchased_at / 1000, 'unixepoch', 'localtime') AS date, \
             CAST(strftime('%w', purchased_at / 1000, 'unixepoch', 'localtime') AS INTEGER) \
                 AS weekday, \
             item_name, price \
         FROM purchases \
         WHERE student_id = ? AND purchased_at >= ? \
         ORDER BY purchased_at DESC, id DESC",
    )
    .bind(student_id)
    .bind(since)
    .fetch_all(db)
    .await
}

/// Milliseconds a student has practiced on the day, in the server's time zone, that
/// contains time `at`, from the sessions they started that day.
pub async fn practice_ms_on_day(db: &SqlitePool, student_id: &str, at: i64) -> sqlx::Result<i64> {
    // `date` gives the local date, and the 'utc' modifier reads its midnight as local time.
    sqlx::query_scalar(
        "WITH day AS (SELECT date(? / 1000, 'unixepoch', 'localtime') AS date) \
         SELECT COALESCE(SUM(s.practice_ms), 0) FROM practice_sessions s, day \
         WHERE s.student_id = ? \
           AND s.started_at >= CAST(strftime('%s', day.date, 'utc') AS INTEGER) * 1000 \
           AND s.started_at < CAST(strftime('%s', day.date, '+1 day', 'utc') AS INTEGER) * 1000",
    )
    .bind(at)
    .bind(student_id)
    .fetch_one(db)
    .await
}

/// One answered question of a practice session.
#[derive(Debug, PartialEq, sqlx::FromRow)]
pub struct SessionAnswer {
    pub question_number: i64,
    /// The op's ASCII value: `+`, `-`, `*` or `/`.
    pub op: String,
    pub x: i64,
    pub y: i64,
    pub answer: i64,
    pub elapsed_ms: f64,
    pub mistake: bool,
    /// Whether the question was failed rather than answered.
    pub failed: bool,
    pub gold: i64,
}

/// A practice session's answered questions, in the order they were asked.
pub async fn session_answers(db: &SqlitePool, session_id: i64) -> sqlx::Result<Vec<SessionAnswer>> {
    sqlx::query_as(
        "SELECT question_number, op, x, y, answer, elapsed_ms, mistake, failed, gold \
         FROM answers WHERE session_id = ? ORDER BY question_number",
    )
    .bind(session_id)
    .fetch_all(db)
    .await
}

/// Totals for one fact, such as 7 × 8, over a student's answers to it.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct FactTotals {
    /// The op's ASCII value: `+`, `-`, `*` or `/`.
    pub op: String,
    /// The smaller number first for addition and multiplication, where 8 × 7 is the same
    /// fact as 7 × 8; otherwise as asked.
    pub x: i64,
    pub y: i64,
    /// Times the fact was answered.
    pub answers: i64,
    /// Answers with a wrong key.
    pub mistakes: i64,
    /// Mean milliseconds to answer for each digit of the answer, which compares facts with
    /// answers of different lengths. Each answer counts as at most the practice time it
    /// can credit, so a student who looks away does not mark a fact as slow; a failed
    /// answer counts as that most.
    pub mean_ms_per_digit: f64,
}

/// A student's totals for each fact they answered in the sessions started at or after
/// `since`, in Unix milliseconds.
pub async fn fact_totals(
    db: &SqlitePool,
    student_id: &str,
    since: i64,
) -> sqlx::Result<Vec<FactTotals>> {
    sqlx::query_as(
        "SELECT a.op, \
             CASE WHEN a.op IN ('+', '*') THEN MIN(a.x, a.y) ELSE a.x END AS x, \
             CASE WHEN a.op IN ('+', '*') THEN MAX(a.x, a.y) ELSE a.y END AS y, \
             COUNT(*) AS answers, \
             SUM(a.mistake) AS mistakes, \
             AVG(CASE WHEN a.failed = 1 THEN ?3 \
                 ELSE MIN(a.elapsed_ms / length(CAST(a.answer AS TEXT)), ?3) END) \
                 AS mean_ms_per_digit \
         FROM answers a JOIN practice_sessions s ON s.id = a.session_id \
         WHERE s.student_id = ?1 AND s.started_at >= ?2 \
         GROUP BY a.op, \
             CASE WHEN a.op IN ('+', '*') THEN MIN(a.x, a.y) ELSE a.x END, \
             CASE WHEN a.op IN ('+', '*') THEN MAX(a.x, a.y) ELSE a.y END \
         ORDER BY 1, 2, 3",
    )
    .bind(student_id)
    .bind(since)
    .bind(crate::MAX_PRACTICE_PER_DIGIT_MS)
    .fetch_all(db)
    .await
}

/// The slugs of the exercises a student has answered questions in, over all time.
pub async fn practiced_exercises(db: &SqlitePool, student_id: &str) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT DISTINCT s.exercise_slug FROM practice_sessions s \
         WHERE s.student_id = ? AND EXISTS (SELECT 1 FROM answers a WHERE a.session_id = s.id) \
         ORDER BY 1",
    )
    .bind(student_id)
    .fetch_all(db)
    .await
}

/// One of a student's most recent answers to a fact in an exercise, for judging how well
/// they know it.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub struct RecentAnswer {
    /// The exercise the answer was given in.
    pub exercise_slug: String,
    /// The op's ASCII value: `+`, `-`, `*` or `/`.
    pub op: String,
    /// The smaller number first for addition and multiplication, as in [`FactTotals`].
    pub x: i64,
    pub y: i64,
    /// Milliseconds to answer for each digit of the answer, up to the practice time it can
    /// credit, as in [`FactTotals`]; that most for a failed answer.
    pub ms_per_digit: f64,
    /// Whether a wrong key was pressed.
    pub mistake: bool,
    /// When it was answered, in Unix milliseconds.
    pub answered_at: i64,
}

/// A student's `count` most recent answers to each fact they answered in each exercise,
/// over all time, newest first within each fact and exercise.
pub async fn recent_answers(
    db: &SqlitePool,
    student_id: &str,
    count: u32,
) -> sqlx::Result<Vec<RecentAnswer>> {
    sqlx::query_as(
        "WITH facts AS ( \
             SELECT a.id, s.exercise_slug, a.op, \
                 CASE WHEN a.op IN ('+', '*') THEN MIN(a.x, a.y) ELSE a.x END AS x, \
                 CASE WHEN a.op IN ('+', '*') THEN MAX(a.x, a.y) ELSE a.y END AS y, \
                 CASE WHEN a.failed = 1 THEN ?3 \
                     ELSE MIN(a.elapsed_ms / length(CAST(a.answer AS TEXT)), ?3) END \
                     AS ms_per_digit, \
                 a.mistake, a.answered_at \
             FROM answers a JOIN practice_sessions s ON s.id = a.session_id \
             WHERE s.student_id = ?1 \
         ) \
         SELECT exercise_slug, op, x, y, ms_per_digit, mistake, answered_at FROM ( \
             SELECT *, ROW_NUMBER() OVER ( \
                 PARTITION BY exercise_slug, op, x, y ORDER BY answered_at DESC, id DESC \
             ) AS recent \
             FROM facts \
         ) \
         WHERE recent <= ?2 \
         ORDER BY exercise_slug, op, x, y, recent",
    )
    .bind(student_id)
    .bind(count)
    .bind(crate::MAX_PRACTICE_PER_DIGIT_MS)
    .fetch_all(db)
    .await
}

/// A student's pace in an exercise, in milliseconds of practice an answer, if they have
/// answered any of its questions.
pub async fn pace(
    db: &SqlitePool,
    student_id: &str,
    exercise_slug: &str,
) -> sqlx::Result<Option<f64>> {
    sqlx::query_scalar(
        "SELECT practice_ms FROM answer_paces WHERE student_id = ? AND exercise_slug = ?",
    )
    .bind(student_id)
    .bind(exercise_slug)
    .fetch_optional(db)
    .await
}

/// The levels a student has reached in each exercise, as exercise slugs and level classes
/// (see `mastery::Level::class`).
pub async fn levels_reached(db: &SqlitePool, student_id: &str) -> sqlx::Result<Vec<(String, String)>> {
    sqlx::query_as("SELECT exercise_slug, level FROM levels_reached WHERE student_id = ?")
        .bind(student_id)
        .fetch_all(db)
        .await
}

/// Records that a student reached `level`, a level class, in an exercise at time `at`, with
/// the gold awarded for it. Returns whether it is new: a level already reached is not
/// recorded, or awarded, again.
pub async fn reach_level(
    db: &SqlitePool,
    student_id: &str,
    exercise_slug: &str,
    level: &str,
    gold: u32,
    at: i64,
) -> sqlx::Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO levels_reached (student_id, exercise_slug, level, gold, reached_at) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT (student_id, exercise_slug, level) DO NOTHING",
    )
    .bind(student_id)
    .bind(exercise_slug)
    .bind(level)
    .bind(gold)
    .bind(at)
    .execute(db)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

/// The levels reached during a practice session, in its exercise, from least to best, as
/// level classes with the gold awarded for each.
pub async fn session_levels(db: &SqlitePool, session_id: i64) -> sqlx::Result<Vec<(String, i64)>> {
    sqlx::query_as(
        "SELECT l.level, l.gold FROM levels_reached l \
         JOIN practice_sessions s \
           ON s.student_id = l.student_id AND s.exercise_slug = l.exercise_slug \
         WHERE s.id = ? AND l.reached_at BETWEEN s.started_at AND s.ended_at \
         ORDER BY l.reached_at, l.rowid",
    )
    .bind(session_id)
    .fetch_all(db)
    .await
}

/// The current time in Unix milliseconds, as times are stored.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ages_come_from_birth_months() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        assert_eq!(student_age(&db, "erin").await.unwrap(), None);
        // Born this month eight years ago, so eight from the start of the month.
        let (year, month): (i64, i64) = sqlx::query_as(
            "SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER), \
                 CAST(strftime('%m', 'now', 'localtime') AS INTEGER)",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        set_birth_month(&db, "erin", (year - 8) as u16, month as u8)
            .await
            .unwrap();
        assert_eq!(student_age(&db, "erin").await.unwrap(), Some(8));
        assert!(set_birth_month(&db, "nobody", 2016, 4).await.is_err());
        assert!(set_birth_month(&db, "erin", 2016, 13).await.is_err());
    }

    #[tokio::test]
    async fn added_students_are_found_and_listed_by_name() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "orion", "Orion").await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let erin = Student {
            id: "erin".to_string(),
            name: "Erin".to_string(),
            hand: Hand::Right,
        };
        assert_eq!(find_student(&db, "erin").await.unwrap(), Some(erin.clone()));
        assert_eq!(find_student(&db, "nobody").await.unwrap(), None);
        // Students write with their right hand unless set otherwise.
        set_hand(&db, "orion", Hand::Left).await.unwrap();
        let orion = find_student(&db, "orion").await.unwrap().unwrap();
        assert_eq!(orion.hand, Hand::Left);
        assert!(set_hand(&db, "nobody", Hand::Left).await.is_err());
        let names: Vec<String> = students(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|student| student.name)
            .collect();
        assert_eq!(names, ["Erin", "Orion"]);
    }

    #[tokio::test]
    async fn practice_is_totaled_for_each_day_with_days_off_included() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        assert!(daily_totals(&db, "erin", 0).await.unwrap().is_empty());
        // Two sessions 3 days ago and one today, an hour into each day, two answers in
        // each; today's first answer has a mistake.
        let three_days_ago = start_of_day(&db, 3).await.unwrap() + HOUR;
        let today = start_of_day(&db, 0).await.unwrap();
        for (at, elapsed_ms, first_mistake) in [
            (three_days_ago, 2000.0, false),
            (three_days_ago + HOUR, 3000.0, false),
            (today, 4000.0, true),
        ] {
            let session = start_session(&db, "erin", "mul-times-7", at).await.unwrap();
            for number in 1..=2 {
                let mistake = first_mistake && number == 1;
                record_answer(
                    &db,
                    &answered(asked(session, number, 7, number as u8), elapsed_ms, mistake),
                    at,
                )
                .await
                .unwrap();
            }
        }
        let days = daily_totals(&db, "erin", 0).await.unwrap();
        let summary: Vec<(i64, i64, i64, i64)> = days
            .iter()
            .map(|day| (day.practice_ms, day.questions, day.clean, day.gold))
            .collect();
        // Newest first: today, two days off, then the day with two sessions.
        assert_eq!(
            summary,
            [
                (8000, 2, 1, 4),
                (0, 0, 0, 0),
                (0, 0, 0, 0),
                (10_000, 4, 4, 16)
            ]
        );
        // Each session's answers, 7 and 14, have 3 digits.
        let digits: Vec<i64> = days.iter().map(|day| day.digits).collect();
        assert_eq!(digits, [3, 0, 0, 6]);
        let date: String = sqlx::query_scalar("SELECT date('now', 'localtime')")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(days[0].date, date);
        assert!((0..7).contains(&days[0].weekday));
        // Practice before `since` is left out, and the days before the first practice.
        let since_yesterday = daily_totals(&db, "erin", start_of_day(&db, 1).await.unwrap())
            .await
            .unwrap();
        assert_eq!(since_yesterday.len(), 1);
        assert!(daily_totals(&db, "orion", 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn facts_are_totaled_with_swapped_facts_together() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let session = start_session(&db, "erin", "mul-times-7", now_ms())
            .await
            .unwrap();
        // 7 × 8 and 8 × 7 are one fact; 6 × 7 is another, with a long pause that counts
        // as only 5 seconds for each of its 2 digits.
        for (number, x, y, elapsed_ms, mistake) in [
            (1, 7, 8, 2000.0, false),
            (2, 8, 7, 4000.0, true),
            (3, 6, 7, 30000.0, false),
        ] {
            record_answer(
                &db,
                &answered(asked(session, number, x, y), elapsed_ms, mistake),
                now_ms(),
            )
            .await
            .unwrap();
        }
        let facts = fact_totals(&db, "erin", 0).await.unwrap();
        assert_eq!(
            facts,
            [
                FactTotals {
                    op: "*".to_string(),
                    x: 6,
                    y: 7,
                    answers: 1,
                    mistakes: 0,
                    mean_ms_per_digit: 5000.0,
                },
                FactTotals {
                    op: "*".to_string(),
                    x: 7,
                    y: 8,
                    answers: 2,
                    mistakes: 1,
                    mean_ms_per_digit: 1500.0,
                },
            ]
        );
        // Other students' answers, and answers before `since`, are left out.
        assert!(fact_totals(&db, "orion", 0).await.unwrap().is_empty());
        assert!(
            fact_totals(&db, "erin", now_ms() + DAY)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn guest_is_found_but_not_listed_or_added() {
        let db = open_in_memory().await.unwrap();
        assert_eq!(
            find_student(&db, GUEST_ID).await.unwrap(),
            Some(Student::guest())
        );
        assert!(students(&db).await.unwrap().is_empty());
        assert!(add_student(&db, GUEST_ID, "Guest").await.is_err());
    }

    const HOUR: i64 = 60 * 60 * 1000;
    const DAY: i64 = 24 * HOUR;

    fn asked(session_id: i64, question_number: u32, x: u8, y: u8) -> Asked<'static> {
        Asked {
            session_id,
            question_number,
            op: "*",
            x,
            y,
        }
    }

    fn answered(asked: Asked<'static>, elapsed_ms: f64, mistake: bool) -> Answered<'static> {
        let answer = asked.x * asked.y;
        Answered {
            question: asked,
            answer,
            elapsed_ms,
            mistake,
            failed: false,
            gold: if mistake { 0 } else { 4 },
            practice_ms: elapsed_ms.min(10_000.0),
            pace_ms: None,
        }
    }

    #[tokio::test]
    async fn answers_set_the_pace_in_their_exercise_once() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let session = start_session(&db, "erin", "mul-times-7", now_ms())
            .await
            .unwrap();
        assert_eq!(pace(&db, "erin", "mul-times-7").await.unwrap(), None);
        let first = Answered {
            pace_ms: Some(1500.0),
            ..answered(asked(session, 1, 7, 8), 1200.0, false)
        };
        record_answer(&db, &first, now_ms()).await.unwrap();
        assert_eq!(pace(&db, "erin", "mul-times-7").await.unwrap(), Some(1500.0));
        // A resent answer is not counted again.
        let resent = Answered {
            pace_ms: Some(1400.0),
            ..answered(asked(session, 1, 7, 8), 1200.0, false)
        };
        record_answer(&db, &resent, now_ms()).await.unwrap();
        assert_eq!(pace(&db, "erin", "mul-times-7").await.unwrap(), Some(1500.0));
        let second = Answered {
            pace_ms: Some(1400.0),
            ..answered(asked(session, 2, 7, 9), 1200.0, false)
        };
        record_answer(&db, &second, now_ms()).await.unwrap();
        assert_eq!(pace(&db, "erin", "mul-times-7").await.unwrap(), Some(1400.0));
        // Other exercises have their own pace.
        assert_eq!(pace(&db, "erin", "mul-times-8").await.unwrap(), None);
    }

    #[tokio::test]
    async fn sessions_belong_to_their_student_and_exercise() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        add_student(&db, "orion", "Orion").await.unwrap();
        let session = start_session(&db, "erin", "mul-times-7", now_ms())
            .await
            .unwrap();
        assert!(
            owns_session(&db, session, "erin", "mul-times-7")
                .await
                .unwrap()
        );
        assert!(
            !owns_session(&db, session, "orion", "mul-times-7")
                .await
                .unwrap()
        );
        assert!(
            !owns_session(&db, session, "erin", "mul-times-8")
                .await
                .unwrap()
        );
        assert!(
            !owns_session(&db, session + 1, "erin", "mul-times-7")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn stats_add_up_a_students_answers() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        add_student(&db, "orion", "Orion").await.unwrap();
        assert_eq!(
            student_stats(&db, "erin", 0).await.unwrap(),
            Stats::default()
        );

        let times_7 = start_session(&db, "erin", "mul-times-7", now_ms())
            .await
            .unwrap();
        record_answer(
            &db,
            &answered(asked(times_7, 1, 7, 8), 1000.0, false),
            now_ms(),
        )
        .await
        .unwrap();
        record_wrong_key(&db, &asked(times_7, 2, 7, 6), "", "4", 800.0, now_ms())
            .await
            .unwrap();
        record_answer(
            &db,
            &answered(asked(times_7, 2, 7, 6), 2000.0, true),
            now_ms(),
        )
        .await
        .unwrap();
        // A resent answer is not counted twice.
        record_answer(
            &db,
            &answered(asked(times_7, 2, 7, 6), 2000.0, true),
            now_ms(),
        )
        .await
        .unwrap();
        let times_8 = start_session(&db, "erin", "mul-times-8", now_ms())
            .await
            .unwrap();
        record_answer(
            &db,
            &answered(asked(times_8, 1, 8, 8), 3000.0, false),
            now_ms(),
        )
        .await
        .unwrap();
        // Sessions without answers, and other students' answers, are left out.
        start_session(&db, "erin", "mul-times-9", now_ms())
            .await
            .unwrap();
        let other = start_session(&db, "orion", "mul-times-7", now_ms())
            .await
            .unwrap();
        record_answer(
            &db,
            &answered(asked(other, 1, 7, 8), 500.0, false),
            now_ms(),
        )
        .await
        .unwrap();

        let stats = student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(
            stats.totals,
            AnswerTotals {
                questions: 3,
                clean: 2,
                gold: 8,
                mean_ms: Some(2000.0)
            }
        );
        assert_eq!(stats.sessions, 2);
        assert_eq!(stats.days, 1);
        assert_eq!(days_since_practice(&db, "erin").await.unwrap(), Some(0));
        assert_eq!(days_since_practice(&db, "loxley").await.unwrap(), None);
        // Each question's practice time counts once, even when its answer is resent.
        assert_eq!(stats.practice_ms, 6000);
        let mut exercises = stats.exercises;
        exercises.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            exercises,
            [
                (
                    "mul-times-7".to_string(),
                    AnswerTotals {
                        questions: 2,
                        clean: 1,
                        gold: 4,
                        mean_ms: Some(1500.0)
                    }
                ),
                (
                    "mul-times-8".to_string(),
                    AnswerTotals {
                        questions: 1,
                        clean: 1,
                        gold: 4,
                        mean_ms: Some(3000.0)
                    }
                ),
            ]
        );
    }

    #[tokio::test]
    async fn stats_cover_the_sessions_since_a_time() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let today = start_of_day(&db, 0).await.unwrap();
        let week = start_of_day(&db, 6).await.unwrap();
        assert!(today <= now_ms() && now_ms() - today < DAY);
        assert!(today - week >= 6 * DAY - HOUR && today - week <= 6 * DAY + HOUR);
        // One exercise today, one 3 days ago, and one 10 days ago.
        for (exercise, at) in [
            ("mul-times-7", now_ms()),
            ("mul-times-8", now_ms() - 3 * DAY),
            ("mul-times-9", now_ms() - 10 * DAY),
        ] {
            let session = start_session(&db, "erin", exercise, at).await.unwrap();
            record_answer(&db, &answered(asked(session, 1, 7, 8), 1000.0, false), at)
                .await
                .unwrap();
        }
        let questions = |since| {
            let db = db.clone();
            async move {
                student_stats(&db, "erin", since)
                    .await
                    .unwrap()
                    .totals
                    .questions
            }
        };
        assert_eq!(questions(today).await, 1);
        assert_eq!(questions(week).await, 2);
        assert_eq!(questions(0).await, 3);
        // The last practice is found however long ago it was.
        add_student(&db, "orion", "Orion").await.unwrap();
        let long_ago = now_ms() - 70 * DAY;
        let session = start_session(&db, "orion", "mul-times-7", long_ago)
            .await
            .unwrap();
        record_answer(
            &db,
            &answered(asked(session, 1, 7, 8), 1000.0, false),
            long_ago,
        )
        .await
        .unwrap();
        assert_eq!(days_since_practice(&db, "orion").await.unwrap(), Some(70));
    }

    #[tokio::test]
    async fn student_ids_are_unique() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let err = add_student(&db, "erin", "Erin Again").await.unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
    }

    #[tokio::test]
    async fn awarded_gold_adds_to_the_balance() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let now = now_ms();
        award_gold(&db, "erin", 2000, Some("tidied room"), now)
            .await
            .unwrap();
        award_gold(&db, "erin", 500, None, now).await.unwrap();
        assert_eq!(gold_balance(&db, "erin").await.unwrap(), 2500);
        // Awarded gold can be spent.
        assert!(buy(&db, "erin", "item", "Item", 1500, now).await.unwrap());
        assert_eq!(gold_balance(&db, "erin").await.unwrap(), 1000);

        assert!(award_gold(&db, "erin", 0, None, now).await.is_err());
        assert!(award_gold(&db, "nobody", 100, None, now).await.is_err());
        assert!(award_gold(&db, GUEST_ID, 100, None, now).await.is_err());
    }
}
