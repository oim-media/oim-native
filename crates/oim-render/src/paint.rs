// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color::ColorContext;
use base64::Engine as _;
use serde_json::Value;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{
    BlendMode, Color, FilterQuality, GradientStop, LinearGradient, Paint, Pattern, Pixmap,
    PixmapPaint, Point, RadialGradient, SpreadMode, Transform,
};

/// Map OIM 2.0 `blend` string to `tiny_skia::BlendMode`.
pub fn parse_blend_mode(blend: Option<&str>) -> BlendMode {
    match blend {
        Some("multiply") => BlendMode::Multiply,
        Some("screen") => BlendMode::Screen,
        Some("overlay") => BlendMode::Overlay,
        Some("darken") => BlendMode::Darken,
        Some("lighten") => BlendMode::Lighten,
        Some("color-dodge") => BlendMode::ColorDodge,
        Some("color-burn") => BlendMode::ColorBurn,
        Some("difference") => BlendMode::Difference,
        _ => BlendMode::SourceOver,
    }
}

const MAX_IMAGE_DIM: u32 = 8192;
const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;

/// Decode raw PNG bytes into a premultiplied `tiny_skia::Pixmap`.
pub fn decode_png_pixmap(bytes: &[u8]) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: MAX_IMAGE_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let header_info = reader.info();
    if header_info.width == 0
        || header_info.height == 0
        || header_info.width > MAX_IMAGE_DIM
        || header_info.height > MAX_IMAGE_DIM
        || reader.output_buffer_size() > MAX_IMAGE_BYTES
    {
        return None;
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let raw = &buf[..info.buffer_size()];
    let mut pixmap = Pixmap::new(info.width, info.height)?;
    let dst = pixmap.data_mut();

    match info.color_type {
        png::ColorType::Rgba => {
            for (src_px, dst_px) in raw
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = src_px[3] as u16;
                dst_px[0] = ((src_px[0] as u16 * a + 127) / 255) as u8;
                dst_px[1] = ((src_px[1] as u16 * a + 127) / 255) as u8;
                dst_px[2] = ((src_px[2] as u16 * a + 127) / 255) as u8;
                dst_px[3] = src_px[3];
            }
        }
        png::ColorType::Rgb => {
            for (src_px, dst_px) in raw
                .as_chunks::<3>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
                dst_px[3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for (src_px, dst_px) in raw
                .as_chunks::<2>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = src_px[1] as u16;
                let g = ((src_px[0] as u16 * a + 127) / 255) as u8;
                dst_px[0] = g;
                dst_px[1] = g;
                dst_px[2] = g;
                dst_px[3] = src_px[1];
            }
        }
        png::ColorType::Grayscale => {
            for (&g, dst_px) in raw.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
                dst_px[0] = g;
                dst_px[1] = g;
                dst_px[2] = g;
                dst_px[3] = 255;
            }
        }
        png::ColorType::Indexed => return None,
    }
    Some(pixmap)
}

/// Precomputed fixed-point reciprocal table for un-premultiplying alpha (`round(255 * 65536 / a)`).
const fn build_inv_alpha_lut() -> [u32; 256] {
    let mut lut = [0u32; 256];
    let mut a = 1usize;
    while a < 256 {
        lut[a] = ((255u32 << 16) + (a as u32 / 2)) / a as u32;
        a += 1;
    }
    lut
}

static INV_ALPHA_LUT: [u32; 256] = build_inv_alpha_lut();

/// Convert premultiplied `Pixmap` bytes into a caller-provided straight RGBA8 slice (zero alloc).
pub fn pixmap_to_straight_rgba_into(pixmap: &Pixmap, out: &mut [u8]) {
    let src = pixmap.data();
    let n = src.len().min(out.len());
    for (s, d) in src[..n]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out[..n].as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 255 {
            d.copy_from_slice(s);
        } else if a == 0 {
            d.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            let inv = INV_ALPHA_LUT[a as usize];
            d[0] = (((s[0] as u32 * inv + 32768) >> 16).min(255)) as u8;
            d[1] = (((s[1] as u32 * inv + 32768) >> 16).min(255)) as u8;
            d[2] = (((s[2] as u32 * inv + 32768) >> 16).min(255)) as u8;
            d[3] = a;
        }
    }
}

/// Convert premultiplied `Pixmap` bytes back to straight RGBA8 (standard for GPU textures & PNG).
pub fn pixmap_to_straight_rgba(pixmap: &Pixmap) -> Vec<u8> {
    let mut out = vec![0u8; pixmap.data().len()];
    pixmap_to_straight_rgba_into(pixmap, &mut out);
    out
}

/// Decode any `data:image/*;base64,...` URI (PNG, JPEG, WebP) into a premultiplied `Pixmap`.
pub fn decode_data_uri_pixmap(uri: &str) -> Option<Pixmap> {
    let (_, b64) = uri.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    decode_any_image_pixmap(&bytes)
}

fn fast_uri_key(uri: &str) -> (usize, u64) {
    let bytes = uri.as_bytes();
    let len = bytes.len();
    let mut h = DefaultHasher::new();
    len.hash(&mut h);
    if len <= 1024 {
        bytes.hash(&mut h);
    } else {
        bytes[..256].hash(&mut h);
        bytes[len - 256..].hash(&mut h);
        let step = len / 16;
        for i in 1..16 {
            let start = i * step;
            bytes[start..(start + 32).min(len)].hash(&mut h);
        }
    }
    (len, h.finish())
}

type DataUriCache = Mutex<HashMap<(usize, u64), Arc<Pixmap>>>;

/// Cached variant of [`decode_data_uri_pixmap`] so repeated animation frames avoid
/// re-decoding large base64 background or overlay images every frame.
pub fn decode_data_uri_pixmap_cached(uri: &str) -> Option<Arc<Pixmap>> {
    static CACHE: OnceLock<DataUriCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = fast_uri_key(uri);
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() {
        return Some(hit);
    }
    let pm = Arc::new(decode_data_uri_pixmap(uri)?);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() >= 32 {
        guard.clear();
    }
    guard.insert(key, Arc::clone(&pm));
    Some(pm)
}

/// Decode PNG, JPEG, or WebP bytes into a premultiplied `tiny_skia::Pixmap`.
pub fn decode_any_image_pixmap(bytes: &[u8]) -> Option<Pixmap> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return decode_png_pixmap(bytes);
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_IMAGE_BYTES as u64);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut pixmap = Pixmap::new(w, h)?;
    let src = rgba.as_raw();
    let dst = pixmap.data_mut();
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3] as u16;
        d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
        d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
        d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
        d[3] = s[3];
    }
    Some(pixmap)
}

/// Resolve `{ "ref": "res_..." }` against `document.resources`.
pub fn resolve_resource<'a>(val: &'a Value, resources: Option<&'a Value>) -> &'a Value {
    if let Some(ref_id) = val.get("ref").and_then(Value::as_str)
        && let Some(res_map) = resources.and_then(Value::as_object)
        && let Some(target) = res_map.get(ref_id)
    {
        return target;
    }
    val
}

/// Build a `tiny_skia::Paint` from an OIM 2.0 paint object (`color` or `gradient`).
pub fn build_paint<'a>(
    fill: &Value,
    colors: &ColorContext,
    w: f32,
    h: f32,
    layer_opacity: f32,
) -> Option<Paint<'a>> {
    let kind = fill.get("kind").and_then(Value::as_str)?;
    let fill_opacity = fill
        .get("opacity")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(1.0);
    let alpha = (fill_opacity * layer_opacity).clamp(0.0, 1.0);

    match kind {
        "color" => {
            let color = colors.resolve_color(fill.get("value")?, alpha)?;
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            Some(paint)
        }
        "gradient" => {
            let preset_grad = fill
                .get("preset")
                .and_then(Value::as_str)
                .and_then(canonical_gradient_preset);
            let grad = fill.get("gradient").or(preset_grad.as_ref())?;
            let gtype = grad
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("linear");
            let stops_val = grad.get("stops").and_then(Value::as_array)?;
            if stops_val.len() < 2 {
                return None;
            }
            let last_idx = (stops_val.len() - 1) as f32;
            let mut stops = Vec::with_capacity(stops_val.len());
            for (i, st) in stops_val.iter().enumerate() {
                let c = colors.resolve_color(st.get("color")?, alpha)?;
                let pos = st
                    .get("at")
                    .and_then(Value::as_f64)
                    .map(|v| v as f32)
                    .unwrap_or(i as f32 / last_idx)
                    .clamp(0.0, 1.0);
                stops.push(GradientStop::new(pos, c));
            }
            let shader = match gtype {
                "radial" => {
                    let cx = w * 0.5;
                    let cy = h * 0.5;
                    let radius = (cx * cx + cy * cy).sqrt().max(1.0);
                    RadialGradient::new(
                        Point::from_xy(cx, cy),
                        Point::from_xy(cx, cy),
                        radius,
                        stops,
                        SpreadMode::Pad,
                        Transform::identity(),
                    )?
                }
                _ => {
                    // CSS angle: 0deg = bottom->top, 90deg = left->right, 180deg = top->bottom
                    let deg = grad.get("angle").and_then(Value::as_f64).unwrap_or(180.0) as f32;
                    let rad = (deg - 90.0).to_radians();
                    let dx = rad.cos();
                    let dy = rad.sin();
                    let cx = w * 0.5;
                    let cy = h * 0.5;
                    let half = (w * dx.abs() + h * dy.abs()) * 0.5;
                    let start = Point::from_xy(cx - dx * half, cy - dy * half);
                    let end = Point::from_xy(cx + dx * half, cy + dy * half);
                    LinearGradient::new(start, end, stops, SpreadMode::Pad, Transform::identity())?
                }
            };
            Some(Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            })
        }
        _ => None,
    }
}

/// Draw a source pixmap into `dst` inside `(0..w, 0..h)` with the given `fit` mode (`contain`, `cover`, `fill`) and optional flip.
#[allow(clippy::too_many_arguments)]
pub fn draw_fitted_pixmap_ex(
    dst: &mut Pixmap,
    src: &Pixmap,
    w: f32,
    h: f32,
    fit: &str,
    flip_x: bool,
    flip_y: bool,
    transform: Transform,
    opacity: f32,
    blend_mode: BlendMode,
) {
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    if sw <= 0.0 || sh <= 0.0 || w <= 0.0 || h <= 0.0 {
        return;
    }

    let (sx, sy) = match fit {
        "fill" => (w / sw, h / sh),
        "contain" | "scale-down" => {
            let s = (w / sw).min(h / sh);
            (s, s)
        }
        _ => {
            // "cover" default
            let s = (w / sw).max(h / sh);
            (s, s)
        }
    };
    let dx = (w - sw * sx) * 0.5;
    let dy = (h - sh * sy) * 0.5;

    let mut img_tf = transform;
    if flip_x {
        img_tf = img_tf.pre_translate(w, 0.0).pre_scale(-1.0, 1.0);
    }
    if flip_y {
        img_tf = img_tf.pre_translate(0.0, h).pre_scale(1.0, -1.0);
    }
    img_tf = img_tf.pre_translate(dx, dy).pre_scale(sx, sy);

    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode,
        quality: FilterQuality::Bicubic,
    };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, img_tf, None);
}

/// Draw a source pixmap into `dst` inside `(0..w, 0..h)` with the given `fit` mode (`contain`, `cover`, `fill`).
pub fn draw_fitted_pixmap(
    dst: &mut Pixmap,
    src: &Pixmap,
    w: f32,
    h: f32,
    fit: &str,
    transform: Transform,
    opacity: f32,
) {
    draw_fitted_pixmap_ex(
        dst,
        src,
        w,
        h,
        fit,
        false,
        false,
        transform,
        opacity,
        BlendMode::SourceOver,
    );
}

/// Canonical named gradient presets from `@oim-media/core/src/v2/gradient-presets.ts`.
fn canonical_gradient_preset(name: &str) -> Option<Value> {
    match name {
        "sunset-gold" => Some(serde_json::json!({
            "type": "linear", "angle": 180,
            "stops": [
                { "color": "#FDE047", "at": 0.0 },
                { "color": "#F97316", "at": 0.5 },
                { "color": "#BE185D", "at": 1.0 }
            ]
        })),
        "metallic-chrome" => Some(serde_json::json!({
            "type": "linear", "angle": 180,
            "stops": [
                { "color": "#FFFFFF", "at": 0.0 },
                { "color": "#E2E8F0", "at": 0.35 },
                { "color": "#64748B", "at": 0.5 },
                { "color": "#0F172A", "at": 0.51 },
                { "color": "#94A3B8", "at": 0.75 },
                { "color": "#FFFFFF", "at": 1.0 }
            ]
        })),
        "neon-glow" => Some(serde_json::json!({
            "type": "linear", "angle": 90,
            "stops": [
                { "color": "#67E8F9", "at": 0.0 },
                { "color": "#A5F3FC", "at": 1.0 }
            ]
        })),
        _ => None,
    }
}

/// Helper to build a tiled pattern paint (unused in v1, kept private if needed later).
#[allow(dead_code)]
pub fn solid_color_paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

#[allow(dead_code)]
pub fn pixmap_pattern<'a>(pm: &'a Pixmap, opacity: f32) -> Paint<'a> {
    Paint {
        shader: Pattern::new(
            pm.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bicubic,
            opacity,
            Transform::identity(),
        ),
        anti_alias: true,
        ..Paint::default()
    }
}
