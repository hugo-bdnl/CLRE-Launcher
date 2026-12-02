//! Visuels des jeux hors Steam : cache local (art-cache.json, repris de la version Electron),
//! visuels intégrés pour les jeux introuvables, et recherche en arrière-plan de ceux qui manquent
//! (API publique GOG, sinon magasin Steam par nom).

use crate::game::{norm_name, Art, Game};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

const MS: &str = "https://store-images.s-microsoft.com/image/";
const TIMEOUT: Duration = Duration::from_secs(10);

pub fn read_cache(dir: &Path) -> Value {
    std::fs::read(dir.join("art-cache.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn art_of(v: &Value) -> Art {
    let s = |k: &str| {
        v[k].as_str()
            .filter(|u| u.starts_with("https://"))
            .unwrap_or("")
            .to_string()
    };
    Art {
        cover: s("cover"),
        hero: s("hero"),
        logo: s("logo"),
        header: s("header"),
    }
}

/// Applique le cache, la jaquette perso puis les visuels intégrés.
pub fn apply(games: &mut [Game], cache: &Value) {
    for g in games.iter_mut() {
        if let Some(c) = cache.get(&g.key) {
            let mut cached = art_of(&c["art"]);
            cached.fill_from(&g.art);
            g.art = cached;
            if g.developer.is_empty() {
                g.developer = c["developer"].as_str().unwrap_or("").to_string();
            }
            g.steam_app_id = c["steamAppId"]
                .as_u64()
                .and_then(|id| u32::try_from(id).ok());
        }
        if let Some(cover) = &g.custom_cover {
            g.art.cover = cover.clone();
        }
        if let Some(builtin) = builtin(g) {
            g.art.fill_from(&builtin);
        }
    }
}

/// Visuels des pages officielles (Microsoft Store, Epic) pour les jeux absents de Steam et de GOG.
fn builtin(g: &Game) -> Option<Art> {
    let epic = |file: &str, w: u32, h: Option<u32>| {
        format!(
            "https://cdn2.unrealengine.com/{file}?resize=1&w={w}{}&quality=high",
            h.map(|h| format!("&h={h}")).unwrap_or_default()
        )
    };
    let name = g.name.to_lowercase();
    if g.key == "riot:league_of_legends" || name == "league of legends" {
        let hero = "epic-2560x1440-2560x1440-2c0f0cf09af6.png";
        return Some(Art {
            cover: epic("epic-1200x1600-1200x1600-62d626f118e0.png", 600, Some(800)),
            hero: epic(hero, 1920, None),
            header: epic(hero, 920, None),
            logo:
                "https://cdn2.unrealengine.com/lol-logo-rendered-350x100-350x100-a2f0d5492480.png"
                    .into(),
        });
    }
    if g.key == "riot:valorant" || name == "valorant" {
        let hero = "egs-valorant-riotgames-s1-2560x1440-4742836df9eb.jpg";
        return Some(Art {
            cover: epic(
                "egs-valorant-riotgames-s2-1200x1600-45ecd201ffcc.jpg",
                600,
                Some(800),
            ),
            hero: epic(hero, 1920, None),
            header: epic(hero, 920, None),
            logo: String::new(),
        });
    }
    let minecraft = g
        .key
        .to_lowercase()
        .starts_with("xbox:microsoft.4297127d64ec6_")
        || ["minecraft", "minecraft launcher"].contains(&name.as_str())
        || name.starts_with("minecraft: java")
        || name.starts_with("minecraft: bedrock");
    minecraft.then(|| Art {
        cover: format!("{MS}apps.808.14492077886571533.be42f4bd-887b-4430-8ed0-622341b4d2b0.c8274c53-105e-478b-9f4b-41b8088210a3"),
        hero: format!("{MS}apps.58378.14492077886571533.338a563a-86e7-47b1-b9dc-41cf411f5dcd.dc840f22-6e8f-4a59-b7bc-57958a0740fd"),
        header: format!("{MS}apps.12171.14492077886571533.da32bb0b-aeec-4028-a235-8a96c1292b6b.7c93ce73-8b7b-47f0-bfda-c7616b9f204f"),
        logo: String::new(),
    })
}

/// Jeux dont le cache n'a encore aucune entrée : à chercher en ligne.
pub fn missing(
    games: &[Game],
    cache: &Value,
) -> Vec<(String, &'static str, Option<String>, String)> {
    games
        .iter()
        .filter(|g| g.store != "steam" && cache.get(&g.key).is_none())
        .map(|g| {
            (
                g.key.clone(),
                g.store,
                g.platform_id.clone(),
                g.name.clone(),
            )
        })
        .collect()
}

/// Cherche les visuels manquants et les ajoute au cache. Renvoie le nombre de jeux traités.
/// Hors ligne, rien n'est enregistré : on réessaiera à la prochaine synchro.
pub fn resolve(dir: &Path, todo: &[(String, &'static str, Option<String>, String)]) -> usize {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .new_agent();
    let mut cache = read_cache(dir);
    let mut done = 0;
    for (key, store, id, name) in todo {
        let found = match (*store, id) {
            ("gog", Some(id)) => gog_art(&agent, id).or_else(|_| steam_art_by_name(&agent, name)),
            _ => steam_art_by_name(&agent, name),
        };
        let Ok(entry) = found else { continue }; // erreur réseau
        cache[key] = entry;
        done += 1;
    }
    if done > 0 {
        if let Err(e) = crate::prefs::write_atomic(&dir.join("art-cache.json"), &cache) {
            eprintln!("Visuels : enregistrement impossible : {e}");
        }
    }
    done
}

type Found = Result<Value, ureq::Error>;

fn get_json(agent: &ureq::Agent, url: &str) -> Result<Value, ureq::Error> {
    agent
        .get(url)
        .header("User-Agent", "CLRE-Launcher")
        .call()?
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_json()
}

fn gog_art(agent: &ureq::Agent, id: &str) -> Found {
    if !id.chars().all(|c| c.is_ascii_digit()) {
        return Ok(json!({ "art": {} }));
    }
    let j = get_json(
        agent,
        &format!("https://api.gog.com/v2/games/{id}?locale=fr-FR"),
    )?;
    let l = &j["_links"];
    let href = |k: &str| l[k]["href"].as_str().unwrap_or("").to_string();
    let or = |a: String, b: String| if a.is_empty() { b } else { a };
    Ok(json!({
        "developer": j["_embedded"]["developers"][0]["name"],
        "art": { "cover": href("boxArtImage"), "hero": or(href("galaxyBackgroundImage"), href("backgroundImage")), "logo": href("logo"), "header": or(href("backgroundImage"), href("galaxyBackgroundImage")) },
    }))
}

fn steam_art_by_name(agent: &ureq::Agent, name: &str) -> Found {
    let q = percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC);
    let search = get_json(
        agent,
        &format!("https://store.steampowered.com/api/storesearch/?term={q}&l=french&cc=FR"),
    )?;
    let wanted = norm_name(name);
    let items: Vec<&Value> = search["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["type"] == "app")
        .collect();
    let item_name = |i: &Value| norm_name(i["name"].as_str().unwrap_or(""));
    let Some(hit) = items.iter().find(|i| item_name(i) == wanted).or_else(|| {
        items
            .iter()
            .find(|i| !wanted.is_empty() && item_name(i).starts_with(&wanted))
    }) else {
        return Ok(json!({ "art": {} })); // introuvable : on ne recherchera plus
    };
    let appid = hit["id"].as_u64().unwrap_or(0);
    let input = json!({ "ids": [{ "appid": appid }], "context": { "language": "french", "country_code": "FR" }, "data_request": { "include_assets": true, "include_basic_info": true } });
    let enc = percent_encoding::utf8_percent_encode(
        &input.to_string(),
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();
    let details = get_json(
        agent,
        &format!("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={enc}"),
    )
    .unwrap_or_default();
    let item = &details["response"]["store_items"][0];
    let assets = &item["assets"];
    let fmt = assets["asset_url_format"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| format!("steam/apps/{appid}/${{FILENAME}}"));
    let url = |k: &str| {
        assets[k]
            .as_str()
            .map(|f| {
                format!(
                    "https://shared.akamai.steamstatic.com/store_item_assets/{}",
                    fmt.replace("${FILENAME}", f)
                )
            })
            .unwrap_or_default()
    };
    Ok(json!({
        "steamAppId": appid,
        "developer": item["basic_info"]["developers"][0]["name"],
        "art": { "cover": url("library_capsule"), "hero": url("library_hero"), "logo": "", "header": url("header") },
    }))
}
