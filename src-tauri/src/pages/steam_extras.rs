//! Fiche Steam : actualités, succès (locaux, sinon Web API avec clé), mods Workshop installés,
//! vitrine des succès rares.

use super::{
    cached, get_json, get_json_status, history, read_json, steam_account, steam_app_id, text,
    write_json,
};
use crate::state::AppState;
use crate::steam::{library, stats, vdf};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

const API: &str = "https://api.steampowered.com";
const NEWS_TTL: u64 = 1800;
const HOME_NEWS_DAYS: i64 = 45;
const RARITY_DAYS: i64 = 7;
const PARALLEL: usize = 6;

// ---------- Actualités ----------

pub fn news(appid: u32, count: u32) -> Result<Value, String> {
    cached(&format!("news:{appid}:{count}"), NEWS_TTL, || {
        let url = format!("{API}/ISteamNews/GetNewsForApp/v2/?appid={appid}&count={count}&maxlength=600&format=json");
        let j = get_json_status(&url).map_err(|e| format!("Actus indisponibles ({e})"))?;
        let list: Vec<Value> = j["appnews"]["newsitems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|n| !text::is_foreign(n["title"].as_str().unwrap_or("")) && !text::is_foreign(n["contents"].as_str().unwrap_or("")))
            .map(|n| {
                let body: String = text::clean_news(n["contents"].as_str().unwrap_or("")).chars().take(320).collect();
                json!({ "title": n["title"], "url": n["url"], "date": n["date"], "feed": n["feedlabel"], "text": body, "official": n["feed_type"].as_i64() == Some(1) })
            })
            .collect();
        Ok(json!(list))
    })
}

/// Accueil : la dernière annonce officielle des 10 jeux Steam installés joués le plus récemment.
pub fn news_home(st: &AppState) -> Vec<Value> {
    let mut recent: Vec<_> = st
        .games()
        .into_iter()
        .filter(|g| g.store == "steam" && g.installed && g.appid.is_some())
        .collect();
    recent.sort_by_key(|g| std::cmp::Reverse(g.last_played));
    recent.truncate(10);
    let cutoff = crate::sessions::now() - HOME_NEWS_DAYS * 86400;
    let found: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = recent
            .iter()
            .map(|g| {
                s.spawn(move || {
                    let list = news(g.appid.unwrap_or(0), 3).ok()?;
                    let n = list
                        .as_array()?
                        .iter()
                        .find(|n| {
                            n["date"].as_i64().unwrap_or(0) > cutoff && n["official"] == true
                        })?
                        .clone();
                    let mut n = n;
                    n["key"] = json!(g.key);
                    n["game"] = json!(g.name);
                    Some(n)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    });
    let mut found = found;
    found.sort_by(|a, b| b["date"].as_i64().cmp(&a["date"].as_i64()));
    found.truncate(6);
    found
}

// ---------- Succès ----------

pub fn achievements(st: &AppState, key: &str) -> Value {
    let Some(g) = st.game(key).filter(|g| g.store == "steam") else {
        return json!({ "error": "nosteam" });
    };
    let Some(appid) = g.appid else {
        return json!({ "error": "nosteam" });
    };
    if let Some((steam, account)) = steam_account(st) {
        if let Some(mut a) = stats::local(&steam, &account, appid).filter(|a| a.total > 0) {
            let pct = stats::global_percents(appid);
            for x in a.list.iter_mut() {
                x.global = pct.get(&x.id).copied();
            }
            return json!(a);
        }
    }
    let key = st.prefs.read()["apiKey"].as_str().unwrap_or("").to_string();
    if key.is_empty() {
        return json!({ "error": "nolocal" });
    }
    let id64 = st.steam_id64().unwrap_or_default();
    web_achievements(&key, &id64, appid).unwrap_or_else(|e| json!({ "error": e }))
}

/// Succès par la Web API de Steam (clé personnelle) : pour les jeux jamais lancés sur ce PC.
fn web_achievements(api_key: &str, id64: &str, appid: u32) -> Result<Value, String> {
    cached(&format!("ach:{appid}"), 300, || {
        let k = utf8_percent_encode(api_key, NON_ALPHANUMERIC).to_string();
        let player = get_json_status(&format!("{API}/ISteamUserStats/GetPlayerAchievements/v1/?key={k}&steamid={id64}&appid={appid}&l=french")).map_err(|e| format!("Succès indisponibles ({e})"))?;
        let player = &player["playerstats"];
        if player["success"] == false {
            return Err(player["error"]
                .as_str()
                .unwrap_or("Succès indisponibles")
                .to_string());
        }
        let schema = get_json(&format!(
            "{API}/ISteamUserStats/GetSchemaForGame/v2/?key={k}&appid={appid}&l=french"
        ))
        .unwrap_or_default();
        let sch: HashMap<&str, &Value> = schema["game"]["availableGameStats"]["achievements"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| Some((a["name"].as_str()?, a)))
            .collect();
        let pct = stats::global_percents(appid);
        let list: Vec<Value> = player["achievements"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| {
                let id = a["apiname"].as_str().unwrap_or_default();
                let s = sch.get(id).copied().unwrap_or(&Value::Null);
                let achieved = a["achieved"].as_i64() == Some(1);
                let name = a["name"].as_str().or_else(|| s["displayName"].as_str()).unwrap_or(id);
                let desc = a["description"].as_str().or_else(|| s["description"].as_str()).unwrap_or("");
                let icon = if achieved { &s["icon"] } else { &s["icongray"] };
                json!({ "id": id, "name": name, "description": desc, "achieved": achieved, "unlocked": a["unlocktime"].as_i64().unwrap_or(0), "hidden": s["hidden"].as_i64() == Some(1), "icon": icon, "global": pct.get(id) })
            })
            .collect();
        let done = list.iter().filter(|a| a["achieved"] == true).count();
        Ok(json!({ "total": list.len(), "done": done, "list": list }))
    })
}

// ---------- Vitrine ----------

/// Pourcentages mondiaux gardés 7 jours dans rarity.json (un appel public par jeu).
fn percents(st: &AppState, appids: &[u32]) -> HashMap<u32, HashMap<String, f64>> {
    let now = crate::sessions::now();
    let mut db = read_json(st, "rarity.json");
    let todo: Vec<u32> = appids
        .iter()
        .copied()
        .filter(|id| db[id.to_string()]["t"].as_i64().unwrap_or(0) < now - RARITY_DAYS * 86400)
        .collect();
    if !todo.is_empty() {
        let next = Mutex::new(todo.iter());
        let got: Mutex<Vec<(u32, HashMap<String, f64>)>> = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..PARALLEL {
                s.spawn(|| {
                    while let Some(id) = next.lock().ok().and_then(|mut it| it.next().copied()) {
                        let p = stats::global_percents(id);
                        if let Ok(mut g) = got.lock() {
                            g.push((id, p));
                        }
                    }
                });
            }
        });
        for (id, p) in got.into_inner().unwrap_or_default() {
            db[id.to_string()] = json!({ "t": now, "p": p });
        }
        write_json(st, "rarity.json", &db);
    }
    appids
        .iter()
        .map(|id| {
            let p = db[id.to_string()]["p"]
                .as_object()
                .map(|o| {
                    o.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
                        .collect()
                })
                .unwrap_or_default();
            (*id, p)
        })
        .collect()
}

pub fn showcase(st: &AppState) -> Value {
    let Some((steam, account)) = steam_account(st) else {
        return json!({ "error": "Steam introuvable sur ce PC" });
    };
    let games = st.games();
    let mut un = history::unlocked(&steam, &account, &games);
    let ids: Vec<u32> = un
        .iter()
        .filter_map(|a| a["appid"].as_u64().map(|x| x as u32))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let pct = percents(st, &ids);
    for a in un.iter_mut() {
        let appid = a["appid"].as_u64().unwrap_or(0) as u32;
        a["global"] = json!(pct
            .get(&appid)
            .and_then(|p| p.get(a["id"].as_str().unwrap_or(""))));
    }
    let mut rated: Vec<&Value> = un.iter().filter(|a| a["global"].is_number()).collect();
    rated.sort_by(|a, b| {
        a["global"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b["global"].as_f64().unwrap_or(0.0))
    });
    let perfect: Vec<&str> = games
        .iter()
        .filter(|g| g.ach.is_some_and(|a| a.total > 0 && a.done == a.total))
        .map(|g| g.key.as_str())
        .collect();
    json!({
        "total": un.len(),
        "games": un.iter().filter_map(|a| a["key"].as_str()).collect::<HashSet<_>>().len(),
        "perfect": perfect,
        "under5": rated.iter().filter(|a| a["global"].as_f64().unwrap_or(100.0) < 5.0).count(),
        "rarest": rated.into_iter().take(30).collect::<Vec<_>>(),
    })
}

// ---------- Mods Workshop ----------

fn mod_names() -> &'static Mutex<HashMap<String, (String, String)>> {
    static N: OnceLock<Mutex<HashMap<String, (String, String)>>> = OnceLock::new();
    N.get_or_init(Default::default)
}

/// Noms et images des mods, par lots de 100 (API publique GetPublishedFileDetails).
fn fetch_mod_names(ids: &[String]) {
    for batch in ids.chunks(100) {
        let count = batch.len().to_string();
        let keys: Vec<String> = (0..batch.len())
            .map(|i| format!("publishedfileids[{i}]"))
            .collect();
        let mut form: Vec<(&str, &str)> = vec![("itemcount", count.as_str())];
        form.extend(
            keys.iter()
                .map(String::as_str)
                .zip(batch.iter().map(String::as_str)),
        );
        let Ok(mut r) = crate::install::agent(20)
            .post(format!(
                "{API}/ISteamRemoteStorage/GetPublishedFileDetails/v1/"
            ))
            .send_form(form)
        else {
            continue;
        };
        let Ok(j) = r
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_json::<Value>()
        else {
            continue;
        };
        let Ok(mut names) = mod_names().lock() else {
            return;
        };
        for d in j["response"]["publishedfiledetails"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(id) = d["publishedfileid"].as_str() {
                let title = d["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map_or_else(|| format!("Mod {id}"), String::from);
                names.insert(
                    id.to_string(),
                    (title, d["preview_url"].as_str().unwrap_or("").to_string()),
                );
            }
        }
    }
}

pub fn workshop(st: &AppState, key: &str) -> Vec<Value> {
    let Some(g) = st.game(key).filter(|g| g.store == "steam") else {
        return Vec::new();
    };
    let (Some(steam), Some(appid)) = (st.steam_path(), g.appid) else {
        return Vec::new();
    };
    let mut items: Vec<(String, i64, i64)> = Vec::new();
    for folder in library::library_folders(&steam) {
        let Some(acf) = vdf::read(
            &folder
                .join("steamapps")
                .join("workshop")
                .join(format!("appworkshop_{appid}.acf")),
        ) else {
            continue;
        };
        for (id, it) in acf
            .get(&["AppWorkshop", "WorkshopItemsInstalled"])
            .map(vdf::Vdf::entries)
            .unwrap_or_default()
        {
            items.push((id.clone(), it.num(&["size"]), it.num(&["timeupdated"])));
        }
    }
    let missing: Vec<String> = {
        let names = mod_names().lock().map(|n| n.clone()).unwrap_or_default();
        items
            .iter()
            .map(|i| i.0.clone())
            .filter(|id| !names.contains_key(id))
            .collect()
    };
    if !missing.is_empty() {
        fetch_mod_names(&missing);
    }
    let names = mod_names().lock().map(|n| n.clone()).unwrap_or_default();
    items.sort_by_key(|i| std::cmp::Reverse(i.1));
    items
        .into_iter()
        .map(|(id, size, updated)| {
            let (title, preview) = names.get(&id).cloned().unwrap_or_else(|| (format!("Mod {id}"), String::new()));
            json!({ "id": id, "size": size, "updated": updated, "title": title, "preview": preview })
        })
        .collect()
}

/// Identifiant Steam à utiliser pour les actualités d'un jeu (ou l'erreur attendue par la page).
pub fn news_for(st: &AppState, key: &str) -> Value {
    match st.game(key).as_ref().and_then(steam_app_id) {
        None => json!({ "error": "nosteam" }),
        Some(id) => news(id, 6)
            .map(|list| json!({ "list": list }))
            .unwrap_or_else(|e| json!({ "error": e })),
    }
}
