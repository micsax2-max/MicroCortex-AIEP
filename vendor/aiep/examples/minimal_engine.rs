//! Minimal self-contained AIEP v0.1 example engine.
//!
//! Run with:
//!   cargo run --example minimal_engine -- info
//!   cargo run --example minimal_engine -- schema
//!   printf '{"cmd":"ping"}\n' | cargo run --example minimal_engine -- pipe

use aiep_core::{
    AiEngine, EngineError, EngineInfo, ExportResult, InspectEnvelope, InspectRequest, NodeReport,
    RenderOptions,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct MinimalScene {
    #[serde(default = "default_dim")]
    width: usize,
    #[serde(default = "default_dim")]
    height: usize,
}

fn default_dim() -> usize {
    512
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum MinimalCommand {
    Ping,
    Resize { width: usize, height: usize },
}

struct MinimalEngine {
    width: usize,
    height: usize,
}

impl AiEngine for MinimalEngine {
    type Scene = MinimalScene;
    type Command = MinimalCommand;

    fn info(&self) -> EngineInfo {
        EngineInfo::new(
            "minimal-aiep-example",
            "0.1.0",
            "demo",
            "Minimal self-contained AIEP v0.1 example engine",
        )
        .with_formats(&["json"])
    }

    fn schema(&self) -> &'static str {
        "# Minimal AIEP Example (v0.1)\nScene: { \"width\": 512, \"height\": 512 }\nCommands: { \"cmd\": \"ping\" } | { \"cmd\": \"resize\", \"width\": 800, \"height\": 600 }\n"
    }

    fn render_scene(
        &mut self,
        scene: Self::Scene,
        opts: &RenderOptions,
    ) -> Result<InspectEnvelope, EngineError> {
        self.width = opts.width.unwrap_or(scene.width);
        self.height = opts.height.unwrap_or(scene.height);
        self.inspect(&InspectRequest::default())
    }

    fn exec_command(&mut self, cmd: Self::Command) -> Result<Value, EngineError> {
        match cmd {
            MinimalCommand::Ping => Ok(json!({ "pong": true })),
            MinimalCommand::Resize { width, height } => {
                self.width = width;
                self.height = height;
                Ok(json!({ "width": self.width, "height": self.height }))
            }
        }
    }

    fn inspect(&self, _req: &InspectRequest) -> Result<InspectEnvelope, EngineError> {
        Ok(InspectEnvelope {
            domain: "demo".into(),
            summary: json!({ "width": self.width, "height": self.height }),
            nodes: vec![NodeReport {
                id: "root".into(),
                kind: "canvas".into(),
                visible: true,
                bounds: Some(vec![0.0, 0.0, self.width as f64, self.height as f64]),
                metrics: json!({ "pixels": self.width * self.height }),
            }],
            warnings: Vec::new(),
            preview_path: None,
        })
    }

    fn export(&self, path: &str) -> Result<ExportResult, EngineError> {
        let body = serde_json::to_string_pretty(&json!({
            "width": self.width,
            "height": self.height
        }))
        .unwrap();
        std::fs::write(path, body).map_err(|e| EngineError::io(e.to_string()))?;
        Ok(ExportResult {
            path: path.to_string(),
            meta: json!({ "width": self.width, "height": self.height }),
        })
    }
}

fn main() {
    aiep_core::run_cli(MinimalEngine {
        width: 512,
        height: 512,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_example_passes_conformance() {
        let mut eng = MinimalEngine {
            width: 512,
            height: 512,
        };
        aiep_core::conformance::verify_engine(
            &mut eng,
            r#"{"width":800,"height":600}"#,
            r#"{"cmd":"ping"}"#,
        )
        .expect("minimal example must pass AIEP v0.1 conformance");
    }
}
