//! Une fenêtre de fond d'écran par écran, glissée derrière les icônes du bureau,
//! et un lecteur Media Foundation (décodage par la carte graphique) qui y dessine la vidéo.

use crate::config::AttachMode;
use crate::sys::{self, Monitor};
use std::path::Path;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, MapWindowPoints};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, Interface, PCWSTR, Result, implement, w};

/// Messages envoyés à la fenêtre de contrôle (WPARAM = numéro d'écran).
pub const WM_VIDEO_READY: u32 = WM_APP + 10;
pub const WM_VIDEO_ERROR: u32 = WM_APP + 11;

const CLASS: PCWSTR = w!("KinemaWallpaper");

#[implement(IMFMediaEngineNotify)]
struct Notify {
    controller: isize,
    index: usize,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _p1: usize, _p2: u32) -> Result<()> {
        // Appelé depuis un autre thread : on se contente de prévenir la fenêtre de contrôle.
        let msg = if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
            WM_VIDEO_READY
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            WM_VIDEO_ERROR
        } else {
            return Ok(());
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.controller as *mut _)),
                msg,
                WPARAM(self.index),
                LPARAM(0),
            );
        }
        Ok(())
    }
}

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
        WM_ERASEBKGND => LRESULT(1),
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
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0xD),
            LPARAM(1),
            SMTO_NORMAL,
            1000,
            Some(&mut res),
        );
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
            sys::log("bureau : WorkerW de premier niveau trouvé (ancienne méthode)");
            return search.0;
        }

        // Windows 11 24H2 et plus : le WorkerW est un enfant de Progman.
        if let Ok(w) = FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null()) {
            sys::log("bureau : WorkerW enfant de Progman trouvé (Windows 11 récent)");
            return Some(w);
        }
        sys::log("bureau : aucun WorkerW, repli sur Progman");
        Some(progman)
    }
}

pub struct Wallpaper {
    pub monitor: Monitor,
    hwnd: HWND,
    engine: IMFMediaEngineEx,
}

impl Wallpaper {
    pub fn new(monitor: Monitor, index: usize, controller: HWND, mute: bool, mode: AttachMode) -> Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                w!("Kinema"),
                WS_POPUP | WS_VISIBLE,
                monitor.rect.left,
                monitor.rect.top,
                monitor.rect.right - monitor.rect.left,
                monitor.rect.bottom - monitor.rect.top,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;

            // On accroche la fenêtre derrière les icônes et on la replace en coordonnées locales.
            // Windows demande de passer le style en « enfant » AVANT SetParent.
            match desktop_parent(mode) {
                Some(parent) => {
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
                        monitor.rect.right - monitor.rect.left,
                        monitor.rect.bottom - monitor.rect.top,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
                    );
                    sys::log(&format!(
                        "écran {} : fenêtre accrochée à « {} » en ({}, {})",
                        monitor.name,
                        class_of(parent),
                        pt[0].x,
                        pt[0].y
                    ));
                }
                None => {
                    sys::log("bureau introuvable : la fenêtre reste au premier plan");
                }
            }

            let engine = create_engine(hwnd, controller, index, mute)?;
            Ok(Self { monitor, hwnd, engine })
        }
    }

    pub fn play_file(&self, path: &Path) {
        unsafe {
            // Media Foundation accepte un chemin Windows tel quel (espaces et accents compris).
            let name = path.to_string_lossy().to_string();
            match self.engine.SetSource(&BSTR::from(name.as_str())) {
                Ok(()) => {
                    let _ = self.engine.Play();
                    sys::log(&format!("lecture : {name}"));
                }
                Err(e) => sys::log(&format!("lecture impossible ({name}) : {e}")),
            }
        }
    }

    /// Code d'erreur détaillé du lecteur, pour le journal.
    pub fn last_error(&self) -> String {
        unsafe {
            match self.engine.GetError() {
                Ok(err) => format!("code {} / détail {:#x}", err.GetErrorCode(), match err.GetExtendedErrorCode() { Ok(()) => 0, Err(e) => e.code().0 }),
                Err(_) => "inconnue".into(),
            }
        }
    }

    pub fn set_paused(&self, paused: bool) {
        unsafe {
            let _ = if paused { self.engine.Pause() } else { self.engine.Play() };
        }
    }

    pub fn set_mute(&self, mute: bool) {
        unsafe {
            let _ = self.engine.SetMuted(mute);
        }
    }

    /// Remplit tout l'écran sans déformer l'image (les bords qui dépassent sont rognés).
    pub fn fit_cover(&self) {
        unsafe {
            let (mut vw, mut vh) = (0u32, 0u32);
            if self.engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)).is_err() || vw == 0 || vh == 0 {
                return;
            }
            let sw = (self.monitor.rect.right - self.monitor.rect.left) as f32;
            let sh = (self.monitor.rect.bottom - self.monitor.rect.top) as f32;
            let (va, sa) = (vw as f32 / vh as f32, sw / sh);
            let (mut x, mut y) = (0.0f32, 0.0f32);
            if va > sa {
                x = (1.0 - sa / va) / 2.0;
            } else {
                y = (1.0 - va / sa) / 2.0;
            }
            let src = MFVideoNormalizedRect { left: x, top: y, right: 1.0 - x, bottom: 1.0 - y };
            let dst = RECT { left: 0, top: 0, right: sw as i32, bottom: sh as i32 };
            let _ = self.engine.UpdateVideoStream(Some(&src), Some(&dst), None);
        }
    }
}

impl Drop for Wallpaper {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe fn create_engine(hwnd: HWND, controller: HWND, index: usize, mute: bool) -> Result<IMFMediaEngineEx> {
    unsafe {
        let notify: IMFMediaEngineNotify = Notify { controller: controller.0 as isize, index }.into();
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 3)?;
        let attrs = attrs.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd.0 as u64)?;
        let factory: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        let engine = factory.CreateInstance(0, &attrs)?.cast::<IMFMediaEngineEx>()?;
        engine.SetLoop(true)?;
        engine.SetMuted(mute)?;
        Ok(engine)
    }
}
