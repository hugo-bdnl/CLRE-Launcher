//! Banc de mesure des pages secondaires sur la vraie bibliothèque de ce PC :
//! `cargo test --release -- --ignored --nocapture perf_pages`
//! Chaque fonction est appelée deux fois : à froid (disque / réseau), puis en cache.

use crate::pages::{history, hltb, steam_extras, store};
use crate::state::AppState;
use crate::steam::{self, stats};
use std::time::Instant;

fn time<T>(label: &str, f: impl Fn() -> T, size: impl Fn(&T) -> String) {
    let mut out = Vec::new();
    for _ in 0..2 {
        let t = Instant::now();
        let r = f();
        out.push((t.elapsed(), size(&r)));
    }
    println!(
        "{label:<28} froid {:>9.1?}  cache {:>9.1?}  · {}",
        out[0].0, out[1].0, out[0].1
    );
}

#[test]
#[ignore = "mesure sur la bibliothèque et le réseau de ce PC"]
fn perf_pages() {
    let st = AppState::new();
    let t = Instant::now();
    let path = st.steam_path().expect("Steam");
    let mut lib = steam::library::load(&path, None).expect("bibliothèque Steam");
    let t_steam = t.elapsed();
    let sums = stats::summaries(
        &path,
        &lib.user.account_id,
        lib.games.iter().filter_map(|g| g.appid),
    );
    for g in lib.games.iter_mut() {
        g.ach = g.appid.and_then(|id| sums.get(&id).copied());
    }
    let t_ach = t.elapsed();
    let others = crate::platforms::load_all(&st.prefs.read()["customGames"]);
    let all = crate::library::dedupe(lib.games.drain(..).chain(others).collect());
    println!("bibliothèque : Steam {t_steam:.1?}, + succès {:.1?}, + autres plateformes {:.1?} ({} jeux)", t_ach - t_steam, t.elapsed() - t_ach, all.len());
    st.set_steam_user(&lib.user.account_id, &lib.user.id64);
    st.set_games(&all);

    let g = all
        .iter()
        .find(|g| g.store == "steam" && g.installed && g.ach.is_some_and(|a| a.done > 0))
        .expect("jeu Steam avec succès")
        .clone();
    let (key, appid) = (g.key.clone(), g.appid.unwrap_or(0));
    println!("jeu de référence : {} ({key})\n", g.name);
    let n = |v: &Vec<serde_json::Value>| format!("{} éléments", v.len());
    let ok = |v: &serde_json::Value| {
        if v.get("error").is_some() {
            format!("erreur {}", v["error"])
        } else {
            "ok".into()
        }
    };
    let res = |v: &Result<serde_json::Value, String>| {
        v.as_ref()
            .map_or_else(|e| format!("erreur {e}"), |_| "ok".into())
    };

    time(
        "sessions",
        || st.sessions.lock().map(|s| s.list().len()).unwrap_or(0),
        |n| format!("{n} sessions"),
    );
    time("journal (tous)", || history::journal(&st, None), n);
    time("journal (un jeu)", || history::journal(&st, Some(&key)), n);
    time("disques", || history::disks(&st), n);
    time("captures (toutes)", || history::screenshots_all(&st), n);
    time(
        "succès (fiche)",
        || steam_extras::achievements(&st, &key),
        ok,
    );
    time("actualités (fiche)", || steam_extras::news(appid, 6), res);
    time("actualités (accueil)", || steam_extras::news_home(&st), n);
    time("mods Workshop", || steam_extras::workshop(&st, &key), n);
    time("vitrine", || steam_extras::showcase(&st), ok);
    time("fiche magasin", || store::details(appid), res);
    time("config du PC", || store::pc_specs(&path), |_| "ok".into());
    time(
        "HowLongToBeat",
        || hltb::get(&st, &key),
        |v| {
            if v.is_null() {
                "non trouvé".into()
            } else {
                ok(v)
            }
        },
    );
}
