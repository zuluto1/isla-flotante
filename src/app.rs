//! Estado de la aplicación y animación spring (orientada a eventos: ~0% CPU en reposo).

use crate::config::Config;
use crate::modules::audio::AudioModule;
use crate::modules::clock::ClockModule;
use crate::modules::media::{MediaButton, MediaModule};
use crate::modules::sysmon::SystemModule;
use crate::modules::{ActiveTab, IslandModule};

pub const VISIBLE_AUDIO_DEVICES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioHit {
    Mute,
    VolDown,
    VolUp,
    Slider,
    Device(usize),
}

/// Geometría compartida de la pestaña Audio en coordenadas de ventana.
pub struct AudioLayout {
    pub mute: UiRect,
    pub vol_down: UiRect,
    pub slider_hit: UiRect,
    pub slider_track: UiRect,
    pub vol_up: UiRect,
    pub pct_rect: UiRect,
    pub heading_rect: UiRect,
    pub device_rows: Vec<(usize, UiRect)>,
}

/// Rectángulo simple en píxeles de ventana compartido entre el renderer y hit-testing.
#[derive(Debug, Clone, Copy)]
pub struct UiRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl UiRect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub fn center_x(self) -> f32 {
        (self.left + self.right) * 0.5
    }

    pub fn center_y(self) -> f32 {
        (self.top + self.bottom) * 0.5
    }
}

pub struct AppState {
    pub config: Config,
    pub active_tab: ActiveTab,
    pub media: MediaModule,
    pub audio: AudioModule,
    pub system: SystemModule,
    pub clock: ClockModule,

    /// Progreso de expansión: `0.0` = colapsada, `1.0` = expandida.
    pub expand_progress: f32,
    pub expand_velocity: f32,
    pub expand_target: f32,

    pub is_hovered: bool,
    pub hovered_media_btn: Option<MediaButton>,
    pub hovered_audio_hit: Option<AudioHit>,
    pub hovered_clock_toggle: bool,
    pub is_dragging: bool,
    pub is_dragging_volume: bool,
    pub user_hidden: bool,
    pub auto_hidden_fullscreen: bool,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            active_tab: ActiveTab::Media,
            media: MediaModule::new(),
            audio: AudioModule::new(),
            system: SystemModule::new(),
            clock: ClockModule::new(),
            expand_progress: 0.0,
            expand_velocity: 0.0,
            expand_target: 0.0,
            is_hovered: false,
            hovered_media_btn: None,
            hovered_audio_hit: None,
            hovered_clock_toggle: false,
            is_dragging: false,
            is_dragging_volume: false,
            user_hidden: false,
            auto_hidden_fullscreen: false,
        }
    }

    pub fn is_visible(&self) -> bool {
        !self.user_hidden && !self.auto_hidden_fullscreen
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.expand_target = if expanded { 1.0 } else { 0.0 };
    }

    /// Avanza el resorte amortiguado críticamente. Devuelve `true` mientras sigue animándose.
    pub fn step_animation(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.001, 0.033);
        let stiffness = 320.0_f32;
        let damping = 32.0_f32;

        let displacement = self.expand_progress - self.expand_target;
        let accel = -stiffness * displacement - damping * self.expand_velocity;
        self.expand_velocity += accel * dt;
        self.expand_progress += self.expand_velocity * dt;

        if self.expand_progress < -0.02 {
            self.expand_progress = -0.02;
        }
        if self.expand_progress > 1.04 {
            self.expand_progress = 1.04;
        }

        let settled = displacement.abs() < 0.002 && self.expand_velocity.abs() < 0.005;
        if settled {
            self.expand_progress = self.expand_target;
            self.expand_velocity = 0.0;
            false
        } else {
            true
        }
    }

    /// Tamaño actual de la ventana en píxeles físicos según `expand_progress` y escala DPI.
    pub fn current_window_size(&self, scale: f32) -> (i32, i32) {
        let t = self.expand_progress;
        let w = self.config.collapsed_width
            + (self.config.expanded_width - self.config.collapsed_width) * t;
        let h = self.config.collapsed_height
            + (self.config.expanded_height - self.config.collapsed_height) * t;
        let win_w = ((w * scale).round() as i32).max(110);
        let win_h = ((h * scale).round() as i32).max(24);
        (win_w, win_h)
    }

    pub fn max_canvas_size(&self, scale: f32) -> (u32, u32) {
        let max_w = (self.config.expanded_width.max(self.config.collapsed_width) * 1.08 * scale)
            .ceil() as u32;
        let max_h = (self.config.expanded_height.max(self.config.collapsed_height) * 1.08 * scale)
            .ceil() as u32;
        (max_w.max(64), max_h.max(28))
    }

    pub fn collapsed_label(&self) -> String {
        if self.media.is_playing {
            return self.media.collapsed_summary();
        }
        match self.active_tab {
            ActiveTab::Media | ActiveTab::Clock => self.clock.format_short(self.config.clock_24h),
            ActiveTab::Audio => self.audio.collapsed_summary(),
            ActiveTab::System => self.system.collapsed_summary(),
        }
    }

    pub fn clock_toggle_rect(&self, win_w: i32, win_h: i32, scale: f32) -> UiRect {
        let w = 88.0 * scale;
        let h = 22.0 * scale;
        let cx = win_w as f32 * 0.5;
        let bottom = win_h as f32 - 18.0 * scale;
        UiRect {
            left: cx - w * 0.5,
            top: bottom - h,
            right: cx + w * 0.5,
            bottom,
        }
    }

    pub fn hit_test_clock_toggle(
        &self,
        client_x: i32,
        client_y: i32,
        win_w: i32,
        win_h: i32,
        scale: f32,
    ) -> bool {
        if self.expand_progress < 0.7 || self.active_tab != ActiveTab::Clock {
            return false;
        }
        self.clock_toggle_rect(win_w, win_h, scale)
            .contains(client_x as f32, client_y as f32)
    }

    /// Rectángulos de los 3 botones multimedia en coordenadas del cliente (`0..win_w`, `0..win_h`).
    pub fn media_button_rects(&self, win_w: i32, win_h: i32, scale: f32) -> [(MediaButton, UiRect); 3] {
        let pad = 11.0 * scale;
        let art_size = 64.0 * scale;
        let text_left = 1.0 + pad + art_size + 10.0 * scale;
        let right = win_w as f32 - 1.0 - pad;
        let center_x = (text_left + right) * 0.5;

        let btn_h = 26.0 * scale;
        let side_w = 32.0 * scale;
        let play_w = 38.0 * scale;
        let gap = 9.0 * scale;
        let bottom = win_h as f32 - 20.0 * scale;
        let top = bottom - btn_h;

        let total_w = side_w * 2.0 + play_w + gap * 2.0;
        let start_x = center_x - total_w * 0.5;

        let prev = UiRect {
            left: start_x,
            top,
            right: start_x + side_w,
            bottom,
        };
        let play = UiRect {
            left: prev.right + gap,
            top: top - 1.5 * scale,
            right: prev.right + gap + play_w,
            bottom: bottom + 1.5 * scale,
        };
        let next = UiRect {
            left: play.right + gap,
            top,
            right: play.right + gap + side_w,
            bottom,
        };

        [
            (MediaButton::Prev, prev),
            (MediaButton::PlayPause, play),
            (MediaButton::Next, next),
        ]
    }

    pub fn hit_test_media_button(
        &self,
        client_x: i32,
        client_y: i32,
        win_w: i32,
        win_h: i32,
        scale: f32,
    ) -> Option<MediaButton> {
        if self.expand_progress < 0.7 || self.active_tab != ActiveTab::Media {
            return None;
        }
        let fx = client_x as f32;
        let fy = client_y as f32;
        for (btn, rect) in self.media_button_rects(win_w, win_h, scale) {
            if rect.contains(fx, fy) {
                return Some(btn);
            }
        }
        None
    }

    pub fn audio_layout(&self, win_w: i32, _win_h: i32, scale: f32) -> AudioLayout {
        let pad = 11.0 * scale;
        let left = 1.0 + pad;
        let right = win_w as f32 - 1.0 - pad;
        let row_top = 1.0 + 8.0 * scale + 22.0 * scale + 5.0 * scale + 6.0 * scale;

        let btn_h = 24.0 * scale;
        let mute_w = 26.0 * scale;
        let step_w = 22.0 * scale;
        let pct_w = 34.0 * scale;
        let gap = 5.0 * scale;

        let mute = UiRect {
            left,
            top: row_top,
            right: left + mute_w,
            bottom: row_top + btn_h,
        };
        let vol_down = UiRect {
            left: mute.right + gap,
            top: row_top + 1.5 * scale,
            right: mute.right + gap + step_w,
            bottom: row_top + btn_h - 1.5 * scale,
        };
        let pct_rect = UiRect {
            left: right - pct_w,
            top: row_top,
            right,
            bottom: row_top + btn_h,
        };
        let vol_up = UiRect {
            left: pct_rect.left - gap - step_w,
            top: row_top + 1.5 * scale,
            right: pct_rect.left - gap,
            bottom: row_top + btn_h - 1.5 * scale,
        };
        let track_left = vol_down.right + 7.0 * scale;
        let track_right = (vol_up.left - 7.0 * scale).max(track_left + 32.0 * scale);
        let cy = row_top + btn_h * 0.5;
        let slider_track = UiRect {
            left: track_left,
            top: cy - 3.0 * scale,
            right: track_right,
            bottom: cy + 3.0 * scale,
        };
        let slider_hit = UiRect {
            left: track_left - 5.0 * scale,
            top: row_top,
            right: track_right + 5.0 * scale,
            bottom: row_top + btn_h,
        };

        let heading_top = row_top + btn_h + 6.0 * scale;
        let heading_rect = UiRect {
            left,
            top: heading_top,
            right,
            bottom: heading_top + 14.0 * scale,
        };

        let mut device_rows = Vec::new();
        let dev_start_y = heading_rect.bottom + 3.0 * scale;
        let dev_h = 21.0 * scale;
        let dev_gap = 3.0 * scale;
        let total = self.audio.devices.len();
        let start_idx = self.audio.scroll_offset.min(total.saturating_sub(VISIBLE_AUDIO_DEVICES));
        let end_idx = (start_idx + VISIBLE_AUDIO_DEVICES).min(total);
        for (slot, idx) in (start_idx..end_idx).enumerate() {
            let y = dev_start_y + slot as f32 * (dev_h + dev_gap);
            device_rows.push((
                idx,
                UiRect {
                    left,
                    top: y,
                    right,
                    bottom: y + dev_h,
                },
            ));
        }

        AudioLayout {
            mute,
            vol_down,
            slider_hit,
            slider_track,
            vol_up,
            pct_rect,
            heading_rect,
            device_rows,
        }
    }

    pub fn hit_test_audio(
        &self,
        client_x: i32,
        client_y: i32,
        win_w: i32,
        win_h: i32,
        scale: f32,
    ) -> Option<AudioHit> {
        if self.expand_progress < 0.7 || self.active_tab != ActiveTab::Audio {
            return None;
        }
        let fx = client_x as f32;
        let fy = client_y as f32;
        let layout = self.audio_layout(win_w, win_h, scale);
        if layout.mute.contains(fx, fy) {
            return Some(AudioHit::Mute);
        }
        if layout.vol_down.contains(fx, fy) {
            return Some(AudioHit::VolDown);
        }
        if layout.vol_up.contains(fx, fy) {
            return Some(AudioHit::VolUp);
        }
        if layout.slider_hit.contains(fx, fy) {
            return Some(AudioHit::Slider);
        }
        for (idx, rect) in layout.device_rows {
            if rect.contains(fx, fy) {
                return Some(AudioHit::Device(idx));
            }
        }
        None
    }

    pub fn slider_value_from_x(&self, client_x: i32, win_w: i32, win_h: i32, scale: f32) -> f32 {
        let layout = self.audio_layout(win_w, win_h, scale);
        let w = (layout.slider_track.right - layout.slider_track.left).max(1.0);
        ((client_x as f32 - layout.slider_track.left) / w).clamp(0.0, 1.0)
    }

    /// Detecta clic sobre una pestaña en la vista expandida.
    pub fn hit_test_tab(&self, client_x: i32, client_y: i32, win_w: i32, scale: f32) -> Option<ActiveTab> {
        if self.expand_progress < 0.7 {
            return None;
        }
        let pad = 11.0 * scale;
        let tab_h = 22.0 * scale;
        let tab_y = 9.0 * scale;
        let tab_gap = 4.0 * scale;
        let fy = client_y as f32;
        if fy < tab_y || fy > tab_y + tab_h {
            return None;
        }
        let count = ActiveTab::ALL.len() as f32;
        let avail_w = (win_w as f32 - 2.0) - pad * 2.0 - tab_gap * (count - 1.0);
        let tab_w = avail_w / count;
        let fx = client_x as f32;

        for (i, tab) in ActiveTab::ALL.iter().enumerate() {
            let tx = 1.0 + pad + i as f32 * (tab_w + tab_gap);
            if fx >= tx && fx <= tx + tab_w {
                return Some(*tab);
            }
        }
        None
    }
}
