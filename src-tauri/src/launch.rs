//! Lancer, installer, désinstaller : chaque plateforme par son propre moyen (protocole de son
//! client, exécutable du jeu…). On ne lance jamais un programme qui ne vient pas de la bibliothèque.

use crate::game::Game;
use crate::platforms::epic;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

type Res = Result<(), String>;

fn open(uri: &str) -> Res {
    open::that_detached(uri).map_err(|e| format!("Ouverture impossible : {e}"))
}

fn search(site: &str, name: &str) -> Res {
    open(&format!(
        "{site}{}",
        utf8_percent_encode(name, NON_ALPHANUMERIC)
    ))
}

fn spawn(exe: &Path, args: &[String]) -> Res {
    Command::new(exe)
        .args(args)
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map(drop)
        .map_err(|e| format!("Lancement impossible : {e}"))
}

pub fn run(g: &Game, kind: &str, extra: Option<&str>) -> Res {
    let platform_id = g.platform_id.as_deref().unwrap_or("");
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    match (g.store, kind) {
        ("steam", _) => steam(g.appid.unwrap_or(0), kind, extra),
        ("epic", "play") => open(&epic::uri(g, "launch")),
        ("epic", "install") => open(&epic::uri(g, "install")),
        ("epic", "store") => search("https://store.epicgames.com/browse?q=", &g.name),
        ("epic", _) => open("com.epicgames.launcher://store/library"),
        ("gog", "play") if g.exe.is_some() => launch_exe(g, extra),
        ("gog", "store") => search("https://www.gog.com/fr/games?query=", &g.name),
        ("gog", _) => open(&format!("goggalaxy://openGameView/{}", enc(platform_id))),
        ("ubisoft", "store") => search("https://store.ubisoft.com/fr/search?q=", &g.name),
        ("ubisoft", _) => open(&format!("uplay://launch/{}/0", enc(platform_id))),
        ("ea", "store") => search("https://www.ea.com/fr-fr/games/library?q=", &g.name),
        ("ea", _) => open(&format!(
            "origin2://game/launch?offerIds={}",
            enc(platform_id)
        )),
        ("xbox", "store") => match &g.store_id {
            Some(id) => open(&format!("ms-windows-store://pdp/?productid={}", enc(id))),
            None => open(&format!(
                "ms-windows-store://search/?query={}",
                enc(&g.name)
            )),
        },
        ("xbox", "play") => match &g.aumid {
            Some(aumid) => spawn(
                Path::new("explorer.exe"),
                &[format!(r"shell:AppsFolder\{aumid}")],
            ),
            None => open("xbox://"),
        },
        ("xbox", _) => open("xbox://"),
        ("battlenet", "play") if g.bnet_exe.is_some() && g.bnet_code.is_some() => spawn(
            g.bnet_exe.as_deref().unwrap_or(Path::new("")),
            &[format!(
                "--exec=launch {}",
                g.bnet_code.as_deref().unwrap_or("")
            )],
        ),
        ("battlenet", "store") => search("https://shop.battle.net/fr-fr/search?q=", &g.name),
        ("battlenet", _) => open(&format!(
            "battlenet://{}",
            g.bnet_code.as_deref().unwrap_or("")
        )),
        ("riot", "play" | "install") if g.riot_client.is_some() => spawn(
            g.riot_client.as_deref().unwrap_or(Path::new("")),
            &[
                format!("--launch-product={platform_id}"),
                "--launch-patchline=live".into(),
            ],
        ),
        ("riot", _) => open("https://www.riotgames.com/fr"),
        ("amazon", "store") => search("https://gaming.amazon.com/search?q=", &g.name),
        ("amazon", "play") => open(&format!("amazon-games://play/{}", enc(platform_id))),
        ("amazon", _) => open("amazon-games://"),
        ("itch", "play") if g.exe.is_some() => launch_exe(g, extra),
        ("itch", "store") => search("https://itch.io/search?q=", &g.name),
        ("itch", _) => open(&format!("itch://games/{}", enc(platform_id))),
        ("custom", "play") => launch_exe(g, extra),
        _ => Err("Action pas disponible pour ce jeu".into()),
    }
}

fn steam(id: u32, kind: &str, extra: Option<&str>) -> Res {
    let uri = match kind {
        // Avec des arguments, Steam les transmet via steam://run/<id>//<args>/
        "play" => match extra.filter(|a| !a.trim().is_empty()) {
            Some(args) => format!(
                "steam://run/{id}//{}/",
                utf8_percent_encode(args, NON_ALPHANUMERIC)
            ),
            None => format!("steam://rungameid/{id}"),
        },
        "install" => format!("steam://install/{id}"),
        "uninstall" => format!("steam://uninstall/{id}"),
        "store" => format!("steam://store/{id}"),
        "details" => format!("steam://nav/games/details/{id}"),
        _ => return Err("Action inconnue".into()),
    };
    open(&uri)
}

/// Découpe une ligne d'arguments en respectant les guillemets : `-a "b c"` → [-a, b c].
pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut quoted, mut any) = (String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// Démarre un programme choisi par l'utilisateur (appli à ouvrir avant un jeu).
pub fn start_program(exe: &Path) -> Res {
    let g = Game {
        name: exe.to_string_lossy().to_string(),
        exe: Some(exe.to_path_buf()),
        ..Game::default()
    };
    launch_exe(&g, None)
}

/// Démarre l'exécutable d'un jeu : .exe directement, .lnk / .url comme un double-clic,
/// .bat / .cmd via cmd.exe (sans caractère qui permettrait d'enchaîner une autre commande).
fn launch_exe(g: &Game, extra: Option<&str>) -> Res {
    let exe = g
        .exe
        .as_deref()
        .filter(|e| e.is_absolute() && e.exists())
        .ok_or("Exécutable introuvable")?;
    let line = format!(
        "{} {}",
        g.args.as_deref().unwrap_or(""),
        extra.unwrap_or("")
    )
    .trim()
    .to_string();
    let ext = exe
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let dir = g
        .working_dir
        .as_deref()
        .filter(|d| d.is_dir())
        .or_else(|| exe.parent())
        .unwrap_or(Path::new("."));
    match ext.as_str() {
        "lnk" | "url" => open(&exe.to_string_lossy()),
        "bat" | "cmd" => {
            let file = exe.to_string_lossy();
            if line.contains(['&', '|', '<', '>', '^', '%']) || file.contains(['"', '%']) {
                return Err("Caractère non pris en charge dans les arguments".into());
            }
            Command::new("cmd.exe")
                .raw_arg(format!("/d /s /c \"\"{file}\" {line}\""))
                .current_dir(dir)
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map(drop)
                .map_err(|e| format!("Lancement impossible : {e}"))
        }
        "exe" => Command::new(exe)
            .args(split_args(&line))
            .current_dir(dir)
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map(drop)
            .map_err(|e| format!("Lancement impossible : {e}")),
        _ => Err("Ce type de fichier ne se lance pas".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::split_args;

    #[test]
    fn decoupe_les_arguments_entre_guillemets() {
        assert_eq!(
            split_args(r#"-windowed "C:\Mon dossier\cfg.ini"  -x"#),
            vec!["-windowed", r"C:\Mon dossier\cfg.ini", "-x"]
        );
        assert_eq!(split_args("  "), Vec::<String>::new());
    }
}
