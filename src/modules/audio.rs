//! Control maestro de volumen y selector de salida de audio para Windows 11.
//!
//! Usa **WASAPI** (`IMMDeviceEnumerator`, `IAudioEndpointVolume`) para volumen/mute y
//! enumeración de dispositivos activos, más la interfaz estándar de facto **`IPolicyConfig`**
//! (slot 13 `SetDefaultEndpoint`) para cambiar la salida predeterminada en Windows.

use std::ffi::c_void;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::core::{GUID, HRESULT, Interface, PCWSTR, Result};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, eCommunications, eConsole, eMultimedia, eRender, IMMDeviceEnumerator,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, STGM_READ,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::IslandModule;

/// Mensaje custom enviado al hilo de UI cuando cambian volumen, mute o salidas de audio.
pub const WM_APP_AUDIO_UPDATE: u32 = WM_APP + 3;

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

#[repr(C)]
struct IPolicyConfigRaw {
    vtable: *const IPolicyConfigVtbl,
}

#[repr(C)]
struct IPolicyConfigVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    // Slots 3..=12 (10 métodos previos no usados)
    _reserved: [usize; 10],
    // Slot 13: SetDefaultEndpoint(PCWSTR wszDeviceId, ERole eRole)
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub struct AudioSnapshot {
    pub volume: f32,
    pub muted: bool,
    pub devices: Vec<AudioDevice>,
}

#[derive(Debug, Clone)]
pub enum AudioCommand {
    SetVolume(f32),
    AdjustVolume(f32),
    ToggleMute,
    SetDefaultDevice(String),
    Shutdown,
}

#[derive(Debug)]
pub struct AudioModule {
    pub volume: f32,
    pub muted: bool,
    pub devices: Vec<AudioDevice>,
    pub scroll_offset: usize,
}

impl Default for AudioModule {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioModule {
    pub fn new() -> Self {
        Self {
            volume: 0.5,
            muted: false,
            devices: Vec::new(),
            scroll_offset: 0,
        }
    }

    pub fn apply_snapshot(&mut self, snap: AudioSnapshot) {
        self.volume = snap.volume.clamp(0.0, 1.0);
        self.muted = snap.muted;
        self.devices = snap.devices;
        let max_scroll = self.devices.len().saturating_sub(3);
        if self.scroll_offset > max_scroll {
            self.scroll_offset = max_scroll;
        }
    }

    pub fn volume_percent(&self) -> u32 {
        (self.volume * 100.0).round().clamp(0.0, 100.0) as u32
    }
}

impl IslandModule for AudioModule {
    fn id(&self) -> &'static str {
        "audio"
    }

    fn title(&self) -> &'static str {
        "Audio"
    }

    fn collapsed_summary(&self) -> String {
        if self.muted {
            "Audio silenciado".to_string()
        } else {
            format!("Volumen {}%", self.volume_percent())
        }
    }
}

pub struct AudioController {
    tx: Sender<AudioCommand>,
    latest: Arc<Mutex<Option<AudioSnapshot>>>,
    worker: Option<JoinHandle<()>>,
}

impl AudioController {
    pub fn start(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let latest_bg = Arc::clone(&latest);

        let worker = thread::Builder::new()
            .name("isla-wasapi".to_string())
            .spawn(move || {
                run_worker(hwnd_raw, rx, latest_bg);
            })
            .ok();

        Self { tx, latest, worker }
    }

    pub fn send(&self, cmd: AudioCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn take_snapshot(&self) -> Option<AudioSnapshot> {
        self.latest.lock().ok().and_then(|mut g| g.take())
    }
}

impl Drop for AudioController {
    fn drop(&mut self) {
        let _ = self.tx.send(AudioCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_worker(
    hwnd_raw: isize,
    rx: mpsc::Receiver<AudioCommand>,
    latest: Arc<Mutex<Option<AudioSnapshot>>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut last_sig = String::new();

    loop {
        if let Ok(snap) = read_audio_snapshot() {
            let dev_sig: String = snap
                .devices
                .iter()
                .map(|d| format!("{}:{}:{}", d.id, d.name, d.is_default as u8))
                .collect::<Vec<_>>()
                .join(",");
            let sig = format!("{:.3}|{}|{}", snap.volume, snap.muted as u8, dev_sig);
            if sig != last_sig {
                last_sig = sig;
                if let Ok(mut g) = latest.lock() {
                    *g = Some(snap);
                }
                unsafe {
                    let hwnd = HWND(hwnd_raw as *mut _);
                    let _ = PostMessageW(hwnd, WM_APP_AUDIO_UPDATE, WPARAM(0), LPARAM(0));
                }
            }
        }

        match rx.recv_timeout(Duration::from_millis(1200)) {
            Ok(AudioCommand::SetVolume(level)) => {
                let _ = set_master_volume(level.clamp(0.0, 1.0));
                // Si el usuario sube volumen > 0 mientras estaba muted, desmutear.
                if level > 0.005 {
                    let _ = set_master_mute(false);
                }
            }
            Ok(AudioCommand::AdjustVolume(delta)) => {
                if let Ok(cur) = read_master_volume() {
                    let next = (cur + delta).clamp(0.0, 1.0);
                    let _ = set_master_volume(next);
                    if delta > 0.0 && next > 0.005 {
                        let _ = set_master_mute(false);
                    }
                }
            }
            Ok(AudioCommand::ToggleMute) => {
                if let Ok(cur_mute) = read_master_mute() {
                    let _ = set_master_mute(!cur_mute);
                }
            }
            Ok(AudioCommand::SetDefaultDevice(id)) => {
                let _ = set_default_audio_endpoint(&id);
                thread::sleep(Duration::from_millis(80));
            }
            Ok(AudioCommand::Shutdown) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    unsafe {
        CoUninitialize();
    }
}

fn read_audio_snapshot() -> Result<AudioSnapshot> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;

        let default_dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let default_id_pwstr = default_dev.GetId()?;
        let default_id = default_id_pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(default_id_pwstr.0 as *const c_void));

        let endpoint_vol: IAudioEndpointVolume = default_dev.Activate(CLSCTX_ALL, None)?;
        let volume = endpoint_vol.GetMasterVolumeLevelScalar().unwrap_or(0.5);
        let muted = endpoint_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);

        let collection = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let count = collection.GetCount().unwrap_or(0);
        let mut devices = Vec::with_capacity(count as usize);

        for i in 0..count {
            let Ok(dev) = collection.Item(i) else {
                continue;
            };
            let Ok(id_pwstr) = dev.GetId() else {
                continue;
            };
            let id = id_pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(id_pwstr.0 as *const c_void));

            let name = dev
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName).ok())
                .map(|prop| prop.to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Salida de audio".to_string());

            let is_default = id == default_id;
            devices.push(AudioDevice { id, name, is_default });
        }

        Ok(AudioSnapshot {
            volume,
            muted,
            devices,
        })
    }
}

fn read_master_volume() -> Result<f32> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
        vol.GetMasterVolumeLevelScalar()
    }
}

fn set_master_volume(level: f32) -> Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
        vol.SetMasterVolumeLevelScalar(level, std::ptr::null())
    }
}

fn read_master_mute() -> Result<bool> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
        Ok(vol.GetMute()?.as_bool())
    }
}

fn set_master_mute(mute: bool) -> Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
        vol.SetMute(mute, std::ptr::null())
    }
}

fn set_default_audio_endpoint(device_id: &str) -> Result<()> {
    unsafe {
        let unknown: windows::core::IUnknown =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_INPROC_SERVER)?;
        let mut policy_ptr: *mut c_void = std::ptr::null_mut();
        let hr = (Interface::vtable(&unknown).QueryInterface)(
            Interface::as_raw(&unknown),
            &IID_IPOLICY_CONFIG,
            &mut policy_ptr,
        );
        if hr.is_err() || policy_ptr.is_null() {
            return Err(hr.into());
        }

        let wide_id: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let raw = policy_ptr as *mut IPolicyConfigRaw;
        let vtbl = (*raw).vtable;

        let _ = ((*vtbl).set_default_endpoint)(policy_ptr, PCWSTR(wide_id.as_ptr()), eConsole.0);
        let _ = ((*vtbl).set_default_endpoint)(policy_ptr, PCWSTR(wide_id.as_ptr()), eMultimedia.0);
        let _ = ((*vtbl).set_default_endpoint)(policy_ptr, PCWSTR(wide_id.as_ptr()), eCommunications.0);

        ((*vtbl).release)(policy_ptr);
        Ok(())
    }
}
