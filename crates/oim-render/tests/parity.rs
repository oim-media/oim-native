// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Renders every canonical vector and compares it with the picture of the web player.
//! `tests/vectors` is a copy of `packages/spec/vectors-2` of github.com/oim-media/oim, and
//! `tests/vectors/tampered` of the files of its `vectors-tampered` that must be refused.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oim_render::{OimDocument, RenderOptions};
use std::path::{Path, PathBuf};
use tiny_skia::Pixmap;

/// Per cent of the picture that may differ from the web.
const MAX_DIFF: f64 = 1.5;

/// Vectors this renderer does not paint right yet, with the difference they have today.
/// Lower a figure when a fix brings it down; take the line out when it fits in `MAX_DIFF`.
const KNOWN_GAPS: &[(&str, f64)] = &[
    ("text-decorations", 3.0),
    ("svg-path-dash", 2.5),
    ("svg-path-dash-zero", 6.0),
    ("pattern-spread", 14.0),
    ("svg-fill-gradient", 20.0),
];

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors")
}

/// Average colour over white of the 5 x 5 pixels around each one: glyph edges that fall
/// half a pixel apart do not count as a difference.
fn soft_channels(rgba: &[u8], w: usize, h: usize) -> Vec<[f64; 3]> {
    let on_white = |i: usize, c: usize| {
        let a = rgba[i * 4 + 3] as f64 / 255.0;
        rgba[i * 4 + c] as f64 * a + 255.0 * (1.0 - a)
    };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0; 3];
            for dy in 0..5 {
                for dx in 0..5 {
                    let sy = (y + dy).saturating_sub(2).min(h - 1);
                    let sx = (x + dx).saturating_sub(2).min(w - 1);
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += on_white(sy * w + sx, c) / 25.0;
                    }
                }
            }
            out.push(sum);
        }
    }
    out
}

fn diff_percent(a: &[u8], b: &[u8], w: usize, h: usize) -> f64 {
    let (a, b) = (soft_channels(a, w, h), soft_channels(b, w, h));
    let far = a
        .iter()
        .zip(&b)
        .filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| (x - y).abs() > 24.0));
    100.0 * far.count() as f64 / (w * h) as f64
}

#[test]
fn canonical_vectors_look_like_the_web() {
    let mut seen = 0;
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(vectors()).unwrap().flatten() {
        let file = entry.file_name().into_string().unwrap();
        let Some(name) = file.strip_suffix(".oim.png") else {
            continue;
        };
        seen += 1;
        let golden = vectors().join(format!("golden/{name}.web.png"));
        let golden = Pixmap::load_png(&golden).expect("golden");
        let bytes = std::fs::read(entry.path()).unwrap();
        let doc = OimDocument::from_bytes(&bytes).expect(name);
        let image = doc
            .render(&RenderOptions {
                width: Some(golden.width()),
                height: Some(golden.height()),
                letterbox: true,
                ..Default::default()
            })
            .expect(name);
        let golden_rgba: Vec<u8> = golden
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let (w, h) = (golden.width() as usize, golden.height() as usize);
        let diff = diff_percent(&image.rgba, &golden_rgba, w, h);
        let allowed = KNOWN_GAPS
            .iter()
            .find(|(gap, _)| *gap == name)
            .map_or(MAX_DIFF, |(_, max)| *max);
        println!("{diff:6.2} % {name}");
        if diff > allowed {
            wrong.push(format!("{name}: {diff:.2} % differs, {allowed} % allowed"));
        }
    }
    assert!(seen >= 54, "only {seen} vectors found");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
