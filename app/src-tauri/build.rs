/// Everything the window may ask the program to do. `capabilities/main.json` allows it to our own page only.
const COMMANDS: &[&str] = &[
    "connect",
    "request",
    "admin_change",
    "open_name",
    "save_link",
    "accent",
    "title_bar",
    "tray",
    "update_ready",
    "update_install",
];

fn main() {
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("tauri-build");
}
