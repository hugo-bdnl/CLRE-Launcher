//! Visuels des jeux Steam : le cache local du client en priorité, sinon le CDN de Steam.
//! Les fichiers locaux sont servis par le protocole `steamart`, limité à quelques dossiers d'images.

use crate::game::Art;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const LOCAL_PREFIX: &str = "http://steamart.localhost/local/";
const LEGACY_PREFIX: &str = "steamart://local/";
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
            .map(|p: &PathBuf| local_url(p))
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

/// Adresse servie par le protocole `steamart` pour un fichier local.
pub fn local_url(p: &Path) -> String {
    format!(
        "{LOCAL_PREFIX}{}",
        utf8_percent_encode(&p.to_string_lossy(), NON_ALPHANUMERIC)
    )
}

/// Adresse au format de la version Electron (`steamart://local/…`), gardée dans les préférences
/// pour que les deux versions affichent les mêmes jaquettes.
pub fn legacy_url(p: &Path) -> String {
    format!(
        "{LEGACY_PREFIX}{}",
        utf8_percent_encode(&p.to_string_lossy(), NON_ALPHANUMERIC)
    )
}

/// Convertit une adresse `steamart://local/…` des préférences en adresse servie par WebView2.
pub fn from_legacy(url: &str) -> String {
    url.strip_prefix(LEGACY_PREFIX)
        .map_or_else(|| url.to_string(), |rest| format!("{LOCAL_PREFIX}{rest}"))
}

/// Fichier à servir pour une adresse `steamart` : une image de l'un des dossiers autorisés
/// (cache d'images de Steam, captures Steam, jaquettes perso), et rien d'autre.
pub fn resolve(uri_path: &str, allowed: &[PathBuf]) -> Option<(PathBuf, &'static str)> {
    let encoded = uri_path.trim_start_matches('/').strip_prefix("local/")?;
    let file = PathBuf::from(percent_decode_str(encoded).decode_utf8().ok()?.into_owned());
    let real = file.canonicalize().ok()?;
    if !allowed
        .iter()
        .filter_map(|d| d.canonicalize().ok())
        .any(|d| real.starts_with(d))
    {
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

/// Dossiers dont les images peuvent être servies.
pub fn allowed_dirs(
    steam_path: Option<&Path>,
    account: Option<&str>,
    data_dir: &Path,
) -> Vec<PathBuf> {
    let mut dirs = vec![data_dir.join("covers")];
    if let Some(steam) = steam_path {
        dirs.push(steam.join("appcache").join("librarycache"));
        if let Some(acc) = account {
            dirs.push(steam.join("userdata").join(acc).join("760").join("remote"));
        }
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuse_les_fichiers_hors_des_dossiers_autorises() {
        let dir = std::env::temp_dir().join(format!("clre-art-{}", std::process::id()));
        let ok = dir.join("covers");
        std::fs::create_dir_all(&ok).unwrap();
        std::fs::write(ok.join("a.png"), b"x").unwrap();
        std::fs::write(dir.join("b.png"), b"x").unwrap();
        std::fs::write(ok.join("c.txt"), b"x").unwrap();
        let allowed = allowed_dirs(None, None, &dir);
        let path = |p: &Path| {
            local_url(p)
                .trim_start_matches("http://steamart.localhost")
                .to_string()
        };
        assert!(resolve(&path(&ok.join("a.png")), &allowed).is_some());
        assert!(resolve(&path(&dir.join("b.png")), &allowed).is_none());
        assert!(resolve(&path(&ok.join("c.txt")), &allowed).is_none());
        assert!(resolve(&path(&ok.join("..").join("b.png")), &allowed).is_none());
        assert_eq!(
            from_legacy(&legacy_url(&ok.join("a.png"))),
            local_url(&ok.join("a.png"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
