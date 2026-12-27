// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pure-Rust CPU renderer for signed `.oim.png` interactive images.
//!
//! Renders multilingual text (with embedded WOFF/TTF fonts), shapes, gradients,
//! SVG paths, embedded/base images, and light/dark palettes directly into a straight
//! `RGBA8` pixel buffer — with zero browser or WebView dependency.

mod animate;
mod artistic;
mod color;
mod effects;
mod generative;
mod geometry;
mod paint;
mod text;
mod woff;

use crate::animate::{evaluate_layer_animation, has_animations, hit_test_layers};
use crate::artistic::{ArtisticCache, build_svg_fontdb, render_artistic_text_layer};
use crate::color::ColorContext;
use crate::effects::{apply_image_filters, gaussian_blur};
use crate::geometry::{
    apply_mask_layer, build_shape_path, paint_shape, paint_shape_masked, render_svg_paths,
};
use crate::paint::{
    build_paint, decode_data_uri_pixmap_cached, decode_png_pixmap, draw_fitted_pixmap,
    pixmap_to_straight_rgba, pixmap_to_straight_rgba_into, resolve_resource,
};
use crate::text::{TextLayerCache, build_font_system, render_text_layer};
use cosmic_text::{FontSystem, SwashCache};
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;
use tiny_skia::{FillRule, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

pub use oim::{DEFAULT_LANGUAGE, OimError, ReeditPermission, SecurityStatus};

/// Errors produced when opening or rendering an `.oim.png` document.
#[derive(Debug)]
pub enum RenderError {
    /// Failed to extract OIM metadata from the PNG.
    Extract(OimError),
    /// Cryptographic signature or image seal check failed (tampered/corrupt file).
    Refused(SecurityStatus),
    /// Invalid or zero canvas dimensions.
    InvalidCanvas,
    /// Failed to encode rendered image as PNG.
    PngEncode(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Extract(e) => write!(f, "failed to extract OIM metadata: {e:?}"),
            Self::Refused(s) => write!(f, "OIM security verification refused file: {s:?}"),
            Self::InvalidCanvas => write!(f, "invalid OIM canvas dimensions"),
            Self::PngEncode(e) => write!(f, "failed to encode PNG: {e}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Options controlling how an [`OimDocument`] is rendered.
#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    /// Target language code (e.g. `"es"`, `"en"`, `"fr"`). Defaults to the document's first language or `"en"`.
    pub language: Option<String>,
    /// Named palette or mode (e.g. `"dark"`, `"light"`).
    pub palette: Option<String>,
    /// Output width in pixels. Defaults to the document's native canvas width.
    pub width: Option<u32>,
    /// Output height in pixels. Defaults to the document's native canvas height.
    pub height: Option<u32>,
    /// When `true` and `(width, height)` has a different aspect ratio than the canvas,
    /// letterboxes the canvas centered (`contain`) instead of stretching.
    pub letterbox: bool,
    /// Optional animation timestamp in milliseconds. When `Some(t)`, evaluates OIM 2.0
    /// keyframe tracks (`loop`, `load`, `enter`) at `t`; when `None`, renders the resting pose.
    pub time_ms: Option<f64>,
}

/// Rendered straight-alpha `RGBA8` image (`width * height * 4` bytes).
#[derive(Debug, Clone)]
pub struct RenderedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RenderedImage {
    /// Encode the rendered RGBA8 buffer into PNG bytes.
    pub fn encode_png(&self) -> Result<Vec<u8>, RenderError> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| RenderError::PngEncode(e.to_string()))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| RenderError::PngEncode(e.to_string()))?;
        }
        Ok(out)
    }
}

type CanvasBgCache = Mutex<HashMap<(u32, u32, bool, String), Arc<Pixmap>>>;
type ScaledImageCache = Mutex<HashMap<(u64, u32, u32), Arc<Pixmap>>>;

/// A parsed, verified `.oim.png` document ready for fast multilingual rendering.
pub struct OimDocument {
    metadata: Value,
    security: SecurityStatus,
    base_pixmap: Option<Pixmap>,
    canvas_width: u32,
    canvas_height: u32,
    languages: Vec<String>,
    font_system: OnceLock<Mutex<FontSystem>>,
    swash_cache: Mutex<SwashCache>,
    svg_fontdb: OnceLock<Arc<resvg::usvg::fontdb::Database>>,
    artistic_cache: ArtisticCache,
    text_cache: TextLayerCache,
    canvas_bg_cache: CanvasBgCache,
    scaled_image_cache: ScaledImageCache,
}

impl OimDocument {
    /// Open and cryptographically verify an `.oim.png` file from raw bytes.
    ///
    /// Refuses files whose signature or image seal is invalid. A file that is unsigned, or signed
    /// with a key that is no longer trusted, opens as the plain picture it carries: none of its
    /// layers are painted (section 6.4 of the specification).
    pub fn from_bytes(png_bytes: &[u8]) -> Result<Self, RenderError> {
        Self::from_bytes_with_policy(png_bytes, true)
    }

    /// Open an `.oim.png` file, optionally allowing unverified/tampered files when `enforce_security` is `false`.
    pub fn from_bytes_with_policy(
        png_bytes: &[u8],
        enforce_security: bool,
    ) -> Result<Self, RenderError> {
        let extraction = oim::extract(png_bytes).map_err(RenderError::Extract)?;
        let security = oim::verify(&extraction, SystemTime::now());
        // An unknown key is refused too; `oim::is_refused` leaves it out.
        if enforce_security && (oim::is_refused(security) || security == SecurityStatus::UnknownKey)
        {
            return Err(RenderError::Refused(security));
        }

        let picture_only = matches!(security, SecurityStatus::Unsigned | SecurityStatus::ExpiredKey);
        let meta = if enforce_security && picture_only {
            serde_json::json!({ "layers": [{ "type": "image", "image": { "src": "oim:base" } }] })
        } else {
            extraction.metadata
        };
        // Lazy base PNG decode: skip decoding the full baked PNG when the document defines
        // explicit canvas dimensions and never references `oim:base`.
        let needs_base = extract_canvas_size(&meta, None).is_none() || metadata_uses_base(&meta);
        let base_pixmap = if needs_base {
            decode_png_pixmap(png_bytes)
        } else {
            None
        };

        let (cw, ch) = extract_canvas_size(&meta, base_pixmap.as_ref())
            .ok_or(RenderError::InvalidCanvas)?;
        let languages = extract_languages(&meta);

        Ok(Self {
            metadata: meta,
            security,
            base_pixmap,
            canvas_width: cw,
            canvas_height: ch,
            languages,
            font_system: OnceLock::new(),
            swash_cache: Mutex::new(SwashCache::new()),
            svg_fontdb: OnceLock::new(),
            artistic_cache: ArtisticCache::default(),
            text_cache: TextLayerCache::default(),
            canvas_bg_cache: CanvasBgCache::default(),
            scaled_image_cache: ScaledImageCache::default(),
        })
    }

    /// Native canvas width in pixels.
    pub fn width(&self) -> u32 {
        self.canvas_width
    }

    /// Native canvas height in pixels.
    pub fn height(&self) -> u32 {
        self.canvas_height
    }

    /// Languages declared or detected in this document.
    pub fn languages(&self) -> &[String] {
        &self.languages
    }

    /// Cryptographic verification status returned by `oim::verify`.
    pub fn security_status(&self) -> SecurityStatus {
        self.security
    }

    /// Re-edit permission declared in the file metadata.
    pub fn reedit_permission(&self) -> ReeditPermission {
        oim::reedit_permission(&self.metadata)
    }

    /// Returns `true` if any layer in the document carries animation tracks.
    pub fn has_animations(&self) -> bool {
        self.metadata
            .get("layers")
            .and_then(Value::as_array)
            .is_some_and(|ls| has_animations(ls))
    }

    /// Hit-test a point `(x, y)` in native canvas pixel coordinates.
    ///
    /// When `interactive_only` is `true`, only considers layers that declare `interactions`.
    pub fn hit_test(&self, x: f32, y: f32, interactive_only: bool) -> Option<String> {
        let layers = self.metadata.get("layers").and_then(Value::as_array)?;
        hit_test_layers(
            layers,
            x,
            y,
            self.canvas_width as f32,
            self.canvas_height as f32,
            interactive_only,
        )
    }

    /// Render the document into a straight `RGBA8` buffer.
    pub fn render(&self, options: &RenderOptions) -> Result<RenderedImage, RenderError> {
        let pixmap = self.render_pixmap(options)?;
        Ok(RenderedImage {
            width: pixmap.width(),
            height: pixmap.height(),
            rgba: pixmap_to_straight_rgba(&pixmap),
        })
    }

    /// Render the document directly into a caller-provided straight `RGBA8` slice
    /// (`width * height * 4` bytes), avoiding per-frame output buffer allocation.
    pub fn render_into(
        &self,
        options: &RenderOptions,
        out_rgba: &mut [u8],
    ) -> Result<(u32, u32), RenderError> {
        let pixmap = self.render_pixmap(options)?;
        let needed = pixmap.data().len();
        if out_rgba.len() < needed {
            return Err(RenderError::InvalidCanvas);
        }
        pixmap_to_straight_rgba_into(&pixmap, &mut out_rgba[..needed]);
        Ok((pixmap.width(), pixmap.height()))
    }

    fn render_pixmap(&self, options: &RenderOptions) -> Result<Pixmap, RenderError> {
        let out_w = options.width.unwrap_or(self.canvas_width);
        let out_h = options.height.unwrap_or(self.canvas_height);
        if out_w == 0 || out_h == 0 || out_w > 8192 || out_h > 8192 {
            return Err(RenderError::InvalidCanvas);
        }

        let mut pixmap = Pixmap::new(out_w, out_h).ok_or(RenderError::InvalidCanvas)?;
        let root_tf = if options.letterbox {
            let s = (out_w as f32 / self.canvas_width as f32)
                .min(out_h as f32 / self.canvas_height as f32);
            let dx = (out_w as f32 - self.canvas_width as f32 * s) * 0.5;
            let dy = (out_h as f32 - self.canvas_height as f32 * s) * 0.5;
            Transform::from_translate(dx, dy).pre_scale(s, s)
        } else {
            let sx = out_w as f32 / self.canvas_width as f32;
            let sy = out_h as f32 / self.canvas_height as f32;
            Transform::from_scale(sx, sy)
        };

        let colors = ColorContext::from_document(&self.metadata, options.palette.as_deref());
        let active_lang = resolve_active_language(&self.languages, options.language.as_deref());

        let layers = self
            .metadata
            .get("layers")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let has_base = has_base_layer(layers);

        let resources = self.metadata.get("resources");

        // Paint canvas background fills (CSS stack order: last fill at bottom, fills[0] on top)
        // unless an `oim:base` layer carries the baked canvas.
        // Cached at (out_w, out_h, letterbox, palette) so animation frames memcpy in <1 ms.
        let palette_key = options.palette.as_deref().unwrap_or("").to_string();
        if !has_base
            && let Some(canvas) = self.metadata.get("canvas")
            && let Some(fills) = canvas.get("fills").and_then(Value::as_array)
            && !fills.is_empty()
        {
            let bg_key = (out_w, out_h, options.letterbox, palette_key.clone());
            let cached_bg = self
                .canvas_bg_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&bg_key)
                .cloned();
            if let Some(bg) = cached_bg {
                pixmap.data_mut().copy_from_slice(bg.data());
            } else if let Some(mut bg_pm) = Pixmap::new(out_w, out_h)
                && let Some(rect) = Rect::from_xywh(
                    0.0,
                    0.0,
                    self.canvas_width as f32,
                    self.canvas_height as f32,
                )
            {
                let path = PathBuilder::from_rect(rect);
                let cw = self.canvas_width as f32;
                let ch = self.canvas_height as f32;
                for raw_fill in fills.iter().rev() {
                    let fill = resolve_resource(raw_fill, resources);
                    if fill.get("kind").and_then(Value::as_str) == Some("image") {
                        if let Some(uri) = fill.get("src").and_then(Value::as_str) {
                            let fit = fill.get("fit").and_then(Value::as_str).unwrap_or("cover");
                            let op = fill.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                            if uri == "oim:base" {
                                if let Some(base) = self.base_pixmap.as_ref() {
                                    draw_fitted_pixmap(&mut bg_pm, base, cw, ch, fit, root_tf, op);
                                }
                            } else if uri.starts_with("data:image/")
                                && let Some(pm) = decode_data_uri_pixmap_cached(uri)
                            {
                                draw_fitted_pixmap(&mut bg_pm, &pm, cw, ch, fit, root_tf, op);
                            }
                        }
                    } else if let Some(paint) = build_paint(fill, &colors, cw, ch, 1.0) {
                        bg_pm.fill_path(&path, &paint, FillRule::Winding, root_tf, None);
                    }
                }
                pixmap.data_mut().copy_from_slice(bg_pm.data());
                let mut guard = self
                    .canvas_bg_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if guard.len() >= 8 {
                    guard.clear();
                }
                guard.insert(bg_key, Arc::new(bg_pm));
            }
        }

        let mut font_system = self
            .font_system
            .get_or_init(|| Mutex::new(build_font_system(&self.metadata)))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut swash_cache = self
            .swash_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        for layer in layers {
            self.render_layer(
                &mut pixmap,
                &mut font_system,
                &mut swash_cache,
                layer,
                &active_lang,
                &palette_key,
                &colors,
                root_tf,
                1.0,
                options.time_ms,
            );
        }

        Ok(pixmap)
    }

    /// Render the document directly to PNG bytes.
    pub fn render_png(&self, options: &RenderOptions) -> Result<Vec<u8>, RenderError> {
        self.render(options)?.encode_png()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_layer(
        &self,
        pixmap: &mut Pixmap,
        font_system: &mut cosmic_text::FontSystem,
        swash_cache: &mut SwashCache,
        layer: &Value,
        lang: &str,
        palette_key: &str,
        colors: &ColorContext,
        parent_tf: Transform,
        parent_opacity: f32,
        time_ms: Option<f64>,
    ) {
        if layer.get("visible").and_then(Value::as_bool) == Some(false) {
            return;
        }
        // Language filter: if `languages` is present on a layer, render only when active lang matches.
        if let Some(layer_langs) = layer.get("languages").and_then(Value::as_array)
            && !layer_langs.is_empty()
            && !layer_langs
                .iter()
                .filter_map(Value::as_str)
                .any(|l| same_language(l, lang))
        {
            return;
        }

        let anim = time_ms
            .map(|t| evaluate_layer_animation(layer, t))
            .unwrap_or_default();

        let base_opacity = layer
            .get("opacity")
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .unwrap_or(1.0);
        let opacity = parent_opacity * anim.opacity.unwrap_or(base_opacity);
        if opacity <= 0.0 {
            return;
        }

        let box_val = layer.get("box");
        let x = box_val.and_then(|b| b.get("x")).and_then(Value::as_f64).unwrap_or(0.0) as f32 + anim.dx;
        let y = box_val.and_then(|b| b.get("y")).and_then(Value::as_f64).unwrap_or(0.0) as f32 + anim.dy;
        let w = box_val
            .and_then(|b| b.get("width"))
            .and_then(Value::as_f64)
            .unwrap_or(self.canvas_width as f64) as f32;
        let h = box_val
            .and_then(|b| b.get("height"))
            .and_then(Value::as_f64)
            .unwrap_or(self.canvas_height as f64) as f32;
        let rotation = box_val
            .and_then(|b| b.get("rotation"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32
            + anim.rotation_deg;

        let mut tf = parent_tf.pre_translate(x, y);
        if (anim.scale_x - 1.0).abs() > 1e-4 || (anim.scale_y - 1.0).abs() > 1e-4 {
            tf = tf
                .pre_translate(w * 0.5, h * 0.5)
                .pre_scale(anim.scale_x, anim.scale_y)
                .pre_translate(-w * 0.5, -h * 0.5);
        }
        if rotation.abs() > f32::EPSILON {
            tf = tf.pre_rotate_at(rotation, w * 0.5, h * 0.5);
        }

        let layer_type = layer.get("type").and_then(Value::as_str).unwrap_or("");

        // If layer has a `blur` effect, render into an offscreen pixmap, blur it, and composite back
        let layer_blur_radius = layer
            .get("effects")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find(|fx| fx.get("kind").and_then(Value::as_str) == Some("blur"))
                    .and_then(|fx| fx.get("radius").and_then(Value::as_f64))
                    .map(|v| v as f32)
            })
            .unwrap_or(0.0);

        if layer_blur_radius > 0.1
            && let Some(mut offscreen) = Pixmap::new(pixmap.width(), pixmap.height())
        {
            self.render_layer_body(
                &mut offscreen,
                font_system,
                swash_cache,
                layer,
                layer_type,
                lang,
                palette_key,
                colors,
                parent_tf,
                tf,
                x,
                y,
                w,
                h,
                rotation,
                opacity,
                time_ms,
            );
            let scale = (tf.sx.hypot(tf.ky)).max(0.01);
            gaussian_blur(&mut offscreen, layer_blur_radius * scale);
            pixmap.draw_pixmap(
                0,
                0,
                offscreen.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            return;
        }

        self.render_layer_body(
            pixmap,
            font_system,
            swash_cache,
            layer,
            layer_type,
            lang,
            palette_key,
            colors,
            parent_tf,
            tf,
            x,
            y,
            w,
            h,
            rotation,
            opacity,
            time_ms,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_layer_body(
        &self,
        pixmap: &mut Pixmap,
        font_system: &mut cosmic_text::FontSystem,
        swash_cache: &mut SwashCache,
        layer: &Value,
        layer_type: &str,
        lang: &str,
        palette_key: &str,
        colors: &ColorContext,
        parent_tf: Transform,
        tf: Transform,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rotation: f32,
        opacity: f32,
        time_ms: Option<f64>,
    ) {

        // Mask layers (`mask: {}` or `mask: { mode: "cutout" }`) paint a window frame or punch a cutout
        if layer.get("mask").is_some() {
            apply_mask_layer(
                pixmap,
                layer,
                colors,
                self.metadata.get("resources"),
                self.canvas_width as f32,
                self.canvas_height as f32,
                w,
                h,
                parent_tf,
                tf,
                opacity,
            );
            return;
        }

        match layer_type {
            "group" => {
                // OIM 2.0 group children are already in canvas coordinates (do not double-translate by group x,y)
                let group_tf = if rotation.abs() > f32::EPSILON {
                    parent_tf.pre_rotate_at(rotation, x + w * 0.5, y + h * 0.5)
                } else {
                    parent_tf
                };
                if let Some(children) = layer.get("children").and_then(Value::as_array) {
                    for child in children {
                        self.render_layer(
                            pixmap,
                            font_system,
                            swash_cache,
                            child,
                            lang,
                            palette_key,
                            colors,
                            group_tf,
                            opacity,
                            time_ms,
                        );
                    }
                }
            }
            "image" => {
                if let Some(img) = layer.get("image") {
                    let resources = self.metadata.get("resources");
                    let src_val = img.get("src").map(|v| resolve_resource(v, resources));
                    let src_str = src_val.and_then(|v| {
                        v.get("src")
                            .and_then(Value::as_str)
                            .or_else(|| resolve_image_src(Some(v), lang))
                    });
                    let fit = img.get("fit").and_then(Value::as_str).unwrap_or("cover");
                    if src_str == Some("oim:base") {
                        if let Some(base) = self.base_pixmap.as_ref() {
                            draw_fitted_pixmap(pixmap, base, w, h, fit, tf, opacity);
                        }
                    } else if let Some(uri) = src_str
                        && uri.starts_with("data:image/")
                        && let Some(cached) = decode_data_uri_pixmap_cached(uri)
                    {
                        let filters = img.get("filters");
                        if tf.kx.abs() < 1e-4 && tf.ky.abs() < 1e-4 && tf.sx > 0.0 && tf.sy > 0.0 {
                            let dst_w = (w * tf.sx).round().clamp(1.0, 4096.0) as u32;
                            let dst_h = (h * tf.sy).round().clamp(1.0, 4096.0) as u32;
                            let mut hasher = DefaultHasher::new();
                            layer.get("id").and_then(Value::as_str).unwrap_or("").hash(&mut hasher);
                            fit.hash(&mut hasher);
                            let skey = (hasher.finish(), dst_w, dst_h);
                            let prescaled = if let Some(hit) = self
                                .scaled_image_cache
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get(&skey)
                                .cloned()
                            {
                                hit
                            } else if let Some(mut spm) = Pixmap::new(dst_w, dst_h) {
                                draw_fitted_pixmap(
                                    &mut spm,
                                    &cached,
                                    w,
                                    h,
                                    fit,
                                    Transform::from_scale(dst_w as f32 / w, dst_h as f32 / h),
                                    1.0,
                                );
                                if let Some(filters) = filters {
                                    apply_image_filters(&mut spm, filters, tf.sx, false);
                                }
                                let arc = Arc::new(spm);
                                let mut guard = self
                                    .scaled_image_cache
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                if guard.len() >= 16 {
                                    guard.clear();
                                }
                                guard.insert(skey, Arc::clone(&arc));
                                arc
                            } else {
                                return;
                            };
                            let paint = PixmapPaint {
                                opacity: opacity.clamp(0.0, 1.0),
                                ..PixmapPaint::default()
                            };
                            pixmap.draw_pixmap(
                                tf.tx.round() as i32,
                                tf.ty.round() as i32,
                                prescaled.as_ref().as_ref(),
                                &paint,
                                Transform::identity(),
                                None,
                            );
                        } else if let Some(filters) = filters {
                            // Rotated: filtered at the picture's own size, so the blur is measured in it.
                            let mut pm = (*cached).clone();
                            let shown = (w / pm.width() as f32).max(h / pm.height() as f32).max(1e-3);
                            apply_image_filters(&mut pm, filters, 1.0 / shown, false);
                            draw_fitted_pixmap(pixmap, &pm, w, h, fit, tf, opacity);
                        } else {
                            draw_fitted_pixmap(pixmap, &cached, w, h, fit, tf, opacity);
                        }
                    }
                }
            }
            "shape" => {
                if let Some(geom) = layer.get("geometry") {
                    let resources = self.metadata.get("resources");
                    match geom.get("kind").and_then(Value::as_str) {
                        Some("paths") => {
                            let paths = geom.get("paths").and_then(Value::as_array);
                            let is_single_frame = paths.is_some_and(|ps| {
                                ps.len() == 1
                                    && ps[0].get("fill").is_none()
                                    && ps[0].get("stroke").is_none()
                            });
                            if is_single_frame
                                && layer.get("fills").and_then(Value::as_array).is_some_and(|f| !f.is_empty())
                            {
                                paint_shape_masked(
                                    pixmap, geom, layer, colors, resources, w, h, tf, opacity,
                                );
                            } else {
                                let fills =
                                    layer.get("fills").and_then(Value::as_array).map(Vec::as_slice);
                                render_svg_paths(pixmap, geom, fills, colors, w, h, tf, opacity);
                            }
                        }
                        Some("preset") => {
                            if let Some(path) = build_shape_path(geom, layer.get("corners"), w, h) {
                                paint_shape(
                                    pixmap, &path, layer, colors, resources, w, h, tf, opacity,
                                );
                            } else {
                                paint_shape_masked(
                                    pixmap, geom, layer, colors, resources, w, h, tf, opacity,
                                );
                            }
                        }
                        _ => {
                            if let Some(path) = build_shape_path(geom, layer.get("corners"), w, h) {
                                paint_shape(
                                    pixmap, &path, layer, colors, resources, w, h, tf, opacity,
                                );
                            }
                        }
                    }
                }
            }
            "text" => {
                if layer.get("text").and_then(|t| t.get("artistic")).is_some() {
                    let db = self
                        .svg_fontdb
                        .get_or_init(|| build_svg_fontdb(&self.metadata));
                    render_artistic_text_layer(
                        pixmap,
                        db,
                        &self.artistic_cache,
                        layer,
                        lang,
                        colors,
                        w,
                        h,
                        tf,
                        opacity,
                    );
                } else {
                    render_text_layer(
                        pixmap,
                        font_system,
                        swash_cache,
                        &self.text_cache,
                        layer,
                        lang,
                        palette_key,
                        colors,
                        w,
                        h,
                        tf,
                        opacity,
                    );
                }
            }
            _ => {}
        }
    }
}

fn extract_canvas_size(meta: &Value, base: Option<&Pixmap>) -> Option<(u32, u32)> {
    if let Some(canvas) = meta.get("canvas") {
        let w = canvas
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let h = canvas
            .get("height")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        if w > 0 && h > 0 && w <= 8192 && h <= 8192 {
            return Some((w, h));
        }
    }
    base.map(|pm| (pm.width(), pm.height()))
        .filter(|&(w, h)| w > 0 && h > 0 && w <= 8192 && h <= 8192)
}

fn extract_languages(meta: &Value) -> Vec<String> {
    if let Some(arr) = meta.get("languages").and_then(Value::as_array) {
        let langs: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(ToString::to_string)
            .collect();
        if !langs.is_empty() {
            return langs;
        }
    }
    vec![DEFAULT_LANGUAGE.to_string()]
}

fn metadata_uses_base(meta: &Value) -> bool {
    match meta {
        Value::String(s) => s == "oim:base",
        Value::Array(arr) => arr.iter().any(metadata_uses_base),
        Value::Object(map) => map.values().any(metadata_uses_base),
        _ => false,
    }
}

fn has_base_layer(layers: &[Value]) -> bool {
    layers.iter().any(|l| {
        if l.get("type").and_then(Value::as_str) == Some("image")
            && l.get("image")
                .and_then(|i| i.get("src"))
                .and_then(Value::as_str)
                == Some("oim:base")
        {
            return true;
        }
        l.get("children")
            .and_then(Value::as_array)
            .is_some_and(|c| has_base_layer(c))
    })
}

fn resolve_image_src<'a>(src: Option<&'a Value>, lang: &str) -> Option<&'a str> {
    match src? {
        Value::String(s) => Some(s.as_str()),
        Value::Object(obj) => {
            if let Some(modes) = obj.get("modes").and_then(Value::as_object)
                && let Some(v) = modes.get(lang).and_then(Value::as_str)
            {
                return Some(v);
            }
            obj.get("value").and_then(Value::as_str)
        }
        _ => None,
    }
}

fn same_language(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let pa = a.split('-').next().unwrap_or(a);
    let pb = b.split('-').next().unwrap_or(b);
    pa.eq_ignore_ascii_case(pb)
}

fn resolve_active_language(available: &[String], requested: Option<&str>) -> String {
    if let Some(req) = requested {
        if let Some(exact) = available.iter().find(|l| l.eq_ignore_ascii_case(req)) {
            return exact.clone();
        }
        if let Some(primary) = available.iter().find(|l| same_language(l, req)) {
            return primary.clone();
        }
        return req.to_string();
    }
    available
        .first()
        .cloned()
        .unwrap_or_else(|| DEFAULT_LANGUAGE.to_string())
}
