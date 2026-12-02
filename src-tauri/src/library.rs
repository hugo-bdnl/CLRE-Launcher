//! Bibliothèque complète : Steam + toutes les autres plateformes, avec temps de jeu mesuré,
//! visuels, doublons masqués et jaquettes choisies à la main.

use crate::game::{norm_name, Game};
use crate::platforms::{self, art};
use crate::state::AppState;
use crate::steam;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};

const PLATFORMS: [&str; 11] = [
    "steam",
    "epic",
    "gog",
    "ubisoft",
    "ea",
    "xbox",
    "battlenet",
    "riot",
    "amazon",
    "itch",
    "custom",
];

pub fn build(app: &AppHandle) -> Result<Value, String> {
    let st = app.state::<AppState>();
    let p = st.prefs.read();
    let steam_lib = st
        .steam_path()
        .ok_or_else(|| "Steam introuvable sur ce PC.".to_string())
        .and_then(|path| steam::library::load(&path, p["steamId"].as_str()));
    let (mut out, steam_games, steam_error) = match steam_lib {
        Ok(mut lib) => {
            st.set_steam_user(&lib.user.account_id, &lib.user.id64);
            let sums = steam::stats::summaries(
                &lib.steam_path,
                &lib.user.account_id,
                lib.games.iter().filter_map(|g| g.appid),
            );
            for g in lib.games.iter_mut() {
                g.ach = g.appid.and_then(|id| sums.get(&id).copied());
            }
            let games = std::mem::take(&mut lib.games);
            (
                serde_json::to_value(&lib).map_err(|e| e.to_string())?,
                games,
                Value::Null,
            )
        }
        Err(e) => (
            json!({ "steamPath": null, "user": { "name": "?", "id64": null }, "users": [], "collections": [] }),
            Vec::new(),
            json!(e),
        ),
    };

    let mut others = platforms::load_all(&p["customGames"]);
    add_epic_legendary(app, &mut others);
    add_gog_owned(app, &mut others);
    let cache = art::read_cache(&st.data_dir);
    art::apply(&mut others, &cache);
    add_measured_playtime(&st, &mut others);

    let mut all = dedupe(steam_games.into_iter().chain(others).collect());
    if all.is_empty() && !steam_error.is_null() {
        return Err(steam_error
            .as_str()
            .unwrap_or("Bibliothèque introuvable")
            .to_string());
    }
    if let Some(covers) = p["coverOverrides"].as_object() {
        for g in all.iter_mut() {
            if let Some(c) = covers.get(&g.key).and_then(Value::as_str) {
                g.art.cover = steam::art::from_legacy(c);
                g.cover_custom = true;
            }
        }
    }
    all.sort_by_cached_key(|g| norm_name(&g.name));
    st.set_games(&all);
    spawn_art_lookup(app, art::missing(&all, &cache));

    let platforms: Vec<Value> = PLATFORMS
        .iter()
        .map(|s| json!({ "id": s, "count": all.iter().filter(|g| g.store == *s).count() }))
        .collect();
    let extra = json!({
        "games": all,
        "platforms": platforms,
        "running": st.running(),
        "runningAppId": steam::running_app_id(),
        "syncedAt": crate::sessions::now() * 1000,
        "steamError": steam_error,
        "apiError": Value::Null,
        "hasApiKey": p["apiKey"].as_str().is_some_and(|k| !k.is_empty()),
        "canAutostart": false,
    });
    if let (Some(o), Some(e)) = (out.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    Ok(out)
}

/// Jeux Epic du compte connecté dans le launcher (Legendary) : possédés, et installés sans le
/// Epic Games Launcher.
fn add_epic_legendary(app: &AppHandle, games: &mut Vec<Game>) {
    let epic = &app.state::<AppState>().epic;
    let find = |games: &Vec<Game>, name: &str| {
        games
            .iter()
            .position(|g| g.store == "epic" && g.app_name.as_deref() == Some(name))
    };
    for o in epic.owned_games(app) {
        match find(games, &o.app_name) {
            Some(i) => games[i].third_party = o.third_party,
            None => {
                let item = json!({ "id": o.catalog_item_id, "namespace": o.namespace, "title": o.title, "developer": o.developer, "keyImages": o.key_images });
                let mut g = platforms::epic::make_game(&item, None, &o.app_name);
                g.third_party = o.third_party;
                games.push(g);
            }
        }
    }
    for (name, inst) in epic.installed_map() {
        let i = find(games, &name).unwrap_or_else(|| {
            games.push(platforms::epic::make_game(
                &json!({ "title": inst["title"] }),
                None,
                &name,
            ));
            games.len() - 1
        });
        let g = &mut games[i];
        let dir = inst["install_path"].as_str().map(PathBuf::from);
        g.installed = true;
        g.via_legendary = true;
        g.needs_update = epic.needs_update(&name);
        g.library = dir.as_ref().and_then(|d| d.parent()).map(PathBuf::from);
        g.install_dir = dir;
        g.size_on_disk = inst["install_size"].as_i64().unwrap_or(g.size_on_disk);
        if let Some(exe) = inst["executable"]
            .as_str()
            .and_then(|e| Path::new(e).file_name())
            .map(|n| n.to_string_lossy().to_lowercase())
        {
            if !g.process_names.contains(&exe) {
                g.process_names.push(exe);
            }
        }
    }
    epic.check_updates(app);
}

/// Jeux GOG possédés mais pas installés (compte GOG connecté dans le launcher).
fn add_gog_owned(app: &AppHandle, games: &mut Vec<Game>) {
    let owned = app.state::<AppState>().gog.owned_games(app);
    for o in owned {
        if !games
            .iter()
            .any(|g| g.store == "gog" && g.platform_id.as_deref() == Some(o.id.as_str()))
        {
            games.push(Game::new("gog", o.id, o.title));
        }
    }
}

/// Temps de jeu hors Steam : sessions mesurées par le launcher, plus l'ancien relevé Epic.
fn add_measured_playtime(st: &AppState, games: &mut [Game]) {
    let totals = st.sessions.lock().map(|s| s.totals()).unwrap_or_default();
    let epic_stats: Value = std::fs::read(st.data_dir.join("epic-stats.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    for g in games.iter_mut() {
        if let Some(app_name) = g.app_name.as_deref().filter(|_| g.store == "epic") {
            let s = &epic_stats[app_name];
            g.playtime += s["seconds"].as_i64().unwrap_or(0) / 60;
            g.last_played = g.last_played.max(s["lastPlayed"].as_i64().unwrap_or(0));
        }
        if let Some(t) = totals.get(&g.key) {
            g.playtime += (t.seconds + 30) / 60;
            g.last_played = g.last_played.max(t.last);
        }
    }
}

fn norm_dir(d: &Path) -> String {
    d.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

/// Un jeu Ubisoft, EA ou Battle.net acheté sur Steam (ou Epic) s'enregistre aussi chez son éditeur :
/// on garde l'entrée Steam / Epic, qui sait lancer et mettre à jour le jeu, et on masque la copie.
pub fn dedupe(all: Vec<Game>) -> Vec<Game> {
    let primary = |g: &Game| g.store == "steam" || g.store == "epic";
    let mut by_dir: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, g) in all.iter().enumerate().filter(|(_, g)| primary(g)) {
        if let Some(d) = &g.install_dir {
            by_dir.insert(norm_dir(d), i);
        }
        by_name.insert(norm_name(&g.name), i);
    }
    let mut also: HashMap<usize, Vec<&'static str>> = HashMap::new();
    let mut hidden = vec![false; all.len()];
    for (i, g) in all.iter().enumerate() {
        if primary(g) || matches!(g.store, "custom" | "gog") {
            continue;
        }
        let dir = g.install_dir.as_deref().map(norm_dir).unwrap_or_default();
        let in_steam = dir.contains("\\steamapps\\common\\");
        let twin = (!dir.is_empty())
            .then(|| by_dir.get(&dir))
            .flatten()
            .or_else(|| {
                (in_steam || g.store == "ea")
                    .then(|| by_name.get(&norm_name(&g.name)))
                    .flatten()
            });
        // Installé dans un dossier Steam : forcément la version Steam, même si son nom diffère
        if twin.is_some() || in_steam {
            hidden[i] = true;
            if let Some(t) = twin {
                also.entry(*t).or_default().push(g.store);
            }
        }
    }
    all.into_iter()
        .enumerate()
        .filter(|(i, _)| !hidden[*i])
        .map(|(i, mut g)| {
            if let Some(stores) = also.remove(&i) {
                g.also_on.extend(stores);
                g.also_on.sort_unstable();
                g.also_on.dedup();
            }
            g
        })
        .collect()
}

/// Cherche en arrière-plan les visuels manquants, puis demande à la page de se rafraîchir.
fn spawn_art_lookup(app: &AppHandle, todo: Vec<(String, &'static str, Option<String>, String)>) {
    if todo.is_empty() {
        return;
    }
    let st = app.state::<AppState>();
    let Ok(mut busy) = st.art_busy.lock() else {
        return;
    };
    if *busy {
        return;
    }
    *busy = true;
    let (app, dir): (AppHandle, PathBuf) = (app.clone(), st.data_dir.clone());
    std::thread::spawn(move || {
        let found = art::resolve(&dir, &todo);
        if let Ok(mut b) = app.state::<AppState>().art_busy.lock() {
            *b = false;
        }
        if found > 0 {
            let _ = app.emit("library-changed", ());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(store: &'static str, name: &str, dir: &str) -> Game {
        let mut g = Game::new(store, name, name);
        g.install_dir = (!dir.is_empty()).then(|| PathBuf::from(dir));
        g
    }

    #[test]
    fn masque_les_copies_editeur_des_jeux_steam() {
        let all = vec![
            game(
                "steam",
                "Far Cry 5",
                r"D:\SteamLibrary\steamapps\common\Far Cry 5",
            ),
            game(
                "ubisoft",
                "Far Cry 5",
                r"D:\SteamLibrary\steamapps\common\Far Cry 5\",
            ),
            game("ea", "It Takes Two", ""),
            game(
                "steam",
                "It Takes Two",
                r"C:\Steam\steamapps\common\ItTakesTwo",
            ),
            game("gog", "Far Cry 5", r"C:\GOG\Far Cry 5"),
        ];
        let kept = dedupe(all);
        assert_eq!(kept.len(), 3);
        let fc = kept
            .iter()
            .find(|g| g.store == "steam" && g.name == "Far Cry 5")
            .unwrap();
        assert_eq!(fc.also_on, vec!["ubisoft"]);
        assert!(kept.iter().any(|g| g.store == "gog"));
    }
}
