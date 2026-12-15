//! Le moteur : fenêtre de contrôle invisible, icône près de l'horloge, rotation des vidéos
//! et pauses automatiques. Les réglages se font dans la galerie, qui prévient le moteur.

use crate::config::{Config, Source};
use crate::playlist::{self, Shuffler};
use crate::render::{Cmd, Renderer, WM_VIDEO_ERROR};
use crate::sys;
use crate::wallpaper::{self, Wallpaper};
use std::collections::HashMap;
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const TIMER_ROTATE: usize = 1;
const TIMER_STATE: usize = 2;
const WM_WTSSESSION_CHANGE_MSG: u32 = 0x02B1;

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
    errors_in_a_row: u32,
    taskbar_created: u32,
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
        }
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
        let had_walls = !self.walls.is_empty();
        self.walls = walls; // les anciennes fenêtres sont détruites ici
        if self.walls.is_empty() && had_walls {
            sys::refresh_windows_wallpaper();
        }
        self.paused_sent = None;
        self.play(false);
    }

    /// Choisit et lance la vidéo de chaque écran. `only_folders` : rotation (les vidéos fixes ne bougent pas).
    fn play(&mut self, only_folders: bool) {
        let mut sync_pick: Option<String> = None;
        for i in 0..self.walls.len() {
            let screen = self.walls[i].monitor.name.clone();
            let Some(src) = self.cfg.source_for(&screen).cloned() else { continue };
            let path = match &src {
                Source::Video(p) => {
                    if only_folders {
                        continue;
                    }
                    Some(p.clone())
                }
                Source::Folder(f) => {
                    let shared = self.cfg.sync_screens;
                    if shared && sync_pick.is_some() {
                        sync_pick.clone()
                    } else {
                        let key = if shared { f.clone() } else { format!("{f}|{screen}") };
                        let files = playlist::scan(f.as_ref());
                        if files.is_empty() {
                            sys::log(&format!("aucune vidéo lisible dans {f}"));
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
                self.renderer.send(Cmd::Play { index: i, path });
            }
        }
        self.apply_pause();
    }

    fn restart_rotation(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ROTATE, self.cfg.interval_minutes.saturating_mul(60_000), None);
        }
    }

    /// La galerie a changé les réglages.
    fn reload(&mut self) {
        let new = Config::load(&self.cfg_path);
        let display_changed = new.sync_screens != self.cfg.sync_screens
            || new.source != self.cfg.source
            || new.screen_sources != self.cfg.screen_sources
            || new.attach_mode != self.cfg.attach_mode;
        let interval_changed = new.interval_minutes != self.cfg.interval_minutes;
        let mute_changed = new.mute != self.cfg.mute;
        self.cfg = new;
        sys::log("réglages rechargés");
        if display_changed {
            self.errors_in_a_row = 0;
            self.rebuild();
            self.restart_rotation();
        } else if interval_changed {
            self.restart_rotation();
        }
        if mute_changed {
            self.renderer.send(Cmd::Mute(self.cfg.mute));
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
                    TIMER_STATE => app.apply_pause(),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_TRAY => {
                match l.0 as u32 {
                    WM_LBUTTONUP => sys::open_gallery(),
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
            errors_in_a_row: 0,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        let app = &mut *app;

        app.add_tray_icon();
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let _ = RegisterPowerSettingNotification(hwnd.into(), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);

        app.rebuild();
        app.restart_rotation();
        SetTimer(Some(hwnd), TIMER_STATE, 3000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
}
