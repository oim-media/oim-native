// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pure-Rust separable Gaussian blur and CSS-compatible image/backdrop filters.

use crate::color::{ColorContext, parse_css_color};
use serde_json::Value;
use std::sync::OnceLock;
use tiny_skia::{Color, IntRect, Pixmap, PixmapPaint, Transform};

/// From here three box averages are within 8/255 of the Gaussian and cost the same at any size;
/// below, the exact kernel is short.
const BOX_BLUR_FROM_SIGMA: f32 = 6.0;

/// The radius comes from the file: without a limit, a huge one would hang the reader.
const MAX_SIGMA: f32 = 500.0;

/// A layer needs two or three; the file says how many, and each costs a blur.
pub const MAX_LAYER_FILTERS: usize = 16;

/// An offset that comes from the file, in whole pixels. Farther than any canvas is far enough:
/// tiny-skia panics when a position plus a width does not fit in an `i32`.
pub fn pixel_offset(v: f32) -> i32 {
    v.round().clamp(-1e6, 1e6) as i32
}

/// Apply a Gaussian blur with standard deviation `sigma` (in pixels) in-place on a
/// premultiplied `RGBA8` `tiny_skia::Pixmap`. Only the part of the pixmap that the
/// painted pixels can reach is touched.
pub fn gaussian_blur(pixmap: &mut Pixmap, sigma: f32) {
    if sigma.is_nan() || sigma <= 0.1 {
        return;
    }
    let sigma = sigma.min(MAX_SIGMA);
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let boxes = box_sizes(sigma);
    let reach = if sigma < BOX_BLUR_FROM_SIGMA {
        (sigma * 3.0).ceil() as usize
    } else {
        boxes.iter().map(|size| size / 2 + 1).sum()
    };
    let Some((x0, y0, x1, y1)) = painted_bounds(pixmap.data(), w) else {
        return;
    };
    let (x0, y0) = (x0.saturating_sub(reach), y0.saturating_sub(reach));
    let (x1, y1) = ((x1 + reach).min(w), (y1 + reach).min(h));
    let (rw, rh) = (x1 - x0, y1 - y0);

    let mut region = Vec::with_capacity(rw * rh * 4);
    for y in y0..y1 {
        region.extend_from_slice(&pixmap.data()[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    let mut tmp = vec![0u8; region.len()];
    if sigma < BOX_BLUR_FROM_SIGMA {
        let kernel = gaussian_kernel(sigma, reach);
        convolve_columns(&region, &mut tmp, rw, &kernel);
        convolve_rows(&tmp, &mut region, rw, &kernel);
    } else {
        for (size, shift) in boxes.into_iter().zip([0, 1, 0]) {
            // Two even boxes lean half a pixel each way, so the pair stays centred.
            let before = if size % 2 == 0 { size / 2 - shift } else { size / 2 };
            box_columns(&region, &mut tmp, rw, size, before);
            box_rows(&tmp, &mut region, rw, size, before);
        }
    }
    let data = pixmap.data_mut();
    for (row, y) in region.chunks_exact(rw * 4).zip(y0..y1) {
        data[(y * w + x0) * 4..(y * w + x1) * 4].copy_from_slice(row);
    }
}

/// `(x0, y0, x1, y1)` of the pixels that are not fully transparent; `None` if there are none.
fn painted_bounds(data: &[u8], w: usize) -> Option<(usize, usize, usize, usize)> {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for (y, row) in data.chunks_exact(w * 4).enumerate() {
        let alphas = || row.iter().skip(3).step_by(4);
        let Some(first) = alphas().position(|&a| a != 0) else {
            continue;
        };
        let last = alphas().rposition(|&a| a != 0).unwrap_or(first) + 1;
        bounds = Some(match bounds {
            Some((x0, y0, x1, _)) => (x0.min(first), y0, x1.max(last), y + 1),
            None => (first, y, last, y + 1),
        });
    }
    bounds
}

/// The three box widths whose repeated average approaches a Gaussian, as in the
/// `feGaussianBlur` definition: all `d` when `d` is odd, else `d`, `d`, `d + 1`.
fn box_sizes(sigma: f32) -> [usize; 3] {
    let d = ((sigma * 3.0 * std::f32::consts::TAU.sqrt() / 4.0 + 0.5) as usize).max(1);
    if d % 2 == 1 { [d; 3] } else { [d, d, d + 1] }
}

/// Average of `size` pixels, starting `before` pixels back, along each row. Past the edge the
/// edge pixel repeats. The running sum makes the cost the same for any `size`.
fn box_rows(src: &[u8], dst: &mut [u8], w: usize, size: usize, before: usize) {
    let n = size as u32;
    for (s, d) in src.chunks_exact(w * 4).zip(dst.chunks_exact_mut(w * 4)) {
        let px = |i: usize| -> [u32; 4] {
            let at = i.saturating_sub(before).min(w - 1) * 4;
            [s[at] as u32, s[at + 1] as u32, s[at + 2] as u32, s[at + 3] as u32]
        };
        let mut sum = [n / 2; 4];
        for i in 0..size {
            let p = px(i);
            for c in 0..4 {
                sum[c] += p[c];
            }
        }
        for (x, out) in d.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (enter, leave) = (px(x + size), px(x));
            for c in 0..4 {
                out[c] = (sum[c] / n) as u8;
                sum[c] = sum[c] + enter[c] - leave[c];
            }
        }
    }
}

/// `box_rows` along the columns, a whole row at a time so the memory is read in order.
fn box_columns(src: &[u8], dst: &mut [u8], w: usize, size: usize, before: usize) {
    let stride = w * 4;
    let h = src.len() / stride;
    let n = size as u32;
    let row = |i: usize| {
        let at = i.saturating_sub(before).min(h - 1) * stride;
        &src[at..at + stride]
    };
    let mut sums = vec![n / 2; stride];
    for i in 0..size {
        for (sum, &v) in sums.iter_mut().zip(row(i)) {
            *sum += v as u32;
        }
    }
    for (y, out) in dst.chunks_exact_mut(stride).enumerate() {
        let edges = row(y + size).iter().zip(row(y));
        for ((o, sum), (&enter, &leave)) in out.iter_mut().zip(&mut sums).zip(edges) {
            *o = (*sum / n) as u8;
            *sum = *sum + enter as u32 - leave as u32;
        }
    }
}

fn gaussian_kernel(sigma: f32, radius: usize) -> Vec<f32> {
    let weights = (0..=radius * 2).map(|i| {
        let d = i as f32 - radius as f32;
        (-d * d / (2.0 * sigma * sigma)).exp()
    });
    let sum: f32 = weights.clone().sum();
    weights.map(|v| v / sum).collect()
}

fn convolve_rows(src: &[u8], dst: &mut [u8], w: usize, kernel: &[f32]) {
    let radius = kernel.len() / 2;
    for (s, d) in src.chunks_exact(w * 4).zip(dst.chunks_exact_mut(w * 4)) {
        for (x, out) in d.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut acc = [0.5f32; 4];
            for (i, k) in kernel.iter().enumerate() {
                let at = (x + i).saturating_sub(radius).min(w - 1) * 4;
                for c in 0..4 {
                    acc[c] += s[at + c] as f32 * k;
                }
            }
            for c in 0..4 {
                out[c] = acc[c] as u8;
            }
        }
    }
}

fn convolve_columns(src: &[u8], dst: &mut [u8], w: usize, kernel: &[f32]) {
    let stride = w * 4;
    let h = src.len() / stride;
    let radius = kernel.len() / 2;
    let mut acc = vec![0.0f32; stride];
    for (y, out) in dst.chunks_exact_mut(stride).enumerate() {
        acc.fill(0.5);
        for (i, k) in kernel.iter().enumerate() {
            let at = (y + i).saturating_sub(radius).min(h - 1) * stride;
            for (a, &v) in acc.iter_mut().zip(&src[at..at + stride]) {
                *a += v as f32 * k;
            }
        }
        for (o, a) in out.iter_mut().zip(&acc) {
            *o = *a as u8;
        }
    }
}

/// The colour of a glow without one, as the web player paints it.
pub const GLOW_FALLBACK: &str = "#f59e0b";

/// Whether `fx` is painted from what the layer draws, not by the layer itself. A text casts its
/// own shadows, because CSS measures those of a text in another way.
fn is_layer_filter(fx: &Value, is_text: bool) -> bool {
    match fx.get("kind").and_then(Value::as_str) {
        Some("blur") => fx.get("radius").and_then(Value::as_f64).unwrap_or(0.0) > 0.1,
        Some("shadow") => !is_text && fx.get("inner").and_then(Value::as_bool) != Some(true),
        Some("glow") => !is_text,
        _ => false,
    }
}

/// Whether the layer has to be painted apart to apply its blur, shadows or glows.
pub fn has_layer_filters(layer: &Value, is_text: bool) -> bool {
    layer
        .get("effects")
        .and_then(Value::as_array)
        .is_some_and(|effects| effects.iter().any(|fx| is_layer_filter(fx, is_text)))
}

/// A CSS `drop-shadow`: a tinted copy of what is painted, blurred with standard deviation
/// `sigma`, under it. A shape without a fill casts only the shadow of its outline.
fn drop_shadow(pixmap: &mut Pixmap, dx: f32, dy: f32, sigma: f32, color: Color) {
    let Some(mut shadow) = Pixmap::new(pixmap.width(), pixmap.height()) else {
        return;
    };
    let copy = PixmapPaint::default();
    let (dx, dy) = (pixel_offset(dx), pixel_offset(dy));
    shadow.draw_pixmap(dx, dy, pixmap.as_ref(), &copy, Transform::identity(), None);
    let ink = color.premultiply();
    let ink = [ink.red(), ink.green(), ink.blue(), ink.alpha()];
    for px in shadow.data_mut().as_chunks_mut::<4>().0 {
        let alpha = px[3] as f32;
        *px = ink.map(|c| (c * alpha + 0.5) as u8);
    }
    gaussian_blur(&mut shadow, sigma);
    shadow.draw_pixmap(0, 0, pixmap.as_ref(), &copy, Transform::identity(), None);
    *pixmap = shadow;
}

/// Apply the blur, shadows and glows of a layer, in their order, to what it painted alone.
/// Returns the part of the canvas that ends up painted and where it starts.
pub fn apply_layer_filters(
    painted: &Pixmap,
    layer: &Value,
    is_text: bool,
    colors: &ColorContext,
    transform: Transform,
) -> Option<(i32, i32, Pixmap)> {
    let scale = transform.sx.hypot(transform.ky).max(0.01);
    let number = |fx: &Value, key: &str| fx.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let blur_of = |fx: &Value, key: &str| (number(fx, key).max(0.0) * scale).min(MAX_SIGMA);
    let filters: Vec<&Value> = layer
        .get("effects")
        .and_then(Value::as_array)?
        .iter()
        .filter(|fx| is_layer_filter(fx, is_text))
        .take(MAX_LAYER_FILTERS)
        .collect();

    let margin: f32 = filters
        .iter()
        .map(|fx| {
            let offset = (number(fx, "x").abs() + number(fx, "y").abs()) * scale;
            (blur_of(fx, "blur") + blur_of(fx, "radius") * 1.4) * 3.0 + offset + 2.0
        })
        .sum();
    let (width, height) = (painted.width(), painted.height());
    let (x0, y0, x1, y1) = painted_bounds(painted.data(), width as usize)?;
    let left = (x0 as f32 - margin).max(0.0) as i32;
    let top = (y0 as f32 - margin).max(0.0) as i32;
    let right = (x1 as f32 + margin).min(width as f32) as i32;
    let bottom = (y1 as f32 + margin).min(height as f32) as i32;
    let mut out = painted.clone_rect(IntRect::from_ltrb(left, top, right, bottom)?)?;

    for fx in filters {
        let ink = |fallback: &str| {
            let opacity = fx.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            fx.get("color").and_then(|c| colors.resolve_color(c, opacity)).unwrap_or_else(|| {
                let mut c = parse_css_color(fallback).unwrap_or(Color::BLACK);
                c.set_alpha(opacity.clamp(0.0, 1.0));
                c
            })
        };
        match fx.get("kind").and_then(Value::as_str) {
            Some("blur") => gaussian_blur(&mut out, blur_of(fx, "radius")),
            Some("shadow") => {
                let (x, y) = (number(fx, "x"), number(fx, "y"));
                let dx = transform.sx * x + transform.kx * y;
                let dy = transform.ky * x + transform.sy * y;
                drop_shadow(&mut out, dx, dy, blur_of(fx, "blur"), ink("#000000"));
            }
            _ => {
                let radius = blur_of(fx, "radius");
                drop_shadow(&mut out, 0.0, 0.0, radius * 0.4, ink(GLOW_FALLBACK));
                drop_shadow(&mut out, 0.0, 0.0, radius, ink(GLOW_FALLBACK));
            }
        }
    }
    Some((left, top, out))
}

/// What each named filter does: a copy of `packages/spec/filter-presets.json` of
/// github.com/oim-media/oim. Replace the file to update it; there is nothing to port by hand.
fn filter_presets() -> &'static Value {
    static TABLE: OnceLock<Value> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("../data/filter-presets.json")).unwrap_or(Value::Null)
    })
}

/// Rows of red, green and blue: how much of each channel, and what is added at the end.
type ColorMatrix = [[f32; 4]; 3];

/// A CSS filter function as a colour matrix (W3C Filter Effects 1); `None` for an unknown name.
fn css_filter_matrix(op: &str, amount: f32) -> Option<ColorMatrix> {
    let diagonal = |v: f32, add: f32| [[v, 0.0, 0.0, add], [0.0, v, 0.0, add], [0.0, 0.0, v, add]];
    // From the full effect (`k` = 0) to the untouched colour (`k` = 1).
    let towards_identity = |full: [[f32; 3]; 3], k: f32| {
        let mut m = diagonal(k, 0.0);
        for (row, full_row) in m.iter_mut().zip(full) {
            for (v, f) in row.iter_mut().zip(full_row) {
                *v += f * (1.0 - k);
            }
        }
        m
    };
    let unit = amount.clamp(0.0, 1.0);
    Some(match op {
        "brightness" => diagonal(amount, 0.0),
        "contrast" => diagonal(amount, 0.5 - 0.5 * amount),
        "grayscale" => towards_identity([[0.2126, 0.7152, 0.0722]; 3], 1.0 - unit),
        "sepia" => towards_identity(
            [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]],
            1.0 - unit,
        ),
        "saturate" => towards_identity([[0.213, 0.715, 0.072]; 3], amount),
        "hue-rotate" => {
            let (s, c) = amount.to_radians().sin_cos();
            let mut m = towards_identity([[0.213, 0.715, 0.072]; 3], c);
            let turn = [[-0.213, -0.715, 0.928], [0.143, 0.140, -0.283], [-0.787, 0.715, 0.072]];
            for (row, turn_row) in m.iter_mut().zip(turn) {
                for (v, t) in row.iter_mut().zip(turn_row) {
                    *v += t * s;
                }
            }
            m
        }
        _ => return None,
    })
}

/// Grey picks a colour between the two tones of the specification, #1e1b4b and #fbbf24.
fn duotone_matrix() -> ColorMatrix {
    let tones: [(f32, f32); 3] = [(0.118, 0.984), (0.106, 0.749), (0.294, 0.141)];
    tones.map(|(dark, light)| {
        let k = 0.33 * (light - dark);
        [k, k, k, dark]
    })
}

/// Apply `steps` one by one, each held to the visible range as a browser does.
fn apply_color_steps(pixmap: &mut Pixmap, steps: &[ColorMatrix]) {
    if steps.is_empty() {
        return;
    }
    for px in pixmap.data_mut().as_chunks_mut::<4>().0 {
        let alpha = px[3] as f32;
        if alpha == 0.0 {
            continue;
        }
        let mut c = [px[0] as f32 / alpha, px[1] as f32 / alpha, px[2] as f32 / alpha];
        for m in steps {
            c = m.map(|r| (r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + r[3]).clamp(0.0, 1.0));
        }
        for (byte, v) in px.iter_mut().zip(c) {
            *byte = (v * alpha + 0.5) as u8;
        }
    }
}

/// Apply the image filters of section 3.8 of the specification, in its order: preset, blur,
/// brightness, contrast, saturate, hue rotation. `backdrop` allows the `duotone` preset too.
pub fn apply_image_filters(pixmap: &mut Pixmap, filters: &Value, scale: f32, backdrop: bool) {
    let preset = filters.get("preset").and_then(Value::as_str);
    if backdrop && preset == Some("duotone") {
        apply_color_steps(pixmap, &[duotone_matrix()]);
        return;
    }
    let named: Vec<ColorMatrix> = preset
        .and_then(|name| filter_presets().get(name)?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|step| {
            css_filter_matrix(step.get("op")?.as_str()?, step.get("amount")?.as_f64()? as f32)
        })
        .collect();
    let setting = |key: &str, neutral: f64, max: f64| {
        filters.get(key).and_then(Value::as_f64).unwrap_or(neutral).clamp(0.0, max) as f32
    };
    let settings: Vec<ColorMatrix> = [
        ("brightness", "brightness", 1.0, 5.0),
        ("contrast", "contrast", 1.0, 5.0),
        ("saturate", "saturate", 1.0, 5.0),
        ("hueRotate", "hue-rotate", 0.0, 360.0),
    ]
    .into_iter()
    .filter_map(|(key, op, neutral, max)| {
        let v = setting(key, neutral, max);
        (v != neutral as f32).then(|| css_filter_matrix(op, v))?
    })
    .collect();

    apply_color_steps(pixmap, &named);
    gaussian_blur(pixmap, setting("blur", 0.0, 100.0) * scale);
    apply_color_steps(pixmap, &settings);
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use tiny_skia::{Color, Paint, Rect, Transform};

    fn square(size: u32, from: f32, side: f32) -> Pixmap {
        let mut pm = Pixmap::new(size, size).expect("pixmap");
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(200, 100, 50, 255));
        let rect = Rect::from_xywh(from, from, side, side).expect("rect");
        pm.fill_rect(rect, &paint, Transform::identity(), None);
        pm
    }

    /// The definition, slow: every pixel against the whole kernel.
    fn exact(pm: &Pixmap, sigma: f32) -> Vec<u8> {
        let w = pm.width() as usize;
        let kernel = gaussian_kernel(sigma, (sigma * 3.0).ceil() as usize);
        let mut tmp = vec![0; pm.data().len()];
        let mut out = tmp.clone();
        convolve_columns(pm.data(), &mut tmp, w, &kernel);
        convolve_rows(&tmp, &mut out, w, &kernel);
        out
    }

    #[test]
    fn blur_matches_the_exact_gaussian_at_any_size() {
        for sigma in [0.6, 2.0, 5.9, 6.0, 6.3, 8.0, 20.0, 41.0] {
            // In the middle, and against the corner where the edge pixel repeats.
            for from in [90.0, 0.0] {
                let mut pm = square(256, from, 70.0);
                let want = exact(&pm, sigma);
                gaussian_blur(&mut pm, sigma);
                let worst = pm.data().iter().zip(&want).map(|(a, b)| a.abs_diff(*b)).max();
                assert!(worst <= Some(8), "sigma {sigma} from {from}: off by {worst:?}");
            }
        }
    }

    fn filtered(rgb: [u8; 3], filters: Value, backdrop: bool) -> [u8; 3] {
        let mut pm = Pixmap::new(1, 1).expect("pixmap");
        pm.fill(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        apply_image_filters(&mut pm, &filters, 1.0, backdrop);
        [pm.data()[0], pm.data()[1], pm.data()[2]]
    }

    const SAMPLES: [[u8; 3]; 3] = [[180, 90, 60], [40, 120, 220], [230, 220, 190]];

    /// What Chrome 2D canvas paints for the samples with each named filter.
    const CHROME: &[(&str, [[u8; 3]; 3])] = &[
        ("grayscale", [[107, 107, 107], [110, 110, 110], [220, 220, 220]]),
        ("sepia", [[157, 126, 96], [128, 130, 127], [255, 254, 202]]),
        ("high-contrast", [[228, 66, 12], [0, 119, 255], [255, 255, 215]]),
        ("vintage", [[173, 110, 80], [84, 129, 182], [255, 255, 217]]),
        ("cool", [[174, 96, 36], [68, 111, 251], [226, 227, 188]]),
        ("warm", [[206, 85, 74], [5, 134, 223], [245, 224, 194]]),
        ("faded", [[175, 107, 86], [71, 131, 205], [233, 226, 204]]),
        ("cinema", [[199, 70, 49], [0, 120, 228], [242, 228, 192]]),
        ("nordic", [[153, 103, 54], [90, 110, 216], [239, 243, 214]]),
        ("sunset", [[214, 100, 93], [49, 142, 181], [255, 241, 198]]),
        ("noir", [[84, 84, 84], [89, 89, 89], [229, 229, 229]]),
        ("dramatic", [[233, 56, 0], [0, 113, 242], [242, 242, 208]]),
        ("cyberpunk", [[0, 155, 71], [255, 61, 68], [193, 255, 255]]),
        ("pastel", [[226, 98, 69], [22, 143, 233], [245, 240, 199]]),
        ("vhs", [[174, 110, 0], [104, 103, 255], [234, 255, 198]]),
    ];

    fn close(ours: [u8; 3], theirs: [u8; 3]) -> bool {
        ours.iter().zip(theirs).all(|(a, b)| a.abs_diff(b) <= 2)
    }

    #[test]
    fn every_named_filter_paints_what_chrome_paints() {
        assert_eq!(filter_presets().as_object().map(|t| t.len()), Some(CHROME.len()));
        for (name, expected) in CHROME {
            for (sample, theirs) in SAMPLES.into_iter().zip(*expected) {
                let ours = filtered(sample, serde_json::json!({ "preset": name }), false);
                assert!(close(ours, theirs), "{name} of {sample:?}: {ours:?}, Chrome {theirs:?}");
            }
        }
    }

    #[test]
    fn a_blurred_picture_keeps_its_settings() {
        use serde_json::json;
        let settings = json!({ "blur": 4, "brightness": 1.2, "contrast": 1.4 });
        let mut pm = Pixmap::new(41, 41).expect("pixmap");
        pm.fill(Color::from_rgba8(100, 50, 100, 255));
        apply_image_filters(&mut pm, &settings, 1.0, false);
        let middle = (20 * 41 + 20) * 4;
        assert!(close([pm.data()[middle], pm.data()[middle + 1], pm.data()[middle + 2]], [117, 33, 117]));
    }

    #[test]
    fn settings_are_factors_and_an_unknown_name_is_ignored() {
        use serde_json::json;
        let one = |setting: Value| filtered(SAMPLES[0], setting, false);
        assert!(close(one(json!({ "brightness": 1.2 })), [216, 108, 72]));
        assert!(close(one(json!({ "contrast": 1.4 })), [201, 75, 33]));
        assert!(close(one(json!({ "saturate": 1.6 })), [224, 80, 32]));
        assert!(close(one(json!({ "hueRotate": 27 })), [151, 102, 32]));
        assert_eq!(filtered([100, 50, 200], json!({ "brightness": 9.0 }), false), [255, 250, 255]);
        let neutral = json!({ "preset": "nope", "contrast": 1, "saturate": 1, "hueRotate": -20 });
        assert_eq!(filtered([100, 50, 200], neutral, false), [100, 50, 200]);
        assert_eq!(filtered([0, 0, 0], json!({ "preset": "duotone" }), true), [30, 27, 75]);
        assert_eq!(filtered([0, 0, 0], json!({ "preset": "duotone" }), false), [0, 0, 0]);
    }

    fn colors() -> ColorContext {
        ColorContext::from_document(&serde_json::json!({}), None)
    }

    #[test]
    fn a_shadow_follows_what_is_painted_with_the_full_blur() {
        // An outline alone: its inside stays empty, unlike under the shadow of a filled box.
        let mut outline = Pixmap::new(200, 200).expect("pixmap");
        let ink = Color::from_rgba8(255, 0, 0, 255);
        for (x, y, w, h) in [(50.0, 50.0, 100.0, 2.0), (50.0, 148.0, 100.0, 2.0)] {
            let mut paint = tiny_skia::Paint::default();
            paint.set_color(ink);
            let rect = tiny_skia::Rect::from_xywh(x, y, w, h).expect("rect");
            outline.fill_rect(rect, &paint, Transform::identity(), None);
        }
        let layer = serde_json::json!({ "effects": [{ "kind": "shadow", "x": 4, "y": 6, "color": "#0000ff" }] });
        let (left, top, out) =
            apply_layer_filters(&outline, &layer, false, &colors(), Transform::identity()).expect("painted");
        let at = |x: i32, y: i32| out.pixel((x - left) as u32, (y - top) as u32).expect("inside");
        assert_eq!((at(100, 51).red(), at(100, 51).blue()), (255, 0));
        assert_eq!((at(100, 57).red(), at(100, 57).blue()), (0, 255));
        assert_eq!(at(100, 100).alpha(), 0);

        // Chrome: 20 px of blur leave 16 % of the ink 20 px away from a straight edge.
        let mut half = Pixmap::new(400, 400).expect("pixmap");
        let rect = tiny_skia::Rect::from_xywh(0.0, 200.0, 400.0, 200.0).expect("rect");
        half.fill_rect(rect, &tiny_skia::Paint::default(), Transform::identity(), None);
        let layer = serde_json::json!({ "effects": [{ "kind": "shadow", "blur": 20 }] });
        let (left, top, out) =
            apply_layer_filters(&half, &layer, false, &colors(), Transform::identity()).expect("painted");
        let alpha = out.pixel((200 - left) as u32, (180 - top) as u32).expect("inside").alpha();
        assert!((36..=46).contains(&alpha), "{alpha}");
    }

    #[test]
    fn a_text_casts_its_own_shadow_and_hostile_numbers_do_not_hang() {
        let shadow = serde_json::json!({ "effects": [{ "kind": "shadow", "blur": 4 }] });
        assert!(has_layer_filters(&shadow, false) && !has_layer_filters(&shadow, true));
        let mut dot = Pixmap::new(20, 20).expect("pixmap");
        dot.fill(Color::BLACK);
        let layer = serde_json::json!({ "effects": [
            { "kind": "shadow", "x": 1e300, "y": -1e300, "blur": 1e300 },
            { "kind": "glow", "radius": 1e300 }, { "kind": "blur", "radius": 1e300 }] });
        let done = apply_layer_filters(&dot, &layer, false, &colors(), Transform::identity());
        assert_eq!(done.map(|(x, y, p)| (x, y, p.width())), Some((0, 0, 20)));

        for far in [1e10, -1e10] {
            let layer = serde_json::json!({ "effects": [{ "kind": "shadow", "x": far, "color": "#f00" }] });
            let (_, _, out) =
                apply_layer_filters(&dot, &layer, false, &colors(), Transform::identity()).expect("painted");
            assert_eq!(out.pixel(5, 5).map(|p| (p.red(), p.alpha())), Some((0, 255)));
        }

        // Only the first ones count: 17 blurs leave the same as 16.
        let blurs = |n: usize| {
            let effects = vec![serde_json::json!({ "kind": "blur", "radius": 1 }); n];
            let layer = serde_json::json!({ "effects": effects });
            let mut dot = Pixmap::new(60, 60).expect("pixmap");
            let rect = tiny_skia::Rect::from_xywh(25.0, 25.0, 10.0, 10.0).expect("rect");
            dot.fill_rect(rect, &tiny_skia::Paint::default(), Transform::identity(), None);
            let done = apply_layer_filters(&dot, &layer, false, &colors(), Transform::identity());
            let (left, top, out) = done.expect("painted");
            out.pixel((30 - left) as u32, (30 - top) as u32).map(|p| p.alpha())
        };
        assert_ne!(blurs(15), blurs(16));
        assert_eq!(blurs(16), blurs(17));
        assert_eq!(pixel_offset(f32::NAN), 0);
    }

    #[test]
    fn blur_survives_boxes_wider_than_the_picture() {
        let mut pm = square(5, 0.0, 5.0);
        let before = pm.data().to_vec();
        for sigma in [300.0, 1e12, f32::INFINITY, f32::NAN] {
            gaussian_blur(&mut pm, sigma);
            assert_eq!(pm.data(), before, "a flat picture stays flat at {sigma}");
        }
        let mut empty = Pixmap::new(5, 5).expect("pixmap");
        gaussian_blur(&mut empty, 10.0);
        assert!(empty.data().iter().all(|&b| b == 0));
    }
}
