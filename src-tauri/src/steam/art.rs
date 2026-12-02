//! Visuels des jeux Steam : le cache local du client en priorité, sinon le CDN de Steam.
//! Les fichiers locaux sont servis par le protocole `steamart`, limité au cache d'images de Steam.

use crate::game::Art;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const LOCAL_PREFIX: &str = "http://steamart.localhost/local/";
const CDN: &str = "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps";
const IMAGE_EXT: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

/// (clé, nom sur le CDN, noms possibles dans le cache local)
const KINDS: [(&str, &str, &[&str]); 4] = [
    (
        "cover",
        "library_600x900.jpg",
        &["library_600x900.jpg", "library_capsule.jpg"],
    ),
    ("hero", "library_hero.jpg", &["library_hero.jpg"]),
    ("logo", "logo.png", &["logo.png"]),
    (
        "header",
        "header.jpg",
        &["header.jpg", "library_header.jpg"],
    ),
];

pub fn art_for(steam_path: &Path, appid: u32) -> Art {
    let mut files = HashMap::new();
    // Les clients récents rangent les images dans des sous-dossiers hachés
    collect(
        &steam_path
            .join("appcache")
            .join("librarycache")
            .join(appid.to_string()),
        0,
        &mut files,
    );
    let pick = |(_, cdn_name, local): &(&str, &str, &[&str])| {
        local
            .iter()
            .find_map(|n| files.get(*n))
            .map(|p: &PathBuf| {
                format!(
                    "{LOCAL_PREFIX}{}",
                    utf8_percent_encode(&p.to_string_lossy(), NON_ALPHANUMERIC)
                )
            })
            .unwrap_or_else(|| format!("{CDN}/{appid}/{cdn_name}"))
    };
    Art {
        cover: pick(&KINDS[0]),
        hero: pick(&KINDS[1]),
        logo: pick(&KINDS[2]),
        header: pick(&KINDS[3]),
    }
}

fn collect(dir: &Path, depth: u8, files: &mut HashMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            if depth < 2 {
                collect(&path, depth + 1, files);
            }
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            files.entry(name.to_string()).or_insert(path);
        }
    }
}

/// Fichier à servir pour une adresse `steamart` : une image du cache de Steam, et rien d'autre.
pub fn resolve(uri_path: &str, steam_path: Option<&Path>) -> Option<(PathBuf, &'static str)> {
    let encoded = uri_path.trim_start_matches('/').strip_prefix("local/")?;
    let file = PathBuf::from(percent_decode_str(encoded).decode_utf8().ok()?.into_owned());
    let cache = steam_path?
        .join("appcache")
        .join("librarycache")
        .canonicalize()
        .ok()?;
    let real = file.canonicalize().ok()?;
    if !real.starts_with(&cache) {
        return None;
    }
    let ext = real.extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGE_EXT.contains(&ext.as_str()) {
        return None;
    }
    let mime = match ext.as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "image/jpeg",
    };
    Some((real, mime))
}
