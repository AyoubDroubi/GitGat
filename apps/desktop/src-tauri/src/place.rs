//! Opens the window where it was when it closed.

use barrage_store::Store;
use serde::{Deserialize, Serialize};
use tauri::{Monitor, PhysicalPosition, PhysicalSize, WebviewWindow, Window};

/// Not one of the settings that the page may read or write.
const KEY: &str = "window";
/// Height of the bar with the title: somebody must be able to take hold of it.
const TITLE_BAR: i64 = 30;

/// In pixels of the screen. The position is the corner of the frame, the size
/// is what is inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

/// A monitor: its corner and its size.
pub type Screen = (i32, i32, u32, u32);

impl Place {
    /// Whether the window can be seen and moved there. A monitor may be gone
    /// since, or have another resolution.
    fn is_on(&self, screens: &[Screen]) -> bool {
        let middle = i64::from(self.x) + i64::from(self.width) / 2;
        let bar = i64::from(self.y) + TITLE_BAR / 2;
        screens.iter().any(|&(x, y, width, height)| {
            let (left, top) = (i64::from(x), i64::from(y));
            (left..left + i64::from(width)).contains(&middle)
                && (top..top + i64::from(height)).contains(&bar)
                && self.width <= width
                && self.height <= height
        })
    }
}

/// What to keep for a window that is at `now`. The size of a maximized one is
/// that of the monitor, so the size it had before stays, on the monitor where
/// it is now.
fn to_keep(now: Place, before: Option<Place>, screens: &[Screen]) -> Place {
    let Some(before) = before.filter(|_| now.maximized) else {
        return now;
    };
    let kept = Place {
        maximized: true,
        ..before
    };
    let middle = (
        i64::from(now.x) + i64::from(now.width) / 2,
        i64::from(now.y) + i64::from(now.height) / 2,
    );
    let here = screens.iter().find(|&&(x, y, width, height)| {
        let (left, top) = (i64::from(x), i64::from(y));
        (left..left + i64::from(width)).contains(&middle.0)
            && (top..top + i64::from(height)).contains(&middle.1)
    });
    match here {
        Some(&(x, y, width, height)) if !before.is_on(&[(x, y, width, height)]) => {
            let (width, height) = (before.width.min(width), before.height.min(height));
            Place {
                x,
                y,
                width,
                height,
                maximized: true,
            }
        }
        _ => kept,
    }
}

fn kept(store: &Store) -> Option<Place> {
    let text = store.get_setting(KEY).ok()??;
    serde_json::from_str(&text).ok()
}

fn screens(monitors: Vec<Monitor>) -> Vec<Screen> {
    let screen = |m: &Monitor| {
        let (at, size) = (m.position(), m.size());
        (at.x, at.y, size.width, size.height)
    };
    monitors.iter().map(screen).collect()
}

/// Where the window is, and the monitors there are; or `None` while it is minimized or can't be asked.
pub fn of(window: &Window) -> Option<(Place, Vec<Screen>)> {
    if window.is_minimized().ok()? {
        return None;
    }
    let (at, size) = (window.outer_position().ok()?, window.inner_size().ok()?);
    let place = Place {
        x: at.x,
        y: at.y,
        width: size.width,
        height: size.height,
        maximized: window.is_maximized().ok()?,
    };
    Some((place, screens(window.available_monitors().ok()?)))
}

/// A failure is not worth a message: the window then opens as the first time.
pub fn keep(store: &Store, now: Place, screens: &[Screen]) {
    if let Ok(text) = serde_json::to_string(&to_keep(now, kept(store), screens)) {
        let _ = store.set_setting(KEY, &text);
    }
}

/// Puts the window back, if that place is still there.
pub fn restore(window: &WebviewWindow, store: &Store) {
    let (Some(place), Ok(monitors)) = (kept(store), window.available_monitors()) else {
        return;
    };
    if !place.is_on(&screens(monitors)) {
        return;
    }
    // First the monitor, then the size: moving to one with another scale changes it.
    let _ = window.set_position(PhysicalPosition::new(place.x, place.y));
    let _ = window.set_size(PhysicalSize::new(place.width, place.height));
    if place.maximized {
        let _ = window.maximize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Screen = (0, 0, 1920, 1080);
    /// Left of the laptop, so its positions are below zero.
    const DESK: Screen = (-2560, -200, 2560, 1440);

    fn at(x: i32, y: i32, width: u32, height: u32) -> Place {
        Place {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    #[test]
    fn a_window_goes_back_only_to_where_it_can_be_seen() {
        let on_desk = at(-2000, 0, 1440, 900);
        assert!(on_desk.is_on(&[LAPTOP, DESK]));
        assert!(!on_desk.is_on(&[LAPTOP]), "that monitor is gone");
        assert!(!on_desk.is_on(&[]));
        // The frame of a window at the left edge begins a little outside.
        assert!(at(-8, 0, 1440, 900).is_on(&[LAPTOP]));
        assert!(!at(0, -60, 1440, 900).is_on(&[LAPTOP]), "no title bar");
        assert!(!at(1900, 0, 1440, 900).is_on(&[LAPTOP]), "nearly outside");
        assert!(!at(0, 0, 2400, 900).is_on(&[LAPTOP]), "too wide now");
        // Numbers from a damaged entry must not stop the start.
        assert!(!at(i32::MAX, i32::MAX, u32::MAX, u32::MAX).is_on(&[LAPTOP]));
    }

    #[test]
    fn a_maximized_window_keeps_the_size_it_had_before() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(kept(&store), None);
        let small = at(100, 100, 1200, 800);
        keep(&store, small, &[LAPTOP]);
        assert_eq!(kept(&store), Some(small));
        let large = Place {
            maximized: true,
            ..at(-8, -8, 1920, 1057)
        };
        keep(&store, large, &[LAPTOP]);
        let both = Place {
            maximized: true,
            ..small
        };
        assert_eq!(kept(&store), Some(both));
        // Moved to the other monitor meanwhile, and maximized there.
        let there = Place {
            maximized: true,
            ..at(-2568, -208, 2576, 1417)
        };
        keep(&store, there, &[LAPTOP, DESK]);
        let moved = kept(&store).unwrap();
        assert!(moved.maximized && moved.is_on(&[DESK]), "{moved:?}");
        assert_eq!((moved.width, moved.height), (1200, 800));
        store.set_setting(KEY, "not a place").unwrap();
        assert_eq!(kept(&store), None);
    }
}
