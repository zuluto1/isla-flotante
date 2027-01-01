//! Módulo de monitoreo nativo del sistema (Fase 3) sin crates externos.
//!
//! - CPU %: `GetSystemTimes` (delta real entre muestras)
//! - RAM % y GB usados/total: `GlobalMemoryStatusEx`
//! - Red ↓/↑: `GetIfTable2` (contadores de 64 bits sin overflow)
//! - Batería: `GetSystemPowerStatus`

use std::ffi::c_void;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use super::IslandModule;

#[derive(Debug)]
pub struct SystemModule {
    pub cpu_percent: f32,
    pub ram_percent: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub battery_percent: Option<u8>,
    pub ac_plugged: bool,

    // Estado previo para deltas
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    prev_in_octets: u64,
    prev_out_octets: u64,
    prev_time: Option<Instant>,
    initialized: bool,
}

impl Default for SystemModule {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemModule {
    pub fn new() -> Self {
        let mut s = Self {
            cpu_percent: 0.0,
            ram_percent: 0.0,
            ram_used_gb: 0.0,
            ram_total_gb: 0.0,
            net_down_bps: 0.0,
            net_up_bps: 0.0,
            battery_percent: None,
            ac_plugged: true,
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
            prev_in_octets: 0,
            prev_out_octets: 0,
            prev_time: None,
            initialized: false,
        };
        s.sample();
        s
    }

    /// Toma una muestra instantánea ligera (solo se llama cuando la pestaña Sistema está visible).
    pub fn sample(&mut self) {
        let now = Instant::now();

        // CPU
        if let Some((idle, kernel, user)) = read_cpu_times() {
            if self.initialized {
                let d_idle = idle.saturating_sub(self.prev_idle);
                let d_kernel = kernel.saturating_sub(self.prev_kernel);
                let d_user = user.saturating_sub(self.prev_user);
                let total = d_kernel.saturating_add(d_user);
                if total > 0 {
                    let busy = total.saturating_sub(d_idle);
                    self.cpu_percent = ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
                }
            }
            self.prev_idle = idle;
            self.prev_kernel = kernel;
            self.prev_user = user;
        }

        // RAM
        if let Some((pct, used_gb, total_gb)) = read_memory_status() {
            self.ram_percent = pct;
            self.ram_used_gb = used_gb;
            self.ram_total_gb = total_gb;
        }

        // Red (64-bit)
        if let Some((rx, tx)) = read_network_octets() {
            if let Some(prev_t) = self.prev_time {
                let dt = now.duration_since(prev_t).as_secs_f64();
                if dt > 0.05 && rx >= self.prev_in_octets && tx >= self.prev_out_octets {
                    self.net_down_bps = (rx - self.prev_in_octets) as f64 / dt;
                    self.net_up_bps = (tx - self.prev_out_octets) as f64 / dt;
                }
            }
            self.prev_in_octets = rx;
            self.prev_out_octets = tx;
        }

        // Batería / energía
        let (bat, ac) = read_battery_status();
        self.battery_percent = bat;
        self.ac_plugged = ac;

        self.prev_time = Some(now);
        self.initialized = true;
    }

    pub fn net_down_label(&self) -> String {
        format_rate(self.net_down_bps)
    }

    pub fn net_up_label(&self) -> String {
        format_rate(self.net_up_bps)
    }
}

impl IslandModule for SystemModule {
    fn id(&self) -> &'static str {
        "system"
    }

    fn title(&self) -> &'static str {
        "Sistema"
    }

    fn collapsed_summary(&self) -> String {
        format!("CPU {:.0}% · RAM {:.0}%", self.cpu_percent, self.ram_percent)
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn read_cpu_times() -> Option<(u64, u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
    }
    Some((
        filetime_to_u64(idle),
        filetime_to_u64(kernel),
        filetime_to_u64(user),
    ))
}

fn read_memory_status() -> Option<(f32, f32, f32)> {
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        GlobalMemoryStatusEx(&mut mem).ok()?;
    }
    let total = mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
    let avail = mem.ullAvailPhys as f64 / (1024.0 * 1024.0 * 1024.0);
    let used = (total - avail).max(0.0);
    let pct = (mem.dwMemoryLoad as f32).clamp(0.0, 100.0);
    Some((pct, used as f32, total as f32))
}

fn read_network_octets() -> Option<(u64, u64)> {
    unsafe {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let err = GetIfTable2(&mut table_ptr);
        if err.0 != 0 || table_ptr.is_null() {
            return None;
        }

        let count = (*table_ptr).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);

        let mut total_rx = 0u64;
        let mut total_tx = 0u64;
        for row in rows {
            if row.Type == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            if row.OperStatus != IfOperStatusUp {
                continue;
            }
            total_rx = total_rx.saturating_add(row.InOctets);
            total_tx = total_tx.saturating_add(row.OutOctets);
        }

        FreeMibTable(table_ptr as *const c_void);
        Some((total_rx, total_tx))
    }
}

fn read_battery_status() -> (Option<u8>, bool) {
    let mut status = SYSTEM_POWER_STATUS::default();
    let ok = unsafe { GetSystemPowerStatus(&mut status).is_ok() };
    if !ok {
        return (None, true);
    }
    let ac = status.ACLineStatus == 1;
    // BatteryFlag == 128 indica sin batería (PC de escritorio); BatteryLifePercent == 255 = desconocido.
    let bat = if status.BatteryFlag == 128 || status.BatteryLifePercent > 100 {
        None
    } else {
        Some(status.BatteryLifePercent)
    };
    (bat, ac)
}

fn format_rate(bps: f64) -> String {
    let kb = bps / 1024.0;
    if kb >= 1000.0 {
        format!("{:.1} MB/s", kb / 1024.0)
    } else if kb >= 10.0 {
        format!("{:.0} KB/s", kb)
    } else {
        format!("{:.1} KB/s", kb.max(0.0))
    }
}
