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
    /// Pour chaque écran : le bureau y est entièrement caché par des fenêtres (inutile de décoder).
    Covered(Vec<bool>),
    /// Images par seconde affichées au plus (0 : cadence de la vidéo).
    MaxFps(u32),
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
    /// Vidéo demandée par le moteur de contrôle pour cet écran.
    want: Option<String>,
    /// Vidéo réellement ouverte dans le lecteur de cet écran (`None` : il ne décode rien).
    playing: Option<String>,
    /// Écran dont on copie l'image au lieu de décoder la même vidéo une seconde fois.
    follow: Option<usize>,
    /// État actuel du lecteur de cet écran (pour n'appeler Play/Pause que si nécessaire).
    engine_paused: bool,
    /// Le recadrage correspond à la vidéo en cours.
    crop_ready: bool,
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
                want: None,
                playing: None,
                follow: None,
                engine_paused: true,
                crop_ready: false,
            })
        }
    }

    /// Ouvre une vidéo dans le lecteur de cet écran (en pause : `sync_play_state` lance la lecture).
    fn play(&mut self, path: &str) {
        unsafe {
            // Media Foundation accepte un chemin Windows tel quel (espaces et accents compris).
            match self.engine.SetSource(&BSTR::from(path)) {
                Ok(()) => {
                    self.has_source = true;
                    self.playing = Some(path.to_string());
                    self.last_pts = -1;
                    self.crop_ready = false;
                    let _ = self.engine.Pause();
                    self.engine_paused = true;
                    sys::log(&format!("lecture : {path}"));
                }
                Err(e) => {
                    self.has_source = false;
                    self.playing = None;
                    sys::log(&format!("lecture impossible ({path}) : {e}"));
                }
            }
        }
    }

    /// Cet écran copie l'image d'un autre : son propre lecteur ne décode plus rien.
    fn follow(&mut self, leader: usize) {
        unsafe {
            let _ = self.engine.Pause();
        }
        self.engine_paused = true;
        self.follow = Some(leader);
        self.playing = None;
        self.has_source = true;
        self.last_pts = -1;
        self.crop_ready = false;
    }

    /// Calcule le recadrage « remplir l'écran » à partir de la taille de la vidéo de `engine`
    /// (le lecteur de cet écran, ou celui de l'écran copié). Faux tant que la taille est inconnue.
    fn update_crop(&mut self, engine: &IMFMediaEngineEx) -> bool {
        let (mut vw, mut vh) = (0u32, 0u32);
        if unsafe { engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)) }.is_err() || vw == 0 || vh == 0 {
            return false;
        }
        let (x, y) = cover_crop(vw, vh, self.width, self.height);
        self.crop = MFVideoNormalizedRect { left: x, top: y, right: 1.0 - x, bottom: 1.0 - y };
        self.crop_ready = true;
        true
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

    /// Dessine dans cet écran l'image `pts` fournie par `engine` (le lecteur de cet écran ou d'un autre).
    /// Renvoie vrai si une image a été affichée.
    fn present(&mut self, engine: &IMFMediaEngineEx, pts: i64, max_fps: u32) -> bool {
        if pts < 0 || pts == self.last_pts || skip_frame(self.last_pts, pts, max_fps) {
            return false;
        }
        if !self.crop_ready && !self.update_crop(engine) {
            return false;
        }
        unsafe {
            let Ok(target) = self.swap.GetBuffer::<ID3D11Texture2D>(0) else { return false };
            let dst = RECT { left: 0, top: 0, right: self.width as i32, bottom: self.height as i32 };
            let black = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
            if engine.TransferVideoFrame(&target, Some(&self.crop), &dst, Some(&black)).is_ok() {
                let _ = self.swap.Present(0, DXGI_PRESENT(0));
                self.last_pts = pts;
                return true;
            }
            false
        }
    }
}

/// Faut-il sauter cette image pour ne pas dépasser `max_fps` images par seconde (0 : aucune limite) ?
/// L'écart minimal est 90 % de la durée d'une image, pour tolérer les petites variations.
/// (Au rebouclage de la vidéo, `pts` repart de zéro : on affiche.)
pub fn skip_frame(last_pts: i64, pts: i64, max_fps: u32) -> bool {
    if max_fps == 0 || last_pts < 0 || pts <= last_pts {
        return false;
    }
    pts - last_pts < 10_000_000 / max_fps as i64 * 9 / 10
}

/// Durée entre deux consultations du lecteur : une image de la vidéo, ou davantage si la limite
/// d'images par seconde est plus basse (inutile de se réveiller plus souvent).
pub fn poll_interval(video_frame: Duration, max_fps: u32) -> Duration {
    let cap = if max_fps == 0 { Duration::ZERO } else { Duration::from_micros(1_000_000 / max_fps as u64) };
    video_frame.max(cap).clamp(Duration::from_millis(8), Duration::from_millis(100))
}

/// Attente précise (environ 1 ms) sans changer la finesse de l'horloge de tout le système,
/// ce qui coûterait de l'énergie. Repli sur `thread::sleep` si la minuterie n'existe pas.
struct Sleeper(Option<windows::Win32::Foundation::HANDLE>);

impl Sleeper {
    fn new() -> Self {
        use windows::Win32::System::Threading::{CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS};
        let h = unsafe {
            CreateWaitableTimerExW(None, windows::core::PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
        };
        Self(h.ok())
    }

    fn sleep(&self, d: Duration) {
        use windows::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObject};
        if let Some(h) = self.0 {
            let due = -((d.as_nanos() / 100) as i64); // négatif : durée relative, en 100 ns
            unsafe {
                if SetWaitableTimer(h, &due, 0, None, None, false).is_ok() {
                    WaitForSingleObject(h, d.as_millis() as u32 + 50);
                    return;
                }
            }
        }
        std::thread::sleep(d);
    }
}

/// Pour chaque écran : l'écran précédent dont il peut copier l'image (même vidéo), sinon `None`.
/// `paths` : la vidéo voulue sur chaque écran.
pub fn leaders(paths: &[Option<String>]) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = vec![None; paths.len()];
    for i in 0..paths.len() {
        let Some(p) = &paths[i] else { continue };
        out[i] = (0..i).find(|&j| {
            out[j].is_none() && paths[j].as_deref().is_some_and(|q| crate::config::key(q) == crate::config::key(p))
        });
    }
    out
}

/// Le lecteur d'un écran doit-il tourner ? Oui s'il n'y a pas de pause et que l'écran, ou l'un de
/// ceux qui copient son image, n'est pas caché par des fenêtres.
pub fn engine_should_play(paused: bool, own_covered: bool, followers_covered: &[bool]) -> bool {
    !paused && (!own_covered || followers_covered.iter().any(|c| !c))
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

fn is_covered(covered: &[bool], i: usize) -> bool {
    covered.get(i).copied().unwrap_or(false)
}

/// Relie les écrans qui montrent la même vidéo : le premier la décode, les suivants copient son image.
fn reconcile(walls: &mut [Option<Wall>]) {
    let wants: Vec<Option<String>> = walls.iter().map(|w| w.as_ref().and_then(|w| w.want.clone())).collect();
    let lead = leaders(&wants);
    for (i, want) in wants.iter().enumerate() {
        let (Some(want), Some(w)) = (want, walls[i].as_mut()) else { continue };
        match lead[i] {
            Some(j) => {
                if w.follow != Some(j) {
                    w.follow(j);
                }
            }
            None => {
                if w.follow.is_some() || w.playing.as_deref() != Some(want.as_str()) {
                    w.follow = None;
                    w.play(want);
                }
            }
        }
    }
}

/// Lance ou arrête chaque lecteur selon la pause générale et les écrans cachés par des fenêtres.
fn sync_play_state(walls: &mut [Option<Wall>], paused: bool, covered: &[bool]) {
    for i in 0..walls.len() {
        let followers: Vec<bool> = (0..walls.len())
            .filter(|&j| walls[j].as_ref().is_some_and(|w| w.follow == Some(i)))
            .map(|j| is_covered(covered, j))
            .collect();
        let Some(w) = walls[i].as_mut() else { continue };
        if w.follow.is_some() || !w.has_source || w.playing.is_none() {
            continue;
        }
        let play = engine_should_play(paused, is_covered(covered, i), &followers);
        if play == w.engine_paused {
            unsafe {
                let _ = if play { w.engine.Play() } else { w.engine.Pause() };
            }
            w.engine_paused = !play;
        }
    }
}

fn thread_main(rx: Receiver<Cmd>, tx: Sender<Cmd>, controller: isize) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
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
    let (mut paused, mut mute, mut max_fps) = (false, true, 30u32);
    let sleeper = Sleeper::new();
    // Rythme de la vidéo : durée d'une image (estimée), et moment de la dernière image reçue.
    let mut frame_dt = Duration::from_millis(33);
    let mut last_new = Instant::now();
    let mut last_tick_pts: i64 = -1;
    let mut covered: Vec<bool> = Vec::new();
    let mut last_lost_report: Option<Instant> = None;

    loop {
        let active = !paused
            && walls.iter().enumerate().any(|(i, w)| w.as_ref().is_some_and(|w| w.has_source) && !is_covered(&covered, i));
        // En pause : on attend une commande (aucun calcul). En lecture : on se réveille une fois par image
        // de la vidéo (ou moins si l'on limite les images par seconde), puis on guette l'image de près.
        let mut cmds: Vec<Cmd> = Vec::new();
        if active {
            let target = poll_interval(frame_dt, max_fps);
            let wait = target.saturating_sub(last_new.elapsed() + Duration::from_millis(4)).max(Duration::from_millis(2));
            sleeper.sleep(wait);
        } else {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(c) => cmds.push(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        cmds.extend(rx.try_iter());
        let had_cmds = !cmds.is_empty();
        let mut videos_changed = false;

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
                    for (i, spec) in specs.into_iter().enumerate() {
                        match Wall::new(&gpu, spec, i, tx.clone(), mute) {
                            Ok(w) => walls.push(Some(w)),
                            Err(e) => {
                                sys::log(&format!("écran {} : lecteur impossible à créer : {e}", i + 1));
                                walls.push(None);
                            }
                        }
                    }
                }
                Cmd::Play { index, path } => {
                    if let Some(Some(w)) = walls.get_mut(index) {
                        w.want = Some(path);
                        videos_changed = true;
                    }
                }
                Cmd::Paused(p) => paused = p,
                Cmd::Covered(c) => covered = c,
                Cmd::MaxFps(f) => max_fps = f,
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
                        let engine = w.engine.clone();
                        w.update_crop(&engine);
                        // Les écrans qui copient celui-ci doivent recalculer leur recadrage.
                        for f in walls.iter_mut().flatten().filter(|f| f.follow == Some(index)) {
                            f.crop_ready = false;
                        }
                    } else {
                        sys::log(&format!("erreur de lecture, écran {} : {}", index + 1, w.last_error()));
                        w.has_source = false;
                        w.playing = None;
                        unsafe {
                            let _ = PostMessageW(Some(HWND(controller as *mut _)), WM_VIDEO_ERROR, WPARAM(index), LPARAM(0));
                        }
                    }
                }
            }
        }

        if had_cmds {
            if videos_changed {
                reconcile(&mut walls);
            }
            sync_play_state(&mut walls, paused, &covered);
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
            for i in 0..walls.len() {
                // Un seul décodage par vidéo : l'image est ensuite copiée vers chaque écran qui la montre
                // et qui n'est pas caché par des fenêtres.
                let (engine, members) = {
                    let Some(w) = walls[i].as_ref() else { continue };
                    if w.follow.is_some() || !w.has_source || w.playing.is_none() {
                        continue;
                    }
                    let mut members = vec![i];
                    members.extend((0..walls.len()).filter(|&j| walls[j].as_ref().is_some_and(|f| f.follow == Some(i))));
                    members.retain(|&m| !is_covered(&covered, m));
                    if members.is_empty() {
                        continue;
                    }
                    (w.engine.clone(), members)
                };
                let Ok(pts) = (unsafe { engine.OnVideoStreamTick() }) else { continue };
                if pts != last_tick_pts {
                    // Nouvelle image : on en déduit la durée d'une image de la vidéo.
                    let gap = pts - last_tick_pts;
                    if last_tick_pts >= 0 && gap > 0 && (40_000..=2_000_000).contains(&gap) {
                        frame_dt = Duration::from_micros(gap as u64 / 10);
                    }
                    last_tick_pts = pts;
                    last_new = Instant::now();
                }
                for m in members {
                    if let Some(w) = walls[m].as_mut() {
                        w.present(&engine, pts, max_fps);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{cover_crop, engine_should_play, leaders, poll_interval, skip_frame};
    use std::time::Duration;

    fn p(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn same_video_on_two_screens_is_decoded_once() {
        assert_eq!(leaders(&[p("C:\\V\\a.mp4"), p("c:/v/A.MP4")]), [None, Some(0)]);
        assert_eq!(leaders(&[p("a.mp4"), p("b.mp4")]), [None, None]);
        assert_eq!(leaders(&[p("a.mp4"), None, p("a.mp4")]), [None, None, Some(0)]);
        // Trois écrans : les deux derniers copient le premier, pas l'un l'autre.
        assert_eq!(leaders(&[p("a.mp4"), p("a.mp4"), p("a.mp4")]), [None, Some(0), Some(0)]);
        assert_eq!(leaders(&[p("a.mp4"), p("b.mp4"), p("b.mp4")]), [None, None, Some(1)]);
        assert!(leaders(&[]).is_empty());
    }

    #[test]
    fn player_runs_unless_everything_it_feeds_is_hidden() {
        assert!(engine_should_play(false, false, &[]));
        assert!(!engine_should_play(false, true, &[]), "écran caché, personne ne copie");
        assert!(engine_should_play(false, true, &[true, false]), "un écran qui copie est visible");
        assert!(!engine_should_play(false, true, &[true, true]));
        assert!(!engine_should_play(true, false, &[false]), "pause générale");
    }

    #[test]
    fn fps_limit_skips_close_frames_only() {
        let ms = |n: i64| n * 10_000;
        assert!(!skip_frame(-1, 0, 30), "première image");
        assert!(skip_frame(0, ms(16), 30), "60 images/s limitées à 30 : une sur deux");
        assert!(!skip_frame(0, ms(33), 30));
        assert!(!skip_frame(0, ms(16), 0), "pas de limite");
        assert!(!skip_frame(ms(5000), 0, 30), "la vidéo a rebouclé");
        assert!(!skip_frame(0, ms(41), 30), "24 images/s : toutes affichées");
        assert!(skip_frame(0, ms(33), 15), "30 images/s limitées à 15");
        assert!(!skip_frame(0, ms(66), 15));
    }

    #[test]
    fn poll_follows_the_video_and_the_cap() {
        let ms = Duration::from_millis;
        assert_eq!(poll_interval(ms(16), 0), ms(16), "60 images/s, sans limite");
        assert_eq!(poll_interval(ms(16), 30), Duration::from_micros(33_333), "60 images/s limitées à 30");
        assert_eq!(poll_interval(ms(41), 30), ms(41), "24 images/s : une image sur le rythme de la vidéo");
        assert_eq!(poll_interval(ms(16), 15), Duration::from_micros(66_666));
        assert_eq!(poll_interval(ms(1), 0), ms(8), "jamais plus de 125 réveils par seconde");
        assert_eq!(poll_interval(ms(500), 0), ms(100));
    }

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
