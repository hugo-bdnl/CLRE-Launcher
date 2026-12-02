//! Epic sans le Epic Games Launcher, avec Legendary (outil open-source, GPLv3, moteur de Heroic).
//! Le launcher le télécharge une fois depuis GitHub, vérifie son empreinte SHA-256, puis le pilote
//! en ligne de commande. Ses données restent dans %APPDATA%\launcher\legendary (comme la v2).

use super::{agent, windows, DownloadView, MIB};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const VERSION: &str = "0.21.1";
const URL: &str =
    "https://github.com/legendary-gl/legendary/releases/download/0.21.1/legendary_windows_x64.exe";
const SHA256: &str = "6be77857dc0a6dd33ea7442ce8b5291944ec6da53757f81ca95b57ce794baf5b";
const MAX_SIZE: u64 = 64 * 1024 * 1024;
/// Page de connexion Epic qui finit sur une réponse JSON contenant « authorizationCode »
const REDIRECT: &str = "https://www.epicgames.com/id/api/redirect?clientId=34a02cf8f4414e29b15921876da36f9a&responseType=code";
const OWNED_TTL: Duration = Duration::from_secs(15 * 60);
const UPDATE_TTL: Duration = Duration::from_secs(6 * 3600);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Owned {
    pub app_name: String,
    pub title: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub catalog_item_id: String,
    #[serde(default)]
    pub developer: String,
    #[serde(default)]
    pub key_images: Vec<Value>,
    #[serde(default)]
    pub third_party: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    key: String,
    app_name: String,
    name: String,
    state: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    progress: f64,
    #[serde(default)]
    dl_size: f64,
    #[serde(default)]
    install_path: String,
    base: PathBuf,
    #[serde(default)]
    update: bool,
    #[serde(skip)]
    speed: f64,
}

pub struct Epic {
    dir: PathBuf,
    jobs: Mutex<Vec<Job>>,
    owned: Mutex<(Vec<Owned>, Option<Instant>)>,
    updates: Mutex<(HashSet<String>, Option<Instant>)>,
    refreshing: AtomicBool,
    checking: AtomicBool,
    worker: AtomicBool,
    /// Processus Legendary du téléchargement en cours (pour pause / annulation)
    child: Mutex<Option<u32>>,
}

pub fn auth_url() -> String {
    format!(
        "https://www.epicgames.com/id/login?redirectUrl={}",
        percent_encoding::utf8_percent_encode(REDIRECT, percent_encoding::NON_ALPHANUMERIC)
    )
}

/// Script de la fenêtre de connexion : sur la page finale (texte JSON), renvoie le code vers une
/// adresse fictive que le launcher intercepte. Il ne fait rien sur les autres pages.
pub fn login_script() -> String {
    format!(
        "if (location.href.startsWith('https://www.epicgames.com/id/api/redirect')) document.addEventListener('DOMContentLoaded', () => {{ try {{ const c = JSON.parse(document.body.innerText).authorizationCode; if (c) location.href = '{}?c=' + encodeURIComponent(c); }} catch (e) {{}} }});",
        super::login::CODE_SINK
    )
}

/// Code accepté : la réponse JSON complète, l'adresse, ou juste le code (32 caractères hexadécimaux).
pub fn code_from_pasted(text: &str) -> Result<String, String> {
    let s = text.trim();
    let from_json = serde_json::from_str::<Value>(s)
        .ok()
        .and_then(|v| v["authorizationCode"].as_str().map(String::from));
    let hex32 = |t: &str| {
        (t.len() == 32 && t.chars().all(|c| c.is_ascii_hexdigit())).then(|| t.to_string())
    };
    let after_key = s.find("authorizationCode").and_then(|i| {
        s[i + 17..]
            .split(|c: char| !c.is_ascii_hexdigit())
            .find(|p| p.len() == 32)
            .map(String::from)
    });
    from_json.or(after_key).or_else(|| hex32(s.trim_matches('"'))).ok_or_else(|| "Colle le texte affiché par la page Epic après la connexion (il contient « authorizationCode »)".into())
}

impl Epic {
    pub fn new(dir: &Path) -> Self {
        let jobs: Vec<Job> = std::fs::read(dir.join("epic-queue.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let owned: Vec<Owned> = std::fs::read(dir.join("epic-owned.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let me = Self {
            dir: dir.to_path_buf(),
            jobs: Mutex::new(Vec::new()),
            owned: Mutex::new((owned, None)),
            updates: Mutex::new((HashSet::new(), None)),
            refreshing: AtomicBool::new(false),
            checking: AtomicBool::new(false),
            worker: AtomicBool::new(false),
            child: Mutex::new(None),
        };
        // Les téléchargements interrompus reprennent en pause ; ceux déjà installés disparaissent
        let installed = me.installed_map();
        let jobs = jobs
            .into_iter()
            .filter(|j| j.update || installed.get(&j.app_name).is_none())
            .map(|j| Job {
                state: if j.state == "error" {
                    "error".into()
                } else {
                    "paused".into()
                },
                ..j
            })
            .collect();
        if let Ok(mut j) = me.jobs.lock() {
            *j = jobs;
        }
        me
    }

    fn bin(&self) -> PathBuf {
        self.dir
            .join("tools")
            .join(format!("legendary-{VERSION}.exe"))
    }
    fn cfg(&self) -> PathBuf {
        self.dir.join("legendary")
    }
    pub fn has_bin(&self) -> bool {
        self.bin().is_file()
    }

    /// Télécharge Legendary une fois, et ne le garde que si son empreinte est celle attendue.
    pub fn ensure_bin(&self) -> Result<(), String> {
        if self.has_bin() {
            return Ok(());
        }
        let r = agent(120)
            .get(URL)
            .call()
            .map_err(|e| format!("Impossible de télécharger Legendary : {e}"))?;
        if !r.status().is_success() {
            return Err(format!(
                "Impossible de télécharger Legendary (HTTP {})",
                r.status().as_u16()
            ));
        }
        let mut bytes = Vec::new();
        r.into_body()
            .into_with_config()
            .limit(MAX_SIZE)
            .reader()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Téléchargement de Legendary interrompu : {e}"))?;
        let sum = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if sum != SHA256 {
            return Err(
                "Le fichier Legendary téléchargé ne correspond pas à la version attendue".into(),
            );
        }
        let bin = self.bin();
        std::fs::create_dir_all(bin.parent().unwrap_or(&self.dir)).map_err(|e| e.to_string())?;
        let part = bin.with_extension("part");
        std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &bin).map_err(|e| e.to_string())
    }

    fn command(&self, args: &[&str]) -> Command {
        let _ = std::fs::create_dir_all(self.cfg());
        let mut c = Command::new(self.bin());
        c.args(args)
            .env("LEGENDARY_CONFIG_PATH", self.cfg())
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .creation_flags(CREATE_NO_WINDOW);
        c
    }

    /// Lance Legendary et attend : (code, sortie standard, dernière erreur lisible)
    fn run(&self, args: &[&str]) -> Result<(i32, String, String), String> {
        self.ensure_bin()?;
        let out = self
            .command(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Legendary : {e}"))?;
        let err = String::from_utf8_lossy(&out.stderr);
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            last_error(err.lines()),
        ))
    }

    // ---------- Compte ----------
    fn user(&self) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.cfg().join("user.json")).ok()?).ok()
    }
    pub fn connected(&self) -> bool {
        self.user().is_some()
    }
    pub fn status(&self, install_dir: &Path) -> Value {
        let u = self.user();
        json!({ "connected": u.is_some(), "username": u.as_ref().and_then(|u| u["displayName"].as_str()).unwrap_or(""), "dir": install_dir, "hasTool": self.has_bin() })
    }

    pub fn finish_login(&self, code: &str) -> Result<(), String> {
        if !code.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Code de connexion invalide".into());
        }
        let (status, _, err) = self.run(&["auth", "--code", code])?;
        if status != 0 || !self.connected() {
            return Err(if err.is_empty() {
                "Connexion Epic refusée".into()
            } else {
                err
            });
        }
        if let Ok(mut o) = self.owned.lock() {
            o.1 = None;
        }
        Ok(())
    }

    pub fn logout(&self) {
        if self.has_bin() {
            let _ = self.run(&["auth", "--delete"]);
        }
        let _ = std::fs::remove_file(self.cfg().join("user.json"));
        let _ = std::fs::remove_file(self.dir.join("epic-owned.json"));
        if let Ok(mut o) = self.owned.lock() {
            *o = (Vec::new(), None);
        }
    }

    // ---------- Bibliothèque ----------
    pub fn installed_map(&self) -> serde_json::Map<String, Value> {
        std::fs::read(self.cfg().join("installed.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    pub fn needs_update(&self, app_name: &str) -> bool {
        self.updates.lock().is_ok_and(|u| u.0.contains(app_name))
    }

    /// Jeux possédés d'après Legendary : la dernière liste connue tout de suite, rafraîchie en fond.
    pub fn owned_games(&self, app: &AppHandle) -> Vec<Owned> {
        if !self.connected() || !self.has_bin() {
            return Vec::new();
        }
        let (list, fresh) = self
            .owned
            .lock()
            .map(|o| (o.0.clone(), o.1.is_some_and(|t| t.elapsed() < OWNED_TTL)))
            .unwrap_or_default();
        if !fresh && !self.refreshing.swap(true, Ordering::SeqCst) {
            let app = app.clone();
            std::thread::spawn(move || {
                let epic = &app.state::<crate::state::AppState>().epic;
                let result = epic.fetch_owned();
                epic.refreshing.store(false, Ordering::SeqCst);
                if let Some(new) = result {
                    let changed = epic.owned.lock().map(|mut o| {
                        let changed =
                            serde_json::to_string(&o.0).ok() != serde_json::to_string(&new).ok();
                        *o = (new.clone(), Some(Instant::now()));
                        changed
                    });
                    if changed.unwrap_or(false) {
                        let _ = crate::prefs::write_atomic(
                            &epic.dir.join("epic-owned.json"),
                            &json!(new),
                        );
                        let _ = tauri::Emitter::emit(&app, "library-changed", ());
                    }
                }
            });
        }
        list
    }

    fn fetch_owned(&self) -> Option<Vec<Owned>> {
        let (code, out, _) = self.run(&["list", "--json"]).ok()?;
        if code != 0 {
            return None;
        }
        let kinds = [
            "DieselGameBoxTall",
            "OfferImageTall",
            "Thumbnail",
            "DieselGameBox",
            "OfferImageWide",
            "Featured",
            "DieselGameBoxLogo",
        ];
        let list: Vec<Value> = serde_json::from_str(&out).ok()?;
        Some(
            list.iter()
                .filter_map(|g| {
                    let m = &g["metadata"];
                    let attrs = &m["customAttributes"];
                    Some(Owned {
                        app_name: g["app_name"].as_str()?.into(),
                        title: g["app_title"].as_str().unwrap_or("").into(),
                        namespace: m["namespace"].as_str().unwrap_or("").into(),
                        catalog_item_id: m["id"].as_str().unwrap_or("").into(),
                        developer: m["developer"].as_str().unwrap_or("").into(),
                        key_images: m["keyImages"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|k| k["type"].as_str().is_some_and(|t| kinds.contains(&t)))
                            .map(|k| json!({ "type": k["type"], "url": k["url"] }))
                            .collect(),
                        third_party: attrs["ThirdPartyManagedApp"]["value"]
                            .as_str()
                            .is_some_and(|v| !v.is_empty())
                            || attrs["partnerLinkType"]["value"]
                                .as_str()
                                .is_some_and(|v| !v.is_empty()),
                    })
                })
                .collect(),
        )
    }

    /// Mises à jour des jeux installés par le launcher (au plus toutes les 6 h), en fond.
    pub fn check_updates(&self, app: &AppHandle) {
        let stale = self
            .updates
            .lock()
            .is_ok_and(|u| u.1.is_none_or(|t| t.elapsed() > UPDATE_TTL));
        if !self.connected()
            || !self.has_bin()
            || self.installed_map().is_empty()
            || !stale
            || self.checking.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let epic = &app.state::<crate::state::AppState>().epic;
            if let Ok((0, out, _)) = epic.run(&["list-installed", "--check-updates", "--tsv"]) {
                let mut rows = out.lines().map(|l| l.split('\t').collect::<Vec<_>>());
                let head = rows.next().unwrap_or_default();
                let (i_app, i_upd) = (
                    head.iter().position(|h| *h == "App name"),
                    head.iter().position(|h| *h == "Update available"),
                );
                let next: HashSet<String> = rows
                    .filter(|r| i_upd.and_then(|i| r.get(i)) == Some(&"True"))
                    .filter_map(|r| i_app.and_then(|i| r.get(i)).map(|s| s.to_string()))
                    .collect();
                let changed = epic.updates.lock().map(|mut u| {
                    let changed = u.0 != next;
                    *u = (next, Some(Instant::now()));
                    changed
                });
                if changed.unwrap_or(false) {
                    let _ = tauri::Emitter::emit(&app, "library-changed", ());
                }
            }
            epic.checking.store(false, Ordering::SeqCst);
        });
    }

    /// Lancement par Legendary : il fournit au jeu les paramètres de connexion Epic.
    pub fn launch(&self, app_name: &str) -> Result<(), String> {
        self.command(&["launch", app_name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| format!("Lancement impossible : {e}"))
    }

    pub fn uninstall(&self, app_name: &str) -> Result<(), String> {
        let (code, _, err) = self.run(&["-y", "uninstall", app_name])?;
        if code != 0 || self.installed_map().contains_key(app_name) {
            return Err(if err.is_empty() {
                "Désinstallation impossible".into()
            } else {
                err
            });
        }
        Ok(())
    }

    // ---------- File de téléchargement ----------
    pub fn list(&self) -> Vec<DownloadView> {
        self.jobs
            .lock()
            .map(|jobs| {
                jobs.iter()
                    .map(|j| DownloadView {
                        key: j.key.clone(),
                        name: j.name.clone(),
                        store: "epic",
                        phase: j.state.clone(),
                        error: j.error.clone(),
                        kind: if j.update { "update" } else { "install" },
                        bytes: (j.dl_size * j.progress).round(),
                        total: j.dl_size,
                        progress: if j.state == "installing" {
                            1.0
                        } else {
                            j.progress
                        },
                        remaining: (j.dl_size * (1.0 - j.progress)).max(0.0),
                        active: j.state == "downloading" || j.state == "installing",
                        speed: j.speed,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn with_jobs<T>(&self, f: impl FnOnce(&mut Vec<Job>) -> T) -> Option<T> {
        let mut jobs = self.jobs.lock().ok()?;
        let out = f(&mut jobs);
        if let Ok(v) = serde_json::to_value(&*jobs) {
            let _ = crate::prefs::write_atomic(&self.dir.join("epic-queue.json"), &v);
        }
        Some(out)
    }

    pub fn enqueue(
        &self,
        app: &AppHandle,
        app_name: &str,
        name: &str,
        root: &Path,
        update: bool,
    ) -> Result<(), String> {
        if !self.connected() {
            return Err("Connecte ton compte Epic".into());
        }
        self.ensure_bin()?;
        if self
            .owned
            .lock()
            .is_ok_and(|o| o.0.iter().any(|x| x.app_name == app_name && x.third_party))
        {
            return Err(
                "Ce jeu s’installe par un autre launcher (Ubisoft Connect ou EA app)".into(),
            );
        }
        let key = format!("epic:{app_name}");
        let added = self.with_jobs(|jobs| match jobs.iter_mut().find(|j| j.key == key) {
            Some(j) => {
                if j.state != "downloading" && j.state != "installing" {
                    j.state = "queued".into();
                    j.error.clear();
                }
            }
            None => jobs.push(Job {
                key: key.clone(),
                app_name: app_name.into(),
                name: name.into(),
                state: "queued".into(),
                error: String::new(),
                progress: 0.0,
                dl_size: 0.0,
                install_path: String::new(),
                base: root.to_path_buf(),
                update,
                speed: 0.0,
            }),
        });
        std::fs::create_dir_all(root).map_err(|e| format!("Dossier {} : {e}", root.display()))?;
        if added.is_some() {
            self.spawn_worker(app);
        }
        super::emit(app, true);
        Ok(())
    }

    fn kill_current(&self) {
        if let Some(pid) = self.child.lock().ok().and_then(|c| *c) {
            // Legendary (PyInstaller) lance un processus enfant : on arrête tout l'arbre
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
        }
    }

    fn is_current(&self, key: &str) -> bool {
        self.jobs
            .lock()
            .is_ok_and(|j| j.iter().any(|x| x.key == key && x.state == "downloading"))
    }

    pub fn pause(&self, app: &AppHandle, key: &str) {
        let current = self.is_current(key);
        self.with_jobs(|jobs| {
            if let Some(j) = jobs
                .iter_mut()
                .find(|j| j.key == key && j.state != "installing")
            {
                j.state = "paused".into();
                j.speed = 0.0;
            }
        });
        if current {
            self.kill_current();
        }
        super::emit(app, true);
    }

    pub fn resume(&self, app: &AppHandle, key: &str) {
        self.with_jobs(|jobs| {
            if let Some(j) = jobs
                .iter_mut()
                .find(|j| j.key == key && j.state != "downloading" && j.state != "installing")
            {
                j.state = "queued".into();
                j.error.clear();
            }
        });
        self.spawn_worker(app);
        super::emit(app, true);
    }

    pub fn cancel(&self, app: &AppHandle, key: &str) {
        let current = self.is_current(key);
        let removed = self
            .with_jobs(|jobs| {
                let i = jobs
                    .iter()
                    .position(|j| j.key == key && j.state != "installing")?;
                Some(jobs.remove(i))
            })
            .flatten();
        if current {
            self.kill_current();
        }
        if let Some(j) = removed.filter(|j| !j.update) {
            // Fichiers partiels : seulement sous le dossier d'installation choisi
            std::thread::sleep(Duration::from_millis(500));
            let path = PathBuf::from(&j.install_path);
            if !j.install_path.is_empty()
                && path.starts_with(&j.base)
                && path != j.base
                && !self.installed_map().contains_key(&j.app_name)
            {
                let _ = std::fs::remove_dir_all(path);
            }
            let _ = std::fs::remove_file(
                self.cfg()
                    .join("tmp")
                    .join(format!("{}.resume", j.app_name)),
            );
        }
        super::emit(app, true);
    }

    fn spawn_worker(&self, app: &AppHandle) {
        if self.worker.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        std::thread::Builder::new()
            .name("epic-telechargements".into())
            .spawn(move || {
                let epic = &app.state::<crate::state::AppState>().epic;
                while let Some(job) = epic.next_queued() {
                    let result = epic.run_job(&app, &job);
                    let still_there = epic.jobs.lock().is_ok_and(|j| {
                        j.iter()
                            .any(|x| x.key == job.key && x.state == "downloading")
                    });
                    if !still_there {
                        continue; // pause ou annulation
                    }
                    match result {
                        Ok(()) => {
                            epic.with_jobs(|jobs| jobs.retain(|j| j.key != job.key));
                            if job.update {
                                if let Ok(mut u) = epic.updates.lock() {
                                    u.0.remove(&job.app_name);
                                }
                            }
                            super::done(&app, &job.name);
                        }
                        Err(e) => {
                            epic.with_jobs(|jobs| {
                                if let Some(j) = jobs.iter_mut().find(|j| j.key == job.key) {
                                    j.state = "error".into();
                                    j.error = e;
                                    j.speed = 0.0;
                                }
                            });
                            super::emit(&app, true);
                        }
                    }
                }
                epic.worker.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    fn next_queued(&self) -> Option<Job> {
        self.with_jobs(|jobs| {
            let j = jobs.iter_mut().find(|j| j.state == "queued")?;
            j.state = "downloading".into();
            Some(j.clone())
        })
        .flatten()
    }

    fn run_job(&self, app: &AppHandle, job: &Job) -> Result<(), String> {
        let base = job.base.to_string_lossy().to_string();
        let args: Vec<&str> = if job.update {
            vec!["-y", "update", &job.app_name, "--skip-sdl"]
        } else {
            vec![
                "-y",
                "install",
                &job.app_name,
                "--base-path",
                &base,
                "--skip-sdl",
            ]
        };
        let mut child: Child = self
            .command(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Legendary : {e}"))?;
        if let Ok(mut c) = self.child.lock() {
            *c = Some(child.id());
        }
        let mut errors: Vec<String> = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                self.parse_progress(&job.key, &line);
                super::emit(app, false);
                errors.push(line);
                if errors.len() > 200 {
                    errors.remove(0);
                }
            }
        }
        let code = child.wait().map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);
        if let Ok(mut c) = self.child.lock() {
            *c = None;
        }
        let inst = self.installed_map().get(&job.app_name).cloned();
        match inst {
            Some(inst) if code == 0 => {
                self.with_jobs(|jobs| {
                    if let Some(j) = jobs.iter_mut().find(|j| j.key == job.key) {
                        j.state = "installing".into();
                        j.speed = 0.0;
                    }
                });
                super::emit(app, true);
                prereqs(&inst); // le jeu marche souvent sans : on n'échoue pas pour ça
                Ok(())
            }
            _ => {
                let e = last_error(errors.iter().map(String::as_str));
                Err(if e.is_empty() {
                    format!("Legendary a échoué (code {code})")
                } else {
                    e
                })
            }
        }
    }

    fn parse_progress(&self, key: &str, line: &str) {
        let num = |after: &str| {
            line.split(after)
                .nth(1)
                .and_then(|r| r.split_whitespace().next())
                .and_then(|n| n.trim_end_matches('%').parse::<f64>().ok())
        };
        if let Ok(mut jobs) = self.jobs.lock() {
            let Some(j) = jobs.iter_mut().find(|j| j.key == key) else {
                return;
            };
            if let Some(p) = line.split("Install path: ").nth(1) {
                j.install_path = p.trim().to_string();
            } else if let Some(mb) = num("Download size: ").filter(|_| line.contains("MiB")) {
                j.dl_size = mb * MIB;
            } else if let Some(p) = num("= Progress: ") {
                j.progress = p / 100.0;
            } else if let Some(speed) = download_speed(line) {
                j.speed = speed * MIB;
            } else if line.contains("Finished installation process")
                || line.contains("Download size is 0")
            {
                j.state = "installing".into();
                j.speed = 0.0;
            }
        }
    }
}

/// « + Download	- 12.34 MiB/s (raw) / … » → 12.34
fn download_speed(line: &str) -> Option<f64> {
    let rest = &line[line.find("+ Download")? + "+ Download".len()..];
    let rest = rest.trim_start().strip_prefix('-')?.trim_start();
    let (n, unit) = rest.split_once(' ')?;
    unit.starts_with("MiB/s").then(|| n.parse().ok()).flatten()
}

/// Dernière ligne d'erreur de Legendary, sans son préfixe « [cli] ERROR: ».
fn last_error<'a>(lines: impl DoubleEndedIterator<Item = &'a str> + Clone) -> String {
    let is_err = |l: &&str| ["ERROR", "CRITICAL", "FATAL"].iter().any(|t| l.contains(t));
    let line = lines
        .clone()
        .rev()
        .find(is_err)
        .or_else(|| lines.rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("");
    let line = line.trim();
    let line = if line.starts_with('[') {
        line.split_once("] ").map_or(line, |(_, r)| r)
    } else {
        line
    };
    ["ERROR: ", "CRITICAL: ", "FATAL: ", "INFO: ", "WARNING: "]
        .iter()
        .find_map(|p| line.strip_prefix(p))
        .unwrap_or(line)
        .trim()
        .to_string()
}

/// Composants requis par le jeu (Visual C++, DirectX…) : Legendary les saute en mode silencieux,
/// on les lance avec l'autorisation administrateur de Windows.
fn prereqs(inst: &Value) {
    let p = &inst["prereq_info"];
    let (Some(rel), Some(dir)) = (p["path"].as_str(), inst["install_path"].as_str()) else {
        return;
    };
    if p["installed"] == true {
        return;
    }
    let exe = Path::new(dir).join(rel);
    if exe.is_file() && exe.starts_with(dir) {
        windows::run_elevated(&exe, p["args"].as_str().unwrap_or(""), exe.parent());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_le_code_epic_colle() {
        let code = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            code_from_pasted(&format!(
                r#"{{"redirectUrl":"x","authorizationCode":"{code}","sid":null}}"#
            ))
            .unwrap(),
            code
        );
        assert_eq!(code_from_pasted(&format!("\"{code}\"")).unwrap(), code);
        assert!(code_from_pasted("bonjour").is_err());
    }

    #[test]
    fn lit_la_vitesse_de_legendary() {
        assert_eq!(
            download_speed(
                "[DLManager] INFO:  + Download\t- 12.34 MiB/s (raw) / 20.00 MiB/s (decompressed)"
            ),
            Some(12.34)
        );
        assert_eq!(download_speed("[DLManager] INFO: = Progress: 3.21%"), None);
    }

    #[test]
    fn extrait_la_derniere_erreur() {
        let lines = [
            "[cli] INFO: Preparing download",
            "[cli] ERROR: Not enough space",
            "",
        ];
        assert_eq!(last_error(lines.iter().copied()), "Not enough space");
    }
}

#[cfg(test)]
mod reseau {
    /// Télécharge Legendary dans un dossier temporaire et vérifie son empreinte :
    /// `cargo test telecharge_legendary -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn telecharge_legendary() {
        let dir = std::env::temp_dir().join(format!("clre-legendary-{}", std::process::id()));
        let epic = super::Epic::new(&dir);
        let t = std::time::Instant::now();
        epic.ensure_bin().expect("téléchargement vérifié");
        println!(
            "Legendary téléchargé et vérifié en {:?} ({} octets)",
            t.elapsed(),
            std::fs::metadata(epic.bin()).unwrap().len()
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
