#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod link;
mod look;
mod pipe;
mod place;
mod request;
mod service;
mod tray;
mod update;

use std::sync::{Arc, Mutex};

use serde_json::Value;
use tauri::ipc::Channel;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use request::Request;
use service::{Failure, Message, Service};

/// Narrow like Hamachi's window, with a little more room for names and addresses.
const WIDTH: f64 = 312.0;
const HEIGHT: f64 = 560.0;

#[derive(Default)]
struct Alan {
    service: tokio::sync::Mutex<Option<Arc<Service>>>,
    window: Mutex<Listener>,
}

/// The page, once it listens, and an invite that came before that.
#[derive(Default)]
struct Listener {
    channel: Option<Channel<Message>>,
    invite: Option<String>,
}

impl Listener {
    fn pass_on_invite(&mut self) {
        if let (Some(channel), Some(code)) = (&self.channel, &self.invite)
            && channel.send(Message::Link { code: code.clone() }).is_ok()
        {
            self.invite = None;
        }
    }
}

/// Opens the connection to the service, or a new one, and answers with the service's greeting.
#[tauri::command]
async fn connect(
    messages: Channel<Message>,
    window: WebviewWindow,
    alan: State<'_, Alan>,
) -> Result<Value, Failure> {
    let _ = window.show();
    {
        let mut listener = alan.window.lock().unwrap();
        listener.channel = Some(messages.clone());
        listener.pass_on_invite();
    }
    let mut current = alan.service.lock().await;
    *current = None;
    let service = Service::new(pipe::open().await?, move |message| {
        let _ = messages.send(message);
    });
    let hello = service.hello().await?;
    *current = Some(Arc::new(service));
    Ok(hello)
}

#[tauri::command]
async fn request(request: Request, alan: State<'_, Alan>) -> Result<Value, Failure> {
    ask(&request, &alan).await
}

async fn ask(request: &Request, alan: &Alan) -> Result<Value, Failure> {
    let service = alan.service.lock().await.clone();
    service
        .ok_or_else(|| Failure::new("service_gone", "not connected"))?
        .ask(request)
        .await
}

/// Opens a name under `.alan` in the browser of the system.
#[tauri::command(async)]
fn open_name(name: String, https: bool) -> Result<(), Failure> {
    let address = link::address_of(&name, https).ok_or_else(|| Failure::new("not_alan", name))?;
    open::that_detached(address).map_err(|e| Failure::new("no_browser", e.to_string()))
}

fn take_invite(app: &AppHandle, args: &[String]) {
    let Some(code) = link::invite_in(args) else { return };
    let alan = app.state::<Alan>();
    let mut listener = alan.window.lock().unwrap();
    listener.invite = Some(code);
    listener.pass_on_invite();
}

fn main() {
    if let Some(code) = update::with_admin_rights() {
        std::process::exit(code);
    }
    tauri::Builder::default()
        // The first plugin, so that a second start ends before it does anything.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            tray::show(app);
            take_invite(app, &args);
        }))
        .manage(Alan::default())
        .invoke_handler(tauri::generate_handler![
            connect,
            request,
            admin::admin_change,
            open_name,
            look::accent,
            look::title_bar,
            tray::tray,
            update::update_ready,
            update::update_install
        ])
        .setup(|app| {
            take_invite(app.handle(), &std::env::args().collect::<Vec<_>>());
            let (width, height) = fitting_size(app.handle());
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Alan")
                .inner_size(width, height)
                .min_inner_size(240.0, 360.0)
                // The page draws the title bar; the system still gives the shadow and the edges to pull
                .decorations(false)
                .shadow(true)
                .center()
                .visible(false)
                .on_navigation(|url| {
                    url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost") || cfg!(dev)
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()?;
            place::remember(&window);
            tray::add(app.handle(), &window);
            update::start(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the window could not be opened");
}

/// The usual size, or less on a small or strongly scaled screen.
fn fitting_size(app: &AppHandle) -> (f64, f64) {
    let Ok(Some(monitor)) = app.primary_monitor() else {
        return (WIDTH, HEIGHT);
    };
    let screen = monitor.size().to_logical::<f64>(monitor.scale_factor());
    (WIDTH.min(screen.width * 0.92), HEIGHT.min(screen.height * 0.84))
}
