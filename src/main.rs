#![windows_subsystem = "windows"]

mod app;
mod config;
mod modules;
mod renderer;
mod tray;
mod window;

use windows::core::{w, Result};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

fn main() -> Result<()> {
    unsafe {
        // Evitar múltiples instancias ejecutándose al mismo tiempo.
        let _mutex = CreateMutexW(None, true, w!("Local\\IslaFloatingWindowMutex"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }

        // DPI Per-Monitor V2 para nitidez real en monitores mixtos de Windows 11.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let config = config::Config::load();
    window::IslandWindow::run(config)
}
