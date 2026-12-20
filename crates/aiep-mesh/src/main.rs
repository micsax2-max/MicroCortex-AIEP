use aiep_mesh::MeshEngine;

fn main() {
    aiep_core::cli::run_cli(MeshEngine::from_env());
}
