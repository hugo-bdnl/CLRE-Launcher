//! Thèmes : un dossier par thème (theme.json + CSS + fichiers statiques), sans aucun JavaScript.
//! - Intégrés : embarqués dans l'exe avec l'interface (ui/themes/<id>/)
//! - Communauté : %APPDATA%\launcher\themes\<id>\ (un thème perso du même id remplace l'intégré)
//! Leurs fichiers sont servis par le protocole `clre-theme`, limité au dossier du thème.

use serde_json::{json, Map, Value};
use std::path::{Component, Path, PathBuf};

pub const BUILTIN: [&str; 19] = [
    "graphite",
    "aero",
    "arene",
    "atelier",
    "blocs",
    "bureau-11",
    "chaines",
    "coeur",
    "croquis",
    "double-ecran",
    "epure",
    "ile",
    "millenium",
    "retro",
    "serie",
    "tactique",
    "tonal",
    "vague",
    "vhs",
];
const DEFAULT_ID: &str = "graphite";
const API_VERSION: i64 = 1;
const URL_BASE: &str = "http://clre-theme.localhost";
const SERVED: [(&str, &str); 12] = [
    ("css", "text/css"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
    ("svg", "image/svg+xml"),
    ("avif", "image/avif"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
];

/// Lecture d'un fichier embarqué de l'interface (ex. « themes/graphite/theme.json »).
pub type AssetFn<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn mime_of(file: &str) -> Option<&'static str> {
    let ext = Path::new(file).extension()?.to_str()?.to_ascii_lowercase();
    SERVED.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m)
}

/// Une valeur de variable CSS ne doit pas pouvoir sortir de sa déclaration ni de la balise <style>.
fn safe_value(v: &str) -> bool {
    v.len() <= 400
        && !v.contains(|c| matches!(c, ';' | '{' | '}' | '<' | '>' | '\\'))
        && !v.contains("/*")
        && !v.contains("*/")
}

fn clean_vars(obj: Option<&Value>) -> Map<String, Value> {
    let valid_name = |k: &str| {
        k.len() <= 62
            && k.starts_with("--")
            && k[2..]
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    };
    obj.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter(|(k, v)| valid_name(k) && v.as_str().is_some_and(safe_value))
                .map(|(k, v)| (k.clone(), json!(v.as_str().unwrap_or("").trim())))
                .collect()
        })
        .unwrap_or_default()
}

fn text(v: &Value, key: &str, max: usize) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(max).collect())
        .unwrap_or_default()
}

pub struct Themes {
    pub user_dir: PathBuf,
}

impl Themes {
    pub fn new(data_dir: &Path) -> Self {
        let user_dir = data_dir.join("themes");
        let _ = std::fs::create_dir_all(&user_dir);
        Self { user_dir }
    }

    /// Lit un fichier d'un thème : le dossier perso d'abord, sinon l'intégré.
    fn file(&self, id: &str, rel: &str, assets: AssetFn) -> Option<Vec<u8>> {
        let user = self.user_dir.join(id);
        if user.join("theme.json").is_file() {
            return std::fs::read(user.join(rel)).ok();
        }
        BUILTIN
            .contains(&id)
            .then(|| assets(&format!("themes/{id}/{rel}")))
            .flatten()
    }

    fn manifest(&self, id: &str, assets: AssetFn) -> Option<Value> {
        if !valid_id(id) {
            return None;
        }
        let raw: Value = serde_json::from_slice(&self.file(id, "theme.json", assets)?).ok()?;
        let builtin = !self.user_dir.join(id).join("theme.json").is_file();
        let mut schemes = Map::new();
        for (name, vars) in raw
            .get("schemes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .take(24)
        {
            schemes.insert(
                name.chars().take(40).collect(),
                Value::Object(clean_vars(Some(vars))),
            );
        }
        if schemes.is_empty() {
            schemes.insert("default".into(), json!({}));
        }
        let options: Vec<Value> = raw.get("options").and_then(Value::as_array).into_iter().flatten().take(16)
            .filter(|o| o["type"] == "toggle" && o["id"].as_str().is_some_and(valid_id))
            .map(|o| json!({ "id": o["id"], "type": "toggle", "label": text(o, "label", 60), "default": o["default"].as_bool().unwrap_or(false) }))
            .collect();
        let has = |f: &str| self.file(id, f, assets).is_some();
        let css = Some(text(&raw, "css", 120))
            .filter(|s| !s.is_empty())
            .or_else(|| has("theme.css").then(|| "theme.css".into()))
            .filter(|c| c.ends_with(".css"))
            .unwrap_or_default();
        let preview = Some(text(&raw, "preview", 120))
            .filter(|s| !s.is_empty())
            .or_else(|| has("preview.png").then(|| "preview.png".into()))
            .unwrap_or_default();
        let api_version = raw["apiVersion"].as_i64().unwrap_or(1);
        let scheme_modes: Map<String, Value> = raw
            .get("schemeColorSchemes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, v)| *v == "light" || *v == "dark")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Some(json!({
            "id": id, "builtin": builtin,
            "name": Some(text(&raw, "name", 60)).filter(|s| !s.is_empty()).unwrap_or_else(|| id.to_string()),
            "author": text(&raw, "author", 60), "version": text(&raw, "version", 20), "description": text(&raw, "description", 200),
            "apiVersion": api_version, "compatible": api_version <= API_VERSION,
            "colorScheme": if raw["colorScheme"] == "light" { "light" } else { "dark" },
            // Mica & co : pas encore gérés par cette version
            "windowMaterial": "none",
            "schemeColorSchemes": scheme_modes, "schemes": schemes, "options": options, "css": css, "preview": preview,
        }))
    }

    pub fn list(&self, assets: AssetFn) -> Vec<Value> {
        let mut ids: Vec<String> = BUILTIN.iter().map(|s| s.to_string()).collect();
        if let Ok(entries) = std::fs::read_dir(&self.user_dir) {
            ids.extend(
                entries
                    .flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|id| valid_id(id) && !BUILTIN.contains(&id.as_str())),
            );
        }
        let mut list: Vec<Value> = ids
            .iter()
            .filter_map(|id| self.manifest(id, assets))
            .collect();
        list.sort_by_key(|m| {
            (
                m["id"] != DEFAULT_ID,
                m["name"].as_str().unwrap_or("").to_lowercase(),
            )
        });
        list
    }

    /// Ce que la page applique au démarrage : CSS, variables du jeu de couleurs, options.
    pub fn active(&self, appearance: &Value, assets: AssetFn) -> Value {
        let base = json!({ "id": DEFAULT_ID, "scheme": "default", "vars": {}, "css": "", "options": [], "colorScheme": "dark", "windowMaterial": "none", "safeMode": false });
        let id = appearance["theme"].as_str().unwrap_or(DEFAULT_ID);
        let Some(m) = self
            .manifest(id, assets)
            .filter(|m| m["compatible"] == true)
        else {
            return base;
        };
        let schemes = m["schemes"].as_object().cloned().unwrap_or_default();
        let first = schemes
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "default".into());
        let scheme = appearance["scheme"]
            .as_str()
            .filter(|s| schemes.contains_key(*s))
            .map(String::from)
            .unwrap_or(first.clone());
        // Le premier jeu de couleurs (ou « default ») sert de base aux autres
        let mut vars = schemes
            .get("default")
            .or_else(|| schemes.get(&first))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        vars.extend(
            schemes
                .get(&scheme)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
        );
        let chosen = appearance["options"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let options: Vec<Value> = m["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| {
                chosen
                    .get(o["id"].as_str().unwrap_or(""))
                    .and_then(Value::as_bool)
                    .unwrap_or(o["default"] == true)
            })
            .map(|o| o["id"].clone())
            .collect();
        let css = m["css"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(|c| format!("{URL_BASE}/{id}/{c}"))
            .unwrap_or_default();
        let color_scheme = m["schemeColorSchemes"]
            .get(&scheme)
            .cloned()
            .unwrap_or(m["colorScheme"].clone());
        json!({ "id": id, "scheme": scheme, "vars": vars, "css": css, "options": options, "colorScheme": color_scheme, "windowMaterial": "none", "safeMode": false })
    }

    /// Nouveau choix de thème à enregistrer dans prefs.appearance (erreur si le thème n'existe pas).
    pub fn choice(
        &self,
        choice: &Value,
        previous: &Value,
        assets: AssetFn,
    ) -> Result<Value, String> {
        let id = choice["id"]
            .as_str()
            .filter(|id| self.manifest(id, assets).is_some())
            .ok_or("Thème introuvable")?;
        let same = previous["theme"] == id;
        let scheme = choice["scheme"]
            .as_str()
            .map(|s| s.chars().take(40).collect::<String>())
            .filter(|s| !s.is_empty())
            .or_else(|| same.then(|| previous["scheme"].as_str().unwrap_or("").to_string()))
            .unwrap_or_default();
        let options = match choice["options"].as_object() {
            Some(o) => Value::Object(
                o.iter()
                    .filter(|(k, _)| valid_id(k))
                    .map(|(k, v)| (k.clone(), json!(v.as_bool().unwrap_or(false))))
                    .collect(),
            ),
            None if same => previous["options"].clone(),
            None => json!({}),
        };
        Ok(json!({ "theme": id, "scheme": scheme, "options": options }))
    }

    /// Fichier à servir pour une adresse clre-theme://<id>/<chemin> : jamais hors du dossier du thème.
    pub fn resolve(&self, uri_path: &str, assets: AssetFn) -> Option<(Vec<u8>, &'static str)> {
        let decoded = percent_encoding::percent_decode_str(uri_path.trim_start_matches('/'))
            .decode_utf8()
            .ok()?
            .into_owned();
        let (id, rel) = decoded.split_once('/')?;
        let safe = valid_id(id)
            && !rel.is_empty()
            && Path::new(rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
        if !safe {
            return None;
        }
        let mime = mime_of(rel)?;
        Some((self.file(id, rel, assets)?, mime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuse_les_chemins_qui_sortent_du_theme() {
        let t = Themes {
            user_dir: std::env::temp_dir().join("clre-test-themes"),
        };
        let assets = |p: &str| (p == "themes/graphite/theme.css").then(|| b"body{}".to_vec());
        assert!(t.resolve("/graphite/theme.css", &assets).is_some());
        assert!(t.resolve("/graphite/../secret.css", &assets).is_none());
        assert!(t.resolve("/graphite/theme.json", &assets).is_none());
        assert!(t.resolve("/../x.css", &assets).is_none());
    }

    #[test]
    fn filtre_les_variables_dangereuses() {
        let vars = clean_vars(Some(
            &json!({ "--ok": "#fff", "--bad": "red;}</style>", "nope": "1" }),
        ));
        assert_eq!(vars.len(), 1);
        assert!(vars.contains_key("--ok"));
    }
}
