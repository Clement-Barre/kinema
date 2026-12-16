//! Aperçu de la galerie sans ouvrir de fenêtre, pour vérifier l'interface :
//! `KINEMA_SNAPSHOTS=<dossier> cargo test ui_snapshots -- --ignored`
//! écrit une image PPM par écran de la galerie. `KINEMA_SNAPSHOT_VIDEOS` (facultatif) désigne un
//! dossier de vidéos dont les miniatures servent de contenu ; sinon des dégradés les remplacent.

use super::*;
use slint::Rgb8Pixel;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PlatformError, WindowAdapter, WindowEvent};
use std::time::Duration;

struct Headless(Rc<MinimalSoftwareWindow>, std::time::Instant);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        self.1.elapsed()
    }
}

fn gradient(seed: usize) -> Image {
    let (w, h) = (480u32, 270u32);
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let base = [(28, 46, 92), (92, 54, 40), (30, 80, 70), (74, 40, 84), (96, 80, 36)][seed % 5];
    for (i, p) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let t = (x + y) * 160 / (w + h);
        *p = Rgba8Pixel { r: (base.0 + t).min(255) as u8, g: (base.1 + t).min(255) as u8, b: (base.2 + t).min(255) as u8, a: 255 };
    }
    Image::from_rgba8(buf)
}

fn cards() -> Vec<VideoCard> {
    let real: Vec<(String, Image)> = std::env::var("KINEMA_SNAPSHOT_VIDEOS")
        .ok()
        .map(|dir| {
            playlist::scan(Path::new(&dir))
                .iter()
                .take(12)
                .filter_map(|f| {
                    let path = f.to_string_lossy().to_string();
                    let (px, w, h) = sys::thumbnail(&path, 480)?;
                    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h);
                    Some((config::pretty_name(&path), Image::from_rgba8(buf)))
                })
                .collect()
        })
        .unwrap_or_default();
    let names = ["planet-encre", "planet-calypso", "foret-sous-la-neige", "nuit-en-ville", "ocean", "aurore"];
    let items: Vec<(String, Image)> =
        if real.is_empty() { (0..9).map(|i| (names[i % names.len()].to_string(), gradient(i))).collect() } else { real };
    items
        .into_iter()
        .enumerate()
        .map(|(i, (name, thumb))| VideoCard {
            path: name.as_str().into(),
            name: name.into(),
            thumb,
            has_thumb: true,
            playing: i == 1,
            hidden: i == 4,
        })
        .collect()
}

fn save(window: &MinimalSoftwareWindow, ui: &AppWindow, dir: &str, name: &str) {
    let size = window.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let mut buf = vec![Rgb8Pixel::default(); w * h];
    // Les animations ont le temps de se terminer avant la capture.
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(150));
        slint::platform::update_timers_and_animations();
        ui.window().request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, w);
        });
    }
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.extend(buf.iter().flat_map(|p| [p.r, p.g, p.b]));
    std::fs::write(Path::new(dir).join(format!("{name}.ppm")), out).unwrap();
}

#[test]
#[ignore]
fn ui_snapshots() {
    let Ok(dir) = std::env::var("KINEMA_SNAPSHOTS") else { return };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone(), std::time::Instant::now()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(slint::PhysicalSize::new(1180, 740));
    ui.show().unwrap();

    let strings = |v: &[&str]| ModelRc::new(VecModel::from(v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>()));
    ui.set_screens(strings(&["Écran 1 · 1920×1200 (principal)", "Écran 2 · 1920×1080"]));
    ui.set_intervals(strings(&["1 minute", "5 minutes", "10 minutes", "15 minutes"]));
    ui.set_interval_index(3);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_library(ModelRc::new(VecModel::from(vec![LibItem {
        path: "Wallpaper".into(),
        name: "Wallpaper".into(),
        is_folder: true,
        count: 20,
    }])));
    ui.set_playlists(ModelRc::new(VecModel::from(vec![
        PlaylistItem { name: "Planètes".into(), count: 7 },
        PlaylistItem { name: "Jeux".into(), count: 4 },
    ])));
    ui.set_videos(ModelRc::new(VecModel::from(cards())));
    ui.set_has_source(true);
    ui.set_is_random(true);
    ui.set_current_label("Tous les écrans · playlist « Planètes » en aléatoire, toutes les 15 minutes".into());
    ui.set_now_playing("planet-calypso".into());
    ui.set_random_label("Tout lire en aléatoire".into());
    ui.set_now_thumb(cards()[1].thumb.clone());
    ui.set_has_now_thumb(true);
    ui.set_pause_fullscreen(true);
    ui.set_pause_locked(true);
    ui.set_pause_covered(true);
    ui.set_fps_index(1);
    ui.set_update_status("Kinema est à jour.".into());

    save(&window, &ui, &dir, "galerie");
    // Survol d'une miniature.
    window.dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(660.0, 240.0) });
    save(&window, &ui, &dir, "survol");
    window.dispatch_event(WindowEvent::PointerExited);
    ui.set_page(1);
    save(&window, &ui, &dir, "reglages");
    ui.set_page(2);
    save(&window, &ui, &dir, "retours");
    ui.set_page(0);
    ui.set_pl_mode(0);
    ui.set_pl_open(true);
    save(&window, &ui, &dir, "dialogue");
    ui.set_pl_mode(3);
    save(&window, &ui, &dir, "suppression");
    ui.set_pl_open(false);
    ui.set_videos(ModelRc::new(VecModel::<VideoCard>::default()));
    ui.set_has_source(false);
    ui.set_is_random(false);
    ui.set_now_playing("Aucun fond pour l'instant".into());
    ui.set_has_now_thumb(false);
    ui.set_random_label("".into());
    ui.set_current_label("Ton écran · clique sur une vidéo pour la mettre à l'écran".into());
    save(&window, &ui, &dir, "vide");
    // Cas le plus serré : taille minimale, playlist ouverte, un fond par écran.
    ui.set_videos(ModelRc::new(VecModel::from(cards())));
    ui.set_has_source(true);
    ui.set_is_random(true);
    ui.set_has_now_thumb(true);
    ui.set_now_playing("Flea caravan hollow knight silksong".into());
    ui.set_current_label("Écran 2 · playlist « Planètes » en aléatoire, toutes les 15 minutes".into());
    ui.set_selected_pl(0);
    ui.set_gallery_title("Planètes et grands espaces".into());
    ui.set_random_label("Lire la playlist en aléatoire".into());
    ui.set_sync_screens(false);
    ui.set_update_version("9.9.9".into());
    window.set_size(slint::PhysicalSize::new(860, 540));
    save(&window, &ui, &dir, "etroit");
}
