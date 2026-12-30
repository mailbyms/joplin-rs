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

fn main() {
    if single::already_running() {
        return;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            markdown_editor::init(cx);
            syntax::install_text_defaults(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-n", NewNote, None),
                KeyBinding::new("ctrl-s", SaveAndSync, None),
                KeyBinding::new("ctrl-f", FocusSearch, None),
                KeyBinding::new("ctrl-e", ToggleMode, None),
                KeyBinding::new("ctrl-q", QuitApp, None),
            ]);
            #[cfg(target_os = "macos")]
            cx.set_menus(build_menus());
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
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach();
        });
}
