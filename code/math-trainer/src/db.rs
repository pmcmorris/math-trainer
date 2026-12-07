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
}

impl Student {
    /// Stands in for a student when practicing without a registered student.
    /// The guest is not stored in the database.
    pub fn guest() -> Self {
        Student {
            id: GUEST_ID.to_string(),
            name: "Guest".to_string(),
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
    sqlx::query_as("SELECT id, name FROM students ORDER BY name, id")
        .fetch_all(db)
        .await
}

/// Finds a registered student, or the guest, by id.
pub async fn find_student(db: &SqlitePool, id: &str) -> sqlx::Result<Option<Student>> {
    if id == GUEST_ID {
        return Ok(Some(Student::guest()));
    }
    sqlx::query_as("SELECT id, name FROM students WHERE id = ?")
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

/// The current time in Unix milliseconds, as times are stored.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn added_students_are_found_and_listed_by_name() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "orion", "Orion").await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let erin = Student {
            id: "erin".to_string(),
            name: "Erin".to_string(),
        };
        assert_eq!(find_student(&db, "erin").await.unwrap(), Some(erin.clone()));
        assert_eq!(find_student(&db, "nobody").await.unwrap(), None);
        let names: Vec<String> = students(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|student| student.name)
            .collect();
        assert_eq!(names, ["Erin", "Orion"]);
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

    #[tokio::test]
    async fn student_ids_are_unique() {
        let db = open_in_memory().await.unwrap();
        add_student(&db, "erin", "Erin").await.unwrap();
        let err = add_student(&db, "erin", "Erin Again").await.unwrap_err();
        assert!(err.to_string().contains("already exists"), "{err}");
    }
}
