//! Persistent NDJSON session pipe: 1 JSON command per line on stdin -> 1 JSON response on stdout.

use std::io::{self, BufRead, Write};

use serde_json::json;

use crate::{AiEngine, EngineError, ErrorCode};

/// Run the standard AIEP NDJSON pipe over stdin/stdout.
pub fn run_pipe<E: AiEngine>(engine: &mut E) -> Result<(), EngineError> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    run_pipe_io(engine, stdin.lock(), &mut stdout)
}

/// Testable NDJSON pipe over arbitrary `BufRead` / `Write` streams.
pub fn run_pipe_io<E: AiEngine, R: BufRead, W: Write>(
    engine: &mut E,
    reader: R,
    writer: &mut W,
) -> Result<(), EngineError> {
    for line in reader.lines() {
        let line = line.map_err(|e| EngineError::io(format!("stdin error: {e}")))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<E::Command>(trimmed) {
            Ok(cmd) => match engine.exec_command(cmd) {
                Ok(val) => json!({ "ok": true, "result": val }),
                Err(err) => json!({ "ok": false, "error": err }),
            },
            Err(e) => {
                let err = EngineError::new(ErrorCode::ParseError, format!("invalid command JSON: {e}"));
                json!({ "ok": false, "error": err })
            }
        };
        let encoded = serde_json::to_string(&resp)
            .unwrap_or_else(|_| "{\"ok\":false,\"error\":{\"code\":\"internal\",\"message\":\"serialize failed\"}}".to_string());
        writeln!(writer, "{encoded}").map_err(|e| EngineError::io(format!("stdout error: {e}")))?;
        writer.flush().map_err(|e| EngineError::io(format!("flush error: {e}")))?;
    }
    Ok(())
}
