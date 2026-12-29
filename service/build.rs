//! Puts Microsoft's C runtime into the program, as Tauri does for the window: a new Windows has no VCRUNTIME140.dll. What remains,
//! ucrtbase.dll, is part of Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let set = |name: &str| std::env::var(name).unwrap_or_default();
    if set("CARGO_CFG_TARGET_ENV") != "msvc" || set("PROFILE") != "release" {
        return;
    }
    for library in ["libucrt", "msvcrt", "vcruntime"] {
        println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:{library}.lib");
    }
    for library in ["libcmt", "libvcruntime", "ucrt"] {
        println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:{library}.lib");
    }
}
