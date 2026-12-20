use aiep_dictate::DictateEngine;

fn main() {
    aiep_core::cli::run_cli(DictateEngine::from_env());
}
