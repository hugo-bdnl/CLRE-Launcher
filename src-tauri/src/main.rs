//! CLRE-Launcher, cœur Rust (Tauri 2 + WebView2).
//! Différence clé avec la version Electron : fermer la fenêtre DÉTRUIT la vue web. Dans la barre
//! des tâches, il ne reste que ce petit processus (quelques Mo) qui surveille les jeux lancés.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(test)]
mod bench;
mod commands;
mod game;
mod install;
mod install_commands;
mod launch;
mod library;
mod page_commands;
mod pages;
mod platforms;
mod prefs;
mod processes;
mod running;
mod sessions;
mod state;
mod steam;
mod themes;
mod window;

use std::borrow::Cow;
use tauri::http::{Request, Response};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, RunEvent};

fn main() {
    // Relancé en administrateur pour installer ou désinstaller un jeu GOG : on fait juste ça
    if let Some(code) = install::elevated::run_from_args() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().collect();
    // Lancé par un raccourci de jeu : on démarre dans la barre des tâches et on lance le jeu
    let play = pages::manage::play_arg(&args);
    let start_hidden = play.is_some() || args.iter().any(|a| a == "--hidden");
    let app = tauri::Builder::default()
        // Une seule instance : un second lancement (raccourci, double-clic) passe la main à la première
        .plugin(tauri_plugin_single_instance::init(
            |app, argv, _cwd| match pages::manage::play_arg(&argv) {
                Some(key) => play_from_shortcut(app.clone(), key),
                None => window::show_main(app),
            },
        ))
        .plugin(tauri_plugin_dialog::init())
        .manage(state::AppState::new())
        .register_uri_scheme_protocol("steamart", |ctx, req| {
            serve_steam_art(ctx.app_handle(), &req)
        })
        .register_uri_scheme_protocol("clre-theme", |ctx, req| {
            serve_theme_file(ctx.app_handle(), &req)
        })
        .invoke_handler(tauri::generate_handler![
            commands::library,
            commands::game_action,
            commands::open_store_home,
            commands::open_url,
            commands::open_folder,
            commands::prefs_get,
            commands::prefs_set,
            commands::local_get,
            commands::local_set,
            commands::themes_list,
            commands::themes_set,
            commands::themes_reset,
            commands::themes_open_folder,
            commands::app_version,
            commands::fullscreen,
            commands::log_js_error,
            install_commands::downloads,
            install_commands::gog_status,
            install_commands::gog_login,
            install_commands::gog_login_browser,
            install_commands::gog_login_code,
            install_commands::gog_logout,
            install_commands::gog_pause,
            install_commands::gog_resume,
            install_commands::gog_cancel,
            install_commands::gog_pick_dir,
            install_commands::epic_status,
            install_commands::epic_login,
            install_commands::epic_login_browser,
            install_commands::epic_login_code,
            install_commands::epic_logout,
            install_commands::epic_pause,
            install_commands::epic_resume,
            install_commands::epic_cancel,
            install_commands::epic_pick_dir,
            install_commands::epic_install_egl,
            page_commands::sessions,
            page_commands::journal,
            page_commands::disks,
            page_commands::screenshots,
            page_commands::screenshots_all,
            page_commands::open_screenshot,
            page_commands::news,
            page_commands::news_home,
            page_commands::achievements,
            page_commands::workshop,
            page_commands::open_mod,
            page_commands::showcase,
            page_commands::store_details,
            page_commands::pc_specs,
            page_commands::howlong,
            page_commands::pick_exe,
            page_commands::pick_image,
            page_commands::pick_folder,
            page_commands::add_custom,
            page_commands::remove_custom,
            page_commands::get_launch_opts,
            page_commands::set_launch_opts,
            page_commands::set_cover,
            page_commands::reset_cover,
            page_commands::create_shortcut,
        ])
        .setup(move |app| {
            build_tray(app.handle())?;
            running::spawn_watcher(app.handle().clone());
            if !start_hidden {
                window::show_main(app.handle());
            }
            if let Some(key) = play.clone() {
                play_from_shortcut(app.handle().clone(), key);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("démarrage de CLRE-Launcher");

    app.run(|_app, event| {
        // Dernière fenêtre fermée : on reste dans la barre des tâches (seul « Quitter » arrête l'appli)
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}

/// Lance un jeu demandé par un raccourci du Bureau (la bibliothèque est lue si besoin).
fn play_from_shortcut(app: tauri::AppHandle, key: String) {
    std::thread::spawn(move || {
        if app.state::<state::AppState>().game(&key).is_none() {
            if let Err(e) = library::build(&app) {
                eprintln!("Raccourci : {e}");
            }
        }
        let r = commands::do_action(&app, &key, "play", None);
        if let Some(e) = r["error"].as_str() {
            eprintln!("Raccourci {key} : {e}");
        }
    });
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Ouvrir CLRE-Launcher", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("CLRE-Launcher")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => window::show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                window::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn respond(body: Option<(Vec<u8>, &'static str)>) -> Response<Cow<'static, [u8]>> {
    let builder = Response::builder().header("Access-Control-Allow-Origin", "*");
    match body {
        Some((bytes, mime)) => builder
            .header("Content-Type", mime)
            .header("Cache-Control", "max-age=86400")
            .body(Cow::Owned(bytes)),
        None => builder.status(404).body(Cow::Borrowed(&[][..])),
    }
    .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

fn serve_steam_art(app: &tauri::AppHandle, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let st = app.state::<state::AppState>();
    let steam_path = st.steam_path();
    let allowed = steam::art::allowed_dirs(
        steam_path.as_deref(),
        st.steam_account().as_deref(),
        &st.data_dir,
    );
    let file = steam::art::resolve(req.uri().path(), &allowed);
    respond(file.and_then(|(path, mime)| std::fs::read(path).ok().map(|b| (b, mime))))
}

fn serve_theme_file(
    app: &tauri::AppHandle,
    req: &Request<Vec<u8>>,
) -> Response<Cow<'static, [u8]>> {
    let st = app.state::<state::AppState>();
    let assets = |p: &str| state::asset(app, p);
    respond(st.themes.resolve(req.uri().path(), &assets))
}
