//! Lecture vidéo : un fil dédié qui décode avec Media Foundation (carte graphique)
//! et dessine chaque nouvelle image dans la fenêtre de chaque écran (chaîne d'échange DXGI),
//! comme le fait mpv. Quand tout est en pause, le fil dort : aucun calcul.

use crate::sys;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{BSTR, Interface, Result, implement};

/// Message envoyé à la fenêtre de contrôle quand une vidéo est illisible (WPARAM = numéro d'écran).
pub const WM_VIDEO_ERROR: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 11;
/// Message envoyé à la fenêtre de contrôle quand la carte graphique a été réinitialisée par Windows
/// (réveil de veille, pilote redémarré) : le moteur doit tout recréer.
pub const WM_VIDEO_DEVICE_LOST: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 12;

/// Fenêtre d'un écran, telle que le fil de rendu doit la connaître.
#[derive(Clone, Copy, Debug)]
pub struct WallSpec {
    pub hwnd: isize,
    pub width: u32,
    pub height: u32,
}

pub enum Cmd {
    SetWalls(Vec<WallSpec>),
    Play { index: usize, path: String },
    Paused(bool),
    Mute(bool),
    Event { index: usize, event: u32 },
    /// Recrée la carte graphique et le lecteur (les fenêtres sont à renvoyer ensuite avec `SetWalls`).
    ResetGpu,
    Quit,
}

pub struct Renderer {
    tx: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

impl Renderer {
    pub fn start(controller: HWND) -> Self {
        let (tx, rx) = channel();
        let tx2 = tx.clone();
        let controller = controller.0 as isize;
        let thread = std::thread::Builder::new()
            .name("kinema-render".into())
            .spawn(move || thread_main(rx, tx2, controller))
            .ok();
        Self { tx, thread }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[implement(IMFMediaEngineNotify)]
struct Notify {
    tx: Sender<Cmd>,
    index: usize,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _p1: usize, _p2: u32) -> Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 || event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            let _ = self.tx.send(Cmd::Event { index: self.index, event });
        }
        Ok(())
    }
}

/// Carte graphique partagée par tous les écrans.
struct Gpu {
    device: ID3D11Device,
    manager: IMFDXGIDeviceManager,
    factory: IDXGIFactory2,
    engines: IMFMediaEngineClassFactory,
}

impl Gpu {
    fn new() -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
            let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let mut device = None;
            let mut ctx = None;
            let hw = D3D11CreateDevice(
                None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx),
            );
            if hw.is_err() {
                sys::log("carte graphique indisponible, rendu logiciel (WARP)");
                D3D11CreateDevice(
                    None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, Some(&levels),
                    D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx),
                )?;
            }
            let device = device.ok_or_else(fail)?;
            // Media Foundation utilise la carte depuis ses propres fils : protection obligatoire.
            if let Some(ctx) = ctx {
                if let Ok(mt) = ctx.cast::<ID3D11Multithread>() {
                    let _ = mt.SetMultithreadProtected(true);
                }
            }
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(fail)?;
            manager.ResetDevice(&device, token)?;
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let engines = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            Ok(Self { device, manager, factory, engines })
        }
    }
}

fn fail() -> windows::core::Error {
    windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
}

struct Wall {
    engine: IMFMediaEngineEx,
    swap: IDXGISwapChain1,
    width: u32,
    height: u32,
    /// Partie de la vidéo affichée (recadrage pour remplir l'écran sans déformer).
    crop: MFVideoNormalizedRect,
    last_pts: i64,
    has_source: bool,
}

impl Wall {
    fn new(gpu: &Gpu, spec: WallSpec, index: usize, tx: Sender<Cmd>, mute: bool) -> Result<Self> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: spec.width,
                Height: spec.height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap = gpu.factory.CreateSwapChainForHwnd(&gpu.device, HWND(spec.hwnd as *mut _), &desc, None, None)?;

            let notify: IMFMediaEngineNotify = Notify { tx, index }.into();
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs: IMFAttributes = attrs.ok_or_else(fail)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &gpu.manager)?;
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
            let engine = gpu.engines.CreateInstance(0, &attrs)?.cast::<IMFMediaEngineEx>()?;
            engine.SetLoop(true)?;
            engine.SetMuted(mute)?;
            Ok(Self {
                engine,
                swap,
                width: spec.width,
                height: spec.height,
                crop: MFVideoNormalizedRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 },
                last_pts: -1,
                has_source: false,
            })
        }
    }

    fn play(&mut self, path: &str, paused: bool) {
        unsafe {
            // Media Foundation accepte un chemin Windows tel quel (espaces et accents compris).
            match self.engine.SetSource(&BSTR::from(path)) {
                Ok(()) => {
                    self.has_source = true;
                    self.last_pts = -1;
                    let _ = if paused { self.engine.Pause() } else { self.engine.Play() };
                    sys::log(&format!("lecture : {path}"));
                }
                Err(e) => sys::log(&format!("lecture impossible ({path}) : {e}")),
            }
        }
    }

    /// Calcule le recadrage « remplir l'écran » une fois la taille de la vidéo connue.
    fn update_crop(&mut self) {
        let (mut vw, mut vh) = (0u32, 0u32);
        if unsafe { self.engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)) }.is_err() || vw == 0 || vh == 0 {
            return;
        }
        let (x, y) = cover_crop(vw, vh, self.width, self.height);
        self.crop = MFVideoNormalizedRect { left: x, top: y, right: 1.0 - x, bottom: 1.0 - y };
    }

    fn last_error(&self) -> String {
        unsafe {
            match self.engine.GetError() {
                Ok(err) => format!(
                    "code {} / détail {:#x}",
                    err.GetErrorCode(),
                    match err.GetExtendedErrorCode() { Ok(()) => 0, Err(e) => e.code().0 }
                ),
                Err(_) => "inconnue".into(),
            }
        }
    }

    /// Dessine l'image courante si elle a changé. Renvoie vrai si une image a été affichée.
    fn render(&mut self) -> bool {
        if !self.has_source {
            return false;
        }
        unsafe {
            let Ok(pts) = self.engine.OnVideoStreamTick() else { return false };
            if pts == self.last_pts || pts < 0 {
                return false;
            }
            let Ok(target) = self.swap.GetBuffer::<ID3D11Texture2D>(0) else { return false };
            let dst = RECT { left: 0, top: 0, right: self.width as i32, bottom: self.height as i32 };
            let black = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
            if self.engine.TransferVideoFrame(&target, Some(&self.crop), &dst, Some(&black)).is_ok() {
                let _ = self.swap.Present(0, DXGI_PRESENT(0));
                self.last_pts = pts;
                return true;
            }
            false
        }
    }
}

impl Drop for Wall {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

/// Marges à rogner (en fraction, à gauche/droite puis en haut/bas) pour qu'une vidéo
/// `vw × vh` remplisse un écran `sw × sh` sans être déformée.
pub fn cover_crop(vw: u32, vh: u32, sw: u32, sh: u32) -> (f32, f32) {
    let (va, sa) = (vw as f32 / vh as f32, sw as f32 / sh.max(1) as f32);
    if va > sa { ((1.0 - sa / va) / 2.0, 0.0) } else { (0.0, (1.0 - va / sa) / 2.0) }
}

fn thread_main(rx: Receiver<Cmd>, tx: Sender<Cmd>, controller: isize) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            sys::log(&format!("Media Foundation indisponible : {e}"));
            return;
        }
    }
    let mut gpu = match Gpu::new() {
        Ok(g) => g,
        Err(e) => {
            sys::log(&format!("initialisation vidéo impossible : {e}"));
            return;
        }
    };
    sys::log("lecteur vidéo prêt (Media Foundation + Direct3D 11)");

    let mut walls: Vec<Option<Wall>> = Vec::new();
    let mut output: Option<IDXGIOutput> = None;
    let (mut paused, mut mute) = (false, true);
    let mut last_lost_report: Option<Instant> = None;

    loop {
        let active = !paused && walls.iter().flatten().any(|w| w.has_source);
        // En pause : on attend une commande (aucun calcul). En lecture : on suit le rythme de l'écran.
        let mut cmds: Vec<Cmd> = Vec::new();
        if active {
            let t = Instant::now();
            let waited = output.as_ref().is_some_and(|o| unsafe { o.WaitForVBlank() }.is_ok());
            if !waited || t.elapsed() < Duration::from_millis(2) {
                std::thread::sleep(Duration::from_millis(8));
            }
        } else {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(c) => cmds.push(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        cmds.extend(rx.try_iter());

        for cmd in cmds {
            match cmd {
                Cmd::Quit => {
                    walls.clear();
                    unsafe {
                        let _ = MFShutdown();
                    }
                    return;
                }
                Cmd::ResetGpu => {
                    walls.clear();
                    output = None;
                    match Gpu::new() {
                        Ok(g) => {
                            gpu = g;
                            sys::log("carte graphique et lecteur recréés");
                        }
                        Err(e) => sys::log(&format!("recréation de la carte graphique impossible : {e}")),
                    }
                }
                Cmd::SetWalls(specs) => {
                    walls.clear();
                    output = None;
                    for (i, spec) in specs.into_iter().enumerate() {
                        match Wall::new(&gpu, spec, i, tx.clone(), mute) {
                            Ok(w) => {
                                if output.is_none() {
                                    output = unsafe { w.swap.GetContainingOutput() }.ok();
                                }
                                walls.push(Some(w));
                            }
                            Err(e) => {
                                sys::log(&format!("écran {} : lecteur impossible à créer : {e}", i + 1));
                                walls.push(None);
                            }
                        }
                    }
                }
                Cmd::Play { index, path } => {
                    if let Some(Some(w)) = walls.get_mut(index) {
                        w.play(&path, paused);
                    }
                }
                Cmd::Paused(p) => {
                    paused = p;
                    for w in walls.iter().flatten() {
                        if w.has_source {
                            unsafe {
                                let _ = if p { w.engine.Pause() } else { w.engine.Play() };
                            }
                        }
                    }
                }
                Cmd::Mute(m) => {
                    mute = m;
                    for w in walls.iter().flatten() {
                        unsafe {
                            let _ = w.engine.SetMuted(m);
                        }
                    }
                }
                Cmd::Event { index, event } => {
                    let Some(Some(w)) = walls.get_mut(index) else { continue };
                    if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
                        w.update_crop();
                    } else {
                        sys::log(&format!("erreur de lecture, écran {} : {}", index + 1, w.last_error()));
                        w.has_source = false;
                        unsafe {
                            let _ = PostMessageW(Some(HWND(controller as *mut _)), WM_VIDEO_ERROR, WPARAM(index), LPARAM(0));
                        }
                    }
                }
            }
        }

        // Windows a réinitialisé la carte graphique (réveil de veille, pilote) : on prévient le moteur,
        // au plus une fois toutes les 5 secondes.
        if !walls.is_empty()
            && unsafe { gpu.device.GetDeviceRemovedReason() }.is_err()
            && last_lost_report.is_none_or(|t| t.elapsed() > Duration::from_secs(5))
        {
            last_lost_report = Some(Instant::now());
            sys::log(&format!("carte graphique perdue : {:?}", unsafe { gpu.device.GetDeviceRemovedReason() }));
            unsafe {
                let _ = PostMessageW(Some(HWND(controller as *mut _)), WM_VIDEO_DEVICE_LOST, WPARAM(0), LPARAM(0));
            }
        }

        if !paused {
            for w in walls.iter_mut().flatten() {
                if w.render() && output.is_none() {
                    // L'écran d'affichage n'est connu qu'après la première image.
                    output = unsafe { w.swap.GetContainingOutput() }.ok();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cover_crop;

    #[test]
    fn crop_wide_video_on_16_9_screen() {
        let (x, y) = cover_crop(2560, 1080, 1920, 1080); // vidéo 21:9 sur écran 16:9
        assert!(x > 0.0 && y == 0.0);
        assert!((1.0 - 2.0 * x - (1920.0 / 1080.0) / (2560.0 / 1080.0)).abs() < 1e-4);
    }

    #[test]
    fn crop_tall_video() {
        let (x, y) = cover_crop(1080, 1920, 1920, 1080);
        assert!(x == 0.0 && y > 0.0);
    }

    #[test]
    fn same_ratio_no_crop() {
        assert_eq!(cover_crop(3840, 2160, 1920, 1080), (0.0, 0.0));
    }
}
