use aiep_screen::ScreenEngine;

fn main() {
    aiep_core::cli::run_cli(ScreenEngine::from_env());
}
