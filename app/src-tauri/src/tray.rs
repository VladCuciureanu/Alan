//! Alan next to the clock. Closing the window only hides it: the connection stays until the user quits.

use serde::Deserialize;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewWindow, WindowEvent};

use crate::Alan;
use crate::service::Message;

const ID: &str = "alan";

/// What the menu says, in the language of the page. `power`: what the switch would do, if it can do anything.
#[derive(Deserialize)]
pub struct Texts {
    tip: String,
    open: String,
    power: Option<String>,
    quit: String,
    on: bool,
    colors: Plate,
}

/// The top and the bottom of the icon's plate, each as red, green and blue.
type Plate = [[u8; 3]; 2];

/// Closing hides the window only if there is an icon that brings it back.
pub fn add(app: &AppHandle, window: &WebviewWindow) {
    let made = TrayIconBuilder::with_id(ID)
        .icon(icon(app, false, None))
        .tooltip("Alan")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app),
            "power" => {
                tell(app, Message::Press);
            }
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show(icon.app_handle());
            }
        })
        .build(app);
    if made.is_err() {
        return;
    }
    let app = app.clone();
    let window = window.clone();
    window.clone().on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            // The page explains it the first time, and then hides the window. Without a page there is nothing to say.
            if !tell(&app, Message::Closing) {
                let _ = window.hide();
            }
        }
    });
}

/// Whether the page listens.
fn tell(app: &AppHandle, message: Message) -> bool {
    let alan = app.state::<Alan>();
    let listener = alan.window.lock().unwrap();
    listener
        .channel
        .as_ref()
        .is_some_and(|channel| channel.send(message).is_ok())
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The end of the program is the end of its connection to the service, which then switches off.
pub fn quit(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        crate::place::note(&window);
    }
    app.exit(0);
}

#[tauri::command]
pub fn tray(texts: Texts, app: AppHandle) {
    // An icon that keeps its old menu still opens the window
    let _ = change(&texts, &app);
}

fn change(texts: &Texts, app: &AppHandle) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(ID) else {
        return Ok(());
    };
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(app, &[&item("open", &texts.open)?])?;
    if let Some(power) = &texts.power {
        menu.append(&item("power", power)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&item("quit", &texts.quit)?)?;
    tray.set_menu(Some(menu))?;
    tray.set_tooltip(Some(&texts.tip))?;
    // Also the taskbar's icon while the window is open. The one in the program's file cannot change.
    if let Some(window) = app.get_webview_window("main") {
        window.set_icon(icon(app, true, Some(texts.colors)))?;
    }
    tray.set_icon(Some(icon(app, texts.on, Some(texts.colors))))
}

/// Alan's face: in color while he is connected, else gray.
fn icon(app: &AppHandle, on: bool, plate: Option<Plate>) -> Image<'static> {
    let icon = app.default_window_icon().expect("the program has an icon");
    let mut points = icon.rgba().to_vec();
    if let Some(plate) = plate {
        paint(&mut points, icon.width(), plate);
    }
    if !on {
        gray(&mut points);
    }
    Image::new_owned(points, icon.width(), icon.height())
}

/// Another color for the plate. The icon is a white face on a blue without any red, so a point's red says how much of
/// the face it shows.
fn paint(points: &mut [u8], width: u32, [top, low]: Plate) {
    let rows = points.chunks_exact_mut(width as usize * 4);
    let last = (rows.len().max(2) - 1) as f32;
    for (y, row) in rows.enumerate() {
        let down = y as f32 / last;
        for point in row.as_chunks_mut::<4>().0 {
            let face = f32::from(point[0]) / 255.0;
            for (i, part) in point[..3].iter_mut().enumerate() {
                let plate = f32::from(top[i]) * (1.0 - down) + f32::from(low[i]) * down;
                *part = (plate + (255.0 - plate) * face).round() as u8;
            }
        }
    }
}

fn gray(points: &mut [u8]) {
    for point in points.as_chunks_mut::<4>().0 {
        let [r, g, b] = [point[0], point[1], point[2]].map(u32::from);
        let light = ((r * 2126 + g * 7152 + b * 722) / 10_000) as u8;
        point[..3].fill(light);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paint_changes_the_plate_and_keeps_the_face() {
        // Two rows: plate and face, then half a face and nothing
        let mut points = [
            0, 146, 198, 255, 255, 255, 255, 255, 128, 170, 188, 255, 0, 0, 0, 0,
        ];
        super::paint(&mut points, 2, [[200, 10, 20], [100, 0, 0]]);
        assert_eq!(points[..8], [200, 10, 20, 255, 255, 255, 255, 255]);
        assert_eq!(points[8..12], [178, 128, 128, 255]);
        assert_eq!(points[15], 0);
    }

    #[test]
    fn gray_keeps_white_and_what_is_see_through() {
        let mut points = [255, 255, 255, 255, 0, 146, 198, 128];
        super::gray(&mut points);
        assert_eq!(points[..4], [255, 255, 255, 255]);
        assert_eq!((points[4], points[5], points[7]), (points[5], points[6], 128));
    }
}
