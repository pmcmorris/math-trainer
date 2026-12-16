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
        /// Year and month the student was born, such as `2016-04`, which sets the speed
        /// goal they start with.
        #[arg(long, value_name = "YYYY-MM")]
        born: Option<BirthMonth>,
        /// The hand the student writes with, `left` or `right`, which puts the number pad
        /// on that side. Right when left out.
        #[arg(long)]
        hand: Option<math_trainer::Hand>,
    },
    /// Records the year and month a registered student was born, which sets the speed goal
    /// they start with.
    SetBirthMonth {
        /// Id of the student.
        id: String,
        /// Year and month the student was born, such as `2016-04`.
        #[arg(value_name = "YYYY-MM")]
        born: BirthMonth,
    },
    /// Records the hand a registered student writes with, which puts the number pad on
    /// that side.
    SetHand {
        /// Id of the student.
        id: String,
        /// `left` or `right`.
        hand: math_trainer::Hand,
    },
    /// Awards a registered student gold, adding it to their balance, such as a bonus from a
    /// parent or teacher.
    AwardGold {
        /// Id of the student.
        id: String,
        /// Gold to award.
        gold: u32,
        /// Why the gold is awarded, kept with the award.
        #[arg(long)]
        note: Option<String>,
    },
    /// Records a simulated exercise for a student, as if they had practiced it on the site,
    /// to try out statistics.
    SimulateExercise {
        /// Id of the student who practices.
        student: String,
        /// Exercise to practice, such as `mul-times-7`. A random exercise when left out.
        exercise: Option<String>,
        /// Questions answered in the exercise. Until the exercise is complete when left out,
        /// as exercises on the site are.
        #[arg(long)]
        questions: Option<u32>,
        /// Whole days before now that the exercise ends.
        #[arg(long, default_value_t = 0)]
        days_ago: u32,
        /// Minutes before that the exercise ends, to spread exercises through a day.
        #[arg(long, default_value_t = 0)]
        minutes_ago: u32,
        /// Chance, from 0 to 1, of a wrong key while answering a question.
        #[arg(long, default_value_t = 0.15)]
        mistake_rate: f64,
        /// Typical seconds to type each digit of an answer.
        #[arg(long, default_value_t = 1.0)]
        seconds_per_digit: f64,
        /// A fact the student is slow at, such as `7x8`, `3+4`, `9-4` or `56/7`, wherever it
        /// is tested: addition and multiplication facts either way round, and in any column
        /// of a longer addition or subtraction. May be given more than once.
        #[arg(long = "slow-fact", value_name = "FACT")]
        slow_facts: Vec<math_trainer::HardFact>,
        /// A fact the student often gets wrong, written as for `--slow-fact`. May be given
        /// more than once.
        #[arg(long = "missed-fact", value_name = "FACT")]
        missed_facts: Vec<math_trainer::HardFact>,
    },
}

/// A year and month, written `YYYY-MM`.
#[derive(Clone, Copy)]
struct BirthMonth {
    year: u16,
    month: u8,
}

impl std::str::FromStr for BirthMonth {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("`{text}` is not a year and month such as 2016-04");
        let (year, month) = text.split_once('-').ok_or_else(invalid)?;
        let year: u16 = year.parse().map_err(|_| invalid())?;
        let month: u8 = month.parse().map_err(|_| invalid())?;
        if !(1900..=9999).contains(&year) || !(1..=12).contains(&month) {
            return Err(invalid());
        }
        Ok(BirthMonth { year, month })
    }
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
        Command::AddStudent {
            id,
            name,
            born,
            hand,
        } => {
            math_trainer::add_student(db, &id, &name).await?;
            if let Some(born) = born {
                math_trainer::set_birth_month(db, &id, born.year, born.month).await?;
            }
            if let Some(hand) = hand {
                math_trainer::set_hand(db, &id, hand).await?;
            }
            println!("added student {name} ({id})");
        }
        Command::SetBirthMonth { id, born } => {
            math_trainer::set_birth_month(db, &id, born.year, born.month).await?;
            println!(
                "set {id}'s birth month to {:04}-{:02}",
                born.year, born.month
            );
        }
        Command::SetHand { id, hand } => {
            math_trainer::set_hand(db, &id, hand).await?;
            println!("set {id}'s hand to {}", hand.as_str());
        }
        Command::AwardGold { id, gold, note } => {
            math_trainer::award_gold(db, &id, gold, note.as_deref(), math_trainer::now_ms())
                .await?;
            let balance = math_trainer::gold_balance(db, &id).await?;
            println!("awarded {id} {gold} gold; their balance is now {balance} gold");
        }
        Command::SimulateExercise {
            student,
            exercise,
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
                math_trainer::simulate_exercise(db, &student, exercise.as_deref(), &practice)
                    .await?;
            let when = match days_ago {
                0 => "today".to_string(),
                1 => "yesterday".to_string(),
                days => format!("{days} days ago"),
            };
            let awarded = if simulated.awarded > 0 {
                format!(", and {} gold for its goal and bonuses", simulated.awarded)
            } else {
                String::new()
            };
            println!(
                "simulated {} for {student} {when}: {} questions, {} with mistakes, {} gold{awarded}",
                simulated.exercise_name, simulated.questions, simulated.mistakes, simulated.gold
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
