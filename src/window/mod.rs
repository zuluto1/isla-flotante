//! Ventana flotante Win11 (`WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP`)
//! con hover suave, drag multi-monitor, auto-ocultado en pantalla completa e icono en bandeja.

pub mod fullscreen;
pub mod position;

use std::time::Instant;

use windows::core::{w, PCWSTR, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, GWLP_USERDATA,
    HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::app::{AppState, AudioHit, VISIBLE_AUDIO_DEVICES};
use crate::config::Config;
use crate::modules::audio::{AudioCommand, AudioController, WM_APP_AUDIO_UPDATE};
use crate::modules::media::{MediaButton, MediaCommand, MediaController, WM_APP_MEDIA_UPDATE};
use crate::modules::ActiveTab;
use crate::renderer::Renderer;
use crate::tray::{
    TrayIcon, MENU_CENTER, MENU_EXIT, MENU_OPEN_CONFIG, MENU_TOGGLE, MENU_TOGGLE_AUTO_HIDE,
    WM_APP_TRAY,
};

const TIMER_ANIM: usize = 1;
const TIMER_COLLAPSE: usize = 2;
const TIMER_FULLSCREEN: usize = 3;
const TIMER_SYSMON: usize = 4;
const TIMER_CLOCK: usize = 5;

const ANIM_INTERVAL_MS: u32 = 8; // ~120 Hz solo mientras hay animación activa
const FULLSCREEN_INTERVAL_MS: u32 = 750;
const SYSMON_INTERVAL_MS: u32 = 1200;
const CLOCK_INTERVAL_MS: u32 = 1000;

pub struct IslandWindow {
    hwnd: HWND,
    state: AppState,
    renderer: Renderer,
    tray: TrayIcon,
    media_ctrl: MediaController,
    audio_ctrl: AudioController,
    monitor: position::MonitorBounds,

    anim_timer_active: bool,
    tracking_leave: bool,
    last_frame: Instant,

    // Estado de arrastre
    pointer_down: bool,
    drag_start_cursor: POINT,
    drag_start_offset_x: i32,
    drag_start_offset_y: i32,
}

impl IslandWindow {
    pub fn run(config: Config) -> Result<()> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;
            let class_name = w!("IslaFloatingWindowClass");

            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassW(&wc);

            let state = AppState::new(config);
            let monitor = position::primary_monitor_info();
            let scale = monitor.scale();
            let (win_w, win_h) = state.current_window_size(scale);
            let (x, y) = position::compute_window_origin(
                &monitor,
                state.config.offset_x,
                state.config.offset_y,
                win_w,
                win_h,
            );

            let ex_style = WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_NOREDIRECTIONBITMAP;

            let hwnd = CreateWindowExW(
                ex_style,
                class_name,
                w!("Isla Flotante"),
                WS_POPUP,
                x,
                y,
                win_w,
                win_h,
                None,
                None,
                hinstance,
                None,
            )?;

            let (max_w, max_h) = state.max_canvas_size(scale);
            let renderer = Renderer::new(hwnd, max_w, max_h, scale)?;
            let tray = TrayIcon::new(hwnd)?;
            let media_ctrl = MediaController::start(hwnd);
            let audio_ctrl = AudioController::start(hwnd);

            let mut app = Box::new(Self {
                hwnd,
                state,
                renderer,
                tray,
                media_ctrl,
                audio_ctrl,
                monitor,
                anim_timer_active: false,
                tracking_leave: false,
                last_frame: Instant::now(),
                pointer_down: false,
                drag_start_cursor: POINT::default(),
                drag_start_offset_x: 0,
                drag_start_offset_y: 0,
            });

            // Primer frame antes de mostrar para evitar parpadeo.
            app.apply_bounds_and_render();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            // Siempre mantenemos los timers ligeros (fullscreen + z-order, sysmon condicional y reloj).
            SetTimer(hwnd, TIMER_FULLSCREEN, FULLSCREEN_INTERVAL_MS, None);
            SetTimer(hwnd, TIMER_SYSMON, SYSMON_INTERVAL_MS, None);
            SetTimer(hwnd, TIMER_CLOCK, CLOCK_INTERVAL_MS, None);

            let raw = Box::into_raw(app);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            // Liberar instancia guardada en GWLP_USERDATA si aún no fue destruida.
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Self;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
        }
        Ok(())
    }

    fn apply_bounds_and_render(&mut self) {
        let scale = self.monitor.scale();
        let (win_w, win_h) = self.state.current_window_size(scale);
        let (x, y) = position::compute_window_origin(
            &self.monitor,
            self.state.config.offset_x,
            self.state.config.offset_y,
            win_w,
            win_h,
        );
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, win_w, win_h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let _ = self.renderer.render(&self.state, win_w, win_h);
    }

    fn start_animation(&mut self) {
        if !self.anim_timer_active {
            self.last_frame = Instant::now();
            unsafe {
                SetTimer(self.hwnd, TIMER_ANIM, ANIM_INTERVAL_MS, None);
            }
            self.anim_timer_active = true;
        }
    }

    fn stop_animation(&mut self) {
        if self.anim_timer_active {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_ANIM);
            }
            self.anim_timer_active = false;
        }
    }

    fn sync_visibility(&mut self) {
        let show = self.state.is_visible();
        unsafe {
            let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_MOUSEMOVE => {
                if !self.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    self.tracking_leave = true;
                }

                if self.state.is_dragging_volume {
                    let x = loword_i32(lparam.0);
                    let scale = self.monitor.scale();
                    let (win_w, win_h) = self.state.current_window_size(scale);
                    let level = self.state.slider_value_from_x(x, win_w, win_h, scale);
                    self.state.audio.volume = level;
                    if level > 0.005 {
                        self.state.audio.muted = false;
                    }
                    self.audio_ctrl.send(AudioCommand::SetVolume(level));
                    self.apply_bounds_and_render();
                    return Some(LRESULT(0));
                }

                if self.pointer_down {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let dx = pt.x - self.drag_start_cursor.x;
                    let dy = pt.y - self.drag_start_cursor.y;
                    if !self.state.is_dragging && (dx.abs() > 5 || dy.abs() > 5) {
                        self.state.is_dragging = true;
                    }
                    if self.state.is_dragging {
                        let new_mon = position::monitor_info_from_point(pt);
                        let dpi_changed = new_mon.dpi != self.monitor.dpi;
                        self.monitor = new_mon;

                        let abs_center_x = self.drag_start_offset_x + dx;
                        let rel_x = abs_center_x - self.monitor.rect.left;
                        let abs_y = self.drag_start_offset_y + dy;
                        self.state.config.offset_x = Some(rel_x);
                        self.state.config.offset_y = (abs_y - self.monitor.rect.top).max(0);
                        self.state.config.monitor_name = Some(self.monitor.name.clone());

                        if dpi_changed {
                            let scale = self.monitor.scale();
                            let (max_w, max_h) = self.state.max_canvas_size(scale);
                            let _ = self.renderer.update_dpi_and_canvas(max_w, max_h, scale);
                        }
                        self.apply_bounds_and_render();
                    }
                    return Some(LRESULT(0));
                }

                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_COLLAPSE);
                }
                if !self.state.is_hovered {
                    self.state.is_hovered = true;
                    self.state.set_expanded(true);
                    self.start_animation();
                } else {
                    let x = loword_i32(lparam.0);
                    let y = hiword_i32(lparam.0);
                    let scale = self.monitor.scale();
                    let (win_w, win_h) = self.state.current_window_size(scale);
                    let hovered_btn = self.state.hit_test_media_button(x, y, win_w, win_h, scale);
                    let hovered_audio = self.state.hit_test_audio(x, y, win_w, win_h, scale);
                    let hovered_clock = self.state.hit_test_clock_toggle(x, y, win_w, win_h, scale);
                    if hovered_btn != self.state.hovered_media_btn
                        || hovered_audio != self.state.hovered_audio_hit
                        || hovered_clock != self.state.hovered_clock_toggle
                    {
                        self.state.hovered_media_btn = hovered_btn;
                        self.state.hovered_audio_hit = hovered_audio;
                        self.state.hovered_clock_toggle = hovered_clock;
                        self.apply_bounds_and_render();
                    }
                }
                Some(LRESULT(0))
            }

            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                if self.state.hovered_media_btn.is_some()
                    || self.state.hovered_audio_hit.is_some()
                    || self.state.hovered_clock_toggle
                {
                    self.state.hovered_media_btn = None;
                    self.state.hovered_audio_hit = None;
                    self.state.hovered_clock_toggle = false;
                    if self.state.is_visible() {
                        self.apply_bounds_and_render();
                    }
                }
                if !self.state.is_dragging && !self.state.is_dragging_volume {
                    unsafe {
                        SetTimer(self.hwnd, TIMER_COLLAPSE, self.state.config.collapse_delay_ms, None);
                    }
                }
                Some(LRESULT(0))
            }

            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let step = if delta > 0 { 1 } else { -1 };

                if self.state.active_tab == ActiveTab::Audio
                    && self.state.expand_progress > 0.7
                    && self.state.audio.devices.len() > VISIBLE_AUDIO_DEVICES
                {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    let mut win_rect = windows::Win32::Foundation::RECT::default();
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
                            self.hwnd,
                            &mut win_rect,
                        );
                    }
                    let local_y = pt.y - win_rect.top;
                    let scale = self.monitor.scale();
                    let (win_w, win_h) = self.state.current_window_size(scale);
                    let layout = self.state.audio_layout(win_w, win_h, scale);
                    if local_y as f32 >= layout.heading_rect.top {
                        let max_scroll = self.state.audio.devices.len().saturating_sub(VISIBLE_AUDIO_DEVICES);
                        let cur = self.state.audio.scroll_offset as isize;
                        self.state.audio.scroll_offset = (cur - step).clamp(0, max_scroll as isize) as usize;
                        self.apply_bounds_and_render();
                        return Some(LRESULT(0));
                    }
                }

                // Rueda del mouse sobre la isla sube/baja el volumen maestro ±4%.
                let vol_delta = step as f32 * 0.04;
                self.state.audio.volume = (self.state.audio.volume + vol_delta).clamp(0.0, 1.0);
                if step > 0 && self.state.audio.volume > 0.005 {
                    self.state.audio.muted = false;
                }
                self.audio_ctrl.send(AudioCommand::AdjustVolume(vol_delta));
                self.apply_bounds_and_render();
                Some(LRESULT(0))
            }

            WM_LBUTTONDOWN => {
                let x = loword_i32(lparam.0);
                let y = hiword_i32(lparam.0);
                let scale = self.monitor.scale();
                let (win_w, win_h) = self.state.current_window_size(scale);

                if let Some(tab) = self.state.hit_test_tab(x, y, win_w, scale) {
                    if self.state.active_tab != tab {
                        self.state.active_tab = tab;
                        self.state.hovered_media_btn = None;
                        self.state.hovered_audio_hit = None;
                        self.state.hovered_clock_toggle = false;
                        if tab == ActiveTab::System {
                            self.state.system.sample();
                        } else if tab == ActiveTab::Clock {
                            self.state.clock.refresh();
                        }
                        self.apply_bounds_and_render();
                    }
                    return Some(LRESULT(0));
                }

                if self.state.hit_test_clock_toggle(x, y, win_w, win_h, scale) {
                    self.state.config.clock_24h = !self.state.config.clock_24h;
                    let _ = self.state.config.save();
                    self.apply_bounds_and_render();
                    return Some(LRESULT(0));
                }

                if let Some(btn) = self.state.hit_test_media_button(x, y, win_w, win_h, scale) {
                    let cmd = match btn {
                        MediaButton::Prev => MediaCommand::Previous,
                        MediaButton::PlayPause => MediaCommand::PlayPause,
                        MediaButton::Next => MediaCommand::Next,
                    };
                    self.media_ctrl.send(cmd);
                    return Some(LRESULT(0));
                }

                if let Some(hit) = self.state.hit_test_audio(x, y, win_w, win_h, scale) {
                    match hit {
                        AudioHit::Mute => {
                            self.state.audio.muted = !self.state.audio.muted;
                            self.audio_ctrl.send(AudioCommand::ToggleMute);
                            self.apply_bounds_and_render();
                        }
                        AudioHit::VolDown => {
                            let next = (self.state.audio.volume - 0.05).clamp(0.0, 1.0);
                            self.state.audio.volume = next;
                            self.audio_ctrl.send(AudioCommand::SetVolume(next));
                            self.apply_bounds_and_render();
                        }
                        AudioHit::VolUp => {
                            let next = (self.state.audio.volume + 0.05).clamp(0.0, 1.0);
                            self.state.audio.volume = next;
                            self.state.audio.muted = false;
                            self.audio_ctrl.send(AudioCommand::SetVolume(next));
                            self.apply_bounds_and_render();
                        }
                        AudioHit::Slider => {
                            let level = self.state.slider_value_from_x(x, win_w, win_h, scale);
                            self.state.audio.volume = level;
                            if level > 0.005 {
                                self.state.audio.muted = false;
                            }
                            self.state.is_dragging_volume = true;
                            unsafe {
                                SetCapture(self.hwnd);
                            }
                            self.audio_ctrl.send(AudioCommand::SetVolume(level));
                            self.apply_bounds_and_render();
                        }
                        AudioHit::Device(idx) => {
                            if let Some(dev) = self.state.audio.devices.get(idx) {
                                let target_id = dev.id.clone();
                                for d in &mut self.state.audio.devices {
                                    d.is_default = d.id == target_id;
                                }
                                self.audio_ctrl.send(AudioCommand::SetDefaultDevice(target_id));
                                self.apply_bounds_and_render();
                            }
                        }
                    }
                    return Some(LRESULT(0));
                }

                let mut pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                    SetCapture(self.hwnd);
                }
                let center_x = match self.state.config.offset_x {
                    Some(dx) => self.monitor.rect.left + dx,
                    None => self.monitor.rect.left + self.monitor.width() / 2,
                };
                self.pointer_down = true;
                self.drag_start_cursor = pt;
                self.drag_start_offset_x = center_x;
                self.drag_start_offset_y = self.monitor.rect.top + self.state.config.offset_y;
                Some(LRESULT(0))
            }

            WM_LBUTTONUP => {
                if self.state.is_dragging_volume {
                    self.state.is_dragging_volume = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.apply_bounds_and_render();
                    return Some(LRESULT(0));
                }
                if self.pointer_down {
                    self.pointer_down = false;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if self.state.is_dragging {
                        self.state.is_dragging = false;
                        if let Some(rel_x) = self.state.config.offset_x {
                            let abs_center = self.monitor.rect.left + rel_x;
                            self.state.config.offset_x = position::maybe_snap_center(
                                &self.monitor,
                                abs_center,
                                (28.0 * self.monitor.scale()).round() as i32,
                            );
                        }
                        let _ = self.state.config.save();
                        self.apply_bounds_and_render();
                    }
                }
                Some(LRESULT(0))
            }

            WM_RBUTTONUP => {
                self.tray.show_menu(self.state.is_visible(), self.state.config.auto_hide_fullscreen);
                Some(LRESULT(0))
            }

            WM_TIMER => match wparam.0 {
                TIMER_ANIM => {
                    let now = Instant::now();
                    let dt = now.duration_since(self.last_frame).as_secs_f32();
                    self.last_frame = now;
                    let keep_going = self.state.step_animation(dt);
                    self.apply_bounds_and_render();
                    if !keep_going {
                        self.stop_animation();
                    }
                    Some(LRESULT(0))
                }
                TIMER_COLLAPSE => {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_COLLAPSE);
                    }
                    self.state.is_hovered = false;
                    self.state.set_expanded(false);
                    self.start_animation();
                    Some(LRESULT(0))
                }
                TIMER_FULLSCREEN => {
                    if self.state.config.auto_hide_fullscreen {
                        let fs = fullscreen::is_fullscreen_active(self.hwnd);
                        if fs != self.state.auto_hidden_fullscreen {
                            self.state.auto_hidden_fullscreen = fs;
                            if fs {
                                self.stop_animation();
                                self.state.is_hovered = false;
                                self.state.set_expanded(false);
                            }
                            self.sync_visibility();
                        }
                    } else if self.state.auto_hidden_fullscreen {
                        self.state.auto_hidden_fullscreen = false;
                        self.sync_visibility();
                    }

                    // Asegurar que siga siempre encima de ventanas normales como Brave.
                    if self.state.is_visible() {
                        unsafe {
                            let _ = SetWindowPos(
                                self.hwnd,
                                HWND_TOPMOST,
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                    Some(LRESULT(0))
                }
                TIMER_SYSMON => {
                    // Solo muestrear si la isla está visible y mostrando Sistema.
                    if self.state.is_visible() && self.state.active_tab == ActiveTab::System {
                        self.state.system.sample();
                        self.apply_bounds_and_render();
                    }
                    Some(LRESULT(0))
                }
                TIMER_CLOCK => {
                    let (sec_changed, min_changed) = self.state.clock.refresh();
                    if self.state.is_visible() {
                        let showing_full_clock = self.state.expand_progress > 0.35
                            && self.state.active_tab == ActiveTab::Clock;
                        let showing_collapsed_clock = self.state.expand_progress <= 0.35
                            && !self.state.media.is_playing
                            && matches!(self.state.active_tab, ActiveTab::Media | ActiveTab::Clock);
                        if (showing_full_clock && sec_changed)
                            || (showing_collapsed_clock && min_changed)
                        {
                            self.apply_bounds_and_render();
                        }
                    }
                    Some(LRESULT(0))
                }
                _ => None,
            },

            WM_DPICHANGED => {
                let mut pt = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut pt);
                }
                self.monitor = position::monitor_info_from_point(pt);
                let scale = self.monitor.scale();
                let (max_w, max_h) = self.state.max_canvas_size(scale);
                let _ = self.renderer.update_dpi_and_canvas(max_w, max_h, scale);
                self.apply_bounds_and_render();
                Some(LRESULT(0))
            }

            WM_APP_MEDIA_UPDATE => {
                if let Some(snap) = self.media_ctrl.take_snapshot() {
                    self.state.media.apply_snapshot(&snap);
                    if snap.art_changed {
                        let _ = self.renderer.set_artwork(snap.artwork.as_ref());
                    }
                    if self.state.is_visible() {
                        self.apply_bounds_and_render();
                    }
                }
                Some(LRESULT(0))
            }

            WM_APP_AUDIO_UPDATE => {
                if let Some(snap) = self.audio_ctrl.take_snapshot() {
                    self.state.audio.apply_snapshot(snap);
                    if self.state.is_visible()
                        && (self.state.active_tab == ActiveTab::Audio
                            || self.state.expand_progress > 0.01)
                    {
                        self.apply_bounds_and_render();
                    }
                }
                Some(LRESULT(0))
            }

            WM_APP_TRAY => {
                let evt = lparam.0 as u32;
                if evt == WM_RBUTTONUP || evt == WM_LBUTTONUP {
                    self.tray.show_menu(self.state.is_visible(), self.state.config.auto_hide_fullscreen);
                }
                Some(LRESULT(0))
            }

            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as usize;
                match id {
                    MENU_TOGGLE => {
                        self.state.user_hidden = !self.state.user_hidden;
                        self.sync_visibility();
                    }
                    MENU_TOGGLE_AUTO_HIDE => {
                        self.state.config.auto_hide_fullscreen = !self.state.config.auto_hide_fullscreen;
                        if !self.state.config.auto_hide_fullscreen {
                            self.state.auto_hidden_fullscreen = false;
                            self.sync_visibility();
                        }
                        let _ = self.state.config.save();
                    }
                    MENU_CENTER => {
                        self.monitor = position::primary_monitor_info();
                        self.state.config.offset_x = None;
                        self.state.config.offset_y = 6;
                        self.state.config.monitor_name = Some(self.monitor.name.clone());
                        let _ = self.state.config.save();
                        self.apply_bounds_and_render();
                    }
                    MENU_OPEN_CONFIG => {
                        let path = Config::file_path();
                        let wide: Vec<u16> = path
                            .to_string_lossy()
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect();
                        unsafe {
                            let _ = ShellExecuteW(
                                None,
                                w!("open"),
                                PCWSTR(wide.as_ptr()),
                                None,
                                None,
                                SW_SHOWNORMAL,
                            );
                        }
                    }
                    MENU_EXIT => unsafe {
                        let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                    },
                    _ => {}
                }
                Some(LRESULT(0))
            }

            WM_DESTROY => {
                self.stop_animation();
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_COLLAPSE);
                    let _ = KillTimer(self.hwnd, TIMER_FULLSCREEN);
                    let _ = KillTimer(self.hwnd, TIMER_SYSMON);
                    let _ = KillTimer(self.hwnd, TIMER_CLOCK);
                    PostQuitMessage(0);
                }
                Some(LRESULT(0))
            }

            _ => None,
        }
    }
}

fn loword_i32(lp: isize) -> i32 {
    (lp & 0xFFFF) as i16 as i32
}

fn hiword_i32(lp: isize) -> i32 {
    ((lp >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut IslandWindow;
    if !ptr.is_null() {
        if let Some(res) = (*ptr).handle_message(msg, wparam, lparam) {
            return res;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
