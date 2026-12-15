//! Fonctions Windows partagées par le moteur et la galerie.

use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits,
    GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, ReleaseDC, HGDIOBJ,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, IShellItemImageFactory, QUNS_BUSY,
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHCreateItemFromParsingName, SHQueryUserNotificationState,
    SIGDN_FILESYSPATH, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_APP,
};
use windows::core::{BOOL, PCWSTR, w};

/// Classe de la fenêtre invisible du moteur (sert à le retrouver depuis la galerie).
pub const ENGINE_CLASS: PCWSTR = w!("KinemaController");
/// La galerie demande au moteur de relire les réglages.
pub const WM_KINEMA_RELOAD: u32 = WM_APP + 50;
/// La galerie demande la vidéo suivante.
pub const WM_KINEMA_NEXT: u32 = WM_APP + 51;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `%APPDATA%\kinema\config.json`
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("kinema").join("config.json")
}

/// `%APPDATA%\kinema\state.json` (vidéo en cours, écrite par le moteur)
pub fn state_path() -> PathBuf {
    config_path().with_file_name("state.json")
}

/// `%APPDATA%\kinema\update_check.txt` (jour de la dernière recherche de mise à jour réussie)
pub fn update_check_path() -> PathBuf {
    config_path().with_file_name("update_check.txt")
}

/// Jour et heure locaux.
pub fn local_now() -> (crate::update::Day, u16) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    ((t.wYear, t.wMonth as u8, t.wDay as u8), t.wHour)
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
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(
            f,
            "{:02}/{:02}/{} {:02}:{:02}:{:02}  {msg}",
            t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond
        );
    }
}

/// Ouvre un fichier ou un dossier avec l'application par défaut.
pub fn open_path(path: &str) {
    let p = wide(path);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

// ---------- Moteur ----------

pub fn engine_window() -> Option<HWND> {
    unsafe { FindWindowW(ENGINE_CLASS, PCWSTR::null()).ok() }
}

pub fn start_engine() {
    let _ = std::process::Command::new(exe_path()).arg("--engine").spawn();
}

/// Prévient le moteur (et le démarre s'il ne tourne pas).
pub fn notify_engine(msg: u32) {
    match engine_window() {
        Some(h) => unsafe {
            let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
        },
        None => start_engine(),
    }
}

pub fn open_gallery() {
    let _ = std::process::Command::new(exe_path()).spawn();
}

// ---------- État du PC ----------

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

/// Redessine le fond d'écran Windows (après avoir retiré les vidéos).
pub fn refresh_windows_wallpaper() {
    unsafe {
        let mut buf = [0u16; 1024];
        if SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() {
            let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(buf.as_mut_ptr() as *mut _), SPIF_SENDCHANGE);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub name: String,
    /// Rectangle en coordonnées écran (pixels physiques).
    pub rect: RECT,
    /// Zone utile (sans la barre des tâches).
    pub work: RECT,
}

/// Écrans branchés : le principal d'abord, puis de gauche à droite.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut info as *mut _ as *mut MONITORINFO) }.as_bool() {
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            list.push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice[..len]),
                rect: info.monitorInfo.rcMonitor,
                work: info.monitorInfo.rcWork,
            });
        }
        true.into()
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|m| (m.rect.left != 0 || m.rect.top != 0, m.rect.left, m.rect.top));
    list
}

/// Rend à Windows la mémoire que le processus n'utilise plus (démarrage, anciennes vidéos).
/// Ce qui sert vraiment est rechargé tout seul : seul le chiffre affiché au Gestionnaire des tâches baisse.
pub fn trim_memory() {
    use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Une fenêtre ordinaire couvre-t-elle toute la zone `work` (à `tol` pixels près) ?
pub fn covers(win: &RECT, work: &RECT, tol: i32) -> bool {
    win.left <= work.left + tol && win.top <= work.top + tol && win.right >= work.right - tol && win.bottom >= work.bottom - tol
}

/// Rectangles des fenêtres visibles qui peuvent cacher le bureau : ni réduites, ni sur un autre
/// bureau virtuel, ni outils, ni transparentes, ni le bureau Windows lui-même ou Kinema.
fn blocking_windows() -> Vec<RECT> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<RECT>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
            if cloaked != 0 {
                return true.into();
            }
            let mut buf = [0u16; 64];
            let n = GetClassNameW(h, &mut buf).max(0) as usize;
            let class = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
            if matches!(
                class.as_str(),
                "Progman" | "WorkerW" | "KinemaWallpaper" | "KinemaController" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return true.into();
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_ok() {
                list.push(r);
            }
        }
        true.into()
    }
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

/// Pour chaque zone utile d'écran : une fenêtre la cache-t-elle entièrement ? (la vidéo n'y est alors pas visible)
pub fn covered_flags(works: &[RECT]) -> Vec<bool> {
    let wins = blocking_windows();
    works.iter().map(|w| wins.iter().any(|r| covers(r, w, 16))).collect()
}

// ---------- Sélecteurs de fichiers ----------

fn run_dialog(owner: Option<HWND>, folders: bool) -> Option<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folders {
            dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS).ok()?;
            dlg.SetTitle(w!("Choisir un dossier de vidéos")).ok()?;
        } else {
            let spec = [
                COMDLG_FILTERSPEC { pszName: w!("Vidéos"), pszSpec: w!("*.mp4;*.m4v;*.mov;*.wmv;*.avi;*.mkv") },
                COMDLG_FILTERSPEC { pszName: w!("Tous les fichiers"), pszSpec: w!("*.*") },
            ];
            dlg.SetFileTypes(&spec).ok()?;
            dlg.SetTitle(w!("Choisir une vidéo")).ok()?;
        }
        dlg.Show(owner).ok()?;
        let item: IShellItem = dlg.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path
    }
}

pub fn pick_folder(owner: Option<HWND>) -> Option<String> {
    run_dialog(owner, true)
}

pub fn pick_video(owner: Option<HWND>) -> Option<String> {
    run_dialog(owner, false)
}

// ---------- Miniatures ----------

/// Miniature d'une vidéo par Windows (avec son cache) : pixels RGBA, largeur, hauteur.
pub fn thumbnail(path: &str, size: i32) -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let p = wide(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).ok()?;
        let bmp = factory
            .GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY)
            .ok()?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, ..Default::default() },
            ..Default::default()
        };
        let dc = GetDC(None);
        // 1er appel : dimensions ; 2e appel : pixels en 32 bits, de haut en bas.
        GetDIBits(dc, bmp, 0, 0, None, &mut info, DIB_RGB_COLORS);
        let (w, h) = (info.bmiHeader.biWidth, info.bmiHeader.biHeight.abs());
        let mut out = None;
        if w > 0 && h > 0 {
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            info.bmiHeader.biHeight = -h;
            let mut px = vec![0u8; (w * h * 4) as usize];
            if GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS) != 0 {
                for c in px.chunks_exact_mut(4) {
                    c.swap(0, 2); // BGRA -> RGBA
                    c[3] = 255;
                }
                out = Some((px, w as u32, h as u32));
            }
        }
        ReleaseDC(None, dc);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        out
    }
}

// ---------- Mises à jour ----------

/// Télécharge une adresse dans un fichier (HTTPS et redirections gérés par Windows).
fn download(url: &str, dest: &std::path::Path) -> Result<(), String> {
    let u = wide(url);
    let d = wide(&dest.to_string_lossy());
    unsafe {
        windows::Win32::System::Com::Urlmon::URLDownloadToFileW(None, PCWSTR(u.as_ptr()), PCWSTR(d.as_ptr()), 0, None)
            .map_err(|e| e.to_string())
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Demande à GitHub s'il existe une version plus récente. `Err` : pas de réponse (hors ligne…).
pub fn fetch_update() -> Result<Option<crate::update::Available>, String> {
    let tmp = std::env::temp_dir().join(format!("kinema-latest-{}.json", std::process::id()));
    // Paramètre unique : évite une réponse gardée en cache par Windows.
    download(&format!("{}?t={}", crate::update::LATEST_URL, now_secs()), &tmp)?;
    let json = std::fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&tmp);
    Ok(crate::update::newer_release(&json, env!("CARGO_PKG_VERSION")))
}

/// Télécharge l'installeur et le lance en mode silencieux : il ferme Kinema, le remplace et le relance.
pub fn install_update(update: &crate::update::Available) -> Result<(), String> {
    let dest = std::env::temp_dir().join(format!("KinemaSetup-{}.exe", update.version));
    download(&update.installer_url, &dest)?;
    log(&format!("mise à jour {} téléchargée, installation", update.version));
    std::process::Command::new(&dest)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ---------- Démarrage avec Windows ----------

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("Kinema");

pub fn autostart_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut key).is_err() {
            return false;
        }
        let found = RegQueryValueExW(key, RUN_NAME, None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        found
    }
}

/// Active ou désactive le lancement du moteur au démarrage de Windows.
pub fn set_autostart(enable: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut key).is_err() {
            return;
        }
        if enable {
            let value = wide(&format!("\"{}\" --engine", exe_path()));
            let bytes = std::slice::from_raw_parts(value.as_ptr() as *const u8, value.len() * 2);
            let _ = RegSetValueExW(key, RUN_NAME, None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, RUN_NAME);
        }
        let _ = RegCloseKey(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rt: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rt, bottom: b }
    }

    #[test]
    fn maximised_window_covers_the_work_area() {
        let work = r(0, 0, 1920, 1152); // écran 1920×1200 moins la barre des tâches
        assert!(covers(&r(-8, -8, 1928, 1160), &work, 16), "fenêtre agrandie (marges invisibles)");
        assert!(covers(&r(0, 0, 1920, 1200), &work, 16), "plein écran");
        assert!(!covers(&r(100, 100, 1500, 900), &work, 16), "fenêtre ordinaire");
        assert!(!covers(&r(0, 0, 960, 1152), &work, 16), "moitié d'écran (fenêtre ancrée)");
    }

    #[test]
    fn a_window_on_the_other_screen_does_not_cover_this_one() {
        let second = r(1920, 0, 3840, 1032);
        assert!(!covers(&r(-8, -8, 1928, 1160), &second, 16));
        assert!(covers(&r(1912, -8, 3848, 1040), &second, 16));
    }
}
