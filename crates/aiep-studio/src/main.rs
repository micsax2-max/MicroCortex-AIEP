use aiep_studio::StudioEngine;

fn main() {
    aiep_core::cli::run_cli(StudioEngine::from_env());
}
