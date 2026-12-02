//! Toutes les plateformes autres que Steam. Chaque lecteur est indépendant : une plateforme
//! absente ou illisible donne simplement une liste vide, sans empêcher les autres.

pub mod art;
pub mod epic;
pub mod launchers;
pub mod local;
pub mod registry;
pub mod xbox;

use crate::game::Game;
use serde_json::Value;

pub fn load_all(custom_games: &Value) -> Vec<Game> {
    let entries = registry::uninstall_entries();
    let mut out = Vec::new();
    out.extend(epic::load());
    out.extend(launchers::gog());
    out.extend(launchers::ubisoft());
    out.extend(launchers::ea());
    out.extend(launchers::battlenet(&entries));
    out.extend(launchers::amazon(&entries));
    out.extend(launchers::riot());
    out.extend(xbox::load());
    out.extend(local::itch());
    out.extend(local::custom(custom_games));
    out
}

#[cfg(test)]
mod tests {
    /// Lit toutes les plateformes de ce PC : `cargo test --release toutes_les_plateformes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn toutes_les_plateformes_de_ce_pc() {
        let t = std::time::Instant::now();
        let games = super::load_all(&serde_json::Value::Null);
        println!("{} jeux hors Steam en {:?}", games.len(), t.elapsed());
        for g in &games {
            println!(
                "  {:<9} {:<40} installé={} exe={:?} dossier={:?}",
                g.store, g.name, g.installed, g.process_names, g.install_dir
            );
        }
    }
}
