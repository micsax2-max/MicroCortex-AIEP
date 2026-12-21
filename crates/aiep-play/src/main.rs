use aiep_play::PlayEngine;

fn main() {
    aiep_core::cli::run_cli(PlayEngine::from_env());
}
