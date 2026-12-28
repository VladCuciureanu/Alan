//! The Windows service around alan-net, and what the installer needs admin rights for.
//!
//!     alan-service.exe service               started by Windows only
//!     alan-service.exe install               after the files are in place; also over an older version
//!     alan-service.exe stop                  before the files are replaced
//!     alan-service.exe uninstall [--forget]  --forget also deletes keys and rooms

#[cfg(windows)]
mod firewall;
#[cfg(windows)]
mod folder;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod names;
#[cfg(windows)]
mod roots;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod scm;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["service"] => scm::dispatch(),
        ["install"] => setup::install(),
        ["stop"] => scm::stop(),
        ["uninstall"] => setup::uninstall(false),
        ["uninstall", "--forget"] => setup::uninstall(true),
        // As an ordinary program of the current user, for tests.
        #[cfg(debug_assertions)]
        ["console", state, pipe, control, alan] => run::console(state, pipe, control, alan),
        _ => Err(anyhow::anyhow!("Alan's service is started by the app Alan.")),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This program is for Windows. Use `alan daemon` here.");
}
