// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pure-Rust separable Gaussian blur and CSS-compatible image/backdrop filters.

use serde_json::Value;
use tiny_skia::Pixmap;

/// From here three box averages are within 8/255 of the Gaussian and cost the same at any size;
/// below, the exact kernel is short.
const BOX_BLUR_FROM_SIGMA: f32 = 6.0;

/// The radius comes from the file: without a limit, a huge one would hang the reader.
const MAX_SIGMA: f32 = 500.0;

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

/// Apply OIM 2.0 `imageFiltersSchema` (`preset`, `blur`, `brightness`, `contrast`, `saturate`)
/// in-place on a premultiplied `Pixmap`.
pub fn apply_image_filters(pixmap: &mut Pixmap, filters: &Value, scale: f32) {
    let preset = filters.get("preset").and_then(Value::as_str);
    let brightness = filters
        .get("brightness")
        .and_then(Value::as_f64)
        .map(|v| v as f32);
    let contrast = filters
        .get("contrast")
        .and_then(Value::as_f64)
        .map(|v| v as f32);
    let saturate = filters
        .get("saturate")
        .and_then(Value::as_f64)
        .map(|v| v as f32);
    let blur = filters
        .get("blur")
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(0.0);

    let has_color_op =
        preset.is_some() || brightness.is_some() || contrast.is_some() || saturate.is_some();

    if has_color_op {
        for px in pixmap.data_mut().as_chunks_mut::<4>().0.iter_mut() {
            let a = px[3];
            if a == 0 {
                continue;
            }
            let af = a as f32 / 255.0;
            let mut r = (px[0] as f32 / af) / 255.0;
            let mut g = (px[1] as f32 / af) / 255.0;
            let mut b = (px[2] as f32 / af) / 255.0;

            if let Some(p) = preset {
                match p {
                    "grayscale" | "bw" | "noir" => {
                        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                        r = l;
                        g = l;
                        b = l;
                        if p == "noir" {
                            r = ((r - 0.5) * 1.3 + 0.5).clamp(0.0, 1.0);
                            g = r;
                            b = r;
                        }
                    }
                    "sepia" | "vintage" => {
                        let nr = (r * 0.393 + g * 0.769 + b * 0.189).min(1.0);
                        let ng = (r * 0.349 + g * 0.686 + b * 0.168).min(1.0);
                        let nb = (r * 0.272 + g * 0.534 + b * 0.131).min(1.0);
                        r = nr;
                        g = ng;
                        b = nb;
                    }
                    "invert" => {
                        r = 1.0 - r;
                        g = 1.0 - g;
                        b = 1.0 - b;
                    }
                    "duotone" => {
                        // Exact sRGB duotone matrix from @oim-media/scene/src/blocks/duotone.ts:
                        // shadows = #1e1b4b (0.118, 0.106, 0.294), lights = #fbbf24 (0.984, 0.749, 0.141)
                        let l = (0.33 * r + 0.33 * g + 0.33 * b).clamp(0.0, 1.0);
                        r = 0.118 + (0.984 - 0.118) * l;
                        g = 0.106 + (0.749 - 0.106) * l;
                        b = 0.294 + (0.141 - 0.294) * l;
                    }
                    _ => {}
                }
            }

            if let Some(br) = brightness {
                let f = if br > 3.0 { br / 100.0 } else { br };
                r *= f;
                g *= f;
                b *= f;
            }
            if let Some(ct) = contrast {
                let f = if ct > 3.0 { ct / 100.0 } else { ct };
                r = (r - 0.5) * f + 0.5;
                g = (g - 0.5) * f + 0.5;
                b = (b - 0.5) * f + 0.5;
            }
            if let Some(sat) = saturate {
                let f = if sat > 3.0 { sat / 100.0 } else { sat };
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = l + (r - l) * f;
                g = l + (g - l) * f;
                b = l + (b - l) * f;
            }

            let cr = r.clamp(0.0, 1.0) * af * 255.0;
            let cg = g.clamp(0.0, 1.0) * af * 255.0;
            let cb = b.clamp(0.0, 1.0) * af * 255.0;
            px[0] = cr.round().clamp(0.0, 255.0) as u8;
            px[1] = cg.round().clamp(0.0, 255.0) as u8;
            px[2] = cb.round().clamp(0.0, 255.0) as u8;
        }
    }

    if blur > 0.0 {
        gaussian_blur(pixmap, blur * scale);
    }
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
