//! Renderer nativo Windows 11: D3D11 + DXGI SwapChainForComposition (alfa premultiplicado)
//! + DirectComposition + Direct2D + DirectWrite.
//!
//! Incluye renderizado de carátula redondeada (vía `ID2D1BitmapBrush`) e iconos vectoriales
//! nítidos para los controles multimedia.

use windows::core::{w, Interface, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, ID2D1Image,
    ID2D1SolidColorBrush, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

use crate::app::{AppState, AudioHit, UiRect, VISIBLE_AUDIO_DEVICES};
use crate::modules::media::{DecodedArtwork, MediaButton};
use crate::modules::ActiveTab;

pub struct Renderer {
    _d3d_device: ID3D11Device,
    dxgi_factory: IDXGIFactory2,
    swap_chain: IDXGISwapChain1,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    dcomp_visual: IDCompositionVisual,
    d2d_factory: ID2D1Factory1,
    d2d_context: ID2D1DeviceContext,
    _d2d_target: ID2D1Bitmap1,
    _dwrite: IDWriteFactory,

    // Carátula en caché GPU
    artwork_bitmap: Option<ID2D1Bitmap1>,
    artwork_size: (u32, u32),

    // Recursos reutilizables (sin asignaciones por frame)
    brush_bg: ID2D1SolidColorBrush,
    brush_glass_sheen: ID2D1SolidColorBrush,
    brush_border: ID2D1SolidColorBrush,
    brush_text: ID2D1SolidColorBrush,
    brush_muted: ID2D1SolidColorBrush,
    brush_accent: ID2D1SolidColorBrush,
    brush_accent_glow: ID2D1SolidColorBrush,
    brush_accent_border: ID2D1SolidColorBrush,
    brush_chip: ID2D1SolidColorBrush,
    brush_chip_active: ID2D1SolidColorBrush,
    brush_btn: ID2D1SolidColorBrush,
    brush_btn_hover: ID2D1SolidColorBrush,
    brush_primary_btn: ID2D1SolidColorBrush,
    brush_primary_btn_hover: ID2D1SolidColorBrush,
    brush_art_bg: ID2D1SolidColorBrush,

    font_title: IDWriteTextFormat,
    font_clock: IDWriteTextFormat,
    font_clock_sub: IDWriteTextFormat,
    font_small: IDWriteTextFormat,
    font_small_left: IDWriteTextFormat,
    font_glyph: IDWriteTextFormat,

    canvas_w: u32,
    canvas_h: u32,
    scale: f32,
}

impl Renderer {
    pub fn new(hwnd: HWND, max_w: u32, max_h: u32, scale: f32) -> Result<Self> {
        let canvas_w = max_w.max(64);
        let canvas_h = max_h.max(32);

        unsafe {
            let mut d3d_device: Option<ID3D11Device> = None;
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                None,
            )?;
            let d3d_device = d3d_device.expect("D3D11CreateDevice succeeded with device");
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let swap_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: canvas_w,
                Height: canvas_h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swap_chain =
                dxgi_factory.CreateSwapChainForComposition(&d3d_device, &swap_desc, None)?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let dcomp_target = dcomp_device.CreateTargetForHwnd(hwnd, true)?;
            let dcomp_visual = dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            dcomp_device.Commit()?;

            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let d2d_context = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d_context.SetDpi(96.0, 96.0);

            let d2d_target = create_target_bitmap(&swap_chain, &d2d_context)?;
            d2d_context.SetTarget(&d2d_target);

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            // Vidrio oscuro translúcido con tinte morado, texto blanco y acentos violeta.
            let brush_bg =
                d2d_context.CreateSolidColorBrush(&rgba(0.055, 0.040, 0.095, 0.62), None)?;
            let brush_glass_sheen =
                d2d_context.CreateSolidColorBrush(&rgba(0.92, 0.86, 1.0, 0.09), None)?;
            let brush_border =
                d2d_context.CreateSolidColorBrush(&rgba(0.68, 0.42, 0.98, 0.58), None)?;
            let brush_text = d2d_context.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None)?;
            let brush_muted =
                d2d_context.CreateSolidColorBrush(&rgba(0.93, 0.90, 0.99, 0.86), None)?;
            let brush_accent =
                d2d_context.CreateSolidColorBrush(&rgba(0.66, 0.34, 0.98, 1.0), None)?;
            let brush_accent_glow =
                d2d_context.CreateSolidColorBrush(&rgba(0.66, 0.34, 0.98, 0.28), None)?;
            let brush_accent_border =
                d2d_context.CreateSolidColorBrush(&rgba(0.76, 0.54, 1.0, 0.82), None)?;
            let brush_chip =
                d2d_context.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.08), None)?;
            let brush_chip_active =
                d2d_context.CreateSolidColorBrush(&rgba(0.60, 0.28, 0.96, 0.38), None)?;
            let brush_btn =
                d2d_context.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.10), None)?;
            let brush_btn_hover =
                d2d_context.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 0.20), None)?;
            let brush_primary_btn =
                d2d_context.CreateSolidColorBrush(&rgba(0.62, 0.30, 0.96, 0.65), None)?;
            let brush_primary_btn_hover =
                d2d_context.CreateSolidColorBrush(&rgba(0.72, 0.42, 1.0, 0.85), None)?;
            let brush_art_bg =
                d2d_context.CreateSolidColorBrush(&rgba(0.18, 0.10, 0.30, 0.72), None)?;

            let fonts = create_fonts(&dwrite, scale)?;

            Ok(Self {
                _d3d_device: d3d_device,
                dxgi_factory,
                swap_chain,
                dcomp_device,
                _dcomp_target: dcomp_target,
                dcomp_visual,
                d2d_factory,
                d2d_context,
                _d2d_target: d2d_target,
                _dwrite: dwrite,
                artwork_bitmap: None,
                artwork_size: (0, 0),
                brush_bg,
                brush_glass_sheen,
                brush_border,
                brush_text,
                brush_muted,
                brush_accent,
                brush_accent_glow,
                brush_accent_border,
                brush_chip,
                brush_chip_active,
                brush_btn,
                brush_btn_hover,
                brush_primary_btn,
                brush_primary_btn_hover,
                brush_art_bg,
                font_title: fonts.0,
                font_clock: fonts.1,
                font_clock_sub: fonts.2,
                font_small: fonts.3,
                font_small_left: fonts.4,
                font_glyph: fonts.5,
                canvas_w,
                canvas_h,
                scale,
            })
        }
    }

    pub fn set_artwork(&mut self, artwork: Option<&DecodedArtwork>) -> Result<()> {
        let Some(art) = artwork else {
            self.artwork_bitmap = None;
            self.artwork_size = (0, 0);
            return Ok(());
        };
        if art.width == 0 || art.height == 0 {
            self.artwork_bitmap = None;
            self.artwork_size = (0, 0);
            return Ok(());
        }
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let bmp = self.d2d_context.CreateBitmap(
                D2D_SIZE_U {
                    width: art.width,
                    height: art.height,
                },
                Some(art.pixels.as_ptr() as *const _),
                art.width * 4,
                &props,
            )?;
            self.artwork_bitmap = Some(bmp);
            self.artwork_size = (art.width, art.height);
        }
        Ok(())
    }

    pub fn update_dpi_and_canvas(&mut self, max_w: u32, max_h: u32, scale: f32) -> Result<()> {
        let new_w = max_w.max(64);
        let new_h = max_h.max(32);
        self.scale = scale;

        unsafe {
            let fonts = create_fonts(&self._dwrite, scale)?;
            self.font_title = fonts.0;
            self.font_clock = fonts.1;
            self.font_clock_sub = fonts.2;
            self.font_small = fonts.3;
            self.font_small_left = fonts.4;
            self.font_glyph = fonts.5;

            if new_w != self.canvas_w || new_h != self.canvas_h {
                self.d2d_context.SetTarget(None::<&ID2D1Image>);
                self.swap_chain.ResizeBuffers(
                    0,
                    new_w,
                    new_h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
                let target = create_target_bitmap(&self.swap_chain, &self.d2d_context)?;
                self.d2d_context.SetTarget(&target);
                self._d2d_target = target;
                self.canvas_w = new_w;
                self.canvas_h = new_h;
            }
        }
        Ok(())
    }

    /// Dibuja la píldora centrada horizontalmente dentro del canvas y alinea el visual
    /// respecto al ancho actual del HWND para recortar limpiamente sin deformar.
    pub fn render(&self, state: &AppState, win_w: i32, win_h: i32) -> Result<()> {
        let s = self.scale;
        let offset_x = ((win_w - self.canvas_w as i32) as f32) * 0.5;
        let pill_w = (win_w as f32).min(self.canvas_w as f32);
        let pill_h = (win_h as f32).min(self.canvas_h as f32);

        let left = (self.canvas_w as f32 - pill_w) * 0.5 + 1.0;
        let top = 1.0;
        let right = left + pill_w - 2.0;
        let bottom = top + pill_h - 2.0;

        let t = state.expand_progress.clamp(0.0, 1.0);
        let radius = lerp((pill_h - 2.0) * 0.5, 17.0 * s, t);

        unsafe {
            self.dcomp_visual.SetOffsetX2(offset_x)?;
            self.dcomp_visual.SetOffsetY2(0.0)?;

            self.d2d_context.BeginDraw();
            self.d2d_context.Clear(Some(&rgba(0.0, 0.0, 0.0, 0.0)));

            let rounded = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left, top, right, bottom },
                radiusX: radius,
                radiusY: radius,
            };

            self.d2d_context.FillRoundedRectangle(&rounded, &self.brush_bg);

            // Brillo sutil superior tipo cristal translúcido
            let sheen_h = ((bottom - top) * 0.42).min(24.0 * s);
            let sheen_inset = 2.0 * s;
            let sheen = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: left + sheen_inset,
                    top: top + sheen_inset,
                    right: right - sheen_inset,
                    bottom: top + sheen_h,
                },
                radiusX: (radius - sheen_inset).max(4.0),
                radiusY: (sheen_h * 0.6).max(4.0),
            };
            self.d2d_context.FillRoundedRectangle(&sheen, &self.brush_glass_sheen);
            self.d2d_context.DrawRoundedRectangle(&rounded, &self.brush_border, 1.25 * s, None);

            if t < 0.35 {
                self.draw_collapsed(state, left, top, right, bottom, s);
            } else {
                self.draw_expanded(state, left, top, right, bottom, win_w, win_h, s);
            }

            self.d2d_context.EndDraw(None, None)?;
            let _ = self.swap_chain.Present(1, DXGI_PRESENT(0));
            self.dcomp_device.Commit()?;
        }

        Ok(())
    }

    unsafe fn draw_collapsed(
        &self,
        state: &AppState,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        s: f32,
    ) {
        let cy = (top + bottom) * 0.5;
        let text_left = if state.media.is_playing {
            // Mini barras moradas tipo ecualizador cuando hay música sonando
            let bx = left + 10.0 * s;
            let bw = 2.2 * s;
            let gap = 1.8 * s;
            let heights = [5.5 * s, 10.5 * s, 7.5 * s];
            for (i, h) in heights.iter().enumerate() {
                let x = bx + i as f32 * (bw + gap);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x,
                        top: cy - h * 0.5,
                        right: x + bw,
                        bottom: cy + h * 0.5,
                    },
                    radiusX: bw * 0.5,
                    radiusY: bw * 0.5,
                };
                self.d2d_context.FillRoundedRectangle(&rr, &self.brush_accent);
            }
            bx + 3.0 * (bw + gap) + 5.0 * s
        } else {
            let dot_r = 3.2 * s;
            let dot_cx = left + 13.0 * s;
            let halo = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dot_cx, y: cy },
                radiusX: dot_r + 2.8 * s,
                radiusY: dot_r + 2.8 * s,
            };
            self.d2d_context.FillEllipse(&halo, &self.brush_accent_glow);
            let dot = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: dot_cx, y: cy },
                radiusX: dot_r,
                radiusY: dot_r,
            };
            self.d2d_context.FillEllipse(&dot, &self.brush_accent);
            dot_cx + 9.0 * s
        };

        let text_rect = D2D_RECT_F {
            left: text_left,
            top,
            right: right - 10.0 * s,
            bottom,
        };
        let label = state.collapsed_label();
        draw_text(
            &self.d2d_context,
            &label,
            &self.font_small_left,
            &text_rect,
            &self.brush_text,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_expanded(
        &self,
        state: &AppState,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        win_w: i32,
        win_h: i32,
        s: f32,
    ) {
        let pad = 11.0 * s;
        let tab_h = 22.0 * s;
        let tab_y = top + 8.0 * s;
        let tab_gap = 4.0 * s;
        let count = ActiveTab::ALL.len() as f32;
        let avail_w = (right - left) - pad * 2.0 - tab_gap * (count - 1.0);
        let tab_w = avail_w / count;

        for (i, tab) in ActiveTab::ALL.iter().enumerate() {
            let tx = left + pad + i as f32 * (tab_w + tab_gap);
            let tr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: tx,
                    top: tab_y,
                    right: tx + tab_w,
                    bottom: tab_y + tab_h,
                },
                radiusX: 8.0 * s,
                radiusY: 8.0 * s,
            };
            let active = *tab == state.active_tab;
            self.d2d_context.FillRoundedRectangle(
                &tr,
                if active { &self.brush_chip_active } else { &self.brush_chip },
            );
            if active {
                self.d2d_context
                    .DrawRoundedRectangle(&tr, &self.brush_accent_border, 1.0 * s, None);
            }
            let brush = if active { &self.brush_text } else { &self.brush_muted };
            draw_text(&self.d2d_context, tab.label(), &self.font_small, &tr.rect, brush);
        }

        // Línea separadora morada sutil bajo las pestañas
        let div_y = tab_y + tab_h + 5.0 * s;
        self.d2d_context.DrawLine(
            D2D_POINT_2F { x: left + pad, y: div_y },
            D2D_POINT_2F { x: right - pad, y: div_y },
            &self.brush_accent_glow,
            1.0 * s,
            None,
        );

        let body_top = div_y + 6.0 * s;

        if state.active_tab == ActiveTab::Media {
            self.draw_media_tab(state, left, body_top, right, bottom, win_w, win_h, pad, s);
        } else if state.active_tab == ActiveTab::Audio {
            self.draw_audio_tab(state, left, right, bottom, win_w, win_h, pad, s);
        } else if state.active_tab == ActiveTab::System {
            self.draw_system_tab(state, left, body_top, right, bottom, pad, s);
        } else {
            self.draw_clock_tab(state, left, body_top, right, bottom, win_w, win_h, pad, s);
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_media_tab(
        &self,
        state: &AppState,
        left: f32,
        body_top: f32,
        right: f32,
        bottom: f32,
        win_w: i32,
        win_h: i32,
        pad: f32,
        s: f32,
    ) {
        let art_size = 64.0 * s;
        let art_rect = D2D_RECT_F {
            left: left + pad,
            top: body_top + 6.0 * s,
            right: left + pad + art_size,
            bottom: body_top + 6.0 * s + art_size,
        };
        let art_rr = D2D1_ROUNDED_RECT {
            rect: art_rect,
            radiusX: 11.0 * s,
            radiusY: 11.0 * s,
        };

        if let Some(ref bmp) = self.artwork_bitmap {
            let (bw, bh) = self.artwork_size;
            let scale_x = art_size / bw.max(1) as f32;
            let scale_y = art_size / bh.max(1) as f32;
            let cover_scale = scale_x.max(scale_y);
            let draw_w = bw as f32 * cover_scale;
            let draw_h = bh as f32 * cover_scale;
            let tx = art_rect.left + (art_size - draw_w) * 0.5;
            let ty = art_rect.top + (art_size - draw_h) * 0.5;

            let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
            };
            if let Ok(bmp_brush) = self.d2d_context.CreateBitmapBrush(bmp, Some(&brush_props), None)
            {
                bmp_brush.SetTransform(&Matrix3x2 {
                    M11: cover_scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: cover_scale,
                    M31: tx,
                    M32: ty,
                });
                self.d2d_context.FillRoundedRectangle(&art_rr, &bmp_brush);
            } else {
                self.d2d_context.FillRoundedRectangle(&art_rr, &self.brush_art_bg);
            }
        } else {
            self.d2d_context.FillRoundedRectangle(&art_rr, &self.brush_art_bg);
            draw_text(&self.d2d_context, "♪", &self.font_glyph, &art_rect, &self.brush_accent_border);
        }
        self.d2d_context
            .DrawRoundedRectangle(&art_rr, &self.brush_accent_border, 1.0 * s, None);

        // Texto de canción a la derecha de la carátula
        let text_left = art_rect.right + 10.0 * s;
        let title_rect = D2D_RECT_F {
            left: text_left,
            top: body_top + 5.0 * s,
            right: right - pad,
            bottom: body_top + 25.0 * s,
        };
        let artist_rect = D2D_RECT_F {
            left: text_left,
            top: body_top + 26.0 * s,
            right: right - pad,
            bottom: body_top + 42.0 * s,
        };

        draw_text(
            &self.d2d_context,
            &state.media.title,
            &self.font_title,
            &title_rect,
            &self.brush_text,
        );
        let subtitle = if !state.media.artist.is_empty() {
            state.media.artist.as_str()
        } else if state.media.is_playing {
            "Reproduciendo"
        } else {
            "Pausado"
        };
        draw_text(
            &self.d2d_context,
            subtitle,
            &self.font_small_left,
            &artist_rect,
            &self.brush_muted,
        );

        // Controles vectoriales de reproducción (convertidos de coords de ventana al canvas)
        let canvas_shift_x = left - 1.0;
        let canvas_shift_y = 0.0;
        for (btn, r_win) in state.media_button_rects(win_w, win_h, s) {
            let r = UiRect {
                left: r_win.left + canvas_shift_x,
                top: r_win.top + canvas_shift_y,
                right: r_win.right + canvas_shift_x,
                bottom: r_win.bottom + canvas_shift_y,
            };
            let hovered = state.hovered_media_btn == Some(btn);
            let is_primary = btn == MediaButton::PlayPause;
            let rad = if is_primary { 11.0 * s } else { 9.0 * s };

            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                },
                radiusX: rad,
                radiusY: rad,
            };

            let fill = match (is_primary, hovered) {
                (true, true) => &self.brush_primary_btn_hover,
                (true, false) => &self.brush_primary_btn,
                (false, true) => &self.brush_btn_hover,
                (false, false) => &self.brush_btn,
            };
            self.d2d_context.FillRoundedRectangle(&rr, fill);
            if is_primary || hovered {
                self.d2d_context
                    .DrawRoundedRectangle(&rr, &self.brush_accent_border, 1.0 * s, None);
            }

            let cx = r.center_x();
            let cy = r.center_y();
            match btn {
                MediaButton::Prev => self.draw_prev_icon(cx, cy, s),
                MediaButton::PlayPause => {
                    if state.media.is_playing {
                        self.draw_pause_icon(cx, cy, s);
                    } else {
                        self.draw_play_icon(cx + 1.0 * s, cy, s);
                    }
                }
                MediaButton::Next => self.draw_next_icon(cx, cy, s),
            }
        }

        let hint_rect = D2D_RECT_F {
            left: left + pad,
            top: bottom - 17.0 * s,
            right: right - pad,
            bottom: bottom - 4.0 * s,
        };
        let hint = if state.is_dragging {
            "Soltando…"
        } else if state.media.has_session {
            if state.media.is_playing {
                "Rueda: volumen · Arrastra para mover"
            } else {
                "Pausado · Rueda: volumen"
            }
        } else {
            "Arrastra para mover · Tray para ajustes"
        };
        draw_text(&self.d2d_context, hint, &self.font_small, &hint_rect, &self.brush_muted);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_audio_tab(
        &self,
        state: &AppState,
        left: f32,
        right: f32,
        bottom: f32,
        win_w: i32,
        win_h: i32,
        pad: f32,
        s: f32,
    ) {
        let shift_x = left - 1.0 - pad;
        let map = |r: UiRect| D2D_RECT_F {
            left: r.left + shift_x,
            top: r.top,
            right: r.right + shift_x,
            bottom: r.bottom,
        };

        let layout = state.audio_layout(win_w, win_h, s);

        // Botón Mute con icono vectorial de bocina
        let mute_rect = map(layout.mute);
        let mute_hovered = state.hovered_audio_hit == Some(AudioHit::Mute);
        let mute_rr = D2D1_ROUNDED_RECT {
            rect: mute_rect,
            radiusX: 9.0 * s,
            radiusY: 9.0 * s,
        };
        let mute_fill = if state.audio.muted {
            &self.brush_primary_btn
        } else if mute_hovered {
            &self.brush_btn_hover
        } else {
            &self.brush_btn
        };
        self.d2d_context.FillRoundedRectangle(&mute_rr, mute_fill);
        if state.audio.muted || mute_hovered {
            self.d2d_context
                .DrawRoundedRectangle(&mute_rr, &self.brush_accent_border, 1.0 * s, None);
        }
        let mcx = (mute_rect.left + mute_rect.right) * 0.5;
        let mcy = (mute_rect.top + mute_rect.bottom) * 0.5;
        self.draw_speaker_icon(mcx, mcy, state.audio.muted, s);

        // Botones - y +
        for (hit, rect, symbol) in [
            (AudioHit::VolDown, layout.vol_down, "−"),
            (AudioHit::VolUp, layout.vol_up, "+"),
        ] {
            let r = map(rect);
            let rr = D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: 8.0 * s,
                radiusY: 8.0 * s,
            };
            let hovered = state.hovered_audio_hit == Some(hit);
            self.d2d_context.FillRoundedRectangle(
                &rr,
                if hovered { &self.brush_btn_hover } else { &self.brush_btn },
            );
            if hovered {
                self.d2d_context
                    .DrawRoundedRectangle(&rr, &self.brush_accent_border, 1.0 * s, None);
            }
            draw_text(&self.d2d_context, symbol, &self.font_title, &r, &self.brush_text);
        }

        // Slider de volumen con relleno morado y thumb blanco
        let track = map(layout.slider_track);
        let track_r = (track.bottom - track.top) * 0.5;
        let track_rr = D2D1_ROUNDED_RECT {
            rect: track,
            radiusX: track_r,
            radiusY: track_r,
        };
        self.d2d_context.FillRoundedRectangle(&track_rr, &self.brush_btn);

        let vol = if state.audio.muted { 0.0 } else { state.audio.volume.clamp(0.0, 1.0) };
        let fill_right = track.left + (track.right - track.left) * vol;
        if fill_right > track.left + 1.0 {
            let fill_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track.left,
                    top: track.top,
                    right: fill_right,
                    bottom: track.bottom,
                },
                radiusX: track_r,
                radiusY: track_r,
            };
            self.d2d_context.FillRoundedRectangle(&fill_rr, &self.brush_accent);
        }

        let thumb_r = if state.is_dragging_volume || state.hovered_audio_hit == Some(AudioHit::Slider) {
            6.0 * s
        } else {
            4.8 * s
        };
        let thumb_cy = (track.top + track.bottom) * 0.5;
        let halo = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: fill_right, y: thumb_cy },
            radiusX: thumb_r + 3.0 * s,
            radiusY: thumb_r + 3.0 * s,
        };
        self.d2d_context.FillEllipse(&halo, &self.brush_accent_glow);
        let thumb = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: fill_right, y: thumb_cy },
            radiusX: thumb_r,
            radiusY: thumb_r,
        };
        self.d2d_context.FillEllipse(&thumb, &self.brush_text);

        // Porcentaje
        let pct_label = if state.audio.muted {
            "Mute".to_string()
        } else {
            format!("{}%", state.audio.volume_percent())
        };
        draw_text(
            &self.d2d_context,
            &pct_label,
            &self.font_small,
            &map(layout.pct_rect),
            &self.brush_text,
        );

        // Título de salidas de audio
        let dev_count = state.audio.devices.len();
        let heading = if dev_count > VISIBLE_AUDIO_DEVICES {
            format!("Salida de audio ({} · rueda para ver más)", dev_count)
        } else {
            "Salida de audio".to_string()
        };
        draw_text(
            &self.d2d_context,
            &heading,
            &self.font_small_left,
            &map(layout.heading_rect),
            &self.brush_muted,
        );

        // Lista de salidas de audio
        if layout.device_rows.is_empty() {
            let empty_rect = D2D_RECT_F {
                left: left + pad,
                top: layout.heading_rect.bottom + 8.0 * s,
                right: right - pad,
                bottom: bottom - 26.0 * s,
            };
            draw_text(
                &self.d2d_context,
                "No se detectaron salidas de audio activas",
                &self.font_small_left,
                &empty_rect,
                &self.brush_muted,
            );
        } else {
            for (idx, rect) in layout.device_rows {
                let Some(dev) = state.audio.devices.get(idx) else {
                    continue;
                };
                let r = map(rect);
                let rr = D2D1_ROUNDED_RECT {
                    rect: r,
                    radiusX: 7.0 * s,
                    radiusY: 7.0 * s,
                };
                let hovered = state.hovered_audio_hit == Some(AudioHit::Device(idx));
                let fill = if dev.is_default {
                    &self.brush_chip_active
                } else if hovered {
                    &self.brush_btn_hover
                } else {
                    &self.brush_chip
                };
                self.d2d_context.FillRoundedRectangle(&rr, fill);
                if dev.is_default || hovered {
                    self.d2d_context
                        .DrawRoundedRectangle(&rr, &self.brush_accent_border, 1.0 * s, None);
                }

                let dot_cx = r.left + 12.0 * s;
                let dot_cy = (r.top + r.bottom) * 0.5;
                let dot_r = if dev.is_default { 3.8 * s } else { 2.8 * s };
                let dot = D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: dot_cx, y: dot_cy },
                    radiusX: dot_r,
                    radiusY: dot_r,
                };
                self.d2d_context.FillEllipse(
                    &dot,
                    if dev.is_default { &self.brush_accent } else { &self.brush_btn_hover },
                );

                let text_rect = D2D_RECT_F {
                    left: dot_cx + 10.0 * s,
                    top: r.top,
                    right: r.right - 10.0 * s,
                    bottom: r.bottom,
                };
                draw_text(
                    &self.d2d_context,
                    &dev.name,
                    &self.font_small_left,
                    &text_rect,
                    if dev.is_default { &self.brush_text } else { &self.brush_muted },
                );
            }
        }

        let hint_rect = D2D_RECT_F {
            left: left + pad,
            top: bottom - 17.0 * s,
            right: right - pad,
            bottom: bottom - 4.0 * s,
        };
        let hint = "Rueda: volumen · Clic: salida";
        draw_text(&self.d2d_context, hint, &self.font_small, &hint_rect, &self.brush_muted);
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_system_tab(
        &self,
        state: &AppState,
        left: f32,
        body_top: f32,
        right: f32,
        bottom: f32,
        pad: f32,
        s: f32,
    ) {
        let gap = 7.0 * s;
        let inner_w = (right - left) - pad * 2.0;
        let card_w = (inner_w - gap) * 0.5;
        let area_h = (bottom - 18.0 * s) - body_top;
        let card_h = ((area_h - gap) * 0.5).max(38.0 * s);

        let sys = &state.system;

        let card = |col: usize, row: usize| D2D_RECT_F {
            left: left + pad + col as f32 * (card_w + gap),
            top: body_top + row as f32 * (card_h + gap),
            right: left + pad + col as f32 * (card_w + gap) + card_w,
            bottom: body_top + row as f32 * (card_h + gap) + card_h,
        };

        // 1. CPU
        let cpu_r = card(0, 0);
        self.draw_metric_card(
            cpu_r,
            "CPU",
            &format!("{:.0}%", sys.cpu_percent),
            Some(sys.cpu_percent / 100.0),
            None,
            s,
        );

        // 2. RAM
        let ram_r = card(1, 0);
        let ram_sub = if sys.ram_total_gb > 0.0 {
            Some(format!("{:.1}/{:.0} GB", sys.ram_used_gb, sys.ram_total_gb))
        } else {
            None
        };
        self.draw_metric_card(
            ram_r,
            "RAM",
            &format!("{:.0}%", sys.ram_percent),
            Some(sys.ram_percent / 100.0),
            ram_sub.as_deref(),
            s,
        );

        // 3. Red
        let net_r = card(0, 1);
        let net_val = format!("↓ {}  ↑ {}", sys.net_down_label(), sys.net_up_label());
        self.draw_metric_card(net_r, "RED", &net_val, None, None, s);

        // 4. Batería / Energía
        let bat_r = card(1, 1);
        let (bat_val, bat_frac, bat_sub) = match sys.battery_percent {
            Some(pct) => (
                format!("{}%", pct),
                Some(pct as f32 / 100.0),
                Some(if sys.ac_plugged { "Cargando" } else { "Batería" }),
            ),
            None => ("AC".to_string(), None, Some("Escritorio")),
        };
        self.draw_metric_card(bat_r, "ENERGÍA", &bat_val, bat_frac, bat_sub, s);

        let hint_rect = D2D_RECT_F {
            left: left + pad,
            top: bottom - 17.0 * s,
            right: right - pad,
            bottom: bottom - 4.0 * s,
        };
        draw_text(
            &self.d2d_context,
            "Actualiza cada 1.2s solo en esta vista",
            &self.font_small,
            &hint_rect,
            &self.brush_muted,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_clock_tab(
        &self,
        state: &AppState,
        left: f32,
        body_top: f32,
        right: f32,
        bottom: f32,
        win_w: i32,
        win_h: i32,
        pad: f32,
        s: f32,
    ) {
        let (main_time, suffix) = state.clock.format_full(state.config.clock_24h);
        let cx = (left + right) * 0.5;
        let time_top = body_top + 6.0 * s;
        let time_h = 46.0 * s;

        // Hora principal centrada con segundos/AM-PM en morado suave
        let main_w = if state.config.clock_24h { 112.0 * s } else { 104.0 * s };
        let sub_w = if state.config.clock_24h { 40.0 * s } else { 62.0 * s };
        let total_w = main_w + sub_w;
        let start_x = cx - total_w * 0.5;

        let main_rect = D2D_RECT_F {
            left: start_x,
            top: time_top,
            right: start_x + main_w,
            bottom: time_top + time_h,
        };
        let sub_rect = D2D_RECT_F {
            left: start_x + main_w + 2.0 * s,
            top: time_top + 10.0 * s,
            right: start_x + total_w + 8.0 * s,
            bottom: time_top + time_h,
        };

        draw_text(&self.d2d_context, &main_time, &self.font_clock, &main_rect, &self.brush_text);
        draw_text(
            &self.d2d_context,
            &suffix,
            &self.font_clock_sub,
            &sub_rect,
            &self.brush_accent_border,
        );

        // Fecha en español
        let date_rect = D2D_RECT_F {
            left: left + pad,
            top: time_top + time_h - 1.0 * s,
            right: right - pad,
            bottom: time_top + time_h + 18.0 * s,
        };
        let date_text = state.clock.format_date_es();
        draw_text(&self.d2d_context, &date_text, &self.font_small, &date_rect, &self.brush_muted);

        // Pill botón para alternar 24h / 12h
        let shift_x = left - 1.0 - pad;
        let tr = state.clock_toggle_rect(win_w, win_h, s);
        let btn_rect = D2D_RECT_F {
            left: tr.left + shift_x,
            top: tr.top,
            right: tr.right + shift_x,
            bottom: tr.bottom,
        };
        let btn_rr = D2D1_ROUNDED_RECT {
            rect: btn_rect,
            radiusX: 9.0 * s,
            radiusY: 9.0 * s,
        };
        self.d2d_context.FillRoundedRectangle(
            &btn_rr,
            if state.hovered_clock_toggle {
                &self.brush_chip_active
            } else {
                &self.brush_chip
            },
        );
        self.d2d_context.DrawRoundedRectangle(
            &btn_rr,
            if state.hovered_clock_toggle {
                &self.brush_accent_border
            } else {
                &self.brush_accent_glow
            },
            1.0 * s,
            None,
        );
        let mode_label = if state.config.clock_24h {
            "Formato 24h"
        } else {
            "Formato 12h"
        };
        draw_text(&self.d2d_context, mode_label, &self.font_small, &btn_rect, &self.brush_text);

        let _ = bottom;
    }

    unsafe fn draw_metric_card(
        &self,
        rect: D2D_RECT_F,
        label: &str,
        value: &str,
        bar_fraction: Option<f32>,
        subtitle: Option<&str>,
        s: f32,
    ) {
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 9.0 * s,
            radiusY: 9.0 * s,
        };
        self.d2d_context.FillRoundedRectangle(&rr, &self.brush_chip);
        self.d2d_context
            .DrawRoundedRectangle(&rr, &self.brush_accent_glow, 1.0 * s, None);

        let px = 9.0 * s;
        let label_rect = D2D_RECT_F {
            left: rect.left + px,
            top: rect.top + 4.0 * s,
            right: rect.right - px,
            bottom: rect.top + 18.0 * s,
        };
        draw_text(
            &self.d2d_context,
            label,
            &self.font_small_left,
            &label_rect,
            &self.brush_accent_border,
        );

        if let Some(sub) = subtitle {
            let mut sub_align_r = D2D_RECT_F {
                left: rect.left + 58.0 * s,
                top: rect.top + 4.0 * s,
                right: rect.right - px,
                bottom: rect.top + 18.0 * s,
            };
            if sub_align_r.right < sub_align_r.left {
                sub_align_r.left = rect.left + px;
            }
            draw_text(
                &self.d2d_context,
                sub,
                &self.font_small_left,
                &sub_align_r,
                &self.brush_muted,
            );
        }

        let val_top = rect.top + 16.0 * s;
        let val_bottom = if bar_fraction.is_some() {
            rect.bottom - 12.0 * s
        } else {
            rect.bottom - 4.0 * s
        };
        let val_rect = D2D_RECT_F {
            left: rect.left + px,
            top: val_top,
            right: rect.right - px,
            bottom: val_bottom,
        };
        let val_font = if bar_fraction.is_some() {
            &self.font_title
        } else {
            &self.font_small_left
        };
        draw_text(&self.d2d_context, value, val_font, &val_rect, &self.brush_text);

        if let Some(frac) = bar_fraction {
            let bar_h = 4.0 * s;
            let bar_y = rect.bottom - 8.5 * s;
            let bar_l = rect.left + px;
            let bar_r = rect.right - px;
            let bg_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_l,
                    top: bar_y,
                    right: bar_r,
                    bottom: bar_y + bar_h,
                },
                radiusX: bar_h * 0.5,
                radiusY: bar_h * 0.5,
            };
            self.d2d_context.FillRoundedRectangle(&bg_rr, &self.brush_btn);

            let f = frac.clamp(0.0, 1.0);
            let fill_r = bar_l + (bar_r - bar_l) * f;
            if fill_r > bar_l + 1.0 {
                let fg_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bar_l,
                        top: bar_y,
                        right: fill_r,
                        bottom: bar_y + bar_h,
                    },
                    radiusX: bar_h * 0.5,
                    radiusY: bar_h * 0.5,
                };
                self.d2d_context.FillRoundedRectangle(&fg_rr, &self.brush_accent);
            }
        }
    }

    unsafe fn draw_speaker_icon(&self, cx: f32, cy: f32, muted: bool, s: f32) {
        let s = s * 0.82;
        // Cuerpo pequeño de bocina
        let box_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 7.5 * s,
                top: cy - 3.0 * s,
                right: cx - 3.2 * s,
                bottom: cy + 3.0 * s,
            },
            radiusX: 1.0 * s,
            radiusY: 1.0 * s,
        };
        self.d2d_context.FillRoundedRectangle(&box_rr, &self.brush_text);
        let p0 = D2D_POINT_2F { x: cx - 4.0 * s, y: cy - 3.0 * s };
        let p1 = D2D_POINT_2F { x: cx + 0.8 * s, y: cy - 6.5 * s };
        let p2 = D2D_POINT_2F { x: cx + 0.8 * s, y: cy + 6.5 * s };
        self.fill_triangle(p0, p1, p2);
        let q0 = D2D_POINT_2F { x: cx - 4.0 * s, y: cy - 3.0 * s };
        let q1 = D2D_POINT_2F { x: cx + 0.8 * s, y: cy + 6.5 * s };
        let q2 = D2D_POINT_2F { x: cx - 4.0 * s, y: cy + 3.0 * s };
        self.fill_triangle(q0, q1, q2);

        if muted {
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx + 3.5 * s, y: cy - 3.5 * s },
                D2D_POINT_2F { x: cx + 8.5 * s, y: cy + 3.5 * s },
                &self.brush_text,
                1.5 * s,
                None,
            );
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx + 8.5 * s, y: cy - 3.5 * s },
                D2D_POINT_2F { x: cx + 3.5 * s, y: cy + 3.5 * s },
                &self.brush_text,
                1.5 * s,
                None,
            );
        } else {
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx + 3.8 * s, y: cy - 2.6 * s },
                D2D_POINT_2F { x: cx + 3.8 * s, y: cy + 2.6 * s },
                &self.brush_text,
                1.4 * s,
                None,
            );
            self.d2d_context.DrawLine(
                D2D_POINT_2F { x: cx + 7.2 * s, y: cy - 5.0 * s },
                D2D_POINT_2F { x: cx + 7.2 * s, y: cy + 5.0 * s },
                &self.brush_text,
                1.4 * s,
                None,
            );
        }
    }

    unsafe fn draw_play_icon(&self, cx: f32, cy: f32, s: f32) {
        let p0 = D2D_POINT_2F { x: cx - 4.0 * s, y: cy - 5.5 * s };
        let p1 = D2D_POINT_2F { x: cx + 5.5 * s, y: cy };
        let p2 = D2D_POINT_2F { x: cx - 4.0 * s, y: cy + 5.5 * s };
        self.fill_triangle(p0, p1, p2);
    }

    unsafe fn draw_pause_icon(&self, cx: f32, cy: f32, s: f32) {
        let w = 3.2 * s;
        let h = 10.5 * s;
        let gap = 3.2 * s;
        let left_bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - gap * 0.5 - w,
                top: cy - h * 0.5,
                right: cx - gap * 0.5,
                bottom: cy + h * 0.5,
            },
            radiusX: 1.2 * s,
            radiusY: 1.2 * s,
        };
        let right_bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + gap * 0.5,
                top: cy - h * 0.5,
                right: cx + gap * 0.5 + w,
                bottom: cy + h * 0.5,
            },
            radiusX: 1.2 * s,
            radiusY: 1.2 * s,
        };
        self.d2d_context.FillRoundedRectangle(&left_bar, &self.brush_text);
        self.d2d_context.FillRoundedRectangle(&right_bar, &self.brush_text);
    }

    unsafe fn draw_prev_icon(&self, cx: f32, cy: f32, s: f32) {
        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 5.8 * s,
                top: cy - 5.0 * s,
                right: cx - 4.0 * s,
                bottom: cy + 5.0 * s,
            },
            radiusX: 0.8 * s,
            radiusY: 0.8 * s,
        };
        self.d2d_context.FillRoundedRectangle(&bar, &self.brush_text);
        let p0 = D2D_POINT_2F { x: cx + 5.2 * s, y: cy - 5.0 * s };
        let p1 = D2D_POINT_2F { x: cx - 3.0 * s, y: cy };
        let p2 = D2D_POINT_2F { x: cx + 5.2 * s, y: cy + 5.0 * s };
        self.fill_triangle(p0, p1, p2);
    }

    unsafe fn draw_next_icon(&self, cx: f32, cy: f32, s: f32) {
        let p0 = D2D_POINT_2F { x: cx - 5.2 * s, y: cy - 5.0 * s };
        let p1 = D2D_POINT_2F { x: cx + 3.0 * s, y: cy };
        let p2 = D2D_POINT_2F { x: cx - 5.2 * s, y: cy + 5.0 * s };
        self.fill_triangle(p0, p1, p2);
        let bar = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx + 4.0 * s,
                top: cy - 5.0 * s,
                right: cx + 5.8 * s,
                bottom: cy + 5.0 * s,
            },
            radiusX: 0.8 * s,
            radiusY: 0.8 * s,
        };
        self.d2d_context.FillRoundedRectangle(&bar, &self.brush_text);
    }

    unsafe fn fill_triangle(&self, p0: D2D_POINT_2F, p1: D2D_POINT_2F, p2: D2D_POINT_2F) {
        let Ok(geo) = self.d2d_factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(p1);
        sink.AddLine(p2);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();
        self.d2d_context.FillGeometry(&geo, &self.brush_text, None);
    }

    #[allow(dead_code)]
    pub fn factory(&self) -> &IDXGIFactory2 {
        &self.dxgi_factory
    }
}

unsafe fn create_target_bitmap(
    swap_chain: &IDXGISwapChain1,
    d2d_context: &ID2D1DeviceContext,
) -> Result<ID2D1Bitmap1> {
    let surface: IDXGISurface = swap_chain.GetBuffer(0)?;
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        ..Default::default()
    };
    d2d_context.CreateBitmapFromDxgiSurface(&surface, Some(&props))
}

unsafe fn set_ellipsis(dwrite: &IDWriteFactory, fmt: &IDWriteTextFormat) {
    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        delimiter: 0,
        delimiterCount: 0,
    };
    if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(fmt) {
        let _ = fmt.SetTrimming(&trimming, &sign);
    }
}

unsafe fn create_fonts(
    dwrite: &IDWriteFactory,
    scale: f32,
) -> Result<(
    IDWriteTextFormat,
    IDWriteTextFormat,
    IDWriteTextFormat,
    IDWriteTextFormat,
    IDWriteTextFormat,
    IDWriteTextFormat,
)> {
    let title = dwrite.CreateTextFormat(
        w!("Segoe UI Variable Text"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        13.5 * scale,
        w!("es-MX"),
    )?;
    title.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
    title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    set_ellipsis(dwrite, &title);

    let clock = dwrite.CreateTextFormat(
        w!("Segoe UI Variable Display"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        36.0 * scale,
        w!("es-MX"),
    )?;
    clock.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    clock.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

    let clock_sub = dwrite.CreateTextFormat(
        w!("Segoe UI Variable Text"),
        None,
        DWRITE_FONT_WEIGHT_MEDIUM,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        15.0 * scale,
        w!("es-MX"),
    )?;
    clock_sub.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
    clock_sub.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

    let small = dwrite.CreateTextFormat(
        w!("Segoe UI Variable Text"),
        None,
        DWRITE_FONT_WEIGHT_MEDIUM,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        10.5 * scale,
        w!("es-MX"),
    )?;
    small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    set_ellipsis(dwrite, &small);

    let small_left = dwrite.CreateTextFormat(
        w!("Segoe UI Variable Text"),
        None,
        DWRITE_FONT_WEIGHT_MEDIUM,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        10.5 * scale,
        w!("es-MX"),
    )?;
    small_left.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
    small_left.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    set_ellipsis(dwrite, &small_left);

    let glyph = dwrite.CreateTextFormat(
        w!("Segoe UI Symbol"),
        None,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        24.0 * scale,
        w!("es-MX"),
    )?;
    glyph.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    glyph.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

    Ok((title, clock, clock_sub, small, small_left, glyph))
}

unsafe fn draw_text(
    ctx: &ID2D1DeviceContext,
    text: &str,
    format: &IDWriteTextFormat,
    rect: &D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    ctx.DrawText(
        &utf16,
        format,
        rect,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

const fn rgba(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
