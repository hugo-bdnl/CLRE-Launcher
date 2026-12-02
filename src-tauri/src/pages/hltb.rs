//! Durée pour finir un jeu (HowLongToBeat). Pas d'API officielle : on passe par la recherche du
//! site, avec son jeton. Résultats gardés dans hltb.json (30 jours, 7 jours si rien trouvé).

use super::{read_json, write_json};
use crate::state::AppState;
use serde_json::{json, Value};
use std::sync::Mutex;

const SITE: &str = "https://howlongtobeat.com";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130 Safari/537.36";
const FOUND_DAYS: i64 = 30;
const MISSING_DAYS: i64 = 7;
const SUFFIXES: [&str; 7] = [
    "goty",
    "definitive",
    "deluxe",
    "complete",
    "enhanced",
    "remastered",
    "edition",
];

static TOKEN: Mutex<Option<String>> = Mutex::new(None);
/// Une écriture de hltb.json à la fois
static DB: Mutex<()> = Mutex::new(());

/// « The Witcher® 3: Wild Hunt » → « the witcher 3 wild hunt » (comparaison des titres).
fn norm(s: &str) -> String {
    let s: String = s
        .to_lowercase()
        .replace('&', " and ")
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn token(force: bool) -> Result<String, String> {
    let mut t = TOKEN.lock().map_err(|e| e.to_string())?;
    if let (Some(tok), false) = (t.as_ref(), force) {
        return Ok(tok.clone());
    }
    let url = format!(
        "{SITE}/api/search/site/init?t={}",
        crate::sessions::now() * 1000
    );
    let mut r = crate::install::agent(15)
        .get(&url)
        .header("User-Agent", UA)
        .header("Referer", &format!("{SITE}/"))
        .call()
        .map_err(|_| "HowLongToBeat injoignable".to_string())?;
    if r.status().as_u16() != 200 {
        return Err(format!(
            "HowLongToBeat indisponible (HTTP {})",
            r.status().as_u16()
        ));
    }
    let j: Value = r
        .body_mut()
        .read_json()
        .map_err(|_| "HowLongToBeat : réponse inattendue".to_string())?;
    let tok = j["token"]
        .as_str()
        .ok_or("HowLongToBeat : réponse inattendue")?
        .to_string();
    *t = Some(tok.clone());
    Ok(tok)
}

fn search(name: &str, retry: bool) -> Result<Vec<Value>, String> {
    let tok = token(false)?;
    let body = json!({
        "searchType": "games", "searchTerms": norm(name).split(' ').collect::<Vec<_>>(), "searchPage": 1, "size": 8,
        "searchOptions": { "games": { "userId": 0, "platform": "", "sortCategory": "popular", "rangeCategory": "main", "rangeTime": { "min": 0, "max": 0 },
            "gameplay": { "perspective": "", "flow": "", "genre": "", "difficulty": "" }, "rangeYear": { "min": "", "max": "" }, "modifier": "" },
            "users": { "sortCategory": "postcount" }, "lists": { "sortCategory": "follows" }, "filter": "", "sort": 0, "randomizer": 0 },
        "useCache": true,
    });
    let mut r = crate::install::agent(15)
        .post(format!("{SITE}/api/search/site"))
        .header("User-Agent", UA)
        .header("Referer", &format!("{SITE}/"))
        .header("Origin", SITE)
        .header("x-auth-token", &tok)
        .send_json(&body)
        .map_err(|_| "HowLongToBeat injoignable".to_string())?;
    match r.status().as_u16() {
        200 => Ok(r
            .body_mut()
            .read_json::<Value>()
            .map_err(|_| "HowLongToBeat : réponse inattendue".to_string())?["data"]
            .as_array()
            .cloned()
            .unwrap_or_default()),
        403 if retry => {
            token(true)?;
            search(name, false)
        }
        s => Err(format!("HowLongToBeat indisponible (HTTP {s})")),
    }
}

/// Le résultat dont le titre correspond le mieux.
fn pick<'a>(name: &str, list: &'a [Value]) -> Option<&'a Value> {
    let n = norm(name);
    let title = |x: &Value, k: &str| norm(x[k].as_str().unwrap_or(""));
    list.iter()
        .find(|x| title(x, "game_name") == n)
        .or_else(|| list.iter().find(|x| title(x, "game_alias") == n))
        .or_else(|| {
            list.iter().find(|x| {
                let t = title(x, "game_name");
                !t.is_empty() && (t.starts_with(&n) || n.starts_with(&t))
            })
        })
        .or_else(|| list.first())
}

/// Titre sans sous-titre ni mention d'édition (« Dishonored: Definitive Edition » → « Dishonored »).
fn short_name(name: &str) -> String {
    let base = name.split([':', '-', '–']).next().unwrap_or(name);
    let mut words: Vec<&str> = base.split_whitespace().collect();
    words.retain(|w| !SUFFIXES.contains(&w.to_lowercase().as_str()));
    words.join(" ")
}

pub fn get(st: &AppState, key: &str) -> Value {
    let Some(g) = st.game(key) else {
        return Value::Null;
    };
    let now = crate::sessions::now();
    let db = read_json(st, "hltb.json");
    let hit = &db[key];
    let days = if hit["v"].is_null() {
        MISSING_DAYS
    } else {
        FOUND_DAYS
    };
    if hit.is_object() && hit["t"].as_i64().unwrap_or(0) > now - days * 86400 {
        return hit["v"].clone();
    }
    let found = (|| -> Result<Value, String> {
        let mut list = search(&g.name, true)?;
        let short = short_name(&g.name);
        if list.is_empty() && !short.is_empty() && short != g.name {
            list = search(&short, true)?;
        }
        Ok(pick(&g.name, &list).map_or(Value::Null, |m| {
            json!({ "id": m["game_id"], "name": m["game_name"], "main": m["comp_main"].as_i64().unwrap_or(0), "plus": m["comp_plus"].as_i64().unwrap_or(0),
                "full": m["comp_100"].as_i64().unwrap_or(0), "score": m["review_score"].as_i64().unwrap_or(0), "url": format!("{SITE}/game/{}", m["game_id"]) })
        }))
    })();
    match found {
        Ok(v) => {
            if let Ok(_lock) = DB.lock() {
                let mut db = read_json(st, "hltb.json");
                db[key] = json!({ "t": now, "v": v });
                write_json(st, "hltb.json", &db);
            }
            v
        }
        Err(e) => json!({ "error": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifie_les_titres() {
        assert_eq!(norm("The Witcher® 3: Wild Hunt"), "the witcher 3 wild hunt");
        assert_eq!(short_name("Dishonored: Definitive Edition"), "Dishonored");
        assert_eq!(short_name("Mafia Definitive Edition"), "Mafia");
    }

    #[test]
    #[ignore = "réseau : HowLongToBeat"]
    fn recherche_hltb() {
        let list = search("Portal 2", true).unwrap();
        let m = pick("Portal 2", &list).expect("Portal 2 trouvé");
        println!("{} : {} s", m["game_name"], m["comp_main"]);
    }

    #[test]
    fn choisit_le_bon_resultat() {
        let list = vec![
            json!({ "game_name": "Portal 2" }),
            json!({ "game_name": "Portal" }),
        ];
        assert_eq!(pick("Portal", &list).unwrap()["game_name"], "Portal");
    }
}
