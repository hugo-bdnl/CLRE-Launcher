//! Sessions de jeu mesurées par le launcher (temps de jeu hors Steam), dans sessions.json :
//! même format que la version Electron, l'historique existant est repris.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Une session plus courte n'est pas gardée (lancement raté)
const MIN_SECONDS: i64 = 60;
/// Pendant une partie seule l'heure de fin avance : une écriture par minute suffit
const SAVE_EVERY_SECS: u64 = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub key: String,
    pub name: String,
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Total {
    pub seconds: i64,
    pub last: i64,
}

pub struct Sessions {
    file: PathBuf,
    list: Vec<Session>,
    /// clé du jeu → index de sa session en cours dans `list`
    open: HashMap<String, usize>,
    saved_at: Option<Instant>,
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Sessions {
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("sessions.json");
        let list = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            file,
            list,
            open: HashMap::new(),
            saved_at: None,
        }
    }

    /// Appelé à chaque relevé avec les jeux en cours (clé, nom).
    pub fn tick(&mut self, running: &[(String, String)]) {
        let t = now();
        let mut changed = false;
        for (key, name) in running {
            match self.open.get(key) {
                Some(&i) => self.list[i].end = t,
                None => {
                    self.list.push(Session {
                        key: key.clone(),
                        name: name.clone(),
                        start: t,
                        end: t,
                    });
                    self.open.insert(key.clone(), self.list.len() - 1);
                    changed = true;
                }
            }
        }
        let stopped: Vec<String> = self
            .open
            .keys()
            .filter(|k| !running.iter().any(|(r, _)| r == *k))
            .cloned()
            .collect();
        for key in stopped {
            if let Some(i) = self.open.remove(&key) {
                self.list[i].end = t;
                changed = true;
            }
        }
        if changed {
            self.drop_short();
        }
        let due = !self.open.is_empty()
            && self
                .saved_at
                .is_none_or(|s| s.elapsed().as_secs() >= SAVE_EVERY_SECS);
        if changed || due {
            self.save();
        }
    }

    /// Retire les sessions terminées trop courtes, puis recalcule les index des sessions ouvertes.
    fn drop_short(&mut self) {
        let open: HashMap<usize, String> = self.open.iter().map(|(k, i)| (*i, k.clone())).collect();
        let mut kept = Vec::with_capacity(self.list.len());
        self.open.clear();
        for (i, s) in std::mem::take(&mut self.list).into_iter().enumerate() {
            if let Some(key) = open.get(&i) {
                self.open.insert(key.clone(), kept.len());
                kept.push(s);
            } else if s.end - s.start >= MIN_SECONDS {
                kept.push(s);
            }
        }
        self.list = kept;
    }

    fn save(&mut self) {
        self.saved_at = Some(Instant::now());
        match serde_json::to_value(&self.list) {
            Ok(v) => {
                if let Err(e) = crate::prefs::write_atomic(&self.file, &v) {
                    eprintln!("Sessions : {e}");
                }
            }
            Err(e) => eprintln!("Sessions : {e}"),
        }
    }

    pub fn list(&self) -> &[Session] {
        &self.list
    }

    pub fn totals(&self) -> HashMap<String, Total> {
        let mut out: HashMap<String, Total> = HashMap::new();
        for s in &self.list {
            let t = out.entry(s.key.clone()).or_default();
            t.seconds += s.end - s.start;
            t.last = t.last.max(s.end);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_les_sessions_trop_courtes_et_garde_les_longues() {
        let dir = std::env::temp_dir().join(format!("clre-sessions-{}", std::process::id()));
        let mut s = Sessions::load(&dir);
        s.list.push(Session {
            key: "a".into(),
            name: "A".into(),
            start: 0,
            end: 30,
        });
        s.list.push(Session {
            key: "b".into(),
            name: "B".into(),
            start: 0,
            end: 600,
        });
        s.tick(&[("c".into(), "C".into())]); // une session s'ouvre : nettoyage
        let totals = s.totals();
        assert!(!totals.contains_key("a"));
        assert_eq!(totals["b"].seconds, 600);
        assert!(totals.contains_key("c"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
