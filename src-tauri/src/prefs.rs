//! Préférences (prefs.json), dans le même dossier que l'ancienne version Electron
//! (%APPDATA%\launcher) : favoris, affichage, thème et réglages sont repris tels quels.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Prefs {
    file: PathBuf,
    cache: Mutex<Value>,
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("launcher")
}

impl Prefs {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("prefs.json");
        let value = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        Self {
            file,
            cache: Mutex::new(value),
        }
    }

    /// Copie des préférences : l'appelant peut la modifier sans toucher au cache.
    pub fn read(&self) -> Value {
        self.cache
            .lock()
            .map(|v| v.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Applique `change` à une copie, l'enregistre sur le disque, puis met le cache à jour.
    pub fn update(&self, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
        let mut guard = self.cache.lock().map_err(|_| "préférences verrouillées")?;
        let mut next = guard.clone();
        if let Some(obj) = next.as_object_mut() {
            change(obj);
        }
        write_atomic(&self.file, &next)?;
        *guard = next;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Value {
        self.read().get(key).cloned().unwrap_or(Value::Null)
    }
}

/// Écrit dans un .tmp puis le renomme : un arrêt brutal laisse l'ancien fichier intact (gardé en .bak).
pub fn write_atomic(file: &Path, value: &Value) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("dossier de données : {e}"))?;
    }
    let text = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("écriture de {} : {e}", tmp.display()))?;
    if file.exists() {
        let _ = std::fs::copy(file, file.with_extension("json.bak"));
    }
    std::fs::rename(&tmp, file).map_err(|e| format!("enregistrement de {} : {e}", file.display()))
}

/// Réglages système avec leurs valeurs par défaut (mêmes que la version Electron).
pub fn system(prefs: &Value) -> Value {
    let mut base = json!({ "closeToTray": true, "autostart": false, "shortcut": true });
    if let (Some(b), Some(s)) = (
        base.as_object_mut(),
        prefs.get("system").and_then(Value::as_object),
    ) {
        b.extend(s.clone());
    }
    base
}

/// Fusion superficielle de deux objets JSON (`patch` l'emporte).
pub fn merge(base: Option<&Value>, patch: &Value) -> Value {
    let mut out = base.and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(p) = patch.as_object() {
        out.extend(p.clone());
    }
    Value::Object(out)
}
