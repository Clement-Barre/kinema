#![cfg_attr(windows, windows_subsystem = "windows")]

mod config;
mod playlist;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod wallpaper;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Kinema fonctionne uniquement sous Windows.");
}
