//! Panda Buddy — a real panda cub that lives on your desktop.
//!
//! Layout:
//! - `config`    persisted settings, validation, atomic writes
//! - `ai`        optional LLM line generation (OpenAI / Anthropic wire formats)
//! - `scheduler` bubble pacing with pause / snooze
//! - `placement` multi-monitor aware window placement
//! - `hit`       click-through hit testing
//! - `commands`  the IPC surface consumed by the two web views

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod commands;
mod config;
mod hit;
mod placement;
mod scheduler;

use commands::AppState;
use config::Config;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

/// Menu items whose text changes with state.
struct TrayMenu {
    toggle: MenuItem<tauri::Wry>,
    mute: MenuItem<tauri::Wry>,
}

fn countdown_text(seconds: Option<u64>) -> String {
    match seconds {
        None => "已暂停".to_string(),
        Some(0..=59) => "马上就来".to_string(),
        Some(secs) if secs < 3600 => format!("{} 分钟后", secs / 60 + 1),
        Some(secs) => format!("{} 小时后", secs / 3600 + 1),
    }
}

pub fn refresh_tray(app: &AppHandle, cfg: &Config) {
    let Some(tray) = app.tray_by_id("main") else {
        return;
    };
    let snoozed = app
        .try_state::<AppState>()
        .map(|state| state.scheduler.is_snoozed())
        .unwrap_or(false);
    let seconds = app
        .try_state::<AppState>()
        .and_then(|state| state.scheduler.seconds_to_due())
        .filter(|_| cfg.enabled && !snoozed);

    let label = if !cfg.enabled {
        "已暂停".to_string()
    } else if snoozed {
        "静音中".to_string()
    } else {
        countdown_text(seconds)
    };
    let _ = tray.set_tooltip(Some(format!("熊猫崽崽 · {label}")));

    if let Some(menu) = app.try_state::<TrayMenu>() {
        let _ = menu.toggle.set_text(if cfg.enabled {
            "暂停冒泡"
        } else {
            "继续冒泡"
        });
        let _ = menu.mute.set_text(if snoozed {
            "静音中…"
        } else {
            "静音 1 小时"
        });
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let now = MenuItem::with_id(app, "now", "现在冒一句", true, None::<&str>)?;
    let mute = MenuItem::with_id(app, "mute", "静音 1 小时", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "暂停冒泡", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "设置…", true, None::<&str>)?;
    let home = MenuItem::with_id(app, "home", "回到右下角", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&now, &mute, &toggle, &settings, &home, &separator, &quit],
    )?;

    app.manage(TrayMenu {
        toggle: toggle.clone(),
        mute: mute.clone(),
    });

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("熊猫崽崽")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "now" => {
                let _ = app.emit("bubble:due", true);
            }
            "mute" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.scheduler.snooze(Duration::from_secs(3600));
                    refresh_tray(app, &state.snapshot());
                }
            }
            "toggle" => {
                let snapshot = {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    let mut cfg = state.cfg.lock().unwrap();
                    cfg.enabled = !cfg.enabled;
                    let snapshot = cfg.clone();
                    drop(cfg);
                    state.persist(&snapshot);
                    commands::apply_runtime(&state, &snapshot);
                    let _ = app.emit("config:changed", snapshot.clone());
                    snapshot
                };
                refresh_tray(app, &snapshot);
            }
            "settings" => commands::open_settings_window(app),
            "home" => {
                if let Some(win) = app.get_webview_window("pet") {
                    placement::place_default(&win);
                }
            }
            "quit" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.persist(&state.snapshot());
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = tray.app_handle().emit("bubble:due", true);
            }
        });

    let icon_bytes: &[u8] = include_bytes!("../icons/tray.png");
    if let Ok(image) = tauri::image::Image::from_bytes(icon_bytes) {
        #[cfg(target_os = "macos")]
        {
            // Template icons follow the menu bar's light / dark appearance.
            builder = builder.icon_templated(image);
        }
        #[cfg(not(target_os = "macos"))]
        {
            builder = builder.icon(image);
        }
    }
    builder.build(app)?;
    Ok(())
}

fn spawn_workers(app: &AppHandle, state: &AppState) {
    // Bubble timer.
    let scheduler = state.scheduler.clone();
    let timer_app = app.clone();
    std::thread::spawn(move || loop {
        scheduler.wait_for_due();
        let _ = timer_app.emit("bubble:due", false);
        if let Some(state) = timer_app.try_state::<AppState>() {
            refresh_tray(&timer_app, &state.snapshot());
        }
    });

    // Heartbeat: keeps the tray countdown honest and makes sure a crash never
    // loses more than a minute of position / settings changes.
    let heartbeat_app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(60));
        if let Some(state) = heartbeat_app.try_state::<AppState>() {
            let snapshot = state.snapshot();
            state.persist(&snapshot);
            refresh_tray(&heartbeat_app, &snapshot);
        }
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(win) = app.get_webview_window("pet") {
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            #[cfg(target_os = "macos")]
            {
                // Menu-bar style app: no Dock icon, the tray is the entry point.
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            let dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::path::PathBuf::from("."));
            let mut cfg = config::load(&dir);

            // The OS is the source of truth for autostart.
            {
                use tauri_plugin_autostart::ManagerExt;
                if let Ok(enabled) = app.autolaunch().is_enabled() {
                    cfg.autostart = enabled;
                }
            }

            let state = AppState {
                cfg: Mutex::new(cfg.clone()),
                dir,
                hits: Arc::new(hit::HitTest::default()),
                scheduler: scheduler::from_minutes(cfg.interval, !cfg.enabled),
                http: ai::http_client(),
            };

            let window =
                WebviewWindowBuilder::new(app, "pet", WebviewUrl::App("index.html".into()))
                    .title("Panda Buddy")
                    .inner_size(330.0, 330.0)
                    .transparent(true)
                    .decorations(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .resizable(false)
                    .shadow(false)
                    .focused(false)
                    .visible(true)
                    .build()?;
            let _ = window.set_always_on_top(true);

            let placed = placement::restore(
                &window,
                match (cfg.pos_x, cfg.pos_y) {
                    (Some(x), Some(y)) => Some((x, y)),
                    _ => None,
                },
            );
            if let Some((x, y)) = placed {
                let scale = window.scale_factor().unwrap_or(1.0);
                let size = window.inner_size().unwrap_or_default();
                state.hits.set_frame(
                    hit::Frame {
                        x: (x * scale).round(),
                        y: (y * scale).round(),
                        w: size.width as f64,
                        h: size.height as f64,
                    },
                    scale,
                );
            }

            let hits = state.hits.clone();
            app.manage(state);

            // Safety net: if the page never reports in, show the pet anyway.
            let fallback = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1500));
                if let Some(win) = fallback.get_webview_window("pet") {
                    if !win.is_visible().unwrap_or(false) {
                        let _ = win.show();
                    }
                }
            });
            build_tray(app.handle())?;

            let handle = app.handle().clone();
            let state = handle.state::<AppState>();
            spawn_workers(&handle, &state);
            hit::start(handle.clone(), hits);
            refresh_tray(&handle, &cfg);
            commands::apply_runtime(&state, &cfg);

            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                if window.label() == "pet" {
                    // The pet is closed from the tray, never by Cmd+W.
                    api.prevent_close();
                }
            }
            WindowEvent::Moved(position) => {
                if window.label() != "pet" {
                    return;
                }
                let app = window.app_handle();
                let scale = window.scale_factor().unwrap_or(1.0);
                if let Some(state) = app.try_state::<AppState>() {
                    state.hits.note_origin(
                        position.x as f64 / scale,
                        position.y as f64 / scale,
                        scale,
                    );
                    let mut cfg = state.cfg.lock().unwrap();
                    cfg.pos_x = Some((position.x as f64 / scale).round() as i32);
                    cfg.pos_y = Some((position.y as f64 / scale).round() as i32);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::save_config_cmd,
            commands::reset_config,
            commands::resize_window,
            commands::set_hit_rects,
            commands::bubble_now,
            commands::snooze_minutes,
            commands::open_settings,
            commands::close_settings,
            commands::show_pet,
            commands::quit_app,
            commands::app_version,
            commands::images,
            commands::start_drag,
            commands::end_drag,
            commands::pick_image,
            commands::clear_image,
            commands::ai_line,
            commands::test_ai,
            commands::set_autostart,
            commands::get_autostart
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
