//! Icono nativo en la bandeja del sistema (`Shell_NotifyIconW`) sin crates extra.

use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, SetForegroundWindow,
    TrackPopupMenu, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP,
};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const TRAY_ICON_ID: u32 = 1;

pub const MENU_TOGGLE: usize = 1001;
pub const MENU_TOGGLE_AUTO_HIDE: usize = 1002;
pub const MENU_CENTER: usize = 1003;
pub const MENU_OPEN_CONFIG: usize = 1004;
pub const MENU_EXIT: usize = 1005;

pub struct TrayIcon {
    hwnd: HWND,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: unsafe { LoadIconW(None, IDI_APPLICATION)? },
            ..Default::default()
        };

        let tip: Vec<u16> = "Isla Flotante".encode_utf16().chain(std::iter::once(0)).collect();
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
        Ok(Self { hwnd, added })
    }

    pub fn show_menu(&self, is_visible: bool, auto_hide_fullscreen: bool) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };

            let toggle_label = if is_visible { w!("Ocultar isla") } else { w!("Mostrar isla") };
            let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle_label);
            let fs_flags = MF_STRING | if auto_hide_fullscreen { MF_CHECKED } else { MF_UNCHECKED };
            let _ = AppendMenuW(
                menu,
                fs_flags,
                MENU_TOGGLE_AUTO_HIDE,
                w!("Ocultar en pantalla completa"),
            );
            let _ = AppendMenuW(menu, MF_STRING, MENU_CENTER, w!("Centrar arriba"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_CONFIG, w!("Abrir config.toml"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Salir"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
        }
    }
}
