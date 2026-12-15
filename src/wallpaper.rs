//! Une fenêtre noire par écran, glissée derrière les icônes du bureau.
//! Le fil de rendu (`render.rs`) y dessine la vidéo.

use crate::config::AttachMode;
use crate::render::WallSpec;
use crate::sys::{self, Monitor};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, MapWindowPoints};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("KinemaWallpaper");

pub fn register_class() {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&wc);
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        // Ne jamais prendre le focus ni la souris : les clics passent au bureau.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Trouve la fenêtre « derrière les icônes » où accrocher le fond d'écran.
fn desktop_parent(mode: AttachMode) -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).ok()?;
        // Demande au bureau de créer la fenêtre WorkerW située derrière les icônes.
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, Some(&mut res));
        if mode == AttachMode::Progman {
            return Some(progman);
        }

        // Windows 10 / 11 avant 24H2 : un WorkerW de premier niveau, frère de celui qui porte les icônes.
        struct Search(Option<HWND>);
        unsafe extern "system" fn each(top: HWND, data: LPARAM) -> windows::core::BOOL {
            let s = unsafe { &mut *(data.0 as *mut Search) };
            if unsafe { FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), PCWSTR::null()) }.is_ok() {
                if let Ok(w) = unsafe { FindWindowExW(None, Some(top), w!("WorkerW"), PCWSTR::null()) } {
                    s.0 = Some(w);
                    return false.into();
                }
            }
            true.into()
        }
        let mut search = Search(None);
        let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut _ as isize));
        if search.0.is_some() {
            return search.0;
        }

        // Windows 11 24H2 et plus : le WorkerW est un enfant de Progman.
        if let Ok(w) = FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null()) {
            return Some(w);
        }
        Some(progman)
    }
}

pub struct Wallpaper {
    pub monitor: Monitor,
    hwnd: HWND,
}

impl Wallpaper {
    pub fn new(monitor: Monitor, mode: AttachMode) -> Result<Self> {
        let (width, height) = (monitor.rect.right - monitor.rect.left, monitor.rect.bottom - monitor.rect.top);
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Kinema (fond)"),
                WS_POPUP,
                monitor.rect.left,
                monitor.rect.top,
                width,
                height,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;

            match desktop_parent(mode) {
                Some(parent) => {
                    // Windows demande de passer en style « enfant » AVANT SetParent.
                    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                    SetWindowLongPtrW(hwnd, GWL_STYLE, ((style & !WS_POPUP.0) | WS_CHILD.0) as isize);
                    let _ = SetParent(hwnd, Some(parent));
                    let mut pt = [POINT { x: monitor.rect.left, y: monitor.rect.top }];
                    MapWindowPoints(None, Some(parent), &mut pt);
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_BOTTOM),
                        pt[0].x,
                        pt[0].y,
                        width,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                    );
                    sys::log(&format!(
                        "écran {} : fenêtre accrochée à « {} » en ({}, {}), {}×{}",
                        monitor.name,
                        class_of(parent),
                        pt[0].x,
                        pt[0].y,
                        width,
                        height
                    ));
                }
                None => {
                    sys::log("bureau introuvable : fenêtre affichée sans accrochage");
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
            Ok(Self { monitor, hwnd })
        }
    }

    pub fn spec(&self) -> WallSpec {
        WallSpec {
            hwnd: self.hwnd.0 as isize,
            width: (self.monitor.rect.right - self.monitor.rect.left).max(1) as u32,
            height: (self.monitor.rect.bottom - self.monitor.rect.top).max(1) as u32,
        }
    }
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
