use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use tokio::net::TcpListener;

/// Math-Trainer web service. Serves the site unless a command is given.
#[derive(Parser)]
struct Args {
    /// Address and port to listen on.
    #[arg(long, default_value = "0.0.0.0:4000")]
    addr: SocketAddr,

    /// SQLite database file. Created, along with its folder, if it does not exist.
    #[arg(long, default_value = "data/math-trainer.db")]
    database: PathBuf,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Registers a new student.
    AddStudent {
        /// Stable id that identifies the student, such as `erin`.
        id: String,
        /// Name shown on the site.
        name: String,
    },
    /// Records a simulated lesson for a student, as if they had practiced it on the site,
    /// to try out statistics.
    SimulateLesson {
        /// Id of the student who practices.
        student: String,
        /// Lesson to practice, such as `mul-times-7`. A random lesson when left out.
        lesson: Option<String>,
        /// Questions answered in the lesson. Until the lesson is complete when left out,
        /// as lessons on the site are.
        #[arg(long)]
        questions: Option<u32>,
        /// Whole days before now that the lesson ends.
        #[arg(long, default_value_t = 0)]
        days_ago: u32,
        /// Minutes before that the lesson ends, to spread lessons through a day.
        #[arg(long, default_value_t = 0)]
        minutes_ago: u32,
        /// Chance, from 0 to 1, of a wrong key while answering a question.
        #[arg(long, default_value_t = 0.15)]
        mistake_rate: f64,
        /// Typical seconds to type each digit of an answer.
        #[arg(long, default_value_t = 1.0)]
        seconds_per_digit: f64,
        /// A fact the student is slow at, such as `7x8`, `3+4`, `9-4` or `56/7`; addition
        /// and multiplication facts either way round. May be given more than once.
        #[arg(long = "slow-fact", value_name = "FACT")]
        slow_facts: Vec<math_trainer::HardFact>,
        /// A fact the student often gets wrong, written as for `--slow-fact`. May be given
        /// more than once.
        #[arg(long = "missed-fact", value_name = "FACT")]
        missed_facts: Vec<math_trainer::HardFact>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let args = Args::parse();
    let db = math_trainer::open_database(&args.database).await?;

    if let Some(command) = args.command {
        let result = run(&db, command).await;
        db.close().await;
        return result;
    }

    let listener = TcpListener::bind(args.addr).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);

    axum::serve(listener, math_trainer::router(db.clone()))
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    db.close().await;
    tracing::info!("shut down");
    Ok(())
}

/// Runs a command other than serving the site.
async fn run(db: &sqlx::SqlitePool, command: Command) -> anyhow::Result<()> {
    match command {
        Command::AddStudent { id, name } => {
            math_trainer::add_student(db, &id, &name).await?;
            println!("added student {name} ({id})");
        }
        Command::SimulateLesson {
            student,
            lesson,
            questions,
            days_ago,
            minutes_ago,
            mistake_rate,
            seconds_per_digit,
            slow_facts,
            missed_facts,
        } => {
            let practice = math_trainer::Practice {
                questions,
                days_ago,
                minutes_ago,
                mistake_rate,
                seconds_per_digit,
                slow_facts,
                missed_facts,
            };
            let simulated =
                math_trainer::simulate_lesson(db, &student, lesson.as_deref(), &practice).await?;
            let when = match days_ago {
                0 => "today".to_string(),
                1 => "yesterday".to_string(),
                days => format!("{days} days ago"),
            };
            println!(
                "simulated {} for {student} {when}: {} questions, {} with mistakes, {} points",
                simulated.lesson_name, simulated.questions, simulated.mistakes, simulated.points
            );
        }
    }
    Ok(())
}

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::error!("failed to listen for shutdown signal: {err}");
        std::future::pending::<()>().await;
    }
}
