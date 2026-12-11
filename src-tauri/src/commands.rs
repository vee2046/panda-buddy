//! Tauri command surface. Every command that can fail returns a readable
//! message: the UI shows it instead of silently falling back.

use crate::ai::{self, AiError};
use crate::config::{self, Config, POSES};
use crate::hit::{Frame, HitTest, Rect};
use crate::placement;
use crate::scheduler::Scheduler;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

/// A custom image larger than this is almost certainly a mistake (a 40MP
/// screenshot), and base64-loading it would stall the transparent window.
const MAX_IMAGE_BYTES: u64 = 12 * 1024 * 1024;

pub struct AppState {
    pub cfg: Mutex<Config>,
    pub dir: PathBuf,
    pub hits: Arc<HitTest>,
    pub scheduler: Arc<Scheduler>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn snapshot(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    pub fn persist(&self, cfg: &Config) {
        if let Err(err) = config::save(&self.dir, cfg) {
            eprintln!("panda-buddy: could not save config: {err}");
        }
    }
}

fn interval_of(cfg: &Config) -> Duration {
    Duration::from_secs_f64(cfg.interval * 60.0)
}

pub fn apply_runtime(state: &AppState, cfg: &Config) {
    state.scheduler.reschedule(interval_of(cfg), !cfg.enabled);
}

fn data_url(path: &PathBuf) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let meta = fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => "image/png",
    };
    Some(format!("data:{};base64,{}", mime, STANDARD.encode(bytes)))
}

pub fn open_settings_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        bring_to_front(&win);
        return;
    }
    match build_settings(app) {
        Ok(win) => {
            bring_to_front(&win);
            keep_on_screen(&win);
        }
        Err(err) => {
            eprintln!("panda-buddy: could not open settings: {err}");
            // Never fail silently: the pet says it, so the tray click is not a
            // dead end on a machine where the window cannot be created.
            let _ = app.emit("app:error", format!("设置窗口打不开：{err}"));
        }
    }
}

fn build_settings(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let base = || {
        WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
            .title("熊猫崽崽 · 设置")
            .inner_size(480.0, 780.0)
            .min_inner_size(420.0, 560.0)
            .resizable(true)
            .center()
            .focused(true)
    };

    // Windows: a layered transparent window with WebView2 sometimes comes up
    // blank or refuses input, and it is the one place the settings page was
    // reported as "not opening". There the window is opaque and the page draws
    // its own background instead.
    #[cfg(target_os = "windows")]
    let first = base().decorations(false).transparent(false).shadow(false);
    #[cfg(not(target_os = "windows"))]
    let first = base().decorations(false).transparent(true).shadow(true);

    if let Ok(win) = first.build() {
        return Ok(win);
    }
    // Fall back to a plain decorated window: ugly beats unusable.
    base().decorations(true).shadow(true).build()
}

fn bring_to_front(win: &WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    // Windows will not hand focus to a background process, so the window can
    // open behind whatever is in front. Pin it for a moment, then release.
    #[cfg(target_os = "windows")]
    {
        let _ = win.set_always_on_top(true);
        let handle = win.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(450));
            let _ = handle.set_always_on_top(false);
        });
    }
    let _ = win.set_focus();
}

fn keep_on_screen(win: &WebviewWindow) {
    let scale = win.scale_factor().unwrap_or(1.0);
    let size = win.outer_size().unwrap_or_default();
    let pos = win.outer_position().unwrap_or_default();
    let target = placement::Area::new(
        pos.x as f64 / scale,
        pos.y as f64 / scale,
        size.width as f64 / scale,
        size.height as f64 / scale,
    );
    let areas = placement::monitor_areas(win);
    if let Some((x, y)) = placement::clamp_into(&areas, target) {
        let _ = win.set_position(PhysicalPosition::new(
            (x * scale).round() as i32,
            (y * scale).round() as i32,
        ));
    }
}

#[tauri::command]
pub fn get_config(state: tauri::State<'_, AppState>) -> Config {
    state.snapshot()
}

#[tauri::command]
pub fn save_config_cmd(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    cfg: Config,
) -> Result<Config, String> {
    let mut next = cfg;
    {
        let current = state.cfg.lock().unwrap();
        // Position and images are owned by the running app, not by the form.
        next.pos_x = current.pos_x;
        next.pos_y = current.pos_y;
        next.custom_images = current.custom_images.clone();
    }
    next.sanitize();

    config::save(&state.dir, &next).map_err(|e| format!("保存失败：{e}"))?;
    {
        let mut current = state.cfg.lock().unwrap();
        *current = next.clone();
    }
    apply_runtime(&state, &next);
    let _ = app.emit("config:changed", next.clone());
    crate::refresh_tray(&app, &next);
    Ok(next)
}

#[tauri::command]
pub fn reset_config(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<Config, String> {
    let mut next = Config::default();
    {
        let current = state.cfg.lock().unwrap();
        next.custom_images = current.custom_images.clone();
    }
    next.sanitize();
    config::save(&state.dir, &next).map_err(|e| format!("保存失败：{e}"))?;
    {
        let mut current = state.cfg.lock().unwrap();
        *current = next.clone();
    }
    apply_runtime(&state, &next);
    let _ = app.emit("config:changed", next.clone());
    crate::refresh_tray(&app, &next);
    Ok(next)
}

#[tauri::command]
pub fn resize_window(win: tauri::WebviewWindow, w: f64, h: f64) {
    let w = w.clamp(120.0, 900.0);
    let h = h.clamp(120.0, 900.0);
    let scale = win.scale_factor().unwrap_or(1.0).max(0.1);
    let phys_w = (w * scale).round();
    let phys_h = (h * scale).round();

    let hits = win
        .app_handle()
        .try_state::<AppState>()
        .map(|state| state.hits.clone());

    // Anchor the bottom edge, using the frame we asked for last time. Reading
    // the frame back is not an option: straight after a resize it still reports
    // the old height, and on Windows it also hides border/DPI rounding, both of
    // which make the pet hop each time the menu or a bubble appears.
    let (x, y) = match hits.as_ref().and_then(|h| h.frame()) {
        Some(f) => (f.x, f.y + f.h - phys_h),
        None => {
            let pos = win.outer_position().unwrap_or_default();
            let size = win.outer_size().unwrap_or_default();
            (pos.x as f64, pos.y as f64 + size.height as f64 - phys_h)
        }
    };

    let _ = win.set_size(PhysicalSize::new(
        phys_w.round() as u32,
        phys_h.round() as u32,
    ));
    let _ = win.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));

    if let Some(hits) = hits {
        hits.set_frame(
            Frame {
                x: x.round(),
                y: y.round(),
                w: phys_w,
                h: phys_h,
            },
            scale,
        );
    }
}

#[tauri::command]
pub fn set_hit_rects(
    state: tauri::State<'_, AppState>,
    pet: Option<Vec<f64>>,
    bubble: Option<Vec<f64>>,
    menu: bool,
) {
    state
        .hits
        .set(Rect::from_vec(pet), Rect::from_vec(bubble), menu);
}

#[tauri::command]
pub fn bubble_now(app: AppHandle) {
    let _ = app.emit("bubble:due", true);
}

#[tauri::command]
pub fn snooze_minutes(app: AppHandle, state: tauri::State<'_, AppState>, minutes: u32) {
    let minutes = minutes.clamp(1, 24 * 60);
    state
        .scheduler
        .snooze(Duration::from_secs(minutes as u64 * 60));
    let cfg = state.snapshot();
    crate::refresh_tray(&app, &cfg);
}

#[tauri::command]
pub fn open_settings(app: AppHandle) {
    open_settings_window(&app);
}

#[tauri::command]
pub fn show_pet(app: AppHandle) {
    if let Some(win) = app.get_webview_window("pet") {
        let _ = win.show();
    }
}

#[tauri::command]
pub fn close_settings(app: AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.close();
    }
}

#[tauri::command]
pub fn quit_app(app: AppHandle, state: tauri::State<'_, AppState>) {
    state.persist(&state.snapshot());
    app.exit(0);
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
pub fn images(state: tauri::State<'_, AppState>) -> std::collections::BTreeMap<String, String> {
    let cfg = state.snapshot();
    let mut out = std::collections::BTreeMap::new();
    for (pose, name) in cfg.custom_images.iter() {
        if let Some(url) = data_url(&state.dir.join("images").join(name)) {
            out.insert(pose.clone(), url);
        }
    }
    out
}

#[tauri::command]
pub fn start_drag(win: tauri::WebviewWindow, state: tauri::State<'_, AppState>) {
    state.hits.set_dragging(true);
    let _ = win.start_dragging();
}

#[tauri::command]
pub fn end_drag(state: tauri::State<'_, AppState>) {
    state.hits.set_dragging(false);
}

#[tauri::command]
pub fn pick_image(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    pose: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    if !POSES.contains(&pose.as_str()) {
        return Err("未知的姿态".into());
    }

    let picked = app
        .dialog()
        .file()
        .add_filter("图片", &["png", "jpg", "jpeg", "webp"])
        .blocking_pick_file();
    let Some(path) = picked else {
        return Ok(None);
    };
    let src = path.into_path().map_err(|e| e.to_string())?;

    let meta = fs::metadata(&src).map_err(|e| format!("读不到这个文件：{e}"))?;
    if meta.len() > MAX_IMAGE_BYTES {
        return Err("图片太大了（超过 12MB），换一张小一点的吧".into());
    }

    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err("只支持 PNG / JPG / WebP".into());
    }

    let img_dir = state.dir.join("images");
    fs::create_dir_all(&img_dir).map_err(|e| format!("建目录失败：{e}"))?;
    let name = format!("{pose}.{ext}");
    let dst = img_dir.join(&name);
    fs::copy(&src, &dst).map_err(|e| format!("复制失败：{e}"))?;

    let url = data_url(&dst).ok_or("这张图读不出来")?;
    {
        let mut cfg = state.cfg.lock().unwrap();
        cfg.custom_images.insert(pose, name);
        let snapshot = cfg.clone();
        drop(cfg);
        state.persist(&snapshot);
    }
    let _ = app.emit("images:changed", true);
    Ok(Some(url))
}

#[tauri::command]
pub fn clear_image(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    pose: String,
) -> Result<(), String> {
    {
        let mut cfg = state.cfg.lock().unwrap();
        cfg.custom_images.remove(&pose);
        let snapshot = cfg.clone();
        drop(cfg);
        state.persist(&snapshot);
    }
    let _ = app.emit("images:changed", true);
    Ok(())
}

#[tauri::command]
pub async fn ai_line(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    let cfg = state.snapshot();
    if !cfg.has_api_key() {
        return Ok(None);
    }
    let prompt = "现在冒一句，安慰一下正在上班的我。";
    match ai::request_line(&state.http, &cfg, prompt).await {
        Ok(text) => Ok(Some(text)),
        Err(err) => Err(err.to_string()),
    }
}

/// Used by the settings page's "测试连接" button: validates the form's draft
/// values without saving them.
#[tauri::command]
pub async fn test_ai(state: tauri::State<'_, AppState>, cfg: Config) -> Result<String, String> {
    let mut draft = cfg;
    draft.sanitize();
    if !draft.has_api_key() {
        return Err(AiError::MissingKey.to_string());
    }
    ai::request_line(&state.http, &draft, "说一句 20 字以内的问候，证明你在线。")
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_autostart(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|e| format!("设置开机自启失败：{e}"))?;

    let mut cfg = state.cfg.lock().unwrap();
    cfg.autostart = enabled;
    let snapshot = cfg.clone();
    drop(cfg);
    state.persist(&snapshot);
    let _ = app.emit("config:changed", snapshot);
    Ok(())
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}
