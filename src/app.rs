//! Le moteur : fenêtre de contrôle invisible, icône près de l'horloge, rotation des vidéos
//! et pauses automatiques. Les réglages se font dans la galerie, qui prévient le moteur.

use crate::config::{Config, Source};
use crate::playlist::{self, Shuffler};
use crate::render::{Cmd, Renderer, WM_VIDEO_DEVICE_LOST, WM_VIDEO_ERROR};
use crate::state::PlayState;
use crate::sys;
use crate::update;
use crate::wallpaper::{self, Wallpaper};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ROTATE: usize = 1;
const TIMER_STATE: usize = 2;
const TIMER_UPDATE: usize = 3;
/// Quelques secondes après le réveil de la veille : on recrée la carte graphique et les fonds.
const TIMER_RESUME: usize = 4;
/// Quelques secondes après un changement de vidéo ou de pause : on libère la mémoire inutilisée.
const TIMER_TRIM: usize = 5;
/// Intervalle de contrôle de la recherche quotidienne (la recherche elle-même a lieu une fois par jour).
const UPDATE_TICK_MS: u32 = 10 * 60 * 1000;
/// Une recherche de mise à jour est déjà en cours.
static CHECKING: AtomicBool = AtomicBool::new(false);
/// Un fil de recherche de mise à jour a trouvé une version (LPARAM : Box<String> du numéro).
const WM_UPDATE_FOUND: u32 = WM_APP + 20;
/// Clic sur la bulle de notification (NIN_BALLOONUSERCLICK).
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const WM_WTSSESSION_CHANGE_MSG: u32 = 0x02B1;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const PBT_APMRESUMESUSPEND: usize = 0x0007;

const ID_OPEN: usize = 100;
const ID_NEXT: usize = 101;
const ID_PAUSE: usize = 102;
const ID_QUIT: usize = 103;

struct App {
    hwnd: HWND,
    cfg: Config,
    cfg_path: PathBuf,
    walls: Vec<Wallpaper>,
    renderer: Renderer,
    /// Une rotation par dossier (clé : chemin du dossier + écran, ou dossier seul en mode synchronisé).
    shufflers: HashMap<String, Shuffler>,
    manual_pause: bool,
    locked: bool,
    display_off: bool,
    paused_sent: Option<bool>,
    /// Derniers écrans signalés comme cachés par des fenêtres au lecteur vidéo.
    covered_sent: Option<Vec<bool>>,
    errors_in_a_row: u32,
    taskbar_created: u32,
    /// Vidéo en cours sur chaque fenêtre (même ordre que `walls`).
    playing: Vec<Option<String>>,
}

impl App {
    fn auto_paused(&self) -> bool {
        (self.cfg.pause_fullscreen && sys::fullscreen_app_running())
            || (self.cfg.pause_battery && sys::on_battery())
            || (self.cfg.pause_locked && (self.locked || self.display_off))
    }

    fn apply_pause(&mut self) {
        let paused = self.manual_pause || self.auto_paused();
        if self.paused_sent != Some(paused) {
            self.paused_sent = Some(paused);
            sys::log(if paused { "pause" } else { "lecture" });
            self.renderer.send(Cmd::Paused(paused));
            self.write_state();
        }
        if !paused {
            self.apply_covered();
        }
    }

    /// Programme la libération de la mémoire inutilisée (une seule fois, après un moment de calme).
    fn schedule_trim(&self, ms: u32) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_TRIM, ms, None);
        }
    }

    /// Écrans dont le bureau est entièrement caché par des fenêtres : leur vidéo n'est pas décodée.
    fn apply_covered(&mut self) {
        let covered = if self.cfg.pause_covered {
            let works: Vec<RECT> = self.walls.iter().map(|w| w.monitor.work).collect();
            sys::covered_flags(&works)
        } else {
            vec![false; self.walls.len()]
        };
        if self.covered_sent.as_ref() != Some(&covered) {
            if !covered.is_empty() && covered.iter().all(|&c| c) {
                self.schedule_trim(5000); // tout est en pause : bon moment pour libérer la mémoire
            }
            self.covered_sent = Some(covered.clone());
            self.renderer.send(Cmd::Covered(covered));
        }
    }

    /// Indique à la galerie ce qui passe sur chaque écran.
    fn write_state(&self) {
        let mut st = PlayState { paused: self.paused_sent.unwrap_or(false), ..Default::default() };
        for (w, p) in self.walls.iter().zip(&self.playing) {
            if let Some(p) = p {
                st.playing.insert(w.monitor.name.clone(), p.clone());
            }
        }
        st.save(&sys::state_path());
    }

    /// (Re)crée une fenêtre par écran qui a un fond, puis lance les vidéos.
    fn rebuild(&mut self) {
        let mut walls = Vec::new();
        for m in sys::monitors() {
            if self.cfg.source_for(&m.name).is_none() {
                continue;
            }
            let name = m.name.clone();
            match Wallpaper::new(m, self.cfg.attach_mode) {
                Ok(w) => walls.push(w),
                Err(e) => sys::log(&format!("écran {name} : fenêtre impossible à créer : {e}")),
            }
        }
        self.renderer.send(Cmd::SetWalls(walls.iter().map(|w| w.spec()).collect()));
        self.renderer.send(Cmd::Mute(self.cfg.mute));
        self.renderer.send(Cmd::MaxFps(self.cfg.max_fps));
        self.covered_sent = None;
        let had_walls = !self.walls.is_empty();
        self.playing = vec![None; walls.len()];
        self.walls = walls; // les anciennes fenêtres sont détruites ici
        if self.walls.is_empty() && had_walls {
            sys::refresh_windows_wallpaper();
        }
        self.paused_sent = None;
        self.play(false);
    }

    /// Choisit et lance la vidéo de chaque écran. `only_random` : rotation (les vidéos fixes ne bougent pas).
    fn play(&mut self, only_random: bool) {
        self.play_screens(only_random, &[]);
    }

    /// Comme `play`, mais sans toucher aux écrans marqués `false` dans `only` (vide : tous les écrans).
    fn play_screens(&mut self, only_random: bool, only: &[bool]) {
        let mut sync_pick: Option<String> = None;
        for i in 0..self.walls.len() {
            if only.get(i) == Some(&false) {
                continue;
            }
            let screen = self.walls[i].monitor.name.clone();
            let Some(src) = self.cfg.source_for(&screen).cloned() else { continue };
            let path = match &src {
                Source::Video(p) => {
                    if only_random && self.playing[i].is_some() {
                        continue;
                    }
                    Some(p.clone())
                }
                Source::Folder(_) | Source::Library | Source::Playlist(_) => {
                    let shared = self.cfg.sync_screens;
                    if shared && sync_pick.is_some() {
                        sync_pick.clone()
                    } else {
                        let base = match &src {
                            Source::Folder(f) => f.clone(),
                            Source::Playlist(n) => format!("*playlist*{n}"),
                            _ => "*bibliothèque*".to_string(),
                        };
                        let key = if shared { base.clone() } else { format!("{base}|{screen}") };
                        let files = playlist::files_for(&src, &self.cfg);
                        if files.is_empty() {
                            sys::log(&format!("aucune vidéo lisible pour {base}"));
                        }
                        let pick = self.shufflers.entry(key).or_default().next(&files).map(|p| p.to_string_lossy().to_string());
                        if shared {
                            sync_pick = pick.clone();
                        }
                        pick
                    }
                }
            };
            if let Some(path) = path {
                self.playing[i] = Some(path.clone());
                self.renderer.send(Cmd::Play { index: i, path });
            }
        }
        self.write_state();
        self.apply_pause();
        self.schedule_trim(20_000); // le temps que la vidéo démarre, puis on libère le surplus
    }

    /// Recherche quotidienne : une fois par jour à partir de 9 h, ou dès que possible si le PC
    /// était éteint ou sans réseau. Silencieuse : seule une bulle prévient s'il y a du nouveau.
    fn check_update_if_due(&self) {
        if !self.cfg.check_updates || CHECKING.load(Ordering::Relaxed) {
            return;
        }
        let (today, hour) = sys::local_now();
        let last = std::fs::read_to_string(sys::update_check_path()).ok().and_then(|s| update::parse_day(&s));
        if !update::check_due(today, hour, last) {
            return;
        }
        CHECKING.store(true, Ordering::Relaxed);
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            match sys::fetch_update() {
                Ok(found) => {
                    // Réussie (même sans nouveauté) : on ne recherche plus avant demain.
                    let _ = std::fs::write(sys::update_check_path(), update::format_day(today));
                    if let Some(up) = found {
                        let data = Box::into_raw(Box::new(up.version)) as isize;
                        unsafe {
                            if PostMessageW(Some(HWND(hwnd as *mut _)), WM_UPDATE_FOUND, WPARAM(0), LPARAM(data)).is_err() {
                                drop(Box::from_raw(data as *mut String));
                            }
                        }
                    }
                }
                Err(e) => sys::log(&format!("recherche de mise à jour impossible : {e} (nouvel essai plus tard)")),
            }
            CHECKING.store(false, Ordering::Relaxed);
        });
    }

    /// Recrée la carte graphique, le lecteur et les fenêtres de fond (après une veille ou une perte du GPU).
    fn reset_video(&mut self) {
        sys::log("réinitialisation de la vidéo");
        self.renderer.send(Cmd::ResetGpu);
        self.errors_in_a_row = 0;
        self.rebuild();
    }

    /// Bulle près de l'horloge : « Kinema X est disponible ».
    fn notify_update(&mut self, version: String) {
        sys::log(&format!("mise à jour disponible : {version}"));
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                uFlags: NIF_INFO,
                dwInfoFlags: NIIF_INFO,
                ..Default::default()
            };
            let title = format!("Kinema {version} est disponible");
            let text = "Clique ici pour ouvrir Kinema et l'installer.";
            for (d, c) in nid.szInfoTitle.iter_mut().zip(title.encode_utf16().chain(std::iter::once(0))) {
                *d = c;
            }
            for (d, c) in nid.szInfo.iter_mut().zip(text.encode_utf16().chain(std::iter::once(0))) {
                *d = c;
            }
            let _ = Shell_NotifyIconW(NIM_MODIFY, &mut nid);
        }
    }

    fn restart_rotation(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ROTATE, self.cfg.interval_minutes.saturating_mul(60_000), None);
        }
    }

    /// La galerie a changé les réglages.
    fn reload(&mut self) {
        let new = Config::load(&self.cfg_path);
        // Écrans qui ont un fond dans les nouveaux réglages : s'ils ont déjà chacun leur fenêtre,
        // on change seulement les vidéos (aucun flash noir).
        let names: Vec<String> = self.walls.iter().map(|w| w.monitor.name.clone()).collect();
        let same_windows = sys::monitors().iter().filter(|m| new.source_for(&m.name).is_some()).map(|m| &m.name).eq(names.iter());
        let changed = self.cfg.changed_screens(&new, &names).filter(|_| same_windows);
        let interval_changed = new.interval_minutes != self.cfg.interval_minutes;
        let mute_changed = new.mute != self.cfg.mute;
        let fps_changed = new.max_fps != self.cfg.max_fps;
        self.cfg = new;
        sys::log("réglages rechargés");
        match changed {
            None => {
                self.errors_in_a_row = 0;
                self.rebuild();
                self.restart_rotation();
            }
            Some(changed) if changed.contains(&true) => {
                self.errors_in_a_row = 0;
                self.play_screens(false, &changed);
                self.restart_rotation();
            }
            Some(_) if interval_changed => self.restart_rotation(),
            Some(_) => {}
        }
        if mute_changed {
            self.renderer.send(Cmd::Mute(self.cfg.mute));
        }
        if fps_changed {
            self.renderer.send(Cmd::MaxFps(self.cfg.max_fps));
        }
        self.apply_pause();
    }

    fn add_tray_icon(&self) {
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let (cx, cy) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            let icon = LoadImageW(Some(hinst.into()), PCWSTR(1 as *const u16), IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                .unwrap_or_default();
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: WM_TRAY,
                hIcon: icon,
                ..Default::default()
            };
            for (d, s) in nid.szTip.iter_mut().zip("Kinema".encode_utf16().chain(std::iter::once(0))) {
                *d = s;
            }
            let _ = Shell_NotifyIconW(NIM_ADD, &mut nid);
        }
    }

    fn show_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu().unwrap_or_default();
            let add = |f: MENU_ITEM_FLAGS, id: usize, text: &str| {
                let t = sys::wide(text);
                let _ = AppendMenuW(menu, f, id, PCWSTR(t.as_ptr()));
            };
            add(MF_STRING, ID_OPEN, "Ouvrir Kinema");
            let _ = SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(MF_STRING, ID_NEXT, "Vidéo suivante");
            add(MF_STRING | if self.manual_pause { MF_CHECKED } else { MF_UNCHECKED }, ID_PAUSE, "Mettre en pause");
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(MF_STRING, ID_QUIT, "Quitter Kinema");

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
            ID_OPEN => sys::open_gallery(),
            ID_NEXT => self.play(true),
            ID_PAUSE => {
                self.manual_pause = !self.manual_pause;
                self.apply_pause();
            }
            ID_QUIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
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
        let Some(app) = app_of(h) else { return DefWindowProcW(h, m, w, l) };
        match m {
            WM_TIMER => {
                match w.0 {
                    TIMER_ROTATE => {
                        app.errors_in_a_row = 0;
                        app.play(true);
                    }
                    TIMER_STATE => {
                        for w in &app.walls {
                            w.realign();
                        }
                        app.apply_pause();
                    }
                    TIMER_UPDATE => {
                        // Une minute après le démarrage, puis toutes les 10 minutes : la recherche
                        // elle-même n'a lieu qu'une fois par jour (voir `check_update_if_due`).
                        SetTimer(Some(h), TIMER_UPDATE, UPDATE_TICK_MS, None);
                        app.check_update_if_due();
                    }
                    TIMER_TRIM => {
                        let _ = KillTimer(Some(h), TIMER_TRIM);
                        sys::trim_memory();
                    }
                    TIMER_RESUME => {
                        let _ = KillTimer(Some(h), TIMER_RESUME);
                        app.reset_video();
                        app.check_update_if_due();
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TRAY => {
                match l.0 as u32 {
                    WM_LBUTTONUP | NIN_BALLOONUSERCLICK => sys::open_gallery(),
                    WM_RBUTTONUP => app.show_menu(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                app.on_command(w.0 & 0xFFFF);
                LRESULT(0)
            }
            sys::WM_KINEMA_RELOAD => {
                app.reload();
                LRESULT(0)
            }
            WM_UPDATE_FOUND => {
                let version = *Box::from_raw(l.0 as *mut String);
                app.notify_update(version);
                LRESULT(0)
            }
            sys::WM_KINEMA_NEXT => {
                app.play(true);
                LRESULT(0)
            }
            WM_VIDEO_ERROR => {
                // Vidéo illisible : on en essaie une autre, mais pas à l'infini.
                app.errors_in_a_row += 1;
                if app.errors_in_a_row <= 5 {
                    app.play(true);
                }
                LRESULT(0)
            }
            WM_VIDEO_DEVICE_LOST => {
                app.reset_video();
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                app.rebuild();
                LRESULT(0)
            }
            WM_WTSSESSION_CHANGE_MSG => {
                match w.0 as u32 {
                    7 => app.locked = true,  // WTS_SESSION_LOCK
                    8 => app.locked = false, // WTS_SESSION_UNLOCK
                    _ => {}
                }
                app.apply_pause();
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                // Réveil de la veille : la carte graphique est souvent réinitialisée. On laisse
                // 3 secondes à Windows (écrans, Explorateur, réseau) puis on recrée tout.
                if w.0 == PBT_APMRESUMEAUTOMATIC || w.0 == PBT_APMRESUMESUSPEND {
                    sys::log("réveil de la veille");
                    SetTimer(Some(h), TIMER_RESUME, 3000, None);
                }
                // PBT_POWERSETTINGCHANGE : données 0 = écran éteint, 1 = allumé, 2 = tamisé.
                if w.0 == 0x8013 && l.0 != 0 {
                    let st = &*(l.0 as *const POWERBROADCAST_SETTING);
                    if st.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && st.DataLength >= 1 {
                        app.display_off = st.Data[0] == 0;
                        app.apply_pause();
                    }
                }
                LRESULT(1)
            }
            WM_DESTROY => {
                let p = SetWindowLongPtrW(h, GWLP_USERDATA, 0) as *mut App;
                let had_walls = !app.walls.is_empty();
                drop(Box::from_raw(p)); // arrête le lecteur et détruit les fenêtres de fond
                if had_walls {
                    sys::refresh_windows_wallpaper();
                }
                let mut nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: h,
                    uID: 1,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
                PostQuitMessage(0);
                LRESULT(0)
            }
            // L'Explorateur a redémarré : on remet l'icône et on raccroche les fonds.
            m if m == app.taskbar_created && m != 0 => {
                app.add_tray_icon();
                app.rebuild();
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

pub fn run() {
    unsafe {
        // Un seul moteur à la fois.
        let _mutex = CreateMutexW(None, true, w!("Local\\KinemaEngine"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        sys::log(&format!("Kinema {} : moteur démarré", env!("CARGO_PKG_VERSION")));

        wallpaper::register_class();
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: sys::ENGINE_CLASS, ..Default::default() };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0), sys::ENGINE_CLASS, w!("Kinema (moteur)"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(hinst.into()), None,
        ) else {
            return;
        };

        let cfg_path = sys::config_path();
        let app = Box::into_raw(Box::new(App {
            hwnd,
            cfg: Config::load(&cfg_path),
            cfg_path,
            walls: Vec::new(),
            renderer: Renderer::start(hwnd),
            shufflers: HashMap::new(),
            manual_pause: false,
            locked: false,
            display_off: false,
            paused_sent: None,
            covered_sent: None,
            errors_in_a_row: 0,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            playing: Vec::new(),
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        let app = &mut *app;

        app.add_tray_icon();
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(hwnd.into(), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

        app.rebuild();
        app.restart_rotation();
        SetTimer(Some(hwnd), TIMER_STATE, 2000, None);
        SetTimer(Some(hwnd), TIMER_UPDATE, 60_000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
}
