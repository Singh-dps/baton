mod capsule;
mod checkpoint;
mod ops;
mod queue;
mod session;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "relay",
    version,
    about = "Local agent queue and handoff capsule"
)]
struct Cli {
    /// Workspace whose .relay directory holds the queue
    #[arg(long, value_name = "DIR", default_value = ".")]
    workspace: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the queue. --json is what the desktop window reads.
    Status {
        #[arg(long)]
        json: bool,
    },
    #[command(subcommand)]
    Queue(QueueCommand),
    /// Mark the first pending task as running. Does not launch an agent.
    Start,
    /// Invoke the active agent once with its task and save stdout and stderr locally.
    Run,
    /// Write a handoff capsule and move the running task to another agent.
    Pass {
        agent: String,
        /// Open the brief in $VISUAL or $EDITOR before publishing it.
        #[arg(long)]
        edit: bool,
    },
    /// Run the running task's acceptance command.
    Verify {
        /// Start the next pending task when the command exits 0 and the queue is not paused.
        #[arg(long)]
        advance: bool,
    },
    /// Print the latest published handoff brief.
    Handoff,
    /// Preview a pre-pass checkpoint, or restore its files and staging with --apply.
    Rollback {
        /// A refs/baton/... name. Defaults to this workspace's most recent pre-pass.
        checkpoint: Option<String>,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum QueueCommand {
    Add(NewTask),
    /// Insert at the front of the pending list. The running task stays running.
    Next(NewTask),
    Move {
        id: i64,
        /// Pending task that should end up immediately after this one. Omit to move to the end.
        #[arg(long)]
        before: Option<i64>,
    },
    /// Replace the pending order atomically. Both lists are comma-separated task IDs.
    Reorder {
        #[arg(long, value_delimiter = ',', required = true)]
        expected: Vec<i64>,
        #[arg(long, value_delimiter = ',', required = true)]
        order: Vec<i64>,
    },
    Remove {
        id: i64,
    },
    /// Replace the acceptance command on a pending or running task.
    SetCheck {
        id: i64,
        #[arg(allow_hyphen_values = true)]
        command: String,
    },
    Pause,
    Resume,
}

#[derive(Args)]
struct NewTask {
    #[arg(allow_hyphen_values = true)]
    title: String,
    #[arg(long)]
    agent: String,
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    check: String,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<String> {
    let workspace = cli.workspace.as_path();
    match cli.command {
        Command::Status { json } => ops::status(workspace, json),
        Command::Queue(QueueCommand::Add(task)) => {
            ops::add(workspace, &task.title, &task.agent, &task.check, false)
        }
        Command::Queue(QueueCommand::Next(task)) => {
            ops::add(workspace, &task.title, &task.agent, &task.check, true)
        }
        Command::Queue(QueueCommand::Move { id, before }) => {
            ops::move_before(workspace, id, before)
        }
        Command::Queue(QueueCommand::Reorder { expected, order }) => {
            ops::reorder(workspace, &expected, &order)
        }
        Command::Queue(QueueCommand::Remove { id }) => ops::remove(workspace, id),
        Command::Queue(QueueCommand::SetCheck { id, command }) => {
            ops::set_check(workspace, id, &command)
        }
        Command::Queue(QueueCommand::Pause) => ops::set_paused(workspace, true),
        Command::Queue(QueueCommand::Resume) => ops::set_paused(workspace, false),
        Command::Start => ops::start(workspace),
        Command::Run => ops::run(workspace),
        Command::Pass { agent, edit } => ops::pass(workspace, &agent, edit),
        Command::Verify { advance } => ops::verify(workspace, advance),
        Command::Rollback { checkpoint, apply } => {
            ops::rollback(workspace, checkpoint.as_deref(), apply)
        }
        Command::Handoff => ops::handoff(workspace),
    }
}
