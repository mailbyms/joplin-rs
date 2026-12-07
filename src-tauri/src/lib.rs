// Without `custom-protocol`, Tauri treats the binary as a dev build and points
// the WebView at `devUrl` (http://localhost:1420), which is not running when the
// exe is launched directly. Fail loudly at compile time instead of shipping a
// broken binary that only shows "localhost refused to connect".
#[cfg(all(not(debug_assertions), dev))]
compile_error!(
    "release builds must enable the `custom-protocol` feature so the frontend is embedded; \
     run `npm run build:app` (or `cargo build --release --features custom-protocol`)"
);

mod commands;
mod db;
mod error;
mod markdown;
mod model;
mod outline;
mod paths;
#[cfg(windows)]
mod print;
#[cfg(target_os = "macos")]
mod print_macos;
mod search;
mod state;
mod sync;

use std::{fs, fs::OpenOptions, io::Write};

use tauri::{Emitter, Manager};

use state::AppState;

/// Append a line to `startup.log` inside our own data directory and to stderr.
/// Useful to diagnose a blank window when the exe is launched by double click
/// (no console attached).
pub(crate) fn startup_log(msg: &str) {
    let line = format!("[{}] {}\n", chrono::Utc::now().to_rfc3339(), msg);
    eprint!("{line}");
    let path = paths::log_path();
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_ok() {
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

pub fn run() {
    startup_log(&format!(
        "app data dir: {} ({} override={})",
        paths::data_dir().display(),
        paths::DATA_DIR_ENV,
        std::env::var_os(paths::DATA_DIR_ENV).is_some()
    ));
    startup_log(&format!(
        "startup mode: {} (custom-protocol={})",
        if cfg!(dev) {
            "DEV / external Vite dev server"
        } else {
            "PRODUCTION / frontend embedded"
        },
        !cfg!(dev)
    ));
    let app_state = match AppState::init() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[joplin-rs] profile 初始化失败（可在界面中重新指定）: {e}");
            AppState::fallback(&e)
        }
    };

    tauri::Builder::default()
        // Only one copy of the app may run at a time. A second launch hands
        // its command line to the running instance and exits; we bring that
        // instance's window forward so the user sees where it went.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            startup_log(&format!(
                "single-instance: second launch redirected ({} args, cwd={})",
                args.len(),
                cwd
            ));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                match window.url() {
                    Ok(url) => startup_log(&format!("initial webview url: {url}")),
                    Err(e) => startup_log(&format!("initial webview url unavailable: {e}")),
                }
                // Native menu bar so the app has the same discoverable entry
                // points as Joplin's Tools > Synchronise. This must be an
                // APP-WIDE menu: `WebviewWindow::set_menu` is a no-op on macOS
                // (Tauri documents it as unsupported there), which used to
                // leave the Mac build with no menu bar at all while the log
                // still claimed "installed". `App::set_menu` works on both
                // platforms: Windows/Linux attach it to the window, macOS sets
                // NSApplication.mainMenu.
                let menu_result = (|| -> tauri::Result<()> {
                    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
                    let m = app.app_handle();

                    // All menu ids are stable across platforms: the frontend
                    // routes them through `menu://action` and must not change.
                    let new_note = MenuItem::with_id(
                        m,
                        "file_new_note",
                        "新建笔记",
                        true,
                        None::<&str>,
                    )?;

                    // View > Mode: raw Markdown source and the WYSIWYG editor.
                    // The WYSIWYG entry is labelled "打字机" in the UI, but the
                    // action id stays `view_wysiwyg` so the behaviour is the
                    // same one the frontend already handles.
                    let view_source =
                        MenuItem::with_id(m, "view_source", "源码", true, None::<&str>)?;
                    let view_wysiwyg =
                        MenuItem::with_id(m, "view_wysiwyg", "打字机", true, None::<&str>)?;

                    let sync_now = MenuItem::with_id(
                        m,
                        "tools_sync_now",
                        "立即同步",
                        true,
                        None::<&str>,
                    )?;
                    let sync_preview = MenuItem::with_id(
                        m,
                        "tools_sync_preview",
                        "同步预演（不写入）",
                        true,
                        None::<&str>,
                    )?;
                    let sync_settings = MenuItem::with_id(
                        m,
                        "tools_sync_settings",
                        "同步设置…",
                        true,
                        None::<&str>,
                    )?;
                    // No "import from the local Joplin profile" entry: WebDAV
                    // is the only data source, so a sync is the only way data
                    // enters this application.
                    let sep = PredefinedMenuItem::separator(m)?;
                    let tools_menu = Submenu::with_items(
                        m,
                        "工具",
                        true,
                        &[&sync_now, &sync_preview, &sep, &sync_settings],
                    )?;

                    let about =
                        MenuItem::with_id(m, "help_about", "关于 Joplin RS", true, None::<&str>)?;

                    #[cfg(target_os = "macos")]
                    let menu = {
                        // macOS: the first submenu is the app menu (shown as
                        // "Joplin RS" next to the Apple icon). AppKit expects
                        // About and Quit to live there, not under 文件/帮助.
                        // Keep our own ids so the existing frontend handlers
                        // still drive the custom About dialog and clean exit.
                        let app_sep1 = PredefinedMenuItem::separator(m)?;
                        let services = PredefinedMenuItem::services(m, None)?;
                        let app_sep2 = PredefinedMenuItem::separator(m)?;
                        let quit = MenuItem::with_id(
                            m,
                            "file_quit",
                            "退出 Joplin RS",
                            true,
                            None::<&str>,
                        )?;
                        let app_menu = Submenu::with_items(
                            m,
                            "Joplin RS",
                            true,
                            &[&about, &app_sep1, &services, &app_sep2, &quit],
                        )?;
                        let file_menu = Submenu::with_items(m, "文件", true, &[&new_note])?;
                        let view_menu =
                            Submenu::with_items(m, "视图", true, &[&view_source, &view_wysiwyg])?;
                        Menu::with_items(
                            m,
                            &[&app_menu, &file_menu, &view_menu, &tools_menu],
                        )?
                    };

                    #[cfg(not(target_os = "macos"))]
                    let menu = {
                        let quit = MenuItem::with_id(
                            m,
                            "file_quit",
                            "退出(&Q)",
                            true,
                            None::<&str>,
                        )?;
                        let file_sep = PredefinedMenuItem::separator(m)?;
                        let file_menu = Submenu::with_items(
                            m,
                            "文件(&F)",
                            true,
                            &[&new_note, &file_sep, &quit],
                        )?;
                        let view_menu = Submenu::with_items(
                            m,
                            "视图(&V)",
                            true,
                            &[&view_source, &view_wysiwyg],
                        )?;
                        let help_menu =
                            Submenu::with_items(m, "帮助(&H)", true, &[&about])?;
                        Menu::with_items(
                            m,
                            &[&file_menu, &view_menu, &tools_menu, &help_menu],
                        )?
                    };

                    // App-level: on Windows/Linux this also assigns the menu
                    // to every window that has no explicit menu of its own.
                    app.set_menu(menu)?;
                    Ok(())
                })();
                if let Err(e) = menu_result {
                    startup_log(&format!("native menu unavailable: {e}"));
                } else {
                    #[cfg(target_os = "macos")]
                    startup_log("native menu installed (Joplin RS / 文件 / 视图 / 工具)");
                    #[cfg(not(target_os = "macos"))]
                    startup_log("native menu installed (文件 / 视图 / 工具 / 帮助)");
                }
            } else {
                startup_log("main webview window not found in setup");
            }
            app.on_menu_event(|app, event| {
                let _ = app.emit("menu://action", event.id().as_ref());
            });
            Ok(())
        })
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::get_config,
            commands::get_stats,
            commands::list_folders,
            commands::list_notes,
            commands::get_note,
            commands::render_note,
            commands::render_markdown,
            commands::save_note,
            commands::create_note,
            commands::move_note,
            commands::delete_note,
            commands::list_trash_notes,
            commands::get_trash_note,
            commands::restore_note,
            commands::permanently_delete_note,
            commands::empty_trash,
            commands::export_note_pdf,
            commands::create_folder,
            commands::rename_folder,
            commands::list_tags,
            commands::search_notes,
            commands::read_resource,
            commands::create_resource,
            commands::app_quit,
            commands::app_data_dir,
            commands::open_devtools,
            sync::sync_get_config,
            sync::sync_status,
            sync::sync_set_config,
            sync::sync_test,
            sync::sync_preview,
            sync::sync_run,
        ])
        .run(tauri::generate_context!())
        .expect("error while running joplin-rs");
}
