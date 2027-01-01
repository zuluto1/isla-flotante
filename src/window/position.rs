//! Helpers multi-monitor y DPI para posicionar/arrastrar la isla en Windows 11.

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

#[derive(Debug, Clone)]
pub struct MonitorBounds {
    pub name: String,
    pub rect: RECT,
    pub dpi: u32,
}

impl MonitorBounds {
    pub fn scale(&self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    pub fn width(&self) -> i32 {
        self.rect.right - self.rect.left
    }
}

pub fn monitor_info_from_point(pt: POINT) -> MonitorBounds {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        read_monitor(hmon)
    }
}

pub fn primary_monitor_info() -> MonitorBounds {
    monitor_info_from_point(POINT { x: 0, y: 0 })
}

fn read_monitor(hmon: HMONITOR) -> MonitorBounds {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let _ = GetMonitorInfoW(hmon, &mut info.monitorInfo);

        let end = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..end]);

        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);

        MonitorBounds {
            name,
            rect: info.monitorInfo.rcMonitor,
            dpi: dpi_x.max(96),
        }
    }
}

/// Calcula la esquina superior izquierda (X, Y) en coordenadas de escritorio virtual
/// para mantener la isla centrada sobre `anchor_center_x` y dentro del monitor.
pub fn compute_window_origin(
    monitor: &MonitorBounds,
    offset_x: Option<i32>,
    offset_y: i32,
    win_w: i32,
    win_h: i32,
) -> (i32, i32) {
    let center_x = match offset_x {
        Some(dx) => monitor.rect.left + dx,
        None => monitor.rect.left + monitor.width() / 2,
    };
    let max_x = (monitor.rect.right - win_w).max(monitor.rect.left);
    let max_y = (monitor.rect.bottom - win_h).max(monitor.rect.top);

    let x = (center_x - win_w / 2).clamp(monitor.rect.left, max_x);
    let y = (monitor.rect.top + offset_y).clamp(monitor.rect.top, max_y);
    (x, y)
}

/// Snap suave al centro superior del monitor si el usuario suelta la isla cerca del centro.
pub fn maybe_snap_center(monitor: &MonitorBounds, center_x: i32, snap_px: i32) -> Option<i32> {
    let rel_x = center_x - monitor.rect.left;
    let mid = monitor.width() / 2;
    if (rel_x - mid).abs() <= snap_px {
        None
    } else {
        Some(rel_x)
    }
}
