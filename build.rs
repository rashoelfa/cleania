// Embeds assets/cleania.ico as resource 1 in both Windows exes (Explorer, taskbar, Start Menu).
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/cleania.rc");
    println!("cargo:rerun-if-changed=assets/cleania.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let res = PathBuf::from(env::var("OUT_DIR").unwrap()).join("cleania.res");
    // `zig rc` ships with the zig toolchain cargo-zigbuild already uses.
    let status = Command::new("zig")
        .args(["rc", "/fo"])
        .arg(&res)
        .arg("assets/cleania.rc")
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res.display()),
        other => println!("cargo:warning=icon not embedded (zig rc failed: {other:?})"),
    }
}
