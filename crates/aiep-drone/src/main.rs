use std::path::PathBuf;

use aiep_core::{AiEngine, mcp, pipe};
use aiep_drone::{DroneDna, DroneEngine};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "AIEP v0.2 generic DNA-driven micro-AI drone")]
struct Cli {
    /// Path to the drone's dna.json file.
    #[arg(long)]
    dna: Option<PathBuf>,

    #[command(subcommand)]
    command: Sub,
}

#[derive(Subcommand)]
enum Sub {
    Info,
    Schema,
    Pipe,
    Mcp,
}

fn main() {
    let cli = Cli::parse();
    let dna_path = cli.dna.or_else(|| {
        std::env::var("AIEP_DRONE_DNA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
    });
    let mut engine = match dna_path {
        Some(p) => DroneEngine::from_file(&p).unwrap_or_else(|e| {
            eprintln!("aiep-drone error: {e}");
            std::process::exit(1);
        }),
        None => DroneEngine::from_dna(DroneDna::default()).unwrap(),
    };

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
    };

    if let Err(e) = res {
        eprintln!("aiep-drone error: {}", e.message);
        std::process::exit(1);
    }
}
