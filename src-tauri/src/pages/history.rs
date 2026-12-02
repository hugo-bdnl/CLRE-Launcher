//! Historique local : sessions, captures Steam, journal (sessions + succès + captures), disques.

use super::steam_account;
use crate::game::Game;
use crate::state::AppState;
use crate::steam::{art, stats};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const JOURNAL_MAX: usize = 6000;
const IMAGE_EXT: [&str; 3] = ["jpg", "jpeg", "png"];

fn shots_root(steam: &Path, account: &str) -> PathBuf {
    steam
        .join("userdata")
        .join(account)
        .join("760")
        .join("remote")
}

fn mtime_secs(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Captures F12 d'un jeu Steam, les plus récentes d'abord.
pub fn screenshots(steam: &Path, account: &str, appid: &str) -> Vec<Value> {
    let dir = shots_root(steam, account).join(appid).join("screenshots");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<(i64, Value)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXT.contains(&e.to_ascii_lowercase().as_str())))
        .map(|full| {
            let thumb = full.parent().map(|d| d.join("thumbnails")).and_then(|d| full.file_name().map(|n| d.join(n))).filter(|t| t.is_file()).unwrap_or_else(|| full.clone());
            let t = mtime_secs(&full);
            (t, json!({ "url": art::local_url(&full), "thumb": art::local_url(&thumb), "file": full, "time": t }))
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out.into_iter().map(|(_, v)| v).collect()
}

fn shot_apps(steam: &Path, account: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(shots_root(steam, account)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

/// Page Captures : tous les jeux qui en ont, le plus récemment photographié d'abord.
pub fn screenshots_all(st: &AppState) -> Vec<Value> {
    let Some((steam, account)) = steam_account(st) else {
        return Vec::new();
    };
    let mut out: Vec<(i64, Value)> = shot_apps(&steam, &account)
        .into_iter()
        .filter_map(|appid| {
            let shots = screenshots(&steam, &account, &appid);
            let latest = shots.first()?["time"].as_i64().unwrap_or(0);
            let name = st
                .game(&appid)
                .map_or_else(|| format!("App {appid}"), |g| g.name);
            Some((
                latest,
                json!({ "key": appid, "name": name, "shots": shots }),
            ))
        })
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out.into_iter().map(|(_, v)| v).collect()
}

/// Succès débloqués des jeux Steam donnés (lus en local).
pub fn unlocked(steam: &Path, account: &str, games: &[Game]) -> Vec<Value> {
    let mut out = Vec::new();
    for g in games
        .iter()
        .filter(|g| g.store == "steam" && g.ach.is_some_and(|a| a.done > 0))
    {
        let Some(appid) = g.appid else { continue };
        let Some(a) = stats::local(steam, account, appid) else {
            continue;
        };
        for x in a.list.into_iter().filter(|x| x.achieved) {
            out.push(json!({ "key": g.key, "appid": appid, "game": g.name, "id": x.id, "name": x.name, "description": x.description, "icon": x.icon, "t": x.unlocked, "total": a.total }));
        }
    }
    out
}

/// Journal : sessions, succès et captures, du plus récent au plus ancien (un jeu ou tous).
pub fn journal(st: &AppState, only: Option<&str>) -> Vec<Value> {
    let games: Vec<Game> = st
        .games()
        .into_iter()
        .filter(|g| only.is_none_or(|k| g.key == k))
        .collect();
    let mut events: Vec<(i64, Value)> = Vec::new();
    if let Ok(s) = st.sessions.lock() {
        for x in s.list().iter().filter(|x| only.is_none_or(|k| x.key == k)) {
            events.push((
                x.start,
                json!({ "type": "session", "key": x.key, "t": x.start, "end": x.end }),
            ));
        }
    }
    if let Some((steam, account)) = steam_account(st) {
        for a in unlocked(&steam, &account, &games) {
            let t = a["t"].as_i64().unwrap_or(0);
            events.push((t, json!({ "type": "ach", "key": a["key"], "t": t, "name": a["name"], "icon": a["icon"], "id": a["id"], "appid": a["appid"] })));
        }
        let apps = match only {
            Some(_) => games
                .iter()
                .filter(|g| g.store == "steam")
                .map(|g| g.key.clone())
                .collect(),
            None => shot_apps(&steam, &account),
        };
        for appid in apps {
            for s in screenshots(&steam, &account, &appid) {
                let t = s["time"].as_i64().unwrap_or(0);
                events.push((t, json!({ "type": "shot", "key": appid, "t": t, "thumb": s["thumb"], "url": s["url"] })));
            }
        }
    }
    events.retain(|(t, _)| *t > 0);
    events.sort_by_key(|x| std::cmp::Reverse(x.0));
    events
        .into_iter()
        .take(JOURNAL_MAX)
        .map(|(_, v)| v)
        .collect()
}

/// Espace (libre, total) du disque qui contient `dir`.
pub fn disk_space(dir: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    let root: Vec<u16> = dir
        .ancestors()
        .last()?
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY : chemin UTF-16 terminé par 0 ; le dernier pointeur de sortie est facultatif (nul).
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            root.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((free, total))
}

/// Disques où sont installés des jeux : place prise par les jeux, libre et totale.
pub fn disks(st: &AppState) -> Vec<Value> {
    let mut roots: BTreeMap<String, (PathBuf, usize, i64)> = BTreeMap::new();
    for g in st.games().iter().filter(|g| g.installed) {
        let Some(root) = g.install_dir.as_deref().and_then(|d| d.ancestors().last()) else {
            continue;
        };
        let e = roots
            .entry(root.to_string_lossy().to_uppercase())
            .or_insert_with(|| (root.to_path_buf(), 0, 0));
        e.1 += 1;
        e.2 += g.size_on_disk;
    }
    roots
        .into_iter()
        .map(|(name, (root, count, used))| {
            let (free, total) = disk_space(&root).unwrap_or((0, 0));
            json!({ "root": name, "games": count, "used": used, "total": total, "free": free })
        })
        .collect()
}
