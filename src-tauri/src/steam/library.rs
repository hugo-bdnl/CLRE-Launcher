//! Assemblage de la bibliothèque Steam : jeux installés (appmanifest), temps de jeu (localconfig),
//! collections et favoris (cloudstorage), métadonnées (appinfo.vdf) et visuels.

use super::appinfo::{self, Kv};
use super::art;
use super::vdf::{self, Vdf};
use crate::game::Game;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

const STEAM64_BASE: u64 = 76_561_197_960_265_728;
/// Steamworks, SteamVR, runtimes Linux… : pas des jeux
const EXCLUDED_IDS: [u32; 8] = [
    228980, 250820, 1070560, 1391110, 1628350, 1826330, 1493710, 2180100,
];

/// Tags du magasin → ambiances du launcher
const MOOD_TAGS: [(&str, &[i64]); 4] = [
    (
        "chill",
        &[
            597, 1654, 1664, 599, 87918, 3810, 1702, 4136, 5350, 1643, 97376,
        ],
    ),
    (
        "intense",
        &[
            19, 1663, 1774, 4026, 1716, 3959, 29482, 1667, 1773, 4747, 1625,
        ],
    ),
    ("histoire", &[1742, 122, 21, 4166, 5984, 5608, 3799]),
    ("amis", &[3859, 1685, 3843, 1775, 3841, 7368, 128, 4508]),
];
/// Catégories Steam coop / multijoueur en ligne
const FRIEND_CATEGORIES: [i64; 10] = [9, 24, 27, 36, 37, 38, 39, 47, 48, 49];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub name: String,
    pub id64: String,
    pub account_id: String,
    #[serde(skip)]
    pub most_recent: bool,
    #[serde(skip)]
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub apps: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamLibrary {
    pub steam_path: PathBuf,
    pub user: User,
    pub users: Vec<User>,
    pub games: Vec<Game>,
    pub collections: Vec<Collection>,
}

pub fn load(steam_path: &Path, forced_id: Option<&str>) -> Result<SteamLibrary, String> {
    let users = find_users(steam_path);
    let user = forced_id
        .and_then(|id| users.iter().find(|u| u.id64 == id))
        .or_else(|| users.first())
        .cloned()
        .ok_or("Aucun compte Steam connecté trouvé.")?;

    let mut games: BTreeMap<u32, Game> = BTreeMap::new();
    read_manifests(steam_path, &mut games);
    read_playtime(steam_path, &user.account_id, &mut games);
    let (favorites, hidden, collections) = read_collections(steam_path, &user.account_id);
    for id in collections
        .iter()
        .flat_map(|c| c.1.iter())
        .chain(favorites.iter())
    {
        ensure(&mut games, *id);
    }

    let wanted: HashSet<u32> = games.keys().copied().collect();
    let info = appinfo::read_common(&steam_path.join("appcache").join("appinfo.vdf"), &wanted);
    let mut list: Vec<Game> = games
        .into_values()
        .filter_map(|mut g| {
            let common = g.appid.and_then(|id| info.get(&id));
            let kind = common
                .and_then(|c| c.str(&["type"]))
                .unwrap_or_default()
                .to_lowercase();
            let appid = g.appid.unwrap_or(0);
            if EXCLUDED_IDS.contains(&appid)
                || !matches!(kind.as_str(), "" | "game" | "demo" | "mod")
            {
                return None;
            }
            if common.is_none() && !g.installed {
                return None;
            }
            if g.name.is_empty() {
                g.name = common.and_then(|c| c.str(&["name"])).unwrap_or_default();
            }
            if g.name.is_empty() {
                return None;
            }
            if let Some(c) = common {
                fill_metadata(&mut g, c, &kind);
            }
            g.favorite = favorites.contains(&appid);
            g.hidden = hidden.contains(&appid);
            g.art = art::art_for(steam_path, appid);
            g.key = appid.to_string();
            g.store = "steam";
            Some(g)
        })
        .collect();
    list.sort_by_cached_key(|g| g.name.to_lowercase());

    let known: HashSet<u32> = list.iter().filter_map(|g| g.appid).collect();
    let collections = collections
        .into_iter()
        .map(|(c, apps)| Collection {
            apps: apps
                .iter()
                .filter(|a| known.contains(a))
                .map(u32::to_string)
                .collect(),
            ..c
        })
        .filter(|c| !c.apps.is_empty())
        .collect();
    Ok(SteamLibrary {
        steam_path: steam_path.to_path_buf(),
        user,
        users,
        games: list,
        collections,
    })
}

fn ensure(games: &mut BTreeMap<u32, Game>, appid: u32) -> &mut Game {
    games.entry(appid).or_insert_with(|| Game {
        appid: Some(appid),
        ..Game::default()
    })
}

fn find_users(steam_path: &Path) -> Vec<User> {
    let Some(lu) = vdf::read(&steam_path.join("config").join("loginusers.vdf")) else {
        return Vec::new();
    };
    let mut users: Vec<User> = lu
        .get(&["users"])
        .map(Vdf::entries)
        .unwrap_or_default()
        .iter()
        .filter_map(|(id64, u)| {
            let account = id64.parse::<u64>().ok()?.checked_sub(STEAM64_BASE)?;
            Some(User {
                name: u
                    .str(&["PersonaName"])
                    .or_else(|| u.str(&["AccountName"]))
                    .unwrap_or("?")
                    .to_string(),
                id64: id64.clone(),
                account_id: account.to_string(),
                most_recent: u.str(&["MostRecent"]) == Some("1"),
                timestamp: u.num(&["Timestamp"]),
            })
        })
        .collect();
    users.sort_by(|a, b| {
        b.most_recent
            .cmp(&a.most_recent)
            .then(b.timestamp.cmp(&a.timestamp))
    });
    users
}

pub fn library_folders(steam_path: &Path) -> Vec<PathBuf> {
    let lf = vdf::read(&steam_path.join("steamapps").join("libraryfolders.vdf"));
    let mut folders: Vec<PathBuf> = lf
        .as_ref()
        .and_then(|v| v.get(&["libraryfolders"]))
        .map(Vdf::entries)
        .unwrap_or_default()
        .iter()
        .filter_map(|(_, f)| f.str(&["path"]).map(PathBuf::from))
        .collect();
    if folders.is_empty() {
        folders.push(steam_path.to_path_buf());
    }
    folders.dedup();
    folders
}

fn read_manifests(steam_path: &Path, games: &mut BTreeMap<u32, Game>) {
    for folder in library_folders(steam_path) {
        let dir = folder.join("steamapps");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Some(st) = vdf::read(&e.path()).and_then(|v| v.get(&["AppState"]).cloned()) else {
                continue;
            };
            let Ok(appid) = u32::try_from(st.num(&["appid"])) else {
                continue;
            };
            let g = ensure(games, appid);
            if let Some(n) = st.str(&["name"]) {
                g.name = n.to_string();
            }
            let flags = st.num(&["StateFlags"]);
            g.installed = true;
            g.needs_update = flags & 2 != 0 || flags & 1024 != 0;
            g.size_on_disk = st.num(&["SizeOnDisk"]);
            g.install_dir = Some(
                dir.join("common")
                    .join(st.str(&["installdir"]).unwrap_or_default()),
            );
            g.library = Some(folder.clone());
            g.last_played = g.last_played.max(st.num(&["LastPlayed"]));
        }
    }
}

fn read_playtime(steam_path: &Path, account_id: &str, games: &mut BTreeMap<u32, Game>) {
    let file = steam_path
        .join("userdata")
        .join(account_id)
        .join("config")
        .join("localconfig.vdf");
    let Some(lc) = vdf::read(&file) else { return };
    let Some(apps) = lc.get(&["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"]) else {
        return;
    };
    for (id, a) in apps.entries() {
        let Ok(appid) = id.parse::<u32>() else {
            continue;
        };
        let (last, time) = (a.num(&["LastPlayed"]), a.num(&["Playtime"]));
        if last == 0 && time == 0 && !games.contains_key(&appid) {
            continue;
        }
        let g = ensure(games, appid);
        g.last_played = g.last_played.max(last);
        g.playtime = g.playtime.max(time);
        g.playtime2wks = a.num(&["Playtime2wks"]);
    }
}

type Collections = (HashSet<u32>, HashSet<u32>, Vec<(Collection, Vec<u32>)>);

fn read_collections(steam_path: &Path, account_id: &str) -> Collections {
    let file = steam_path
        .join("userdata")
        .join(account_id)
        .join("config")
        .join("cloudstorage")
        .join("cloud-storage-namespace-1.json");
    let (mut fav, mut hidden, mut list) = (HashSet::new(), HashSet::new(), Vec::new());
    let data: Vec<(String, serde_json::Value)> = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    for (key, entry) in data {
        if !key.starts_with("user-collections.") || entry["is_deleted"].as_bool() == Some(true) {
            continue;
        }
        let Some(v) = entry["value"]
            .as_str()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        else {
            continue;
        };
        let added: Vec<u32> = v["added"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_u64())
                    .filter_map(|x| u32::try_from(x).ok())
                    .collect()
            })
            .unwrap_or_default();
        match v["id"].as_str() {
            Some("favorite") => fav.extend(added),
            Some("hidden") => hidden.extend(added),
            Some(id) if v.get("filterSpec").is_none_or(|f| f.is_null()) => {
                let name = v["name"].as_str().unwrap_or(id).to_string();
                list.push((
                    Collection {
                        id: id.to_string(),
                        name,
                        apps: Vec::new(),
                    },
                    added,
                ));
            }
            _ => {}
        }
    }
    (fav, hidden, list)
}

fn fill_metadata(g: &mut Game, c: &Kv, kind: &str) {
    let assoc = c
        .get(&["associations"])
        .map(Kv::entries)
        .unwrap_or_default();
    let role = |r: &str| {
        assoc
            .iter()
            .find(|(_, a)| a.str(&["type"]).as_deref() == Some(r))
            .and_then(|(_, a)| a.str(&["name"]))
            .unwrap_or_default()
    };
    g.developer = role("developer");
    g.publisher = role("publisher");
    g.release_date = Some(c.num(&["steam_release_date"]))
        .filter(|d| *d > 0)
        .unwrap_or_else(|| c.num(&["original_release_date"]));
    g.review_pct = c.num(&["review_percentage"]);
    g.controller = c.str(&["controller_support"]).unwrap_or_default();
    let tags: Vec<i64> = c
        .get(&["store_tags"])
        .map(Kv::entries)
        .unwrap_or_default()
        .iter()
        .map(|(_, t)| match t {
            Kv::Int(n) => *n,
            Kv::Str(s) => s.parse().unwrap_or(0),
            Kv::Obj(_) => 0,
        })
        .filter(|t| *t > 0)
        .collect();
    let categories: Vec<i64> = c
        .get(&["category"])
        .map(Kv::entries)
        .unwrap_or_default()
        .iter()
        .filter_map(|(k, _)| k.trim_start_matches("category_").parse().ok())
        .collect();
    // Les tags sont triés par pertinence : on ne garde que les plus représentatifs
    let top: HashSet<i64> = tags.iter().take(6).copied().collect();
    g.moods = MOOD_TAGS
        .iter()
        .filter(|(_, ids)| ids.iter().any(|id| top.contains(id)))
        .map(|(m, _)| *m)
        .collect();
    if !g.moods.contains(&"amis") && categories.iter().any(|c| FRIEND_CATEGORIES.contains(c)) {
        g.moods.push("amis");
    }
    g.tags = tags.into_iter().take(12).collect();
    g.is_demo = kind == "demo";
}

#[cfg(test)]
mod tests {
    /// Lit la vraie bibliothèque Steam de ce PC : `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn lit_la_bibliotheque_de_ce_pc() {
        let path = crate::steam::find_steam_path().expect("Steam installé");
        let t = std::time::Instant::now();
        let lib = super::load(&path, None).expect("bibliothèque lue");
        let installed = lib.games.iter().filter(|g| g.installed).count();
        let local_art = lib
            .games
            .iter()
            .filter(|g| g.art.cover.starts_with(crate::steam::art::LOCAL_PREFIX))
            .count();
        let with_meta = lib.games.iter().filter(|g| !g.developer.is_empty()).count();
        println!("{} jeux ({installed} installés, {with_meta} avec métadonnées, {local_art} jaquettes locales), {} collections, en {:?}", lib.games.len(), lib.collections.len(), t.elapsed());
        assert!(!lib.games.is_empty());
    }
}
