// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pure-Rust separable Gaussian blur and CSS-compatible image/backdrop filters.

use serde_json::Value;
use tiny_skia::Pixmap;

/// Apply a separable Gaussian blur with standard deviation `sigma` (in pixels)
/// in-place on a premultiplied `RGBA8` `tiny_skia::Pixmap`.
pub fn gaussian_blur(pixmap: &mut Pixmap, sigma: f32) {
    if sigma <= 0.1 {
        return;
    }
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    if w == 0 || h == 0 {
        return;
    }

    let radius = (sigma * 3.0).ceil().clamp(1.0, 96.0) as usize;
    let mut kernel = vec![0.0f32; radius * 2 + 1];
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0f32;
    for (i, k) in kernel.iter_mut().enumerate() {
        let d = i as f32 - radius as f32;
        let v = (-d * d * inv_2s2).exp();
        *k = v;
        sum += v;
    }
    for k in &mut kernel {
        *k /= sum;
    }

    let src = pixmap.data();
    let mut tmp = vec![0.0f32; w * h * 4];

    // Horizontal pass
    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sx = (x as isize + ki as isize - radius as isize).clamp(0, (w - 1) as isize)
                    as usize;
                let idx = (row_off + sx) * 4;
                acc[0] += src[idx] as f32 * kv;
                acc[1] += src[idx + 1] as f32 * kv;
                acc[2] += src[idx + 2] as f32 * kv;
                acc[3] += src[idx + 3] as f32 * kv;
            }
            let out = (row_off + x) * 4;
            tmp[out] = acc[0];
            tmp[out + 1] = acc[1];
            tmp[out + 2] = acc[2];
            tmp[out + 3] = acc[3];
        }
    }

    // Vertical pass
    let dst = pixmap.data_mut();
    for y in 0..h {
        let row_off = y * w;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy = (y as isize + ki as isize - radius as isize).clamp(0, (h - 1) as isize)
                    as usize;
                let idx = (sy * w + x) * 4;
                acc[0] += tmp[idx] * kv;
                acc[1] += tmp[idx + 1] * kv;
                acc[2] += tmp[idx + 2] * kv;
                acc[3] += tmp[idx + 3] * kv;
            }
            let out = (row_off + x) * 4;
            dst[out] = acc[0].round().clamp(0.0, 255.0) as u8;
            dst[out + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
            dst[out + 2] = acc[2].round().clamp(0.0, 255.0) as u8;
            dst[out + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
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
