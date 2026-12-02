//! GOG sans GOG Galaxy.
//! - Connexion : page officielle de GOG (identifiants publics du client Galaxy, comme Heroic ou
//!   Lutris) ; le jeton est chiffré par Windows (DPAPI).
//! - Installation : installateur hors-ligne officiel (le même que sur gog.com), téléchargé avec
//!   reprise, puis lancé en silencieux avec une seule autorisation Windows. Il s'enregistre dans le
//!   registre de GOG : la synchro le voit toute seule.

use super::{agent, safe_name, windows, DownloadView};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use ureq::ResponseExt;

const CLIENT_ID: &str = "46899977096215655";
const CLIENT_SECRET: &str = "9d85c43b1482497dbbce61f6e4aa173a433796eeae2ca8c5f6129f2dc4de46d9";
const REDIRECT: &str = "https://embed.gog.com/on_login_success?origin=client";
const EMBED: &str = "https://embed.gog.com";
const OWNED_TTL: Duration = Duration::from_secs(10 * 60);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Auth {
    access: String,
    refresh: String,
    expires: i64,
    #[serde(default)]
    username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JobFile {
    url: String,
    size: f64,
    name: String,
    group: u32,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    got: f64,
    #[serde(default)]
    path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    key: String,
    id: String,
    name: String,
    state: String,
    #[serde(default)]
    error: String,
    bytes: f64,
    total: f64,
    #[serde(default)]
    update: bool,
    dl_dir: PathBuf,
    install_dir: PathBuf,
    files: Vec<JobFile>,
    #[serde(skip)]
    speed: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Owned {
    pub id: String,
    pub title: String,
}

pub struct Gog {
    dir: PathBuf,
    auth: Mutex<Option<Auth>>,
    jobs: Mutex<Vec<Job>>,
    owned: Mutex<(Vec<Owned>, Option<Instant>)>,
    refreshing: AtomicBool,
    worker: AtomicBool,
    /// Pause ou annulation du téléchargement en cours
    stop: Mutex<Option<Arc<AtomicBool>>>,
}

pub fn installed(dir: &Path, id: &str) -> bool {
    dir.join(format!("goggame-{id}.info")).exists()
}

impl Gog {
    pub fn new(dir: &Path) -> Self {
        let auth = std::fs::read(dir.join("gog-auth.dpapi"))
            .ok()
            .and_then(|b| windows::unprotect(&b))
            .and_then(|b| serde_json::from_slice(&b).ok());
        // Les téléchargements interrompus (launcher fermé) reprennent en pause ; ceux déjà installés disparaissent
        let jobs: Vec<Job> = std::fs::read(dir.join("gog-queue.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let jobs = jobs
            .into_iter()
            .filter(|j| {
                let done = installed(&j.install_dir, &j.id);
                if done {
                    let _ = std::fs::remove_dir_all(&j.dl_dir);
                }
                !done
            })
            .map(|j| Job {
                state: if j.state == "error" {
                    "error".into()
                } else {
                    "paused".into()
                },
                ..j
            })
            .collect();
        let owned = std::fs::read(dir.join("gog-owned.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            dir: dir.to_path_buf(),
            auth: Mutex::new(auth),
            jobs: Mutex::new(jobs),
            owned: Mutex::new((owned, None)),
            refreshing: AtomicBool::new(false),
            worker: AtomicBool::new(false),
            stop: Mutex::new(None),
        }
    }

    // ---------- Compte ----------
    fn write_auth(&self, a: Option<Auth>) {
        let file = self.dir.join("gog-auth.dpapi");
        match &a {
            Some(a) => {
                if let Some(enc) = serde_json::to_vec(a)
                    .ok()
                    .and_then(|b| windows::protect(&b))
                {
                    if let Err(e) = std::fs::write(&file, enc) {
                        eprintln!("GOG : jeton non enregistré : {e}");
                    }
                }
            }
            None => {
                let _ = std::fs::remove_file(&file);
            }
        }
        if let Ok(mut cur) = self.auth.lock() {
            *cur = a;
        }
    }

    pub fn connected(&self) -> bool {
        self.auth.lock().is_ok_and(|a| a.is_some())
    }

    pub fn status(&self, install_dir: &Path) -> Value {
        let a = self.auth.lock().ok().and_then(|a| a.clone());
        json!({ "connected": a.is_some(), "username": a.map(|a| a.username).unwrap_or_default(), "dir": install_dir })
    }

    pub fn auth_url() -> String {
        format!("https://auth.gog.com/auth?client_id={CLIENT_ID}&redirect_uri={}&response_type=code&layout=client2", percent_encoding::utf8_percent_encode(REDIRECT, percent_encoding::NON_ALPHANUMERIC))
    }

    fn token_request(params: &[(&str, &str)]) -> Result<Auth, String> {
        let mut req = agent(30)
            .get("https://auth.gog.com/token")
            .query("client_id", CLIENT_ID)
            .query("client_secret", CLIENT_SECRET);
        for (k, v) in params {
            req = req.query(*k, *v);
        }
        let mut r = req.call().map_err(|e| format!("GOG injoignable : {e}"))?;
        if !r.status().is_success() {
            return Err(format!(
                "GOG a refusé la connexion (HTTP {})",
                r.status().as_u16()
            ));
        }
        let j: Value = r
            .body_mut()
            .read_json()
            .map_err(|_| "Réponse de GOG inattendue")?;
        let access = j["access_token"]
            .as_str()
            .ok_or("Réponse de GOG inattendue")?
            .to_string();
        Ok(Auth {
            access,
            refresh: j["refresh_token"].as_str().unwrap_or("").into(),
            expires: now_ms() + j["expires_in"].as_i64().unwrap_or(3600) * 1000 - 60_000,
            username: String::new(),
        })
    }

    fn token(&self) -> Result<String, String> {
        let a = self
            .auth
            .lock()
            .ok()
            .and_then(|a| a.clone())
            .ok_or("Connecte ton compte GOG")?;
        if now_ms() < a.expires {
            return Ok(a.access);
        }
        match Self::token_request(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &a.refresh),
        ]) {
            Ok(t) => {
                let access = t.access.clone();
                self.write_auth(Some(Auth {
                    username: a.username,
                    ..t
                }));
                Ok(access)
            }
            Err(e) if e.contains("HTTP 4") => {
                self.write_auth(None);
                Err("Ta connexion GOG a expiré, reconnecte-toi".into())
            }
            Err(e) => Err(e),
        }
    }

    fn api(&self, url: &str) -> Result<Value, String> {
        let mut r = agent(30)
            .get(url)
            .header("Authorization", &format!("Bearer {}", self.token()?))
            .call()
            .map_err(|e| format!("GOG injoignable : {e}"))?;
        if !r.status().is_success() {
            return Err(format!("GOG indisponible (HTTP {})", r.status().as_u16()));
        }
        r.body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_json()
            .map_err(|e| e.to_string())
    }

    pub fn finish_login(&self, code: &str) -> Result<(), String> {
        let t = Self::token_request(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", REDIRECT),
        ])?;
        self.write_auth(Some(t.clone()));
        let username = self
            .api(&format!("{EMBED}/userData.json"))
            .ok()
            .and_then(|u| u["username"].as_str().map(String::from))
            .unwrap_or_default();
        self.write_auth(Some(Auth { username, ..t }));
        if let Ok(mut o) = self.owned.lock() {
            o.1 = None;
        }
        Ok(())
    }

    /// Connexion dans le navigateur : on accepte l'adresse finale entière ou juste le code.
    pub fn code_from_pasted(text: &str) -> Result<String, String> {
        let s = text.trim();
        let from_url = tauri::Url::parse(s).ok().and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| v.into_owned())
        });
        let bare = (s.len() >= 20
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then(|| s.to_string());
        from_url.or(bare).ok_or_else(|| {
            "Colle l’adresse complète de la page GOG affichée après la connexion".into()
        })
    }

    pub fn logout(&self) {
        self.write_auth(None);
        if let Ok(mut o) = self.owned.lock() {
            *o = (Vec::new(), None);
        }
        let _ = std::fs::remove_file(self.dir.join("gog-owned.json"));
    }

    // ---------- Bibliothèque ----------
    /// Jeux Windows du compte : la dernière liste connue tout de suite, rafraîchie en fond si besoin.
    pub fn owned_games(&self, app: &AppHandle) -> Vec<Owned> {
        if !self.connected() {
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
                let gog = &app.state::<crate::state::AppState>().gog;
                let result = gog.fetch_owned();
                gog.refreshing.store(false, Ordering::SeqCst);
                if let Ok(new) = result {
                    let changed = gog.owned.lock().map(|mut o| {
                        let changed =
                            serde_json::to_string(&o.0).ok() != serde_json::to_string(&new).ok();
                        *o = (new.clone(), Some(Instant::now()));
                        changed
                    });
                    if changed.unwrap_or(false) {
                        let _ = crate::prefs::write_atomic(
                            &gog.dir.join("gog-owned.json"),
                            &json!(new),
                        );
                        let _ = tauri::Emitter::emit(&app, "library-changed", ());
                    }
                }
            });
        }
        list
    }

    fn fetch_owned(&self) -> Result<Vec<Owned>, String> {
        let mut out = Vec::new();
        let (mut page, mut pages) = (1, 1);
        while page <= pages && page <= 50 {
            let j = self.api(&format!(
                "{EMBED}/account/getFilteredProducts?mediaType=1&sortBy=title&page={page}"
            ))?;
            pages = j["totalPages"].as_i64().unwrap_or(1);
            for p in j["products"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["worksOn"]["Windows"] == true)
            {
                if let Some(id) = p["id"].as_i64() {
                    out.push(Owned {
                        id: id.to_string(),
                        title: p["title"].as_str().unwrap_or("").to_string(),
                    });
                }
            }
            page += 1;
        }
        Ok(out)
    }

    /// Fichiers de l'installateur Windows (français, sinon anglais) du jeu et de ses DLC possédés.
    fn installer_files(&self, id: &str) -> Result<(String, Vec<JobFile>), String> {
        let d = self.api(&format!("{EMBED}/account/gameDetails/{id}.json"))?;
        // GOG renvoie une liste vide quand le jeu n'est pas sur le compte connecté
        let title = d["title"]
            .as_str()
            .filter(|_| d.is_object())
            .ok_or("Ce jeu n’est pas sur ton compte GOG")?
            .to_string();
        let pick = |downloads: &Value| -> Vec<Value> {
            let langs: Vec<&Value> = downloads
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| x[1]["windows"].as_array().is_some_and(|w| !w.is_empty()))
                .collect();
            let lang = |pat: &str| {
                langs
                    .iter()
                    .find(|l| {
                        l[0].as_str()
                            .is_some_and(|n| n.to_lowercase().contains(pat))
                    })
                    .copied()
            };
            lang("fran")
                .or_else(|| lang("english"))
                .or_else(|| langs.first().copied())
                .and_then(|l| l[1]["windows"].as_array().cloned())
                .unwrap_or_default()
        };
        let file = |f: &Value, name: &str, group: u32| JobFile {
            url: f["manualUrl"].as_str().unwrap_or("").into(),
            size: size_of(f["size"].as_str().unwrap_or("")),
            name: name.into(),
            group,
            done: false,
            got: 0.0,
            path: None,
        };
        let base = pick(&d["downloads"]);
        if base.is_empty() {
            return Err("Pas d’installateur Windows pour ce jeu".into());
        }
        let mut files: Vec<JobFile> = base
            .iter()
            .map(|f| file(f, f["name"].as_str().unwrap_or(&title), 0))
            .collect();
        for (i, dlc) in d["dlcs"].as_array().into_iter().flatten().enumerate() {
            for f in pick(&dlc["downloads"]) {
                files.push(file(&f, dlc["title"].as_str().unwrap_or(""), i as u32 + 1));
            }
        }
        Ok((title, files))
    }

    // ---------- File de téléchargement ----------
    pub fn list(&self) -> Vec<DownloadView> {
        self.jobs
            .lock()
            .map(|jobs| {
                jobs.iter()
                    .map(|j| {
                        let total = j.total.max(1.0);
                        DownloadView {
                            key: j.key.clone(),
                            name: j.name.clone(),
                            store: "gog",
                            phase: j.state.clone(),
                            error: j.error.clone(),
                            kind: if j.update { "update" } else { "install" },
                            bytes: j.bytes,
                            total: j.total,
                            progress: if j.state == "installing" {
                                1.0
                            } else {
                                (j.bytes / total).min(1.0)
                            },
                            remaining: (j.total - j.bytes).max(0.0),
                            active: j.state == "downloading" || j.state == "installing",
                            speed: j.speed,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn save(&self, jobs: &[Job]) {
        if let Ok(v) = serde_json::to_value(jobs) {
            let _ = crate::prefs::write_atomic(&self.dir.join("gog-queue.json"), &v);
        }
    }

    fn with_jobs<T>(&self, f: impl FnOnce(&mut Vec<Job>) -> T) -> Option<T> {
        let mut jobs = self.jobs.lock().ok()?;
        let out = f(&mut jobs);
        self.save(&jobs);
        Some(out)
    }

    pub fn enqueue(
        &self,
        app: &AppHandle,
        id: &str,
        name: &str,
        root: &Path,
        update_dir: Option<PathBuf>,
    ) -> Result<(), String> {
        if !id.chars().all(|c| c.is_ascii_digit()) {
            return Err("Identifiant GOG invalide".into());
        }
        let key = format!("gog:{id}");
        let requeued = self.with_jobs(|jobs| match jobs.iter_mut().find(|j| j.key == key) {
            Some(j) if j.state != "downloading" && j.state != "installing" => {
                j.state = "queued".into();
                j.error.clear();
                true
            }
            Some(_) => true,
            None => false,
        });
        if requeued == Some(true) {
            self.spawn_worker(app);
            return Ok(());
        }
        let (title, files) = self.installer_files(id)?;
        let total: f64 = files.iter().map(|f| f.size).sum();
        std::fs::create_dir_all(root).map_err(|e| format!("Dossier {} : {e}", root.display()))?;
        // Installateur + jeu installé : il faut environ deux fois la taille
        let need = total * if update_dir.is_some() { 1.1 } else { 2.1 };
        if super::free_space(root).is_some_and(|free| (free as f64) < need) {
            return Err(format!(
                "Pas assez de place : il faut environ {} Go",
                (need / 1e9).ceil()
            ));
        }
        let title = if name.is_empty() {
            title
        } else {
            name.to_string()
        };
        let job = Job {
            key,
            id: id.into(),
            state: "queued".into(),
            error: String::new(),
            bytes: 0.0,
            total,
            update: update_dir.is_some(),
            dl_dir: root.join(".clre-downloads").join(id),
            install_dir: update_dir.unwrap_or_else(|| root.join(safe_name(&title))),
            name: title,
            files,
            speed: 0.0,
        };
        self.with_jobs(|jobs| jobs.push(job));
        self.spawn_worker(app);
        super::emit(app, true);
        Ok(())
    }

    pub fn pause(&self, app: &AppHandle, key: &str) {
        self.stop_if_current(key);
        self.with_jobs(|jobs| {
            if let Some(j) = jobs
                .iter_mut()
                .find(|j| j.key == key && j.state != "installing")
            {
                j.state = "paused".into();
                j.speed = 0.0;
            }
        });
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
        let removed = self.with_jobs(|jobs| {
            let i = jobs
                .iter()
                .position(|j| j.key == key && j.state != "installing")?;
            Some(jobs.remove(i))
        });
        if let Some(Some(j)) = removed {
            self.stop_if_current(key);
            let _ = std::fs::remove_dir_all(&j.dl_dir);
        }
        super::emit(app, true);
    }

    fn stop_if_current(&self, key: &str) {
        let running = self.jobs.lock().is_ok_and(|jobs| {
            jobs.iter()
                .any(|j| j.key == key && j.state == "downloading")
        });
        if running {
            if let Some(flag) = self.stop.lock().ok().and_then(|s| s.clone()) {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    fn spawn_worker(&self, app: &AppHandle) {
        if self.worker.swap(true, Ordering::SeqCst) {
            return; // un travail tourne déjà : il prendra la suite
        }
        let app = app.clone();
        std::thread::Builder::new()
            .name("gog-telechargements".into())
            .spawn(move || {
                let gog = &app.state::<crate::state::AppState>().gog;
                while let Some(key) = gog.next_queued() {
                    let stop = Arc::new(AtomicBool::new(false));
                    if let Ok(mut s) = gog.stop.lock() {
                        *s = Some(stop.clone());
                    }
                    let result = gog.run(&app, &key, &stop);
                    if stop.load(Ordering::SeqCst) {
                        continue; // pause ou annulation : l'état est déjà à jour
                    }
                    match result {
                        Ok(name) => super::done(&app, &name),
                        Err(e) => {
                            gog.with_jobs(|jobs| {
                                if let Some(j) = jobs.iter_mut().find(|j| j.key == key) {
                                    j.state = "error".into();
                                    j.error = e;
                                    j.speed = 0.0;
                                }
                            });
                            super::emit(&app, true);
                        }
                    }
                }
                gog.worker.store(false, Ordering::SeqCst);
            })
            .ok();
    }

    fn next_queued(&self) -> Option<String> {
        self.with_jobs(|jobs| {
            let j = jobs.iter_mut().find(|j| j.state == "queued")?;
            j.state = "downloading".into();
            Some(j.key.clone())
        })
        .flatten()
    }

    fn job(&self, key: &str) -> Option<Job> {
        self.jobs
            .lock()
            .ok()?
            .iter()
            .find(|j| j.key == key)
            .cloned()
    }

    /// Télécharge les fichiers manquants, puis lance les installateurs. Renvoie le nom du jeu.
    fn run(&self, app: &AppHandle, key: &str, stop: &AtomicBool) -> Result<String, String> {
        let job = self.job(key).ok_or("Téléchargement retiré")?;
        std::fs::create_dir_all(&job.dl_dir).map_err(|e| e.to_string())?;
        for i in 0..job.files.len() {
            if self.job(key).is_some_and(|j| j.files[i].done) {
                continue;
            }
            self.download(app, key, i, stop)?;
            if stop.load(Ordering::SeqCst) {
                return Ok(String::new());
            }
            self.with_jobs(|jobs| {
                if let Some(j) = jobs.iter_mut().find(|j| j.key == key) {
                    j.files[i].done = true;
                }
            });
        }
        self.with_jobs(|jobs| {
            if let Some(j) = jobs.iter_mut().find(|j| j.key == key) {
                j.state = "installing".into();
                j.speed = 0.0;
            }
        });
        super::emit(app, true);
        let job = self.job(key).ok_or("Téléchargement retiré")?;
        // Un installateur par groupe (jeu puis DLC) : le premier .exe du groupe, les .bin l'accompagnent
        let mut groups: Vec<u32> = job.files.iter().map(|f| f.group).collect();
        groups.dedup();
        let setups: Vec<PathBuf> = groups
            .iter()
            .filter_map(|g| {
                job.files
                    .iter()
                    .filter(|f| f.group == *g)
                    .filter_map(|f| f.path.clone())
                    .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
            })
            .collect();
        if setups.is_empty() {
            return Err("Installateur introuvable dans le téléchargement".into());
        }
        super::elevated::install(&job.install_dir, &setups, &job.id)?;
        let _ = std::fs::remove_dir_all(&job.dl_dir);
        self.with_jobs(|jobs| jobs.retain(|j| j.key != key));
        Ok(job.name)
    }

    fn download(
        &self,
        app: &AppHandle,
        key: &str,
        i: usize,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let job = self.job(key).ok_or("Téléchargement retiré")?;
        let f = &job.files[i];
        let have = f
            .path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map_or(0, |m| m.len());
        let mut req = agent(60)
            .get(&format!("{EMBED}{}", f.url))
            .header("Authorization", &format!("Bearer {}", self.token()?));
        if have > 0 {
            req = req.header("Range", &format!("bytes={have}-"));
        }
        let r = req
            .call()
            .map_err(|e| format!("Téléchargement interrompu : {e}"))?;
        let status = r.status().as_u16();
        // 416 : le fichier était déjà complet (arrêt juste avant de le noter « fini »)
        if status == 416 && have > 0 {
            self.update_file(key, i, |j, f| {
                j.total += have as f64 - f.size;
                j.bytes += have as f64 - f.got;
                f.size = have as f64;
                f.got = have as f64;
            });
            return Ok(());
        }
        if !(200..300).contains(&status) {
            return Err(format!("Téléchargement refusé par GOG (HTTP {status})"));
        }
        let partial = status == 206;
        // Le lien GOG redirige vers le CDN ; le nom du fichier est dans l'adresse finale
        let path = f.path.clone().unwrap_or_else(|| {
            let last = r
                .get_uri()
                .path()
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            let decoded = percent_encoding::percent_decode_str(&last)
                .decode_utf8_lossy()
                .to_string();
            job.dl_dir.join(if decoded.is_empty() {
                format!("setup-{}.exe", job.id)
            } else {
                safe_name(&decoded)
            })
        });
        let len = r
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let start = if partial { have as f64 } else { 0.0 };
        self.update_file(key, i, |j, f| {
            if len > 0.0 {
                j.total += start + len - f.size; // la vraie taille remplace l'estimation
                f.size = start + len;
            }
            j.bytes += start - f.got;
            f.got = start;
            f.path = Some(path.clone());
        });
        let mut out = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(partial)
            .truncate(!partial)
            .open(&path)
            .map_err(|e| format!("Écriture impossible : {e}"))?;
        let mut body = r.into_body().into_with_config().limit(u64::MAX).reader();
        let mut buf = vec![0u8; 256 * 1024];
        let (mut window_start, mut window_bytes) = (Instant::now(), 0usize);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let n = body
                .read(&mut buf)
                .map_err(|e| format!("Téléchargement interrompu : {e}"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])
                .map_err(|e| format!("Écriture impossible : {e}"))?;
            window_bytes += n;
            let elapsed = window_start.elapsed();
            if elapsed >= Duration::from_secs(1) {
                let speed = window_bytes as f64 / elapsed.as_secs_f64();
                let added = window_bytes as f64;
                self.update_file_quiet(key, i, |j, f| {
                    f.got += added;
                    j.bytes += added;
                    j.speed = speed;
                });
                (window_start, window_bytes) = (Instant::now(), 0);
                super::emit(app, false);
            }
        }
        let added = window_bytes as f64;
        self.update_file(key, i, |j, f| {
            f.got += added;
            j.bytes += added;
        });
        Ok(())
    }

    fn update_file(&self, key: &str, i: usize, f: impl FnOnce(&mut Job, &mut JobFile)) {
        self.with_jobs(|jobs| Self::apply(jobs, key, i, f));
    }

    /// Mise à jour en mémoire seulement (progression pendant le téléchargement)
    fn update_file_quiet(&self, key: &str, i: usize, f: impl FnOnce(&mut Job, &mut JobFile)) {
        if let Ok(mut jobs) = self.jobs.lock() {
            Self::apply(&mut jobs, key, i, f);
        }
    }

    fn apply(jobs: &mut [Job], key: &str, i: usize, f: impl FnOnce(&mut Job, &mut JobFile)) {
        if let Some(j) = jobs.iter_mut().find(|j| j.key == key) {
            if i < j.files.len() {
                let mut file = j.files[i].clone();
                f(j, &mut file);
                j.files[i] = file;
            }
        }
    }
}

/// « 1.2 GB » → octets (estimation donnée par GOG, remplacée par la vraie taille au téléchargement)
fn size_of(s: &str) -> f64 {
    let s = s.replace(',', ".");
    let mut parts = s.split_whitespace();
    let n: f64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0.0);
    let unit = parts.next().unwrap_or("B").to_uppercase();
    n * match unit.as_str() {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_le_code_colle() {
        assert_eq!(
            Gog::code_from_pasted(
                "https://embed.gog.com/on_login_success?origin=client&code=abcDEF123_-xyz456789"
            )
            .unwrap(),
            "abcDEF123_-xyz456789"
        );
        assert!(Gog::code_from_pasted("pas un code").is_err());
    }

    #[test]
    fn convertit_les_tailles() {
        assert_eq!(size_of("1.5 GB"), 1.5e9);
        assert_eq!(size_of("700 KB"), 700e3);
    }
}
