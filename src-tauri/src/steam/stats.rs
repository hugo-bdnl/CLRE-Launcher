//! Succès Steam lus en local (appcache/stats), sans clé API : le schéma du jeu
//! (UserGameStatsSchema_<appid>.bin) et la progression du compte (UserGameStats_<compte>_<appid>.bin).

use super::binkv;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

const PERCENTS_TTL: u64 = 6 * 3600;
const ICON: &str = "https://cdn.akamai.steamstatic.com/steamcommunity/public/images/apps";

#[derive(Clone)]
struct Bit {
    stat_id: String,
    bit: u32,
    id: String,
    name: String,
    description: String,
    hidden: bool,
    icon: String,
    icon_gray: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Achievement {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub achieved: bool,
    pub unlocked: i64,
    pub icon: String,
    pub global: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Achievements {
    pub list: Vec<Achievement>,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Summary {
    pub done: usize,
    pub total: usize,
}

type SchemaCache = Mutex<HashMap<u32, (SystemTime, Vec<Bit>)>>;
fn schemas() -> &'static SchemaCache {
    static CACHE: OnceLock<SchemaCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Texte localisé : français, sinon anglais, sinon la première langue disponible.
fn loc(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => ["french", "english"]
            .iter()
            .find_map(|l| o.get(*l).and_then(Value::as_str).filter(|s| !s.is_empty()))
            .or_else(|| {
                o.values()
                    .find_map(|x| x.as_str().filter(|s| !s.is_empty()))
            })
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn icon(appid: u32, file: &Value) -> String {
    file.as_str()
        .filter(|f| !f.is_empty())
        .map(|f| format!("{ICON}/{appid}/{f}"))
        .unwrap_or_default()
}

fn read_schema(dir: &Path, appid: u32) -> Option<Vec<Bit>> {
    let file = dir.join(format!("UserGameStatsSchema_{appid}.bin"));
    let mtime = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
    if let Some((t, bits)) = schemas().lock().ok()?.get(&appid) {
        if *t == mtime {
            return Some(bits.clone());
        }
    }
    let kv = std::fs::read(&file)
        .ok()
        .and_then(|b| binkv::parse(&b))
        .unwrap_or_default();
    let root = kv
        .get(appid.to_string())
        .or_else(|| kv.as_object().and_then(|o| o.values().next()))
        .cloned()
        .unwrap_or_default();
    let mut bits = Vec::new();
    for (stat_id, s) in root["stats"].as_object().into_iter().flatten() {
        for (bit, b) in s["bits"].as_object().into_iter().flatten() {
            let d = &b["display"];
            let id = b["name"].as_str().unwrap_or_default().to_string();
            let name = loc(&d["name"]);
            bits.push(Bit {
                stat_id: stat_id.clone(),
                bit: bit.parse().unwrap_or(0),
                name: if name.is_empty() { id.clone() } else { name },
                id,
                description: loc(&d["desc"]),
                hidden: d["hidden"]
                    .as_str()
                    .map_or(d["hidden"].as_i64() == Some(1), |h| h == "1"),
                icon: icon(appid, &d["icon"]),
                icon_gray: icon(appid, &d["icon_gray"]),
            });
        }
    }
    if let Ok(mut c) = schemas().lock() {
        c.insert(appid, (mtime, bits.clone()));
    }
    Some(bits)
}

fn as_u32(v: &Value) -> u32 {
    v.as_u64()
        .map(|n| n as u32)
        .or_else(|| v.as_i64().map(|n| n as u32))
        .unwrap_or(0)
}

/// Succès d'un jeu, None si Steam ne les a pas encore enregistrés sur ce PC.
pub fn local(steam_path: &Path, account_id: &str, appid: u32) -> Option<Achievements> {
    let dir = steam_path.join("appcache").join("stats");
    let bits = read_schema(&dir, appid)?;
    let user = std::fs::read(dir.join(format!("UserGameStats_{account_id}_{appid}.bin")))
        .ok()
        .and_then(|b| binkv::parse(&b))
        .unwrap_or_default();
    let cache = &user["cache"];
    let list: Vec<Achievement> = bits
        .into_iter()
        .map(|b| {
            let s = &cache[&b.stat_id];
            let achieved = (as_u32(&s["data"]) >> b.bit.min(31)) & 1 == 1;
            let unlocked = s["AchievementTimes"][b.bit.to_string()]
                .as_i64()
                .unwrap_or(0);
            let icon = if achieved || b.icon_gray.is_empty() {
                b.icon
            } else {
                b.icon_gray
            };
            Achievement {
                id: b.id,
                name: b.name,
                description: b.description,
                hidden: b.hidden,
                achieved,
                unlocked,
                icon,
                global: None,
            }
        })
        .collect();
    let done = list.iter().filter(|a| a.achieved).count();
    Some(Achievements {
        total: list.len(),
        done,
        list,
    })
}

/// Compteurs de succès de toute la bibliothèque (affichés sur les jaquettes et les listes).
pub fn summaries(
    steam_path: &Path,
    account_id: &str,
    appids: impl Iterator<Item = u32>,
) -> HashMap<u32, Summary> {
    appids
        .filter_map(|id| {
            local(steam_path, account_id, id)
                .filter(|a| a.total > 0)
                .map(|a| {
                    (
                        id,
                        Summary {
                            done: a.done,
                            total: a.total,
                        },
                    )
                })
        })
        .collect()
}

/// Pourcentage de joueurs ayant débloqué chaque succès (API publique de Steam, sans clé).
pub fn global_percents(appid: u32) -> HashMap<String, f64> {
    let url = format!("https://api.steampowered.com/ISteamUserStats/GetGlobalAchievementPercentagesForApp/v2/?gameid={appid}");
    // Gardés 6 h en mémoire : rouvrir l'onglet Succès ne repasse pas par le réseau
    let Ok(v) = crate::pages::cached(&format!("pct:{appid}"), PERCENTS_TTL, || {
        crate::pages::get_json_status(&url)
    }) else {
        return HashMap::new();
    };
    v["achievementpercentages"]["achievements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let pct = a["percent"]
                .as_f64()
                .or_else(|| a["percent"].as_str().and_then(|s| s.parse().ok()))?;
            Some((a["name"].as_str()?.to_string(), pct))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "lit les succès Steam de ce PC"]
    fn succes_de_ce_pc() {
        let steam = crate::steam::find_steam_path().expect("Steam");
        let lib = crate::steam::library::load(&steam, None).expect("bibliothèque");
        for pass in ["à froid", "en cache"] {
            let t = std::time::Instant::now();
            let s = summaries(
                &steam,
                &lib.user.account_id,
                lib.games.iter().filter_map(|g| g.appid),
            );
            println!("{pass} : {} jeux avec succès en {:?}", s.len(), t.elapsed());
        }
        let s = summaries(
            &steam,
            &lib.user.account_id,
            lib.games.iter().filter_map(|g| g.appid),
        );
        for (id, x) in s.iter().take(5) {
            println!("{id}: {}/{}", x.done, x.total);
        }
    }
}
