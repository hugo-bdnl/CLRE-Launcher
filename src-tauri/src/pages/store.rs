//! Fiche magasin enrichie (description, trailers, captures, tags, configuration requise) et
//! caractéristiques du PC pour la comparer. Le matériel est lu dans le registre et par l'API
//! Windows : pas de PowerShell.

use super::{cached, get_json_status, history, text};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::OnceLock;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

const STORE_TTL: u64 = 6 * 3600;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn reqs(v: &Value) -> Vec<Value> {
    v.as_str()
        .map(text::requirements)
        .unwrap_or_default()
        .into_iter()
        .map(|(label, value)| json!({ "label": label, "value": value }))
        .collect()
}

pub fn details(appid: u32) -> Result<Value, String> {
    cached(&format!("store:{appid}"), STORE_TTL, || {
        let j = get_json_status(&format!(
            "https://store.steampowered.com/api/appdetails?appids={appid}&l=french&cc=FR"
        ))
        .map_err(|e| format!("Fiche magasin indisponible ({e})"))?;
        let j = &j[appid.to_string()];
        if j["success"] != true {
            return Err("Ce jeu n’a plus de page sur le magasin Steam".into());
        }
        let d = &j["data"];
        let s = |k: &str| d[k].as_str().unwrap_or("");
        let list = |k: &str| d[k].as_array().cloned().unwrap_or_default();
        let about = text::html_text(if s("about_the_game").is_empty() {
            s("detailed_description")
        } else {
            s("about_the_game")
        });
        let movies: Vec<Value> = list("movies")
            .iter()
            .take(4)
            .map(|m| json!({ "name": m["name"], "thumb": m["thumbnail"], "hls": m["hls_h264"].as_str().unwrap_or(""), "mp4": m["mp4"]["max"].as_str().or_else(|| m["mp4"]["480"].as_str()).unwrap_or("") }))
            .filter(|m| m["hls"] != "" || m["mp4"] != "")
            .collect();
        Ok(json!({
            "short": text::decode_entities(s("short_description")),
            "about": about.chars().take(2400).collect::<String>(),
            "movies": movies,
            "screenshots": list("screenshots").iter().take(12).map(|x| json!({ "thumb": x["path_thumbnail"], "full": x["path_full"] })).collect::<Vec<_>>(),
            "genres": list("genres").iter().map(|x| x["description"].clone()).collect::<Vec<_>>(),
            "categories": list("categories").iter().map(|x| x["description"].clone()).collect::<Vec<_>>(),
            "release": d["release_date"]["date"].as_str().unwrap_or(""),
            "website": s("website"),
            "metacritic": d["metacritic"]["score"],
            "languages": text::html_text(s("supported_languages")).lines().next().unwrap_or("").chars().take(200).collect::<String>(),
            "min": reqs(&d["pc_requirements"]["minimum"]),
            "rec": reqs(&d["pc_requirements"]["recommended"]),
        }))
    })
}

// ---------- Caractéristiques du PC ----------

fn hklm(path: &str) -> Option<RegKey> {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()
}

fn cpu() -> String {
    hklm(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|k| k.get_value::<String, _>("ProcessorNameString").ok())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// Cartes graphiques déclarées par leurs pilotes (sans les adaptateurs virtuels ou de secours).
fn gpus() -> Vec<String> {
    let Some(class) =
        hklm(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}")
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = class
        .enum_keys()
        .flatten()
        .filter(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|n| {
            class
                .open_subkey(n)
                .ok()?
                .get_value::<String, _>("DriverDesc")
                .ok()
                .map(|d| d.trim().to_string())
        })
        .filter(|n| {
            let l = n.to_lowercase();
            ![
                "basic display",
                "basic render",
                "remote",
                "virtual",
                "parsec",
                "meta ",
            ]
            .iter()
            .any(|x| l.contains(x))
        })
        .collect();
    out.dedup();
    out
}

fn os_name() -> String {
    let Some(k) = hklm(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return "Windows".into();
    };
    let name: String = k
        .get_value("ProductName")
        .unwrap_or_else(|_| "Windows".into());
    let build: u32 = k
        .get_value::<String, _>("CurrentBuild")
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    // Windows 11 garde « Windows 10 » dans ProductName : le numéro de build fait foi
    let name = if build >= 22000 {
        name.replace("Windows 10", "Windows 11")
    } else {
        name
    };
    name.replace("Microsoft ", "")
}

fn ram_gb() -> i64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY : structure initialisée à zéro avec sa taille, comme l'exige l'API.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    if ok == 0 {
        0
    } else {
        (m.ullTotalPhys as f64 / GIB).round() as i64
    }
}

fn specs() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| {
        json!({
            "cpu": cpu(),
            "threads": std::thread::available_parallelism().map_or(0, |n| n.get()),
            "ramGb": ram_gb(),
            "gpus": gpus(),
            "os": os_name(),
        })
    })
}

/// Le PC, avec l'espace libre du disque où le jeu est (ou serait) installé.
pub fn pc_specs(dir: &Path) -> Value {
    let mut s = specs().clone();
    s["freeGb"] = json!(history::disk_space(dir).map(|(free, _)| free as f64 / GIB));
    s
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "lit le matériel de ce PC"]
    fn materiel_de_ce_pc() {
        println!("{}", super::pc_specs(std::path::Path::new(r"C:\")));
    }

    #[test]
    #[ignore = "réseau : magasin Steam"]
    fn fiche_magasin() {
        let d = super::details(620).unwrap();
        assert!(!d["short"].as_str().unwrap().is_empty());
        println!(
            "{} lignes min, {} films",
            d["min"].as_array().unwrap().len(),
            d["movies"].as_array().unwrap().len()
        );
    }
}
