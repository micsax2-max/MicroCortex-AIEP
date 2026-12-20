use aiep_hive::HiveEngine;

fn main() {
    aiep_core::cli::run_cli(HiveEngine::from_env());
}
