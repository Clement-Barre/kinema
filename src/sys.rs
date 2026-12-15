//! Petites fonctions Windows : état du PC, dossier de config, sélecteur de dossier, démarrage auto.

use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW, SW_SHOWNORMAL};
use windows::Win32::UI::Shell::{ShellExecuteW,
    FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, SIGDN_FILESYSPATH,
};
use windows::core::{BOOL, PCWSTR, w};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `%APPDATA%\kinema\config.json`
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("kinema").join("config.json")
}

/// `%APPDATA%\kinema\kinema.log`
pub fn log_path() -> PathBuf {
    config_path().with_file_name("kinema.log")
}

/// Ajoute une ligne au journal (repart de zéro au-delà de 200 Ko).
pub fn log(msg: &str) {
    use std::io::Write;
    let path = log_path();
    if std::fs::metadata(&path).map(|m| m.len() > 200_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(
            f,
            "{:02}/{:02}/{} {:02}:{:02}:{:02}  {msg}",
            t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond
        );
    }
}

/// Fenêtre d'information (erreurs que l'utilisateur doit voir).
pub fn message_box(owner: HWND, text: &str) {
    let t = wide(text);
    unsafe {
        MessageBoxW(Some(owner), PCWSTR(t.as_ptr()), w!("Kinema"), MB_OK | MB_ICONINFORMATION);
    }
}

/// Ouvre le journal dans le Bloc-notes (ou l'éditeur par défaut).
pub fn open_log() {
    let p = wide(&log_path().to_string_lossy());
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// Une application est en plein écran (jeu, film, présentation).
pub fn fullscreen_app_running() -> bool {
    unsafe {
        matches!(
            SHQueryUserNotificationState(),
            Ok(s) if s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE
        )
    }
}

/// Le PC fonctionne sur batterie (secteur débranché).
pub fn on_battery() -> bool {
    unsafe {
        let mut st = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut st).is_ok() && st.ACLineStatus == 0
    }
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    /// Rectangle en coordonnées écran (pixels physiques).
    pub rect: RECT,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, data: windows::Win32::Foundation::LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            list.push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice[..len]),
                rect: info.monitorInfo.rcMonitor,
            });
        }
        true.into()
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            windows::Win32::Foundation::LPARAM(&mut list as *mut _ as isize),
        );
    }
    // Écran principal (position 0,0) en premier, puis de gauche à droite.
    list.sort_by_key(|m| (m.rect.left != 0 || m.rect.top != 0, m.rect.left, m.rect.top));
    list
}

/// Ouvre le sélecteur de dossier Windows.
pub fn pick_folder(owner: HWND) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS).ok()?;
        dlg.SetTitle(w!("Choisir le dossier de vidéos")).ok()?;
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("Kinema");

/// Active ou désactive le lancement au démarrage de Windows.
pub fn set_autostart(enable: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key).is_err() {
            return;
        }
        if enable {
            let mut buf = [0u16; 1024];
            let n = GetModuleFileNameW(None, &mut buf) as usize;
            let mut value: Vec<u16> = vec!['"' as u16];
            value.extend_from_slice(&buf[..n]);
            value.push('"' as u16);
            value.push(0);
            let bytes = std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2);
            let _ = RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, RUN_NAME);
        }
        let _ = RegCloseKey(key);
    }
}
