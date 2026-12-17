//! Compiles the bundled symbolic icons into a GResource with the SDK's glib-compile-resources.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=icons");
    println!("cargo::rerun-if-changed=../assets/icon");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let status = Command::new("glib-compile-resources")
        .arg("--sourcedir=icons")
        .arg("--sourcedir=../assets/icon")
        .arg(format!(
            "--target={}",
            out.join("icons.gresource").display()
        ))
        .arg("icons/icons.gresource.xml")
        .status()
        .expect("run glib-compile-resources (part of the GLib development tools)");
    assert!(status.success(), "glib-compile-resources failed");
}
