//! Where the pet lives on screen. Multi-monitor aware: placement uses the
//! monitor's work area (so the Dock / taskbar is not covered) and a restored
//! position is dropped if that monitor is gone.

use tauri::{LogicalPosition, WebviewWindow};

pub const EDGE_MARGIN: f64 = 18.0;
/// A restored window must show at least this much of itself on some monitor.
pub const MIN_VISIBLE: f64 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Area { x, y, w, h }
    }
}

pub fn overlaps(areas: &[Area], win: Area, min_visible: f64) -> bool {
    areas.iter().any(|area| {
        let ox = (win.x + win.w).min(area.x + area.w) - win.x.max(area.x);
        let oy = (win.y + win.h).min(area.y + area.h) - win.y.max(area.y);
        ox >= min_visible && oy >= min_visible
    })
}

/// Nudges a window fully inside the work area with the largest overlap, so a
/// saved position from a smaller screen / different Dock layout cannot leave
/// the pet half off the desktop.
pub fn clamp_into(areas: &[Area], win: Area) -> Option<(f64, f64)> {
    let area = areas
        .iter()
        .max_by(|a, b| {
            let overlap = |r: &Area| {
                let ox = (win.x + win.w).min(r.x + r.w) - win.x.max(r.x);
                let oy = (win.y + win.h).min(r.y + r.h) - win.y.max(r.y);
                (ox.max(0.0)) * (oy.max(0.0))
            };
            overlap(a)
                .partial_cmp(&overlap(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .filter(|area| {
            let ox = (win.x + win.w).min(area.x + area.w) - win.x.max(area.x);
            let oy = (win.y + win.h).min(area.y + area.h) - win.y.max(area.y);
            ox.max(0.0) * oy.max(0.0) > 0.0
        })?;

    let x = win.x.clamp(area.x, (area.x + area.w - win.w).max(area.x));
    let y = win.y.clamp(area.y, (area.y + area.h - win.h).max(area.y));
    Some((x, y))
}

/// Bottom-right corner of the work area, inset by `EDGE_MARGIN`.
pub fn default_spot(area: &Area, w: f64, h: f64) -> (f64, f64) {
    let x = area.x + area.w - w - EDGE_MARGIN;
    let y = area.y + area.h - h - EDGE_MARGIN;
    (x.max(area.x + EDGE_MARGIN), y.max(area.y + EDGE_MARGIN))
}

pub fn monitor_areas(win: &WebviewWindow) -> Vec<Area> {
    let fallback_scale = win.scale_factor().unwrap_or(1.0);
    win.available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|monitor| {
            let scale = if monitor.scale_factor() > 0.0 {
                monitor.scale_factor()
            } else {
                fallback_scale
            };
            let work = monitor.work_area();
            Area::new(
                work.position.x as f64 / scale,
                work.position.y as f64 / scale,
                work.size.width as f64 / scale,
                work.size.height as f64 / scale,
            )
        })
        .collect()
}

fn current_area(win: &WebviewWindow) -> Option<Area> {
    let monitor = win.current_monitor().ok().flatten()?;
    let scale = if monitor.scale_factor() > 0.0 {
        monitor.scale_factor()
    } else {
        win.scale_factor().unwrap_or(1.0)
    };
    let work = monitor.work_area();
    Some(Area::new(
        work.position.x as f64 / scale,
        work.position.y as f64 / scale,
        work.size.width as f64 / scale,
        work.size.height as f64 / scale,
    ))
}

fn window_area(win: &WebviewWindow) -> Area {
    let scale = win.scale_factor().unwrap_or(1.0);
    let size = win
        .outer_size()
        .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
        .unwrap_or((330.0, 300.0));
    let pos = win
        .outer_position()
        .map(|p| (p.x as f64 / scale, p.y as f64 / scale))
        .unwrap_or((0.0, 0.0));
    Area::new(pos.0, pos.1, size.0, size.1)
}

pub fn place_default(win: &WebviewWindow) -> Option<(f64, f64)> {
    let area = current_area(win).or_else(|| monitor_areas(win).into_iter().next())?;
    let size = window_area(win);
    let (x, y) = default_spot(&area, size.w, size.h);
    let _ = win.set_position(LogicalPosition::new(x, y));
    Some((x, y))
}

/// Restores a saved position, but only when it is still on a connected
/// monitor; otherwise falls back to the default corner.
pub fn restore(win: &WebviewWindow, pos: Option<(i32, i32)>) -> Option<(f64, f64)> {
    let areas = monitor_areas(win);
    if let Some((x, y)) = pos {
        let size = window_area(win);
        let target = Area::new(x as f64, y as f64, size.w, size.h);
        if areas.is_empty() {
            let _ = win.set_position(LogicalPosition::new(x as f64, y as f64));
            return Some((x as f64, y as f64));
        }
        if overlaps(&areas, target, MIN_VISIBLE) {
            // Keep the spot the user chose, but pull it back on screen if the
            // display layout changed underneath us.
            let (cx, cy) = clamp_into(&areas, target).unwrap_or((x as f64, y as f64));
            let _ = win.set_position(LogicalPosition::new(cx, cy));
            return Some((cx, cy));
        }
    }
    place_default(win)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_spot_sits_inside_the_corner() {
        let area = Area::new(0.0, 0.0, 1440.0, 860.0);
        let (x, y) = default_spot(&area, 330.0, 300.0);
        assert_eq!(x, 1440.0 - 330.0 - EDGE_MARGIN);
        assert_eq!(y, 860.0 - 300.0 - EDGE_MARGIN);
    }

    #[test]
    fn default_spot_never_leaves_a_small_screen() {
        let area = Area::new(0.0, 0.0, 200.0, 150.0);
        let (x, y) = default_spot(&area, 330.0, 300.0);
        assert_eq!((x, y), (EDGE_MARGIN, EDGE_MARGIN));
    }

    #[test]
    fn a_mostly_offscreen_window_is_not_visible() {
        let areas = [Area::new(0.0, 0.0, 1440.0, 900.0)];
        assert!(overlaps(
            &areas,
            Area::new(100.0, 100.0, 330.0, 300.0),
            MIN_VISIBLE
        ));
        assert!(!overlaps(
            &areas,
            Area::new(1500.0, 100.0, 330.0, 300.0),
            MIN_VISIBLE
        ));
        assert!(!overlaps(
            &areas,
            Area::new(-400.0, 100.0, 330.0, 300.0),
            MIN_VISIBLE
        ));
    }

    #[test]
    fn clamp_pulls_a_window_back_on_screen() {
        let areas = [Area::new(0.0, 0.0, 1440.0, 900.0)];
        let clamped = clamp_into(&areas, Area::new(1200.0, 800.0, 330.0, 300.0));
        assert_eq!(clamped, Some((1110.0, 600.0)));
    }

    #[test]
    fn clamp_keeps_a_valid_position_untouched() {
        let areas = [Area::new(0.0, 0.0, 1440.0, 900.0)];
        let clamped = clamp_into(&areas, Area::new(100.0, 120.0, 330.0, 300.0));
        assert_eq!(clamped, Some((100.0, 120.0)));
    }

    #[test]
    fn clamp_gives_up_when_nothing_overlaps() {
        let areas = [Area::new(0.0, 0.0, 1440.0, 900.0)];
        assert_eq!(
            clamp_into(&areas, Area::new(3000.0, 3000.0, 330.0, 300.0)),
            None
        );
    }

    #[test]
    fn a_window_on_a_second_monitor_is_kept() {
        let areas = [
            Area::new(0.0, 0.0, 1440.0, 900.0),
            Area::new(1440.0, 0.0, 1920.0, 1080.0),
        ];
        assert!(overlaps(
            &areas,
            Area::new(2000.0, 300.0, 330.0, 300.0),
            MIN_VISIBLE
        ));
    }
}
