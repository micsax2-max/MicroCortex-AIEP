use aiep_queen::QueenEngine;

fn main() {
    aiep_core::cli::run_cli(QueenEngine::from_env());
}
