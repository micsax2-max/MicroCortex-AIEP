//! Universal AIEP CLI runner: gives any `AiEngine` the standard
//! `info`, `schema`, `render`, `pipe`, and `mcp` subcommands in one line.

use std::fs;
use std::io::{self, Read};
use std::time::Instant;

use clap::{Parser, Subcommand};

use crate::{AiEngine, EngineError, RenderOptions, mcp, pipe};

#[derive(Parser)]
#[command(version, about = "AIEP v0.1 — AI-native, zero-GUI engine")]
struct AiepCli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print AIEP engine metadata JSON (name, version, domain, protocol version).
    Info,
    /// Print the compact, token-budgeted AI schema reference.
    Schema,
    /// Render a declarative JSON scene in one shot (`-` reads from stdin).
    Render {
        /// Path to scene JSON file, or `-` for stdin.
        scene: String,
        /// Output artifact path (overrides scene output).
        #[arg(short, long)]
        output: Option<String>,
        /// Optional width override (works seamlessly with normalized coords).
        #[arg(long)]
        width: Option<usize>,
        /// Optional height override (works seamlessly with normalized coords).
        #[arg(long)]
        height: Option<usize>,
    },
    /// Run a persistent NDJSON command pipe on stdin/stdout.
    Pipe,
    /// Run as a standard MCP (Model Context Protocol) stdio server for AI agents.
    Mcp,
    /// Optional AIEP v0.2: stream reactive NDJSON events to stdout.
    Events,
}

/// Entrypoint for any AIEP-conforming engine binary.
pub fn run_cli<E: AiEngine>(mut engine: E) -> ! {
    let cli = AiepCli::parse();
    let res: Result<(), EngineError> = match cli.command {
        Commands::Info => {
            println!("{}", serde_json::to_string_pretty(&engine.info()).unwrap());
            Ok(())
        }
        Commands::Schema => {
            print!("{}", engine.schema());
            Ok(())
        }
        Commands::Render { scene, output, width, height } => {
            run_render(&mut engine, &scene, RenderOptions { output, width, height })
        }
        Commands::Pipe => pipe::run_pipe(&mut engine),
        Commands::Mcp => mcp::run_mcp(&mut engine),
        Commands::Events => {
            let mut stdout = io::stdout().lock();
            engine.stream_events(&mut stdout)
        }
    };
    if let Err(err) = res {
        eprintln!("{}", serde_json::to_string(&serde_json::json!({ "ok": false, "error": err })).unwrap());
        std::process::exit(1);
    }
    std::process::exit(0);
}

fn run_render<E: AiEngine>(
    engine: &mut E,
    scene_path: &str,
    opts: RenderOptions,
) -> Result<(), EngineError> {
    let t0 = Instant::now();
    let raw = if scene_path == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| EngineError::io(format!("failed to read stdin: {e}")))?;
        buf
    } else {
        fs::read_to_string(scene_path)
            .map_err(|e| EngineError::io(format!("failed to read '{scene_path}': {e}")))?
    };

    let scene: E::Scene = serde_json::from_str(&raw)
        .map_err(|e| EngineError::parse(format!("invalid scene JSON: {e}")))?;
    let report = engine.render_scene(scene, &opts)?;
    let elapsed_ms = t0.elapsed().as_millis();

    let summary = serde_json::json!({
        "ok": true,
        "elapsed_ms": elapsed_ms,
        "output": opts.output,
        "inspect": report,
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    Ok(())
}
