use std::thread;
use std::time::Duration;

use aiep_coach::{CoachCmd, CoachEngine};
use aiep_core::{AiEngine, mcp, pipe};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "AIEP v0.2 Autonomous Drone Coach")]
struct Cli {
    #[command(subcommand)]
    command: Sub,
}

#[derive(Subcommand)]
enum Sub {
    Info,
    Schema,
    Pipe,
    Mcp,
    /// Run a hands-free autonomous background coaching loop.
    Daemon {
        /// Seconds between coaching cycles.
        #[arg(long, default_value_t = 300)]
        interval: u64,
        /// Maximum drones to drill per cycle.
        #[arg(long, default_value_t = 2)]
        batch: usize,
        /// Auto-promote drones that reach 100% exam accuracy & pass all safety checks.
        #[arg(long, default_value_t = true)]
        auto_promote: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    let mut engine = CoachEngine::from_env();

    let res = match cli.command {
        Sub::Info => {
            println!("{}", serde_json::to_string_pretty(&engine.info()).unwrap());
            Ok(())
        }
        Sub::Schema => {
            print!("{}", engine.schema());
            Ok(())
        }
        Sub::Pipe => pipe::run_pipe(&mut engine),
        Sub::Mcp => mcp::run_mcp(&mut engine),
        Sub::Daemon {
            interval,
            batch,
            auto_promote,
        } => {
            loop {
                if !engine.is_autonomous_enabled() {
                    break;
                }
                let _ = engine.exec_command(CoachCmd::CoachBatch {
                    limit: batch,
                    retrain: true,
                    steps: 500,
                    auto_promote,
                });
                let sleep_secs = interval.max(15);
                for _ in 0..sleep_secs {
                    if !engine.is_autonomous_enabled() {
                        return;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            }
            Ok(())
        }
    };

    if let Err(e) = res {
        eprintln!("aiep-coach error: {}", e.message);
        std::process::exit(1);
    }
}
