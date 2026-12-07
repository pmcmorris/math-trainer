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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let args = Args::parse();
    let db = math_trainer::open_database(&args.database).await?;

    if let Some(Command::AddStudent { id, name }) = args.command {
        math_trainer::add_student(&db, &id, &name).await?;
        println!("added student {name} ({id})");
        db.close().await;
        return Ok(());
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

async fn shutdown_signal() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::error!("failed to listen for shutdown signal: {err}");
        std::future::pending::<()>().await;
    }
}
