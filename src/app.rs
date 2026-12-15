//! Fenêtre de contrôle invisible : icône de la barre des tâches, menu, minuteurs et pauses automatiques.

use crate::config::{AttachMode, Config, INTERVALS};
use crate::playlist::{self, Shuffler};
use crate::sys;
use crate::wallpaper::{self, Wallpaper, WM_VIDEO_ERROR, WM_VIDEO_READY};
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::Media::MediaFoundation::{MFSTARTUP_FULL, MFStartup, MFShutdown, MF_VERSION};
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ROTATE: usize = 1;
const TIMER_STATE: usize = 2;

// Identifiants du menu.
const ID_NEXT: usize = 100;
const ID_PAUSE: usize = 101;
const ID_FOLDER: usize = 102;
const ID_SYNC: usize = 103;
const ID_MUTE: usize = 104;
const ID_PAUSE_FULL: usize = 105;
const ID_PAUSE_BATT: usize = 106;
const ID_PAUSE_LOCK: usize = 107;
const ID_AUTOSTART: usize = 108;
const ID_QUIT: usize = 109;
const ID_LOG: usize = 110;
const ID_ATTACH: usize = 120; // + 0 auto, 1 workerw, 2 progman
const ID_INTERVAL: usize = 200; // + index dans INTERVALS
const ID_SCREEN: usize = 300; // + numéro d'écran

struct App {
    hwnd: HWND,
    cfg: Config,
    cfg_path: PathBuf,
    walls: Vec<Wallpaper>,
    /// Une rotation par écran en mode indépendant, une seule (index 0) en mode synchronisé.
    shufflers: Vec<Shuffler>,
    manual_pause: bool,
    locked: bool,
    display_off: bool,
    /// Erreurs de lecture consécutives (évite de tourner en boucle si aucune vidéo ne passe).
    errors_in_a_row: u32,
    warned_empty: bool,
}

impl App {
    fn save(&self) {
        let _ = self.cfg.save(&self.cfg_path);
    }

    fn auto_paused(&self) -> bool {
        (self.cfg.pause_fullscreen && sys::fullscreen_app_running())
            || (self.cfg.pause_battery && sys::on_battery())
            || (self.cfg.pause_locked && (self.locked || self.display_off))
    }

    fn apply_pause(&self) {
        let paused = self.manual_pause || self.auto_paused();
        for w in &self.walls {
            w.set_paused(paused);
        }
    }

    /// (Re)crée une fenêtre par écran.
    fn rebuild(&mut self) {
        self.walls.clear();
        let mons = sys::monitors();
        self.shufflers = (0..mons.len().max(1)).map(|_| Shuffler::default()).collect();
        for (i, m) in mons.into_iter().enumerate() {
            let name = m.name.clone();
            match Wallpaper::new(m, i, self.hwnd, self.cfg.mute, self.cfg.attach_mode) {
                Ok(w) => self.walls.push(w),
                // Un écran qui échoue ne bloque pas les autres.
                Err(e) => sys::log(&format!("écran {name} : création impossible : {e}")),
            }
        }
        if self.walls.is_empty() {
            sys::message_box(self.hwnd, "Kinema n'a pas pu créer la fenêtre de fond d'écran.\n\nOuvre le journal depuis l'icône (clic droit) pour en savoir plus.");
        }
        self.next_all();
    }

    /// Vidéo suivante sur tous les écrans.
    fn next_all(&mut self) {
        if self.cfg.sync_screens {
            // Même vidéo partout : tirée dans le dossier commun.
            let files = self.cfg.folder.as_deref().map(|f| playlist::scan(f.as_ref())).unwrap_or_default();
            if let Some(pick) = self.shufflers[0].next(&files) {
                for w in &self.walls {
                    w.play_file(&pick);
                }
            } else {
                self.warn_no_video(self.cfg.folder.clone());
            }
        } else {
            for i in 0..self.walls.len() {
                self.next_one(i);
            }
        }
        self.apply_pause();
    }

    fn next_one(&mut self, i: usize) {
        let Some(w) = self.walls.get(i) else { return };
        let Some(folder) = self.cfg.folder_for(&w.monitor.name) else { return };
        let files = playlist::scan(&folder);
        if let Some(pick) = self.shufflers[i].next(&files) {
            self.walls[i].play_file(&pick);
        } else {
            self.warn_no_video(Some(folder.to_string_lossy().to_string()));
        }
    }

    /// Prévient une seule fois quand le dossier choisi ne contient aucune vidéo lisible.
    fn warn_no_video(&mut self, folder: Option<String>) {
        let msg = match &folder {
            Some(f) => format!("Aucune vidéo trouvée dans :\n{f}\n\nFormats lus : mp4, m4v, mov, wmv, avi, mkv.\nLes sous-dossiers sont inclus. Choisis un autre dossier depuis l'icône de Kinema."),
            None => "Aucun dossier de vidéos n'est choisi.\n\nClic droit sur l'icône de Kinema, puis « Dossier de vidéos… ».".to_string(),
        };
        sys::log(&msg.replace('\n', " "));
        if !self.warned_empty {
            self.warned_empty = true;
            sys::message_box(self.hwnd, &msg);
        }
    }

    fn restart_rotation(&self) {
        unsafe {
            let ms = self.cfg.interval_minutes.saturating_mul(60_000);
            SetTimer(Some(self.hwnd), TIMER_ROTATE, ms, None);
        }
    }

    fn choose_folder(&mut self, screen: Option<usize>) {
        let Some(path) = sys::pick_folder(self.hwnd) else { return };
        match screen {
            Some(i) => {
                if let Some(w) = self.walls.get(i) {
                    self.cfg.screen_folders.insert(w.monitor.name.clone(), path);
                }
            }
            None => self.cfg.folder = Some(path),
        }
        self.save();
        self.warned_empty = false;
        self.next_all();
    }

    fn show_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu().unwrap_or_default();
            let flag = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
            let add = |m: HMENU, f: MENU_ITEM_FLAGS, id: usize, text: &str| {
                let t = sys::wide(text);
                let _ = AppendMenuW(m, f, id, PCWSTR(t.as_ptr()));
            };
            add(menu, MF_STRING, ID_NEXT, "Vidéo suivante");
            add(menu, MF_STRING | flag(self.manual_pause), ID_PAUSE, "Mettre en pause");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let iv = CreatePopupMenu().unwrap_or_default();
            for (k, m) in INTERVALS.iter().enumerate() {
                let label = if *m >= 60 && m % 60 == 0 { format!("{} h", m / 60) } else { format!("{m} min") };
                add(iv, MF_STRING | flag(*m == self.cfg.interval_minutes), ID_INTERVAL + k, &label);
            }
            let t = sys::wide("Changer de vidéo toutes les…");
            let _ = AppendMenuW(menu, MF_POPUP, iv.0 as usize, PCWSTR(t.as_ptr()));

            add(menu, MF_STRING, ID_FOLDER, "Dossier de vidéos…");
            add(menu, MF_STRING | flag(self.cfg.sync_screens), ID_SYNC, "Même vidéo sur tous les écrans");
            if !self.cfg.sync_screens {
                let sc = CreatePopupMenu().unwrap_or_default();
                for i in 0..self.walls.len() {
                    add(sc, MF_STRING, ID_SCREEN + i, &format!("Écran {} : choisir le dossier…", i + 1));
                }
                let t = sys::wide("Dossier par écran");
                let _ = AppendMenuW(menu, MF_POPUP, sc.0 as usize, PCWSTR(t.as_ptr()));
            }
            add(menu, MF_STRING | flag(!self.cfg.mute), ID_MUTE, "Activer le son");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

            let ap = CreatePopupMenu().unwrap_or_default();
            add(ap, MF_STRING | flag(self.cfg.pause_fullscreen), ID_PAUSE_FULL, "Application en plein écran");
            add(ap, MF_STRING | flag(self.cfg.pause_battery), ID_PAUSE_BATT, "Sur batterie");
            add(ap, MF_STRING | flag(self.cfg.pause_locked), ID_PAUSE_LOCK, "Session verrouillée / écran éteint");
            let t = sys::wide("Pause automatique");
            let _ = AppendMenuW(menu, MF_POPUP, ap.0 as usize, PCWSTR(t.as_ptr()));

            let at = CreatePopupMenu().unwrap_or_default();
            add(at, MF_STRING | flag(self.cfg.attach_mode == AttachMode::Auto), ID_ATTACH, "Automatique");
            add(at, MF_STRING | flag(self.cfg.attach_mode == AttachMode::Workerw), ID_ATTACH + 1, "Méthode 1 (WorkerW)");
            add(at, MF_STRING | flag(self.cfg.attach_mode == AttachMode::Progman), ID_ATTACH + 2, "Méthode 2 (Progman)");
            let t = sys::wide("Compatibilité du bureau (si rien ne s'affiche)");
            let _ = AppendMenuW(menu, MF_POPUP, at.0 as usize, PCWSTR(t.as_ptr()));
            add(menu, MF_STRING, ID_LOG, "Ouvrir le journal");

            add(menu, MF_STRING | flag(self.cfg.autostart), ID_AUTOSTART, "Lancer au démarrage de Windows");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(menu, MF_STRING, ID_QUIT, "Quitter");

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Nécessaire pour que le menu se ferme quand on clique ailleurs.
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, Some(0), self.hwnd, None);
            let _ = DestroyMenu(menu);
        }
    }

    fn on_command(&mut self, id: usize) {
        match id {
            ID_NEXT => self.next_all(),
            ID_PAUSE => {
                self.manual_pause = !self.manual_pause;
                self.apply_pause();
            }
            ID_FOLDER => self.choose_folder(None),
            ID_SYNC => {
                self.cfg.sync_screens = !self.cfg.sync_screens;
                self.save();
                self.next_all();
            }
            ID_MUTE => {
                self.cfg.mute = !self.cfg.mute;
                for w in &self.walls {
                    w.set_mute(self.cfg.mute);
                }
                self.save();
            }
            ID_PAUSE_FULL => { self.cfg.pause_fullscreen = !self.cfg.pause_fullscreen; self.save(); self.apply_pause(); }
            ID_PAUSE_BATT => { self.cfg.pause_battery = !self.cfg.pause_battery; self.save(); self.apply_pause(); }
            ID_PAUSE_LOCK => { self.cfg.pause_locked = !self.cfg.pause_locked; self.save(); self.apply_pause(); }
            ID_AUTOSTART => {
                self.cfg.autostart = !self.cfg.autostart;
                sys::set_autostart(self.cfg.autostart);
                self.save();
            }
            ID_LOG => sys::open_log(),
            n if (ID_ATTACH..ID_ATTACH + 3).contains(&n) => {
                self.cfg.attach_mode = [AttachMode::Auto, AttachMode::Workerw, AttachMode::Progman][n - ID_ATTACH];
                self.save();
                sys::log(&format!("méthode d'accrochage : {:?}", self.cfg.attach_mode));
                self.rebuild();
            }
            ID_QUIT => unsafe { let _ = DestroyWindow(self.hwnd); },
            n if (ID_INTERVAL..ID_INTERVAL + INTERVALS.len()).contains(&n) => {
                self.cfg.interval_minutes = INTERVALS[n - ID_INTERVAL];
                self.save();
                self.restart_rotation();
            }
            n if n >= ID_SCREEN => self.choose_folder(Some(n - ID_SCREEN)),
            _ => {}
        }
    }
}

unsafe fn app_of<'a>(h: HWND) -> Option<&'a mut App> {
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *mut App;
    if p.is_null() { None } else { Some(unsafe { &mut *p }) }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_TIMER => {
                if let Some(app) = app_of(h) {
                    match w.0 {
                        TIMER_ROTATE => app.next_all(),
                        TIMER_STATE => app.apply_pause(),
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_TRAY => {
                if matches!(l.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
                    if let Some(app) = app_of(h) {
                        app.show_menu();
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                if let Some(app) = app_of(h) {
                    app.on_command(w.0 & 0xFFFF);
                }
                LRESULT(0)
            }
            WM_VIDEO_READY => {
                if let Some(app) = app_of(h) {
                    app.errors_in_a_row = 0;
                    if let Some(wall) = app.walls.get(w.0) {
                        wall.fit_cover();
                    }
                }
                LRESULT(0)
            }
            WM_VIDEO_ERROR => {
                // Fichier illisible : on essaie une autre vidéo, mais pas à l'infini.
                if let Some(app) = app_of(h) {
                    let why = app.walls.get(w.0).map(|x| x.last_error()).unwrap_or_default();
                    sys::log(&format!("erreur de lecture, écran {} : {why}", w.0));
                    app.errors_in_a_row += 1;
                    if app.errors_in_a_row <= 5 {
                        if app.cfg.sync_screens { app.next_all() } else { app.next_one(w.0) }
                    } else if app.errors_in_a_row == 6 {
                        sys::message_box(h, "Kinema n'arrive pas à lire les vidéos de ce dossier.\n\nEssaie des fichiers mp4 en H.264, ou ouvre le journal depuis l'icône pour voir le détail.");
                    }
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                if let Some(app) = app_of(h) {
                    app.rebuild();
                }
                LRESULT(0)
            }
            WM_WTSSESSION_CHANGE_MSG => {
                if let Some(app) = app_of(h) {
                    match w.0 as u32 {
                        7 => app.locked = true,  // WTS_SESSION_LOCK
                        8 => app.locked = false, // WTS_SESSION_UNLOCK
                        _ => {}
                    }
                    app.apply_pause();
                }
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                // PBT_POWERSETTINGCHANGE = 0x8013 ; données : 0 = écran éteint, 1 = allumé, 2 = tamisé.
                if w.0 == 0x8013 && l.0 != 0 {
                    let st = &*(l.0 as *const POWERBROADCAST_SETTING);
                    if st.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && st.DataLength >= 1 {
                        if let Some(app) = app_of(h) {
                            app.display_off = st.Data[0] == 0;
                            app.apply_pause();
                        }
                    }
                }
                LRESULT(1)
            }
            WM_DESTROY => {
                let p = SetWindowLongPtrW(h, GWLP_USERDATA, 0) as *mut App;
                if !p.is_null() {
                    drop(Box::from_raw(p)); // détruit les fenêtres de fond d'écran
                }
                let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() };
                let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

const WM_WTSSESSION_CHANGE_MSG: u32 = 0x02B1;

pub fn run() {
    unsafe {
        // Une seule instance à la fois.
        let _mutex = CreateMutexW(None, true, w!("Local\\KinemaSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
            return;
        }

        wallpaper::register_class();
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("KinemaController");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0), class, w!("Kinema"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(hinst.into()), None,
        ) else { return };

        sys::log(&format!("Kinema {} démarre", env!("CARGO_PKG_VERSION")));
        let cfg_path = sys::config_path();
        let cfg = Config::load(&cfg_path);
        let first_run = cfg.folder.is_none();
        let app = Box::new(App {
            hwnd,
            cfg,
            cfg_path,
            walls: Vec::new(),
            shufflers: vec![Shuffler::default()],
            manual_pause: false,
            locked: false,
            display_off: false,
            errors_in_a_row: 0,
            warned_empty: false,
        });
        let app = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        let app = &mut *app;

        // Icône de la barre des tâches.
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        for (d, s) in nid.szTip.iter_mut().zip("Kinema".encode_utf16().chain(std::iter::once(0))) {
            *d = s;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &mut nid);

        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(hwnd.into(), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

        if first_run {
            app.choose_folder(None);
        }
        app.rebuild();
        app.restart_rotation();
        SetTimer(Some(hwnd), TIMER_STATE, 3000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = MFShutdown();
        CoUninitialize();
    }
}
