#![cfg_attr(windows, windows_subsystem = "windows")]

mod config;
mod feedback;
mod playlist;
mod state;
mod update;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod gallery;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod wallpaper;

/// `kinema.exe --engine` : le moteur seul (fond d'écran + icône près de l'horloge).
/// `kinema.exe` : ouvre la galerie, et démarre le moteur s'il ne tourne pas encore.
#[cfg(windows)]
fn main() {
    if std::env::args().any(|a| a == "--engine") {
        app::run();
    } else {
        gallery::run();
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Kinema fonctionne uniquement sous Windows.");
}
