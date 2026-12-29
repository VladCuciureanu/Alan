//! What the page cannot know or do about the window itself: the accent color of the system, and the title bar's work.

use serde::Deserialize;
use tauri::{Manager, WebviewWindow};

/// The accent color that the user chose for the system, as `#rrggbb`. `None` where there is none to find.
#[tauri::command(async)]
pub fn accent() -> Option<String> {
    system::accent().map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Drag,
    Minimize,
    /// Asks first, like Alt+F4 does; `Hide` is the answer.
    Close,
    Hide,
    Quit,
}

/// The window has no title bar of the system's: the page draws it.
#[tauri::command]
pub fn title_bar(act: Act, window: WebviewWindow) {
    // Nothing to tell the user: the window stays as it is.
    let _ = match act {
        Act::Drag => window.start_dragging(),
        Act::Minimize => window.minimize(),
        Act::Close => window.close(),
        Act::Hide => window.hide(),
        Act::Quit => {
            crate::tray::quit(window.app_handle());
            Ok(())
        }
    };
}

#[cfg(windows)]
mod system {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::w;

    pub fn accent() -> Option<[u8; 3]> {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the names are constants, and `value` has room for the `size` bytes of a DWORD.
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\DWM"),
                w!("AccentColor"),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&raw mut value).cast(),
                &mut size,
            )
        };
        // Stored as 0xAABBGGRR
        let [r, g, b, _] = value.to_le_bytes();
        (result == 0).then_some([r, g, b])
    }
}

#[cfg(target_os = "macos")]
mod system {
    pub fn accent() -> Option<[u8; 3]> {
        let output = std::process::Command::new("/usr/bin/defaults")
            .args(["read", "-g", "AppleAccentColor"])
            .output()
            .ok()?;
        super::macos_accent(
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).into_owned()),
        )
    }
}

/// macOS stores a number, and nothing for "multicolor", where programs use blue.
#[cfg(any(target_os = "macos", test))]
fn macos_accent(stored: Option<String>) -> Option<[u8; 3]> {
    match stored.as_deref().map(str::trim) {
        None | Some("4") => Some([0x00, 0x7a, 0xff]),
        Some("-1") => Some([0x8c, 0x8c, 0x8c]),
        Some("0") => Some([0xff, 0x52, 0x57]),
        Some("1") => Some([0xf7, 0x82, 0x1b]),
        Some("2") => Some([0xff, 0xc6, 0x00]),
        Some("3") => Some([0x62, 0xba, 0x46]),
        Some("5") => Some([0xa5, 0x50, 0xa7]),
        Some("6") => Some([0xf7, 0x4f, 0x9e]),
        Some(_) => None,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    /// The desktop portal answers for GNOME, KDE and others alike.
    pub fn accent() -> Option<[u8; 3]> {
        let output = std::process::Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--timeout",
                "2",
                "--dest",
                "org.freedesktop.portal.Desktop",
            ])
            .args(["--object-path", "/org/freedesktop/portal/desktop"])
            .args(["--method", "org.freedesktop.portal.Settings.ReadOne"])
            .args(["org.freedesktop.appearance", "accent-color"])
            .output()
            .ok()?;
        super::portal_accent(&String::from_utf8_lossy(&output.stdout))
    }
}

/// `(<(0.2, 0.5, 0.9)>,)`; numbers outside 0 to 1 mean that no color is set.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn portal_accent(answer: &str) -> Option<[u8; 3]> {
    let parts: Vec<f64> = answer
        .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e')))
        .filter_map(|part| part.parse().ok())
        .collect();
    let parts: [f64; 3] = parts.try_into().ok()?;
    parts
        .iter()
        .all(|part| (0.0..=1.0).contains(part))
        .then(|| parts.map(|part| (part * 255.0).round() as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_other_systems_say() {
        assert_eq!(portal_accent("(<(0.2, 0.5, 1.0)>,)"), Some([51, 128, 255]));
        assert_eq!(portal_accent("(<(-1.0, -1.0, -1.0)>,)"), None);
        assert_eq!(portal_accent(""), None);
        assert_eq!(macos_accent(None), Some([0, 122, 255]));
        assert_eq!(macos_accent(Some("5\n".into())), Some([0xa5, 0x50, 0xa7]));
        assert_eq!(macos_accent(Some("99".into())), None);
    }

    #[test]
    fn an_accent_is_a_color() {
        if let Some(color) = accent() {
            assert!(color.len() == 7 && color.starts_with('#'), "{color}");
        }
    }
}
