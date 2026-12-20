use aiep_teach::TeachEngine;

fn main() {
    aiep_core::cli::run_cli(TeachEngine::from_env());
}
