use aiep_scout::ScoutEngine;

fn main() {
    aiep_core::cli::run_cli(ScoutEngine::from_env());
}
