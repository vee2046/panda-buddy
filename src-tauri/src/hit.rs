//! Click-through hit testing.
//!
//! The window is a transparent rectangle far larger than the panda, so every
//! pixel that is not the pet / bubble / menu must let clicks fall through to
//! whatever is behind it. The frontend reports the rectangles it currently
//! occupies; this loop keeps `ignore_cursor_events` in sync.
//!
//! The loop is adaptive: it only re-evaluates when the pointer, the window
//! origin or the reported rectangles actually change, so an idle pet costs
//! almost nothing.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

const IDLE_POLL: Duration = Duration::from_millis(120);
const HIDDEN_POLL: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn from_vec(value: Option<Vec<f64>>) -> Option<Self> {
        let v = value?;
        if v.len() != 4 || v[2] <= 0.0 || v[3] <= 0.0 {
            return None;
        }
        Some(Rect {
            x: v[0],
            y: v[1],
            w: v[2],
            h: v[3],
        })
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[derive(Clone, Copy, Default)]
struct Rects {
    pet: Option<Rect>,
    bubble: Option<Rect>,
    menu: bool,
}

/// Last frame we asked the window manager for, in physical pixels. Everything
/// that moves or resizes the window goes through here instead of reading the
/// frame back: right after a resize those reads return the previous height,
/// which would make the pet hop every time the menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub struct HitTest {
    rects: Mutex<Rects>,
    version: AtomicU64,
    frame: Mutex<Option<Frame>>,
    /// Logical screen position of the window's top-left corner. Kept in sync
    /// from the window events and from our own moves, because reading it back
    /// through the window API right after a resize can return a stale frame.
    origin: Mutex<Option<(f64, f64)>>,
    dragging: std::sync::atomic::AtomicBool,
}

impl Default for HitTest {
    fn default() -> Self {
        HitTest {
            rects: Mutex::new(Rects::default()),
            version: AtomicU64::new(0),
            frame: Mutex::new(None),
            origin: Mutex::new(None),
            dragging: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

impl HitTest {
    pub fn set(&self, pet: Option<Rect>, bubble: Option<Rect>, menu: bool) {
        let mut rects = self.rects.lock().unwrap();
        rects.pet = pet;
        rects.bubble = bubble;
        rects.menu = menu;
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// True when the point should receive the click.
    pub fn wants_pointer(&self, x: f64, y: f64) -> bool {
        let rects = self.rects.lock().unwrap();
        rects.menu
            || rects.pet.is_some_and(|r| r.contains(x, y))
            || rects.bubble.is_some_and(|r| r.contains(x, y))
    }

    pub fn set_dragging(&self, dragging: bool) {
        self.dragging.store(dragging, Ordering::Relaxed);
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.load(Ordering::Relaxed)
    }

    /// Move events are only trusted while the user is dragging. A resize moves
    /// the window too, and the frame reported at that moment still carries the
    /// old height, so the position it implies is wrong by the height difference.
    pub fn note_origin(&self, x: f64, y: f64, scale: f64) {
        if self.is_dragging() {
            self.set_frame_origin((x * scale).round(), (y * scale).round(), scale);
        }
    }

    pub fn set_frame(&self, frame: Frame, scale: f64) {
        self.set_frame_origin(frame.x, frame.y, scale);
        *self.frame.lock().unwrap() = Some(frame);
    }

    fn set_frame_origin(&self, x: f64, y: f64, scale: f64) {
        if let Some(f) = self.frame.lock().unwrap().as_mut() {
            f.x = x;
            f.y = y;
        }
        let scale = if scale > 0.0 { scale } else { 1.0 };
        self.set_origin(x / scale, y / scale);
    }

    pub fn frame(&self) -> Option<Frame> {
        *self.frame.lock().unwrap()
    }

    pub fn set_origin(&self, x: f64, y: f64) {
        let mut origin = self.origin.lock().unwrap();
        if *origin != Some((x, y)) {
            *origin = Some((x, y));
            self.version.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn origin(&self) -> Option<(f64, f64)> {
        *self.origin.lock().unwrap()
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Relaxed)
    }
}

pub fn start(app: AppHandle, hits: std::sync::Arc<HitTest>) {
    std::thread::spawn(move || {
        let mut last_cursor = (f64::NAN, f64::NAN);
        let mut last_origin = (i32::MIN, i32::MIN);
        let mut last_version = u64::MAX;
        let mut ignoring = true;

        loop {
            let Some(win) = app.get_webview_window("pet") else {
                std::thread::sleep(HIDDEN_POLL);
                continue;
            };

            if !win.is_visible().unwrap_or(true) {
                std::thread::sleep(HIDDEN_POLL);
                continue;
            }

            let version = hits.version();
            // App-level cursor stays readable even while the window itself is
            // click-through; the window one starts failing in that state.
            let cursor = app.cursor_position().or_else(|_| win.cursor_position());
            let origin = win.outer_position().unwrap_or_default();
            if let Ok(c) = cursor {
                if c.x == last_cursor.0
                    && c.y == last_cursor.1
                    && origin.x == last_origin.0
                    && origin.y == last_origin.1
                    && version == last_version
                {
                    std::thread::sleep(IDLE_POLL);
                    continue;
                }

                let scale = win.scale_factor().unwrap_or(1.0);
                let (origin_x, origin_y) = hits
                    .origin()
                    .unwrap_or((origin.x as f64 / scale, origin.y as f64 / scale));
                let local_x = c.x / scale - origin_x;
                let local_y = c.y / scale - origin_y;
                let next_ignore = !hits.wants_pointer(local_x, local_y);

                if next_ignore != ignoring {
                    let _ = win.set_ignore_cursor_events(next_ignore);
                    ignoring = next_ignore;
                }

                last_cursor = (c.x, c.y);
                last_origin = (origin.x, origin.y);
                last_version = version;
            }

            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_reject_bad_payloads() {
        assert!(Rect::from_vec(Some(vec![1.0, 2.0, 3.0])).is_none());
        assert!(Rect::from_vec(Some(vec![1.0, 2.0, 0.0, 3.0])).is_none());
        assert!(Rect::from_vec(None).is_none());
    }

    #[test]
    fn rect_contains_edges() {
        let rect = Rect::from_vec(Some(vec![10.0, 20.0, 30.0, 40.0])).unwrap();
        assert!(rect.contains(10.0, 20.0));
        assert!(rect.contains(40.0, 60.0));
        assert!(!rect.contains(41.0, 30.0));
    }

    #[test]
    fn menu_or_pet_takes_the_pointer() {
        let hits = HitTest::default();
        assert!(!hits.wants_pointer(5.0, 5.0));
        hits.set(
            Some(Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            }),
            None,
            false,
        );
        assert!(hits.wants_pointer(50.0, 50.0));
        assert!(!hits.wants_pointer(150.0, 50.0));
        hits.set(None, None, true);
        assert!(hits.wants_pointer(500.0, 500.0));
    }

    #[test]
    fn version_moves_when_rects_change() {
        let hits = HitTest::default();
        let before = hits.version();
        hits.set(None, None, false);
        assert!(hits.version() > before);
    }
}
