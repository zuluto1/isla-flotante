//! Módulo de control multimedia real (Fase 2) con **GSMTC**
//! (`GlobalSystemMediaTransportControls`) + decodificación ligera de carátula vía **WIC**.
//!
//! Corre en un hilo de fondo con COM MTA para no bloquear nunca la ventana ni gastar CPU en reposo.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::IslandModule;

/// Mensaje custom enviado al hilo de UI cuando cambia la canción o el estado de reproducción.
pub const WM_APP_MEDIA_UPDATE: u32 = WM_APP + 2;

const MAX_ART_DIM: u32 = 160;
const MAX_ART_BYTES: usize = 6 * 1024 * 1024; // Límite de seguridad 6 MB

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaButton {
    Prev,
    PlayPause,
    Next,
}

#[derive(Debug, Clone, Copy)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Previous,
    Shutdown,
}

/// Carátula decodificada en BGRA32 premultiplicado (lista para Direct2D).
#[derive(Debug, Clone)]
pub struct DecodedArtwork {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub has_session: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub art_key: String,
    pub art_changed: bool,
    pub artwork: Option<DecodedArtwork>,
}

#[derive(Debug)]
pub struct MediaModule {
    pub has_session: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub has_artwork: bool,
}

impl Default for MediaModule {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaModule {
    pub fn new() -> Self {
        Self {
            has_session: false,
            title: "Sin reproducción".to_string(),
            artist: "Abre Spotify, Brave o tu reproductor".to_string(),
            album: String::new(),
            is_playing: false,
            has_artwork: false,
        }
    }

    pub fn apply_snapshot(&mut self, snap: &MediaSnapshot) {
        self.has_session = snap.has_session;
        self.title = snap.title.clone();
        self.artist = snap.artist.clone();
        self.album = snap.album.clone();
        self.is_playing = snap.is_playing;
        if snap.art_changed {
            self.has_artwork = snap.artwork.is_some();
        }
    }
}

impl IslandModule for MediaModule {
    fn id(&self) -> &'static str {
        "media"
    }

    fn title(&self) -> &'static str {
        "Media"
    }

    fn collapsed_summary(&self) -> String {
        if self.has_session && !self.title.is_empty() {
            if self.is_playing {
                if self.artist.is_empty() {
                    self.title.clone()
                } else {
                    format!("{} · {}", self.title, self.artist)
                }
            } else {
                self.title.clone()
            }
        } else {
            "Isla lista".to_string()
        }
    }
}

/// Controlador en segundo plano que habla con GSMTC y notifica al hilo de UI.
pub struct MediaController {
    tx: Sender<MediaCommand>,
    latest: Arc<Mutex<Option<MediaSnapshot>>>,
    worker: Option<JoinHandle<()>>,
}

impl MediaController {
    pub fn start(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let latest_bg = Arc::clone(&latest);

        let worker = thread::Builder::new()
            .name("isla-gsmtc".to_string())
            .spawn(move || {
                run_worker(hwnd_raw, rx, latest_bg);
            })
            .ok();

        Self { tx, latest, worker }
    }

    pub fn send(&self, cmd: MediaCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn take_snapshot(&self) -> Option<MediaSnapshot> {
        self.latest.lock().ok().and_then(|mut guard| guard.take())
    }
}

impl Drop for MediaController {
    fn drop(&mut self) {
        let _ = self.tx.send(MediaCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_worker(
    hwnd_raw: isize,
    rx: mpsc::Receiver<MediaCommand>,
    latest: Arc<Mutex<Option<MediaSnapshot>>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_key = String::new();
    let mut last_state_sig = String::new();

    loop {
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
                .ok();
        }

        if let Some(mgr) = manager.as_ref() {
            if let Some(snap) = poll_session(mgr, &mut last_key) {
                let sig = format!(
                    "{}|{}|{}|{}|{}|{}",
                    snap.has_session,
                    snap.is_playing,
                    snap.title,
                    snap.artist,
                    snap.album,
                    snap.art_key
                );
                if sig != last_state_sig || snap.art_changed {
                    last_state_sig = sig;
                    if let Ok(mut guard) = latest.lock() {
                        *guard = Some(snap);
                    }
                    unsafe {
                        let hwnd = HWND(hwnd_raw as *mut _);
                        let _ = PostMessageW(hwnd, WM_APP_MEDIA_UPDATE, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }

        match rx.recv_timeout(Duration::from_millis(1200)) {
            Ok(MediaCommand::PlayPause) => {
                if let Some(session) = current_session(&manager) {
                    let _ = session.TryTogglePlayPauseAsync().and_then(|op| op.get());
                }
                thread::sleep(Duration::from_millis(120));
            }
            Ok(MediaCommand::Next) => {
                if let Some(session) = current_session(&manager) {
                    let _ = session.TrySkipNextAsync().and_then(|op| op.get());
                }
                thread::sleep(Duration::from_millis(180));
            }
            Ok(MediaCommand::Previous) => {
                if let Some(session) = current_session(&manager) {
                    let _ = session.TrySkipPreviousAsync().and_then(|op| op.get());
                }
                thread::sleep(Duration::from_millis(180));
            }
            Ok(MediaCommand::Shutdown) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    unsafe {
        CoUninitialize();
    }
}

fn current_session(
    manager: &Option<GlobalSystemMediaTransportControlsSessionManager>,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    manager.as_ref()?.GetCurrentSession().ok()
}

fn poll_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
    last_art_key: &mut String,
) -> Option<MediaSnapshot> {
    let Ok(session) = mgr.GetCurrentSession() else {
        let art_changed = !last_art_key.is_empty();
        last_art_key.clear();
        return Some(MediaSnapshot {
            has_session: false,
            title: "Sin reproducción".to_string(),
            artist: "Abre Spotify, Brave o tu reproductor".to_string(),
            album: String::new(),
            is_playing: false,
            art_key: String::new(),
            art_changed,
            artwork: None,
        });
    };

    let is_playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);

    let props = session.TryGetMediaPropertiesAsync().and_then(|op| op.get()).ok();
    let (title, artist, album) = if let Some(ref p) = props {
        (
            p.Title().map(|s| s.to_string()).unwrap_or_default(),
            p.Artist().map(|s| s.to_string()).unwrap_or_default(),
            p.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
        )
    } else {
        (String::new(), String::new(), String::new())
    };

    let art_key = format!("{}|{}|{}", title, artist, album);
    let (art_changed, artwork) = if art_key != *last_art_key {
        let decoded = props
            .as_ref()
            .and_then(|p| p.Thumbnail().ok())
            .and_then(|thumb| read_thumbnail_bytes(&thumb).ok())
            .and_then(|bytes| decode_artwork_wic(&bytes).ok());
        *last_art_key = art_key.clone();
        (true, decoded)
    } else {
        (false, None)
    };

    let display_title = if title.is_empty() {
        "Reproduciendo audio".to_string()
    } else {
        title
    };

    Some(MediaSnapshot {
        has_session: true,
        title: display_title,
        artist,
        album,
        is_playing,
        art_key,
        art_changed,
        artwork,
    })
}

fn read_thumbnail_bytes(
    thumb: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Result<Vec<u8>> {
    let stream = thumb.OpenReadAsync()?.get()?;
    let size = stream.Size()?;
    if size == 0 || size as usize > MAX_ART_BYTES {
        return Ok(Vec::new());
    }
    let len = size as usize;
    let input: IInputStream = stream.cast()?;
    let reader = DataReader::CreateDataReader(&input)?;
    let loaded = reader.LoadAsync(size as u32)?.get()?;
    let actual = (loaded as usize).min(len);
    let mut buf = vec![0u8; actual];
    if actual > 0 {
        reader.ReadBytes(&mut buf)?;
    }
    Ok(buf)
}

fn decode_artwork_wic(bytes: &[u8]) -> Result<DecodedArtwork> {
    if bytes.is_empty() {
        return Err(windows::core::Error::from_win32());
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;

        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnLoad,
        )?;
        let frame = decoder.GetFrame(0)?;

        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h)?;
        if src_w == 0 || src_h == 0 {
            return Err(windows::core::Error::from_win32());
        }

        // Redimensionar para mantener el uso de RAM mínimo (~100 KB por carátula).
        let (dst_w, dst_h) = if src_w.max(src_h) > MAX_ART_DIM {
            let ratio = MAX_ART_DIM as f32 / src_w.max(src_h) as f32;
            (
                ((src_w as f32 * ratio).round() as u32).max(1),
                ((src_h as f32 * ratio).round() as u32).max(1),
            )
        } else {
            (src_w, src_h)
        };

        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, dst_w, dst_h, WICBitmapInterpolationModeFant)?;

        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;

        let stride = dst_w * 4;
        let mut pixels = vec![0u8; (stride * dst_h) as usize];
        converter.CopyPixels(std::ptr::null(), stride, &mut pixels)?;

        Ok(DecodedArtwork {
            width: dst_w,
            height: dst_h,
            pixels,
        })
    }
}
