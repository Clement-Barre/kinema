//! La galerie : la fenêtre de Kinema (menu Démarrer, clic sur l'icône).
//! Elle modifie les réglages puis prévient le moteur. Fermée, elle ne consomme plus rien.

slint::include_modules!();

use crate::config::{AttachMode, Config, INTERVALS, Source};
use crate::playlist;
use crate::sys;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, MB_ICONERROR, MB_OK, MessageBoxW, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::{PCWSTR, w};

struct State {
    cfg: Config,
    cfg_path: PathBuf,
    monitors: Vec<sys::Monitor>,
    videos: Rc<VecModel<VideoCard>>,
    /// Miniatures déjà calculées (chemin -> image).
    thumbs: HashMap<String, Image>,
    generation: Arc<AtomicU64>,
    thumb_tx: Sender<(u64, String)>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    static UI: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string())
}

fn interval_label(m: u32) -> String {
    match m {
        60 => "1 heure".into(),
        m if m % 60 == 0 => format!("{} heures", m / 60),
        1 => "1 minute".into(),
        m => format!("{m} minutes"),
    }
}

fn owner() -> Option<HWND> {
    let h = unsafe { GetForegroundWindow() };
    (!h.is_invalid()).then_some(h)
}

impl State {
    /// Écran visé dans la galerie (`None` : tous les écrans).
    fn target(&self, ui: &AppWindow) -> Option<String> {
        if self.cfg.sync_screens {
            return None;
        }
        let i = ui.get_screen_index().max(0) as usize;
        self.monitors.get(i).or(self.monitors.first()).map(|m| m.name.clone())
    }

    fn save(&self) {
        if let Err(e) = self.cfg.save(&self.cfg_path) {
            sys::log(&format!("réglages non enregistrés : {e}"));
        }
        sys::notify_engine(sys::WM_KINEMA_RELOAD);
    }

    fn refresh_library(&self, ui: &AppWindow) {
        let items: Vec<LibItem> = self
            .cfg
            .library
            .iter()
            .map(|p| {
                let is_folder = Path::new(p).is_dir();
                LibItem {
                    path: p.into(),
                    name: file_name(p).into(),
                    is_folder,
                    count: if is_folder { playlist::scan(p.as_ref()).len() as i32 } else { 0 },
                }
            })
            .collect();
        ui.set_library(ModelRc::new(VecModel::from(items)));
    }

    fn selected_path(&self, ui: &AppWindow) -> Option<String> {
        let i = ui.get_selected_lib();
        (i >= 0).then(|| self.cfg.library.get(i as usize).cloned()).flatten()
    }

    fn refresh_videos(&mut self, ui: &AppWindow) {
        let selected = self.selected_path(ui);
        let sources: Vec<String> = match &selected {
            Some(p) => vec![p.clone()],
            None => self.cfg.library.clone(),
        };
        let mut files: Vec<String> = Vec::new();
        for s in &sources {
            let p = Path::new(s);
            if p.is_dir() {
                files.extend(playlist::scan(p).into_iter().map(|f| f.to_string_lossy().to_string()));
            } else if playlist::is_video(p) {
                files.push(s.clone());
            }
        }
        let mut seen = std::collections::HashSet::new();
        files.retain(|f| seen.insert(f.to_lowercase()));

        ui.set_gallery_title(match &selected {
            Some(p) => file_name(p).into(),
            None => "Toutes les vidéos".into(),
        });
        ui.set_selected_is_folder(selected.as_deref().is_some_and(|p| Path::new(p).is_dir()));

        let batch = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let cards: Vec<VideoCard> = files
            .iter()
            .map(|f| {
                let thumb = self.thumbs.get(f).cloned();
                if thumb.is_none() {
                    let _ = self.thumb_tx.send((batch, f.clone()));
                }
                VideoCard {
                    path: f.into(),
                    name: file_name(f).into(),
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    active: false,
                }
            })
            .collect();
        self.videos.set_vec(cards);
        self.refresh_status(ui);
    }

    /// Bandeau « fond actuel » et carte mise en avant.
    fn refresh_status(&self, ui: &AppWindow) {
        let target = self.target(ui);
        let where_ = match &target {
            None if self.monitors.len() > 1 => "tous les écrans".to_string(),
            None => "l'écran".to_string(),
            Some(_) => format!("l'écran {}", ui.get_screen_index() + 1),
        };
        let src = match &target {
            None => self.cfg.source.as_ref(),
            Some(t) => self.cfg.source_for(t),
        };
        let label = match src {
            None => format!("Aucun fond vidéo sur {where_} : clique sur une vidéo pour l'appliquer."),
            Some(Source::Video(p)) => format!("Sur {where_} : {} (en boucle)", file_name(p)),
            Some(Source::Folder(f)) => format!(
                "Sur {where_} : dossier « {} » en aléatoire, nouvelle vidéo toutes les {}",
                file_name(f),
                interval_label(self.cfg.interval_minutes)
            ),
        };
        ui.set_current_label(label.into());
        ui.set_has_source(src.is_some());
        let active = match src {
            Some(Source::Video(p)) => p.to_lowercase(),
            _ => String::new(),
        };
        for i in 0..self.videos.row_count() {
            if let Some(mut c) = self.videos.row_data(i) {
                let a = c.path.to_lowercase() == active;
                if c.active != a {
                    c.active = a;
                    self.videos.set_row_data(i, c);
                }
            }
        }
    }

    fn load_settings_into(&self, ui: &AppWindow) {
        let c = &self.cfg;
        ui.set_sync_screens(c.sync_screens);
        ui.set_interval_index(INTERVALS.iter().position(|&m| m == c.interval_minutes).unwrap_or(3) as i32);
        ui.set_sound(!c.mute);
        ui.set_pause_fullscreen(c.pause_fullscreen);
        ui.set_pause_battery(c.pause_battery);
        ui.set_pause_locked(c.pause_locked);
        ui.set_autostart(sys::autostart_enabled());
        ui.set_attach_index(match c.attach_mode {
            AttachMode::Auto => 0,
            AttachMode::Workerw => 1,
            AttachMode::Progman => 2,
        });
    }

    /// Ajoute un dossier ou une vidéo ; s'il n'y avait encore aucun fond, il est appliqué tout de suite.
    fn add(&mut self, ui: &AppWindow, path: String, source: Source) {
        self.cfg.add_to_library(&path);
        let target = self.target(ui);
        let current = match &target {
            None => self.cfg.source.as_ref(),
            Some(t) => self.cfg.source_for(t),
        };
        if current.is_none() {
            self.cfg.set_source(target.as_deref(), source);
        }
        self.save();
        self.refresh_library(ui);
        if let Some(i) = self.cfg.library.iter().position(|p| *p == path) {
            ui.set_selected_lib(i as i32);
        }
        self.refresh_videos(ui);
    }
}

fn with_state(f: impl FnOnce(&mut State, &AppWindow)) {
    let state = STATE.with(|s| s.borrow().clone());
    let ui = UI.with(|u| u.borrow().as_ref().and_then(|w| w.upgrade()));
    if let (Some(state), Some(ui)) = (state, ui) {
        f(&mut state.borrow_mut(), &ui);
    }
}

/// Calcule les miniatures sur un fil à part, sans bloquer la fenêtre.
fn start_thumbnail_worker(generation: Arc<AtomicU64>) -> Sender<(u64, String)> {
    let (tx, rx) = channel::<(u64, String)>();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        for (batch, path) in rx {
            if batch != generation.load(Ordering::SeqCst) {
                continue; // liste changée entre-temps
            }
            let Some((px, w, h)) = sys::thumbnail(&path, 360) else { continue };
            let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h);
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|st, _ui| {
                    let img = Image::from_rgba8(buf);
                    st.thumbs.insert(path.clone(), img.clone());
                    for i in 0..st.videos.row_count() {
                        if let Some(mut c) = st.videos.row_data(i) {
                            if c.path.as_str() == path {
                                c.thumb = img.clone();
                                c.has_thumb = true;
                                st.videos.set_row_data(i, c);
                            }
                        }
                    }
                });
            });
        }
    });
    tx
}

pub fn run() {
    unsafe {
        // Une seule galerie : si elle est déjà ouverte, on la ramène devant.
        let _mutex = CreateMutexW(None, true, w!("Local\\KinemaGallery"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(PCWSTR::null(), w!("Kinema")) {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if sys::engine_window().is_none() {
        sys::start_engine();
    }

    let ui = match AppWindow::new() {
        Ok(ui) => ui,
        Err(e) => {
            sys::log(&format!("galerie impossible à ouvrir : {e}"));
            let msg = sys::wide(&format!("La fenêtre de Kinema n'a pas pu s'ouvrir :\n{e}\n\nLe fond vidéo continue de fonctionner."));
            unsafe {
                MessageBoxW(None, PCWSTR(msg.as_ptr()), w!("Kinema"), MB_OK | MB_ICONERROR);
            }
            return;
        }
    };

    let cfg_path = sys::config_path();
    let generation = Arc::new(AtomicU64::new(0));
    let monitors = sys::monitors();
    let state = Rc::new(RefCell::new(State {
        cfg: Config::load(&cfg_path),
        cfg_path,
        monitors: monitors.clone(),
        videos: Rc::new(VecModel::default()),
        thumbs: HashMap::new(),
        thumb_tx: start_thumbnail_worker(generation.clone()),
        generation,
    }));
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    UI.with(|u| *u.borrow_mut() = Some(ui.as_weak()));

    // Contenu initial
    let screens: Vec<SharedString> = monitors
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (w, h) = (m.rect.right - m.rect.left, m.rect.bottom - m.rect.top);
            let main = if m.rect.left == 0 && m.rect.top == 0 { " (principal)" } else { "" };
            format!("Écran {} · {w}×{h}{main}", i + 1).into()
        })
        .collect();
    ui.set_screens(ModelRc::new(VecModel::from(screens)));
    let intervals: Vec<SharedString> = INTERVALS.iter().map(|&m| interval_label(m).into()).collect();
    ui.set_intervals(ModelRc::new(VecModel::from(intervals)));
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    {
        let st = state.borrow();
        ui.set_videos(ModelRc::from(st.videos.clone()));
        st.load_settings_into(&ui);
        st.refresh_library(&ui);
    }
    state.borrow_mut().refresh_videos(&ui);

    // Actions
    ui.on_add_folder(|| {
        if let Some(p) = sys::pick_folder(owner()) {
            with_state(|st, ui| st.add(ui, p.clone(), Source::Folder(p)));
        }
    });
    ui.on_add_video(|| {
        if let Some(p) = sys::pick_video(owner()) {
            with_state(|st, ui| st.add(ui, p.clone(), Source::Video(p)));
        }
    });
    ui.on_remove_lib(|i| {
        with_state(|st, ui| {
            if let Some(p) = st.cfg.library.get(i as usize).cloned() {
                st.cfg.remove_from_library(&p);
                st.save();
                ui.set_selected_lib(-1);
                st.refresh_library(ui);
                st.refresh_videos(ui);
            }
        })
    });
    ui.on_select_lib(|i| {
        with_state(|st, ui| {
            ui.set_selected_lib(i);
            st.refresh_videos(ui);
        })
    });
    ui.on_apply_video(|path| {
        with_state(|st, ui| {
            let target = st.target(ui);
            st.cfg.set_source(target.as_deref(), Source::Video(path.to_string()));
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_apply_folder(|| {
        with_state(|st, ui| {
            if let Some(p) = st.selected_path(ui).filter(|p| Path::new(p).is_dir()) {
                let target = st.target(ui);
                st.cfg.set_source(target.as_deref(), Source::Folder(p));
                st.save();
                st.refresh_status(ui);
            }
        })
    });
    ui.on_clear_source(|| {
        with_state(|st, ui| {
            let target = st.target(ui);
            st.cfg.clear_source(target.as_deref());
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_next_video(|| sys::notify_engine(sys::WM_KINEMA_NEXT));
    ui.on_screen_changed(|_| with_state(|st, ui| st.refresh_status(ui)));
    ui.on_sync_changed(|sync| {
        with_state(|st, ui| {
            let names: Vec<String> = st.monitors.iter().map(|m| m.name.clone()).collect();
            st.cfg.set_sync(sync, &names);
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_settings_changed(|| {
        with_state(|st, ui| {
            let c = &mut st.cfg;
            c.interval_minutes = INTERVALS.get(ui.get_interval_index().max(0) as usize).copied().unwrap_or(10);
            c.mute = !ui.get_sound();
            c.pause_fullscreen = ui.get_pause_fullscreen();
            c.pause_battery = ui.get_pause_battery();
            c.pause_locked = ui.get_pause_locked();
            c.attach_mode = match ui.get_attach_index() {
                1 => AttachMode::Workerw,
                2 => AttachMode::Progman,
                _ => AttachMode::Auto,
            };
            if ui.get_autostart() != sys::autostart_enabled() {
                sys::set_autostart(ui.get_autostart());
            }
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_open_log(|| sys::open_path(&sys::log_path().to_string_lossy()));

    if let Err(e) = ui.run() {
        sys::log(&format!("galerie : {e}"));
    }
}
