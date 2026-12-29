#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod config;
#[cfg(target_os = "linux")]
mod gamemode;
#[cfg(target_os = "linux")]
mod licenses;
#[cfg(target_os = "linux")]
mod logic;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod ui;
#[cfg(target_os = "linux")]
mod words;

#[cfg(target_os = "linux")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Aetheryte Linux requires Linux");
}
