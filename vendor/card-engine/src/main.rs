use std::env;

use card_engine::{
    create_game, find_by_slug, AssetCatalog, CardGame, GameStatus, Rng, ALL_GAMES,
};

fn simulate_game(game: &mut dyn CardGame, max_steps: usize, seed: u64) -> usize {
    let mut rng = Rng::from_seed(seed ^ 0xA5A5_5A5A);
    let mut steps = 0;
    while matches!(game.status(), GameStatus::InProgress) && steps < max_steps {
        let actions = game.legal_actions();
        if actions.is_empty() {
            break;
        }
        let idx = rng.gen_range(actions.len());
        if game.apply_action(actions[idx].clone()).is_err() {
            break;
        }
        steps += 1;
    }
    steps
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("list");

    match cmd {
        "list" => {
            println!("=== Universal Rust Card Engine ({} Games) ===", ALL_GAMES.len());
            let mut last_cat = None;
            for spec in ALL_GAMES {
                if last_cat != Some(spec.category) {
                    println!("\n[{}]", spec.category.label());
                    last_cat = Some(spec.category);
                }
                println!("  {:<12} - {}", spec.slug, spec.name);
            }
            println!("\nUsage:");
            println!("  cargo run -- list");
            println!("  cargo run -- assets");
            println!("  cargo run -- sim <slug|all> [seed]");
        }
        "assets" => {
            let catalog = AssetCatalog::default_local();
            let (found, missing) = catalog.verify_standard_deck_assets();
            println!("Standard 52-card assets found: {}/52", found);
            if !missing.is_empty() {
                println!("Missing files: {:?}", missing);
            }
            println!("Sample card back: {}", catalog.card_back(0));
            println!("Sample chip:      {}", catalog.monaco_chip(0));
            println!("Sample table:     {}", catalog.table_surface(0));
            println!("Card shoe:        {}", catalog.card_shoe());
        }
        "sim" => {
            let target = args.get(2).map(|s| s.as_str()).unwrap_or("all");
            let seed: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(42);
            if target == "all" {
                for spec in ALL_GAMES {
                    let mut game = create_game(spec.id, None, seed);
                    let steps = simulate_game(game.as_mut(), 300, seed);
                    println!(
                        "{:<32} | {:>3} steps | {:?}",
                        spec.name,
                        steps,
                        match game.status() {
                            GameStatus::InProgress => "InProgress (step cap)".to_string(),
                            GameStatus::Finished { reason, .. } => reason,
                        }
                    );
                }
            } else if let Some(spec) = find_by_slug(target) {
                let mut game = create_game(spec.id, None, seed);
                println!("Initial: {}", game.summary());
                let steps = simulate_game(game.as_mut(), 500, seed);
                println!("After {} steps: {}", steps, game.summary());
                println!("Final status: {:?}", game.status());
            } else {
                eprintln!("Unknown game slug '{}'. Run `cargo run -- list`.", target);
            }
        }
        other => {
            eprintln!("Unknown command '{}'. Use `list`, `assets`, or `sim`.", other);
        }
    }
}
