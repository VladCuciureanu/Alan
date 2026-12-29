//! Where the window was, so that it opens there again.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

/// In the screen's own points, as the system counts them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Place {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// Enough of the title bar has to be on a screen to pull the window with the mouse.
const GRIP: i32 = 48;

impl Place {
    fn can_be_reached(&self, screens: &[(PhysicalPosition<i32>, PhysicalSize<u32>)]) -> bool {
        screens.iter().any(|(at, size)| {
            let (right, bottom) = (at.x + size.width as i32, at.y + size.height as i32);
            self.x + self.width as i32 - GRIP >= at.x
                && self.x + GRIP <= right
                && self.y >= at.y
                && self.y + GRIP <= bottom
        })
    }
}

fn file(window: &WebviewWindow) -> Option<PathBuf> {
    Some(window.path().app_local_data_dir().ok()?.join("window.json"))
}

fn read(window: &WebviewWindow) -> Option<Place> {
    serde_json::from_slice(&std::fs::read(file(window)?).ok()?).ok()
}

/// Without the note, the window opens in the middle.
pub fn note(window: &WebviewWindow) {
    let _ = write(window);
}

fn write(window: &WebviewWindow) -> Option<()> {
    // Such a window is not where the user put it
    if window.is_minimized().ok()? || window.is_maximized().ok()? {
        return None;
    }
    let (at, size) = (window.outer_position().ok()?, window.inner_size().ok()?);
    let place = Place {
        x: at.x,
        y: at.y,
        width: size.width,
        height: size.height,
    };
    let file = file(window)?;
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(file, serde_json::to_vec(&place).ok()?).ok()
}

/// Puts the window where it was, if that is still on a screen, and notes from now on where it is.
pub fn remember(window: &WebviewWindow) {
    let screens: Vec<_> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|screen| (*screen.position(), *screen.size()))
        .collect();
    if let Some(place) = read(window).filter(|place| place.can_be_reached(&screens)) {
        // First the place: another screen may have another scale, which changes the size
        let _ = window.set_position(PhysicalPosition::new(place.x, place.y));
        let _ = window.set_size(PhysicalSize::new(place.width, place.height));
    }
    let own = window.clone();
    window.on_window_event(move |event| {
        // Losing the focus, too: Windows may end the program without closing its window
        if matches!(
            event,
            WindowEvent::CloseRequested { .. } | WindowEvent::Focused(false)
        ) {
            note(&own);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_place_on_a_screen_counts() {
        let screens = [
            (PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080)),
            (PhysicalPosition::new(-1280, 0), PhysicalSize::new(1280, 1024)),
        ];
        let at = |x, y| Place {
            x,
            y,
            width: 380,
            height: 680,
        };
        assert!(at(100, 100).can_be_reached(&screens));
        assert!(at(-800, 0).can_be_reached(&screens));
        assert!(at(1800, 1000).can_be_reached(&screens));
        assert!(!at(2500, 100).can_be_reached(&screens));
        assert!(!at(100, -200).can_be_reached(&screens));
        assert!(!at(-32000, -32000).can_be_reached(&screens));
        assert!(!at(100, 1070).can_be_reached(&screens));
        assert!(!at(100, 100).can_be_reached(&[]));
    }
}
