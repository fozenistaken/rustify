#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod backend;
mod cache;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod effects;
#[expect(dead_code)]
mod jam;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod made;
mod nav;
mod player;
mod queue;
mod secrets;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod sets;
mod setup;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod share;
mod state;
mod store;
mod system;
mod tray;
mod ui;
mod update;
mod web_api;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

fn main() {
    system::adopt_old_data();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = setup::run_cli(&args) {
        std::process::exit(code);
    }
    let backend = backend::start();
    application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if ui::overlay::is_all_that_is_open(cx) {
                cx.quit();
            }
        })
        .detach();
        ui::text_input::bind_keys(cx);
        ui::shell::bind_keys(cx);
        #[cfg(target_os = "macos")]
        app_menu(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        let (tx, rx) = async_channel::unbounded();
        let overlay_key = ui::overlay::global_key(tx.clone());
        tray::listen(tx);
        cx.spawn(async move |cx| {
            let _overlay_key = overlay_key;
            while let Ok(action) = rx.recv().await {
                match action {
                    tray::Action::Show => {
                        tray::show();
                        #[cfg(target_os = "macos")]
                        cx.update(|cx| cx.activate(true));
                    }
                    tray::Action::Quit => {
                        tray::show();
                        cx.update(|cx| cx.quit());
                    }
                    tray::Action::Overlay => cx.update(ui::overlay::toggle),
                }
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Rustify".into()),
                    appears_transparent: true,
                    traffic_light_position: cfg!(target_os = "macos").then(|| gpui::point(px(16.), px(21.))),
                }),
                window_min_size: Some(size(px(1100.), px(640.))),
                app_owns_titlebar_drag: cfg!(target_os = "macos"),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let mut shell = ui::shell::Shell::new(backend, cx);
                    shell.attach(window, cx);
                    shell
                })
            },
        )
        .detach();
        cx.activate(true);
    });
}

#[cfg(target_os = "macos")]
fn app_menu(cx: &mut App) {
    gpui::actions!(app, [Quit]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
    cx.set_menus([gpui::Menu::new("Rustify").items([gpui::MenuItem::action("Quit Rustify", Quit)])]);
}
