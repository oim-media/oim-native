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
mod color_font;
mod effects;
mod fill;
mod generative;
mod geometry;
mod lottie;
mod paint;
mod text;
mod texture;
mod woff;

use crate::animate::{evaluate_layer_animation, has_animations, hit_test_layers};
use crate::artistic::{ArtisticCache, build_svg_fontdb, render_artistic_text_layer};
use crate::color::ColorContext;
use crate::effects::{
    apply_image_filters, apply_layer_filters, has_layer_filters, pixel_offset,
};
use crate::fill::{moves, paint_fill, painting_order};
use crate::geometry::{
    apply_mask_layer, build_shape_path, paint_backdrop, paint_shape, paint_shape_masked,
    render_svg_paths, round_corners,
};
use crate::paint::{
    decode_data_uri_pixmap_cached, decode_png_pixmap, draw_picture,
    paint_image_fill, parse_blend_mode, pixmap_to_straight_rgba, pixmap_to_straight_rgba_into, resolve_resource,
};
use crate::texture::{needs_isolation, paint_textures};
use crate::text::{TextLayerCache, build_font_system, render_text_layer};
use cosmic_text::{FontSystem, SwashCache};
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;
use tiny_skia::{BlendMode, FilterQuality, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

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
    /// The data of the document broke one of the libraries that paint it.
    Unpaintable,
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Extract(e) => write!(f, "failed to extract OIM metadata: {e:?}"),
            Self::Refused(s) => write!(f, "OIM security verification refused file: {s:?}"),
            Self::InvalidCanvas => write!(f, "invalid OIM canvas dimensions"),
            Self::PngEncode(e) => write!(f, "failed to encode PNG: {e}"),
            Self::Unpaintable => write!(f, "the OIM document cannot be painted"),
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

/// A panic must not cross into the program that opens a file: from C it would close it.
fn no_panic<T>(paint: impl FnOnce() -> Result<T, RenderError>) -> Result<T, RenderError> {
    // The caches a panic leaves half written are only read through their locks, poisoned or not.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(paint))
        .unwrap_or(Err(RenderError::Unpaintable))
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

    /// Returns `true` if anything in the document moves: animation tracks, animated icons, patterns.
    pub fn has_animations(&self) -> bool {
        let list = |at| self.metadata.pointer(at).and_then(Value::as_array);
        let resources = self.metadata.get("resources");
        list("/canvas/fills").is_some_and(|f| moves(f, resources))
            || list("/layers").is_some_and(|l| has_animations(l, resources))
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
        no_panic(|| self.paint_document(options))
    }

    fn paint_document(&self, options: &RenderOptions) -> Result<Pixmap, RenderError> {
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

        // Paint canvas background fills (as listed, first at the bottom)
        // unless an `oim:base` layer carries the baked canvas.
        // Cached at (out_w, out_h, letterbox, palette) so animation frames memcpy in <1 ms.
        let palette_key = options.palette.as_deref().unwrap_or("").to_string();
        if !has_base
            && let Some(canvas) = self.metadata.get("canvas")
            && let Some(fills) = canvas.get("fills").and_then(Value::as_array)
            && !fills.is_empty()
        {
            let bg_key = (out_w, out_h, options.letterbox, palette_key.clone());
            // A pattern that moves makes a background of its own for every frame.
            let still = options.time_ms.is_none() || !moves(fills, resources);
            let cached_bg = self
                .canvas_bg_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&bg_key)
                .filter(|_| still)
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
                for fill in painting_order(fills, resources) {
                    if fill.get("kind").and_then(Value::as_str) == Some("image") {
                        if let Some(uri) = fill.get("src").and_then(Value::as_str) {
                            let op = fill.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                            if uri == "oim:base" {
                                if let Some(base) = self.base_pixmap.as_ref() {
                                    draw_picture(&mut bg_pm, base, fill, cw, ch, root_tf, op);
                                }
                            } else {
                                paint_image_fill(&mut bg_pm, fill, cw, ch, root_tf, 1.0);
                            }
                        }
                    } else {
                        let normal = BlendMode::SourceOver;
                        let time = options.time_ms;
                        paint_fill(&mut bg_pm, &path, fill, &colors, (cw, ch), root_tf, 1.0, normal, None, time);
                    }
                }
                pixmap.data_mut().copy_from_slice(bg_pm.data());
                if still {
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

        let masks = layer.get("mask").is_some();
        if layer_type == "shape" && !masks {
            paint_backdrop(pixmap, layer, w, h, tf);
        }

        // Blur, shadows and glows come from what the layer paints: it is painted apart first.
        let is_text = layer_type == "text";
        let isolated = needs_isolation(layer, layer_type == "shape", opacity);
        if !masks
            && (has_layer_filters(layer, is_text) || isolated)
            && let Some(mut alone) = Pixmap::new(pixmap.width(), pixmap.height())
        {
            self.render_layer_body(
                &mut alone,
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
                1.0,
                time_ms,
            );
            paint_textures(&mut alone, layer, colors, (w, h), tf);
            if let Some((left, top, done)) = apply_layer_filters(&alone, layer, is_text, colors, tf) {
                let paint = PixmapPaint {
                    opacity: opacity.clamp(0.0, 1.0),
                    blend_mode: parse_blend_mode(layer.get("blend").and_then(Value::as_str)),
                    ..PixmapPaint::default()
                };
                pixmap.draw_pixmap(left, top, done.as_ref(), &paint, Transform::identity(), None);
            }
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
        if !masks {
            paint_textures(pixmap, layer, colors, (w, h), tf);
        }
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
                time_ms,
            );
            return;
        }

        match layer_type {
            "lottie" => {
                lottie::render_lottie_layer(pixmap, layer, (w, h), tf, opacity, time_ms);
            }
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
                    if src_str == Some("oim:base") {
                        if let Some(base) = self.base_pixmap.as_ref() {
                            draw_picture(pixmap, base, img, w, h, tf, opacity);
                        }
                    } else if let Some(uri) = src_str
                        && uri.starts_with("data:image/")
                        && let Some(cached) = decode_data_uri_pixmap_cached(uri)
                    {
                        // The picture at its size on screen, filtered and with its corners, is kept:
                        // later frames only place it.
                        let (scale_x, scale_y) = (tf.sx.hypot(tf.ky), tf.kx.hypot(tf.sy));
                        let dst_w = (w * scale_x).round().clamp(1.0, 4096.0) as u32;
                        let dst_h = (h * scale_y).round().clamp(1.0, 4096.0) as u32;
                        let mut hasher = DefaultHasher::new();
                        layer.get("id").and_then(Value::as_str).unwrap_or("").hash(&mut hasher);
                        let skey = (hasher.finish(), dst_w, dst_h);
                        let kept = self
                            .scaled_image_cache
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(&skey)
                            .cloned();
                        let shown = if let Some(kept) = kept {
                            kept
                        } else if let Some(mut spm) = Pixmap::new(dst_w, dst_h) {
                            let fitted = Transform::from_scale(dst_w as f32 / w, dst_h as f32 / h);
                            draw_picture(&mut spm, &cached, img, w, h, fitted, 1.0);
                            if let Some(filters) = img.get("filters") {
                                apply_image_filters(&mut spm, filters, scale_x, false);
                            }
                            round_corners(&mut spm, layer.get("corners"), w, h, fitted);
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
                        let upright =
                            tf.kx.abs() < 1e-4 && tf.ky.abs() < 1e-4 && tf.sx > 0.0 && tf.sy > 0.0;
                        let (left, top, place) = if upright {
                            (pixel_offset(tf.tx), pixel_offset(tf.ty), Transform::identity())
                        } else {
                            (0, 0, tf.pre_scale(w / dst_w as f32, h / dst_h as f32))
                        };
                        let paint = PixmapPaint {
                            opacity: opacity.clamp(0.0, 1.0),
                            quality: if upright { FilterQuality::Nearest } else { FilterQuality::Bilinear },
                            ..PixmapPaint::default()
                        };
                        pixmap.draw_pixmap(left, top, shown.as_ref().as_ref(), &paint, place, None);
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
                                    && ps[0].get("fillGradient").is_none()
                                    && ps[0].get("stroke").is_none()
                            });
                            if is_single_frame
                                && layer.get("fills").and_then(Value::as_array).is_some_and(|f| !f.is_empty())
                            {
                                paint_shape_masked(
                                    pixmap, geom, layer, colors, resources, w, h, tf, opacity, time_ms,
                                );
                            } else {
                                render_svg_paths(pixmap, geom, layer, colors, w, h, tf, opacity);
                            }
                        }
                        Some("preset") => {
                            if let Some(path) = build_shape_path(geom, layer.get("corners"), w, h) {
                                paint_shape(
                                    pixmap, &path, layer, colors, resources, w, h, tf, opacity, time_ms,
                                );
                            } else {
                                paint_shape_masked(
                                    pixmap, geom, layer, colors, resources, w, h, tf, opacity, time_ms,
                                );
                            }
                        }
                        _ => {
                            if let Some(path) = build_shape_path(geom, layer.get("corners"), w, h) {
                                paint_shape(
                                    pixmap, &path, layer, colors, resources, w, h, tf, opacity, time_ms,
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_panic_while_painting_is_an_error() {
        let result: Result<(), _> = no_panic(|| panic!("a font without glyphs"));
        assert!(matches!(result, Err(RenderError::Unpaintable)));
    }

    #[test]
    fn a_texture_meets_the_canvas_unless_its_layer_is_isolated() {
        let bytes = include_bytes!("../../../tests/fixtures/mark_card.oim.png");
        let brightest = |extras: Value| {
            let mut doc = OimDocument::from_bytes(bytes).unwrap();
            doc.metadata["canvas"]["fills"] = json!([{ "kind": "color", "value": "#000000" }]);
            let mut layer = json!({
                "type": "shape", "geometry": { "kind": "rect" },
                "box": { "x": 0, "y": 0, "width": 300, "height": 300 },
                "effects": [{ "kind": "texture", "preset": "scanlines", "intensity": 100, "blend": "overlay" }],
            });
            for (key, value) in extras.as_object().unwrap() {
                layer[key] = value.clone();
            }
            doc.metadata["layers"] = json!([layer]);
            let image = doc.render(&RenderOptions::default()).unwrap();
            image.rgba.chunks(4).map(|p| p[0]).max().unwrap()
        };
        // Over black, `overlay` leaves black. With nothing under it, white is seen.
        assert_eq!(brightest(json!({})), 0);
        assert!(brightest(json!({ "opacity": 0.5 })) > 100);
        // Over the layer's own grey it is lighter than the grey, also when a filter follows.
        let grey = json!([{ "kind": "color", "value": "#808080" }]);
        assert!(brightest(json!({ "fills": grey })) > 200);
        let mut effects = json!([{ "kind": "shadow", "color": "#000000", "blur": 0 }]);
        effects.as_array_mut().unwrap().push(json!({ "kind": "texture", "preset": "scanlines", "intensity": 100 }));
        assert!(brightest(json!({ "fills": grey, "effects": effects })) > 200);
    }

    #[test]
    fn a_moving_pattern_of_the_canvas_or_of_a_layer_changes_with_the_time() {
        let bytes = include_bytes!("../../../tests/fixtures/mark_card.oim.png");
        let fills = |motion: Value| {
            json!([{ "kind": "pattern", "pattern": {
                "preset": "clouds", "colors": ["#ffffff"], "bg": "#000000", "motion": motion,
            } }])
        };
        let shape = |geometry: Value, fills: Value| {
            json!([{ "type": "group", "children": [{
                "type": "shape", "geometry": geometry, "fills": fills,
                "box": { "x": 0, "y": 0, "width": 300, "height": 300 },
            }] }])
        };
        let (moving, still) = (fills(json!({ "period": 2 })), fills(json!({})));
        let rect = json!({ "kind": "rect" });
        let blob = json!({ "kind": "preset", "name": "blob" });
        let mut window = shape(rect.clone(), moving.clone());
        window[0]["children"][0]["mask"] = json!({});
        for (canvas, layers, moves) in [
            (&moving, json!([]), true),
            (&still, shape(rect.clone(), moving.clone()), true),
            (&still, shape(blob, moving.clone()), true),
            (&still, window, true),
            (&still, shape(rect, still.clone()), false),
        ] {
            let mut doc = OimDocument::from_bytes(bytes).unwrap();
            doc.metadata["canvas"]["fills"] = canvas.clone();
            doc.metadata["layers"] = layers.clone();
            assert_eq!(doc.has_animations(), moves, "{layers}");
            let at = |time_ms| doc.render(&RenderOptions { time_ms, ..Default::default() }).unwrap().rgba;
            let rest = at(None);
            assert_eq!(at(Some(500.0)) != rest, moves, "{layers}");
            // The frame painted in between is not the one kept for the next.
            assert_eq!(at(None), rest);
            assert_eq!(at(Some(2000.0)), rest);
        }
    }
}
