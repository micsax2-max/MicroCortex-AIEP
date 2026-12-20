use aiep_voice::VoiceEngine;

fn main() {
    aiep_core::cli::run_cli(VoiceEngine::from_env());
}
