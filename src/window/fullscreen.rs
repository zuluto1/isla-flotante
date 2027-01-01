//! Detección precisa de juegos o videos en pantalla completa real en Windows 11.
//!
//! Evita falsos positivos con navegadores maximizados (Brave, Chrome, Edge, etc.)
//! incluso cuando la barra de tareas está en auto-ocultado.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, IsWindowVisible,
    IsZoomed, GWL_STYLE, WS_CAPTION,
};

/// Devuelve `true` solo si hay una aplicación/juego en pantalla completa exclusiva
/// o una ventana sin borde que cubre exactamente el monitor (no solo maximizada).
pub fn is_fullscreen_active(island_hwnd: HWND) -> bool {
    unsafe {
        if let Ok(state) = SHQueryUserNotificationState() {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                return true;
            }
        }

        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == island_hwnd || !IsWindowVisible(fg).as_bool() {
            return false;
        }

        // Ignorar el escritorio y la barra de tareas.
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut class_buf);
        if len > 0 {
            let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
            if matches!(
                class_name.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }

        let island_mon = MonitorFromWindow(island_hwnd, MONITOR_DEFAULTTONEAREST);
        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        if island_mon != fg_mon {
            return false;
        }

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(island_mon, &mut mi).as_bool() {
            return false;
        }
        let mr = mi.rcMonitor;

        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() {
            return false;
        }

        // Bounds visibles reales sin el borde invisible de redimensionado de Windows 11.
        let mut ext_rect = fg_rect;
        let _ = DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut ext_rect as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        );

        let covers_monitor = ext_rect.left <= mr.left
            && ext_rect.top <= mr.top
            && ext_rect.right >= mr.right
            && ext_rect.bottom >= mr.bottom;
        if !covers_monitor {
            return false;
        }

        // Las ventanas maximizadas normales (p. ej. Brave con barra de pestañas o auto-hide taskbar)
        // tienen marco/título o un margen de borde negativo (-8 px) fuera del monitor.
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let is_maximized = IsZoomed(fg).as_bool();
        let has_resize_overhang = fg_rect.left < mr.left
            || fg_rect.top < mr.top
            || fg_rect.right > mr.right
            || fg_rect.bottom > mr.bottom;

        if is_maximized && (has_caption || has_resize_overhang) {
            return false;
        }

        // Solo pantalla completa real (F11 / video fullscreen / juego borderless exacto).
        fg_rect.left == mr.left
            && fg_rect.top == mr.top
            && fg_rect.right == mr.right
            && fg_rect.bottom == mr.bottom
    }
}
