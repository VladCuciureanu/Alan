//! The Windows service around alan-net, and what the installer needs admin rights for.
//!
//!     alan-service.exe service               started by Windows only
//!     alan-service.exe network <handle>...   started by the service only, without rights; see sandbox.rs
//!     alan-service.exe install               after the files are in place; also over an older version
//!     alan-service.exe stop                  before the files are replaced; `install` allows starting it again
//!     alan-service.exe check <name=sum>...   whether the files beside this program are the ones the installer brought
//!     alan-service.exe admin <change>        asks, and then has an owner key sign a change; see admin.rs
//!     alan-service.exe uninstall [--forget]  --forget also deletes keys and rooms

#[cfg(windows)]
mod admin;
#[cfg(windows)]
mod authority;
#[cfg(windows)]
mod calls;
#[cfg(windows)]
mod channel;
#[cfg(windows)]
mod client;
#[cfg(windows)]
mod clients;
#[cfg(windows)]
mod firewall;
#[cfg(windows)]
mod folder;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod names;
#[cfg(windows)]
mod network;
#[cfg(windows)]
mod packets;
#[cfg(windows)]
mod roots;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod sandbox;
#[cfg(windows)]
mod scm;
#[cfg(windows)]
mod setup;
#[cfg(all(windows, debug_assertions))]
mod trial;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if let ["admin", change] = args[..] {
        return admin::run(None, change);
    }
    // On another pipe, for tests.
    #[cfg(debug_assertions)]
    if let ["admin-on", pipe, change] = args[..] {
        return admin::run(Some(pipe), change);
    }
    #[cfg(debug_assertions)]
    if let ["trial", place, ref what @ ..] = args[..] {
        return trial::run(place, what).map_or_else(
            |e| {
                eprintln!("{e:#}");
                std::process::ExitCode::FAILURE
            },
            |code| std::process::ExitCode::from(code as u8),
        );
    }
    let result = match args[..] {
        ["service"] => scm::dispatch(),
        ["network", calls, windows, log] => network::run([calls, windows, log], None),
        #[cfg(debug_assertions)]
        ["network", calls, windows, log, desk] => network::run([calls, windows, log], Some(desk)),
        ["install"] => setup::install(),
        ["stop"] => scm::stop(),
        ["check", ref sums @ ..] => setup::check(sums),
        ["uninstall"] => setup::uninstall(false),
        ["uninstall", "--forget"] => setup::uninstall(true),
        // As an ordinary program of the current user, for tests.
        #[cfg(debug_assertions)]
        ["trial-inside", answers, ref what @ ..] => trial::inside(answers, what),
        #[cfg(debug_assertions)]
        ["console", state, pipe] => run::console(state, pipe, None),
        #[cfg(debug_assertions)]
        ["console", state, pipe, desk] => run::console(state, pipe, Some(desk)),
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
