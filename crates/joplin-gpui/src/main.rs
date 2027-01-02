#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod editor;
mod outline;
mod pdf;
mod rem;
mod resources;
mod roundtrip;
mod single;
mod startup;
mod syntax;
mod theme;
mod ui;

use app::AppView;
use gpui_kit::component::Root;
use gpui_kit::*;

gpui_kit::actions!(
    joplin,
    [
        NewNote,
        SaveAndSync,
        FocusSearch,
        ToggleMode,
        QuitApp,
        ViewSource,
        ViewWysiwyg,
        SyncNow,
        SyncPreview,
        SyncSettings,
        About,
    ]
);

fn build_menus() -> Vec<Menu> {
    vec![
        Menu::new("文件").items([
            MenuItem::action("新建笔记", NewNote),
            MenuItem::separator(),
            MenuItem::action("退出", QuitApp),
        ]),
        Menu::new("视图").items([
            MenuItem::action("源码", ViewSource),
            MenuItem::action("打字机", ViewWysiwyg),
        ]),
        Menu::new("工具").items([
            MenuItem::action("立即同步", SyncNow),
            MenuItem::action("同步预演（不写入）", SyncPreview),
            MenuItem::separator(),
            MenuItem::action("同步设置…", SyncSettings),
        ]),
        Menu::new("帮助").items([MenuItem::action("关于 Joplin RS", About)]),
    ]
}

/// Handles for the app's single window and root view, used by global action
/// listeners so menu items stay enabled regardless of the current focus node.
struct AppTargets {
    view: Entity<AppView>,
    window: AnyWindowHandle,
}

impl Global for AppTargets {}

/// GPUI enables/disables native macOS menu items via `is_action_available`,
/// which only walks the dispatch path from the focused node upward (plus
/// app-level action listeners). Because `AppView`'s `on_action` handlers live
/// on an inner div, the menus appear greyed out until focus happens to land
/// inside that subtree. Registering app-level listeners makes the actions
/// available everywhere; `App::on_action` runs in the bubble phase, so when
/// focus is inside `AppView` its own `on_action` handles the action first and
/// these listeners only run as a fallback.
///
/// The listener fires while the window is still taken out of `cx.windows` for
/// action dispatch, so `window.update` would fail here. Deferring to the end
/// of the current update cycle ensures the window has been put back.
fn register_global_actions(cx: &mut App) {
    fn bind<A: Action>(
        cx: &mut App,
        handler: fn(&mut AppView, &mut Window, &mut Context<AppView>),
    ) {
        cx.on_action(move |_: &A, cx: &mut App| {
            let Some(targets) = cx.try_global::<AppTargets>() else {
                return;
            };
            let view = targets.view.clone();
            let window = targets.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    view.update(cx, |app, cx| handler(app, window, cx));
                });
            });
        });
    }

    fn save_and_sync(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        app.flush_save(window, cx);
        app.sync_from_sidebar(window, cx);
    }

    fn focus_search(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        window.focus(&app.search_input.focus_handle(cx), cx);
    }

    fn toggle_mode(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        if !matches!(app.selection, app::Selection::Trash) {
            app.toggle_view_mode(window, cx);
        }
    }

    // Quit must also work if the window has already gone away: the stored
    // window handle is then stale and updating it fails. The view's quit
    // handler flushes pending edits before quitting; fall back to a direct
    // quit when it is unreachable.
    cx.on_action(|_: &QuitApp, cx: &mut App| {
        cx.defer(|cx| {
            let target = cx
                .try_global::<AppTargets>()
                .map(|targets| (targets.view.clone(), targets.window));
            let handled = target.is_some_and(|(view, window)| {
                window
                    .update(cx, |_, window, cx| {
                        view.update(cx, |app, cx| app.quit(window, cx));
                    })
                    .is_ok()
            });
            if !handled {
                cx.quit();
            }
        });
    });

    bind::<NewNote>(cx, AppView::new_note);
    bind::<SaveAndSync>(cx, save_and_sync);
    bind::<FocusSearch>(cx, focus_search);
    bind::<ToggleMode>(cx, toggle_mode);
    bind::<ViewSource>(cx, AppView::menu_view_source);
    bind::<ViewWysiwyg>(cx, AppView::menu_view_wysiwyg);
    bind::<SyncNow>(cx, AppView::menu_sync_now);
    bind::<SyncPreview>(cx, AppView::menu_sync_preview);
    bind::<SyncSettings>(cx, AppView::menu_sync_settings);
    bind::<About>(cx, AppView::menu_about);
}

/// Binds the app-level shortcuts.
///
/// macOS uses Command (⌘) for application shortcuts while Windows/Linux use
/// Ctrl. Registering `ctrl-*` on macOS means ⌘Q/⌘N/⌘S never match any action
/// and the native menu items also lose their ⌘ equivalents.
fn bind_app_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        cx.bind_keys([
            KeyBinding::new("cmd-n", NewNote, None),
            KeyBinding::new("cmd-s", SaveAndSync, None),
            KeyBinding::new("cmd-f", FocusSearch, None),
            KeyBinding::new("cmd-e", ToggleMode, None),
            KeyBinding::new("cmd-q", QuitApp, None),
        ]);
    }
    #[cfg(not(target_os = "macos"))]
    {
        cx.bind_keys([
            KeyBinding::new("ctrl-n", NewNote, None),
            KeyBinding::new("ctrl-s", SaveAndSync, None),
            KeyBinding::new("ctrl-f", FocusSearch, None),
            KeyBinding::new("ctrl-e", ToggleMode, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
        ]);
    }
}

fn main() {
    if single::already_running() {
        return;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            // This is a single-window app: closing the window (red title-bar
            // button or Cmd+W) should quit the app. GPUI's default keeps
            // macOS apps alive without windows after the last one closes.
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            gpui_kit::init(cx);
            // Built-in component text (e.g. the source editor's context menu)
            // follows the app's Chinese UI.
            gpui_kit::component::set_locale("zh-CN");
            markdown_editor::init(cx);
            syntax::install_text_defaults(cx);
            bind_app_keys(cx);
            #[cfg(target_os = "macos")]
            cx.set_menus(build_menus());
            register_global_actions(cx);
            // Windows/Linux: gpui's platform keeps native menus but does not
            // draw a menu bar; the in-app AppMenuBar reads these instead.
            #[cfg(not(target_os = "macos"))]
            {
                let owned = build_menus().into_iter().map(|m| m.owned()).collect();
                gpui_kit::component::global_state::GlobalState::global_mut(cx)
                    .set_app_menus(owned);
            }
            // Pick the initial size from the primary display's work area so
            // the window fits smaller screens and does not balloon on 4K ones.
            let work_area = cx
                .primary_display()
                .map(|d| d.visible_bounds().size)
                .unwrap_or(size(px(1440.), px(900.)));
            let window_size = startup::initial_window_size(work_area);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    window_size,
                    cx,
                ))),
                window_min_size: Some(size(
                    px(startup::MIN_W),
                    px(startup::MIN_H),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some("Joplin RS".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                let view = cx.new(|cx| AppView::new(window, cx));
                view.update(cx, |view, cx| view.boot(window, cx));
                cx.set_global(AppTargets {
                    view: view.clone(),
                    window: window.window_handle(),
                });
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
        });
}
