//! La galerie : la fenêtre de Kinema (menu Démarrer, clic sur l'icône).
//! Elle modifie les réglages puis prévient le moteur. Fermée, elle ne consomme plus rien.

slint::include_modules!();

use crate::config::{self, AttachMode, Config, INTERVALS, Source};
use crate::feedback;
use crate::state::PlayState;
use crate::update::Available;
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
    /// Ce que le moteur joue (relu chaque seconde).
    play_state: PlayState,
    state_mtime: Option<std::time::SystemTime>,
    update: Option<Available>,
    /// Vidéo montrée dans le cadre « À l'écran ».
    now_path: Option<String>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    static UI: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
}

#[cfg(test)]
#[path = "snapshot.rs"]
mod snapshot;

fn file_name(p: &str) -> String {
    config::file_name(p)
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

    fn refresh_playlists(&self, ui: &AppWindow) {
        let items: Vec<PlaylistItem> = self
            .cfg
            .playlists
            .iter()
            .map(|p| PlaylistItem { name: p.name.clone().into(), count: p.videos.len() as i32 })
            .collect();
        ui.set_playlists(ModelRc::new(VecModel::from(items)));
    }

    /// Nom de la playlist ouverte dans la galerie.
    fn selected_playlist(&self, ui: &AppWindow) -> Option<String> {
        let i = ui.get_selected_pl();
        (i >= 0).then(|| self.cfg.playlists.get(i as usize).map(|p| p.name.clone())).flatten()
    }

    fn selected_path(&self, ui: &AppWindow) -> Option<String> {
        let i = ui.get_selected_lib();
        (i >= 0).then(|| self.cfg.library.get(i as usize).cloned()).flatten()
    }

    fn random_source(&self, ui: &AppWindow) -> Option<Source> {
        playlist::random_source(&self.cfg, self.selected_playlist(ui).as_deref(), self.selected_path(ui).as_deref())
    }

    fn refresh_videos(&mut self, ui: &AppWindow) {
        let selected = self.selected_path(ui);
        let playlist = self.selected_playlist(ui);
        let mut files: Vec<String> = match (&selected, &playlist) {
            (_, Some(name)) => self
                .cfg
                .playlist(name)
                .map(|p| p.videos.iter().filter(|v| Path::new(v).is_file()).cloned().collect())
                .unwrap_or_default(),
            (selected, None) => match selected {
            Some(p) if Path::new(p).is_dir() => playlist::scan(Path::new(p)).into_iter().map(|f| f.to_string_lossy().to_string()).collect(),
            Some(p) => vec![p.clone()],
            None => playlist::library_files(&self.cfg).into_iter().map(|f| f.to_string_lossy().to_string()).collect(),
            },
        };
        files.retain(|f| playlist::is_video(Path::new(f)));

        ui.set_gallery_title(match (&selected, &playlist) {
            (_, Some(name)) => name.as_str().into(),
            (Some(p), None) => file_name(p).into(),
            (None, None) => "Toutes les vidéos".into(),
        });
        let is_folder = playlist.is_none() && selected.as_deref().is_some_and(|p| Path::new(p).is_dir());
        ui.set_selected_is_folder(is_folder);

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
                    name: self.cfg.display_name(f).into(),
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    playing: false,
                    hidden: self.cfg.is_hidden(f),
                }
            })
            .collect();
        self.videos.set_vec(cards);
        self.refresh_status(ui);
    }

    /// Bandeau « fond actuel » et contour bleu sur la vidéo qui passe.
    fn refresh_status(&mut self, ui: &AppWindow) {
        let target = self.target(ui);
        let where_ = match &target {
            None if self.monitors.len() > 1 => "Tous les écrans".to_string(),
            None => "Ton écran".to_string(),
            Some(_) => format!("Écran {}", ui.get_screen_index() + 1),
        };
        let src = match &target {
            None => self.cfg.source.as_ref(),
            Some(t) => self.cfg.source_for(t),
        };
        // Vidéo en cours sur l'écran visé (ou sur n'importe quel écran en mode « même fond »).
        let now = match &target {
            Some(t) => self.play_state.playing.get(t).cloned(),
            None => self.play_state.playing.values().next().cloned(),
        };
        let every = interval_label(self.cfg.interval_minutes);
        let mut label = match src {
            None => format!("{where_} · clique sur une vidéo pour la mettre à l'écran"),
            Some(Source::Video(_)) => format!("{where_} · en boucle"),
            Some(Source::Folder(f)) => format!("{where_} · dossier « {} » en aléatoire, toutes les {every}", file_name(f)),
            Some(Source::Library) => format!("{where_} · toutes les vidéos en aléatoire, toutes les {every}"),
            Some(Source::Playlist(n)) => format!("{where_} · playlist « {n} » en aléatoire, toutes les {every}"),
        };
        let random = matches!(src, Some(Source::Folder(_) | Source::Library | Source::Playlist(_)));
        if self.play_state.paused && src.is_some() {
            label.push_str(" · en pause");
        }
        // Cadre « À l'écran » : une vidéo fixe est connue tout de suite, sans attendre le moteur.
        let now_path = match src {
            None => None,
            Some(Source::Video(p)) => Some(p.clone()),
            Some(_) => now.clone(),
        };
        ui.set_now_playing(match (&now_path, src) {
            (Some(n), _) => self.cfg.display_name(n).into(),
            (None, Some(_)) => "Démarrage…".into(),
            (None, None) => "Aucun fond pour l'instant".into(),
        });

        // Bouton « aléatoire » : pour ce qui est ouvert dans la galerie, sauf si ça passe déjà.
        let candidate = self.random_source(ui);
        let showing = candidate.is_some() && src == candidate.as_ref();
        ui.set_showing_this(showing);
        ui.set_random_label(match &candidate {
            _ if showing => "".into(),
            Some(Source::Playlist(_)) => "Lire la playlist en aléatoire".into(),
            Some(Source::Folder(_)) => "Lire le dossier en aléatoire".into(),
            Some(_) => "Tout lire en aléatoire".into(),
            None => "".into(),
        });
        ui.set_current_label(label.into());
        ui.set_has_source(src.is_some());
        ui.set_is_random(random);
        self.now_path = now_path;
        self.show_now_thumb(ui);
        let now = now.map(|n| config::key(&n)).unwrap_or_default();
        for i in 0..self.videos.row_count() {
            if let Some(mut c) = self.videos.row_data(i) {
                let playing = src.is_some() && config::key(&c.path) == now;
                let hidden = self.cfg.is_hidden(&c.path);
                let name: SharedString = self.cfg.display_name(&c.path).into();
                if c.playing != playing || c.hidden != hidden || c.name != name {
                    c.playing = playing;
                    c.hidden = hidden;
                    c.name = name;
                    self.videos.set_row_data(i, c);
                }
            }
        }
    }

    /// Miniature du cadre « À l'écran » (demandée au fil des miniatures si elle manque).
    fn show_now_thumb(&self, ui: &AppWindow) {
        let thumb = self.now_path.as_ref().and_then(|p| self.thumbs.get(p));
        ui.set_has_now_thumb(thumb.is_some());
        ui.set_now_thumb(thumb.cloned().unwrap_or_default());
        if let (Some(p), None) = (&self.now_path, thumb) {
            let _ = self.thumb_tx.send((self.generation.load(Ordering::SeqCst), p.clone()));
        }
    }

    /// Relit l'état du moteur s'il a changé (appelé chaque seconde).
    fn poll_engine(&mut self, ui: &AppWindow) {
        let path = sys::state_path();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime != self.state_mtime {
            self.state_mtime = mtime;
            self.play_state = PlayState::load(&path);
            self.refresh_status(ui);
        }
    }

    fn set_update(&mut self, ui: &AppWindow, result: Result<Option<Available>, String>) {
        ui.set_update_busy(false);
        match result {
            Ok(Some(up)) => {
                ui.set_update_version(up.version.clone().into());
                ui.set_update_status(format!("La version {} est prête à être installée.", up.version).into());
                self.update = Some(up);
            }
            Ok(None) => {
                ui.set_update_version("".into());
                ui.set_update_status("Kinema est à jour.".into());
                self.update = None;
            }
            Err(e) => {
                sys::log(&format!("recherche de mise à jour impossible : {e}"));
                ui.set_update_status("Impossible de joindre GitHub (connexion internet ?).".into());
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
        ui.set_pause_covered(c.pause_covered);
        ui.set_fps_index(config::FPS_CHOICES.iter().position(|&f| f == c.max_fps).unwrap_or(1) as i32);
        ui.set_autostart(sys::autostart_enabled());
        ui.set_check_updates(c.check_updates);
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
        ui.set_selected_pl(-1);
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
            let Some((px, w, h)) = sys::thumbnail(&path, 480) else { continue };
            let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&px, w, h);
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|st, ui| {
                    let img = Image::from_rgba8(buf);
                    st.thumbs.insert(path.clone(), img.clone());
                    if st.now_path.as_deref() == Some(path.as_str()) {
                        st.show_now_thumb(ui);
                    }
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

/// Cherche une mise à jour sur un fil à part, puis affiche le résultat.
fn check_update_async() {
    std::thread::spawn(|| {
        let result = sys::fetch_update();
        let _ = slint::invoke_from_event_loop(move || with_state(|st, ui| st.set_update(ui, result)));
    });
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
        play_state: PlayState::default(),
        state_mtime: None,
        update: None,
        now_path: None,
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
        ui.set_update_status("".into());
        st.load_settings_into(&ui);
        st.refresh_library(&ui);
        st.refresh_playlists(&ui);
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
            ui.set_selected_pl(-1);
            st.refresh_videos(ui);
        })
    });
    ui.on_select_pl(|i| {
        with_state(|st, ui| {
            ui.set_selected_lib(-1);
            ui.set_selected_pl(i);
            st.refresh_videos(ui);
        })
    });
    ui.on_delete_pl(|i| {
        with_state(|st, ui| {
            let Some(name) = st.cfg.playlists.get(i as usize).map(|p| p.name.clone()) else { return };
            let open = st.selected_playlist(ui).filter(|n| *n != name);
            st.cfg.delete_playlist(&name);
            st.save();
            let index = open.and_then(|n| st.cfg.playlists.iter().position(|p| p.name == n));
            ui.set_selected_pl(index.map_or(-1, |i| i as i32));
            st.refresh_playlists(ui);
            st.refresh_videos(ui);
        })
    });
    ui.on_pl_confirm(|| {
        with_state(|st, ui| {
            let text = ui.get_pl_text().to_string();
            let error = |ui: &AppWindow| ui.set_pl_error("Ce nom est vide ou déjà utilisé par une autre playlist.".into());
            match ui.get_pl_mode() {
                2 => {
                    let Some(old) = st.selected_playlist(ui) else { return };
                    if !st.cfg.rename_playlist(&old, &text) {
                        return error(ui);
                    }
                }
                mode => {
                    let Some(name) = st.cfg.create_playlist(&text) else { return error(ui) };
                    if mode == 0 {
                        st.cfg.add_to_playlist(&name, &ui.get_pl_path());
                    } else if let Some(i) = st.cfg.playlists.iter().position(|p| p.name == name) {
                        ui.set_selected_lib(-1);
                        ui.set_selected_pl(i as i32);
                    }
                }
            }
            ui.set_pl_error("".into());
            ui.set_pl_open(false);
            st.save();
            st.refresh_playlists(ui);
            st.refresh_videos(ui);
        })
    });
    ui.on_pl_add(|i| {
        with_state(|st, ui| {
            if let Some(name) = st.cfg.playlists.get(i as usize).map(|p| p.name.clone()) {
                st.cfg.add_to_playlist(&name, &ui.get_pl_path());
                st.save();
                ui.set_pl_open(false);
                st.refresh_playlists(ui);
            }
        })
    });
    ui.on_pl_remove(|path| {
        with_state(|st, ui| {
            if let Some(name) = st.selected_playlist(ui) {
                st.cfg.remove_from_playlist(&name, &path);
                st.save();
                st.refresh_playlists(ui);
                st.refresh_videos(ui);
            }
        })
    });
    ui.on_open_feedback(|kind| sys::open_path(&feedback::url(kind, env!("CARGO_PKG_VERSION"))));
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
            let Some(source) = st.random_source(ui) else { return };
            let target = st.target(ui);
            st.cfg.set_source(target.as_deref(), source);
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_rename_video(|path, name| {
        with_state(|st, ui| {
            st.cfg.rename(&path, &name);
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_toggle_hidden(|path| {
        with_state(|st, ui| {
            let hide = !st.cfg.is_hidden(&path);
            st.cfg.set_hidden(&path, hide);
            st.save();
            st.refresh_status(ui);
        })
    });
    ui.on_check_update(|| {
        with_state(|_st, ui| {
            ui.set_update_busy(true);
            ui.set_update_status("Recherche en cours…".into());
        });
        check_update_async();
    });
    ui.on_install_update(|| {
        with_state(|st, ui| {
            let Some(up) = st.update.clone() else { return };
            ui.set_update_busy(true);
            ui.set_update_status(format!("Téléchargement de Kinema {}… Kinema va se fermer puis revenir tout seul.", up.version).into());
            std::thread::spawn(move || {
                if let Err(e) = sys::install_update(&up) {
                    sys::log(&format!("mise à jour impossible : {e}"));
                    let _ = slint::invoke_from_event_loop(move || {
                        with_state(|_st, ui| {
                            ui.set_update_busy(false);
                            ui.set_update_status(format!("Le téléchargement a échoué : {e}").into());
                        })
                    });
                }
            });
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
            c.pause_covered = ui.get_pause_covered();
            c.max_fps = config::FPS_CHOICES.get(ui.get_fps_index().max(0) as usize).copied().unwrap_or(30);
            c.check_updates = ui.get_check_updates();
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

    // La vidéo en cours peut changer à tout moment (rotation, « Suivante ») : on relit l'état du moteur.
    let poll = slint::Timer::default();
    poll.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(1), || {
        with_state(|st, ui| st.poll_engine(ui));
    });
    if state.borrow().cfg.check_updates {
        check_update_async();
    }

    if let Err(e) = ui.run() {
        sys::log(&format!("galerie : {e}"));
    }
}
