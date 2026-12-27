// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Generated backgrounds: the drawings of `@oim-media/core` (`generative/`), as the same SVG.
//! `data/generators.json` is the catalogue of the core without its labels.

use crate::color::{ColorContext, is_markup_color};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::sync::LazyLock;

/// Core's own cap: a very tall, very thin box would ask for millions of cells.
const MAX_ROWS: f64 = 400.0;

#[allow(clippy::expect_used)]
static CATALOG: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/generators.json")).expect("generators.json is valid")
});

struct Mulberry32(u32);

impl Mulberry32 {
    fn new(seed: u32) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = (self.0 ^ (self.0 >> 15)).wrapping_mul(1 | self.0);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

fn srgb_to_linear(c: f64) -> f64 {
    if c > 0.04045 {
        ((c + 0.055) / 1.055).powf(2.4)
    } else {
        c / 12.92
    }
}

fn linear_to_srgb(c: f64) -> f64 {
    let clamped = c.clamp(0.0, 1.0);
    if clamped > 0.003_130_8 {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    } else {
        12.92 * clamped
    }
}

fn hex_to_rgb(hex: &str) -> (f64, f64, f64) {
    let clean = hex.trim().trim_start_matches('#');
    let full = if clean.len() == 3 {
        let mut s = String::with_capacity(6);
        for ch in clean.chars() {
            s.push(ch);
            s.push(ch);
        }
        s
    } else {
        clean.to_string()
    };
    let num = u32::from_str_radix(&full, 16).unwrap_or(0);
    (
        ((num >> 16) & 255) as f64 / 255.0,
        ((num >> 8) & 255) as f64 / 255.0,
        (num & 255) as f64 / 255.0,
    )
}

fn rgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);
    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2118591070 * lr + 0.6806951351 * lg + 0.1074457579 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
    (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )
}

fn oklab_to_hex(l_ch: f64, a_ch: f64, b_ch: f64) -> String {
    let l_ = l_ch + 0.3963377774 * a_ch + 0.2158037573 * b_ch;
    let m_ = l_ch - 0.1055613458 * a_ch - 0.0638541728 * b_ch;
    let s_ = l_ch - 0.0894841775 * a_ch - 1.2914855480 * b_ch;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    let lr = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let lb = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
    let rb = (linear_to_srgb(lr) * 255.0).round().clamp(0.0, 255.0) as u8;
    let gb = (linear_to_srgb(lg) * 255.0).round().clamp(0.0, 255.0) as u8;
    let bb = (linear_to_srgb(lb) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{rb:02x}{gb:02x}{bb:02x}")
}

fn interpolate_oklab(c1: &str, c2: &str, t: f64) -> String {
    let ct = t.clamp(0.0, 1.0);
    let (r1, g1, b1) = hex_to_rgb(c1);
    let (r2, g2, b2) = hex_to_rgb(c2);
    let (l1, a1, bb1) = rgb_to_oklab(r1, g1, b1);
    let (l2, a2, bb2) = rgb_to_oklab(r2, g2, b2);
    oklab_to_hex(l1 + (l2 - l1) * ct, a1 + (a2 - a1) * ct, bb1 + (bb2 - bb1) * ct)
}


/// A number of the file, as `Number()` reads it.
fn number(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n: &f64| n.is_finite())
}

/// JavaScript's `Math.round`.
fn round(v: f64) -> f64 {
    (v + 0.5).floor()
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

type Pt = (f64, f64);

struct Params(Map<String, Value>);

impl Params {
    /// The generator's parameters inside their limits, over what each of its layers fixes.
    fn new(spec: &Value, layer: &Value, config: &Value) -> Self {
        let mut out = layer.get("fixed").and_then(Value::as_object).cloned().unwrap_or_default();
        for (key, rule) in spec.get("params").and_then(Value::as_object).into_iter().flatten() {
            let given = config.get("params").and_then(|p| p.get(key));
            let mut value = given.or(rule.get("default")).cloned().unwrap_or_default();
            if let (Some(min), Some(max)) = (number(rule.get("min")), number(rule.get("max")))
                && let Some(n) = number(Some(&value)).or_else(|| number(rule.get("default")))
            {
                value = n.clamp(min, max).into();
            }
            out.insert(key.clone(), value);
        }
        Self(out)
    }

    fn num(&self, key: &str, min: f64, max: f64, default: f64) -> f64 {
        number(self.0.get(key)).unwrap_or(default).clamp(min, max)
    }

    fn text(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }

    fn on(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
}

struct Stop {
    offset: f64,
    color: String,
    opacity: f64,
}

struct Ctx {
    w: f64,
    h: f64,
    bleed: f64,
    rng: Mulberry32,
    defs: String,
    ids: HashMap<String, usize>,
    stops: Vec<String>,
    mode: String,
    direction: String,
}

impl Ctx {
    fn ramp(&self, i: usize, total: usize) -> String {
        if total <= 1 {
            return self.stops[0].clone();
        }
        let mut t = i as f64 / (total - 1) as f64;
        match self.direction.as_str() {
            "reverse" => t = 1.0 - t,
            "radial" => t = (t - 0.5).abs() * 2.0,
            _ => {}
        }
        let last = self.stops.len() - 1;
        if self.mode == "monochrome" || last <= 1 {
            return interpolate_oklab(&self.stops[0], &self.stops[last], t);
        }
        let scaled = t * last as f64;
        // A ring counts one past the last colour: reversed, that is below 0 (the cast stops there).
        let at = (scaled.floor() as usize).min(last - 1);
        interpolate_oklab(&self.stops[at], &self.stops[at + 1], scaled - at as f64)
    }

    /// Write a definition once; `body` gets its id.
    fn define(&mut self, body: impl Fn(usize) -> String) -> usize {
        let key = body(0);
        let next = self.ids.len() + 1;
        if let Some(id) = self.ids.get(&key) {
            return *id;
        }
        self.ids.insert(key, next);
        self.defs.push_str(&body(next));
        next
    }

    fn gradient(&mut self, tag: &str, axis: &str, stops: &[Stop]) -> usize {
        let mut inner = String::new();
        for s in stops {
            let _ = write!(
                inner,
                r#"<stop offset="{}%" stop-color="{}" stop-opacity="{}"/>"#,
                s.offset, s.color, s.opacity
            );
        }
        self.define(|id| format!(r#"<{tag} id="d{id}" {axis}>{inner}</{tag}>"#))
    }

    fn blur(&mut self, px: f64) -> usize {
        self.define(|id| {
            format!(r#"<filter id="d{id}"><feGaussianBlur stdDeviation="{px}"/></filter>"#)
        })
    }
}

fn join(points: &[Pt]) -> String {
    let mut out = String::new();
    for (x, y) in points {
        let _ = write!(out, "{}{x} {y}", if out.is_empty() { "" } else { " L " });
    }
    out
}

fn polygon(points: &[Pt], attrs: &str) -> String {
    format!(r#"<path d="M {} Z" {attrs}/>"#, join(points))
}

fn layer_stack(p: &Params, ctx: &mut Ctx) -> String {
    let layers = p.num("layers", 1.0, 12.0, 5.0) as usize;
    let frequency = p.num("frequency", 2.0, 12.0, 4.0) as usize;
    let amplitude = p.num("amplitude", 0.0, 1.0, 0.5);
    let balance = p.num("balance", 0.0, 1.0, 0.5);
    let anchor = p.text("anchor");
    let shared = p.text("boundary") != "independent";
    let (w, h, bleed) = (ctx.w, ctx.h, ctx.bleed);

    let vertical = !matches!(anchor, "left" | "right");
    let (main, cross) = if vertical { (h, w) } else { (w, h) };
    let span = main / (layers as f64 + 1.0);
    let bias = (balance - 0.5) * cross * 0.4;

    let fronts: Vec<Vec<Pt>> = (0..layers)
        .map(|l| {
            (0..=frequency)
                .map(|f| {
                    let noise = (ctx.rng.next() - 0.5) * span * amplitude * 1.6;
                    // Not clamp: in a box under 20 units the limits cross.
                    let depth = ((l as f64 + 1.0) * span + noise).min(main - 10.0).max(10.0);
                    let along = f as f64 * (cross / frequency as f64)
                        + if f > 0 && f < frequency { bias } else { 0.0 };
                    match anchor {
                        "top" => (along, depth),
                        "left" => (depth, along),
                        "right" => (w - depth, along),
                        _ => (along, h - depth),
                    }
                })
                .collect()
        })
        .collect();

    let mut out = String::new();
    for step in 0..layers {
        let l = if shared { step } else { layers - 1 - step };
        let color = ctx.ramp(l, layers);
        let front = &fronts[l];
        let mut d = format!("M {} {}", front[0].0, front[0].1);
        for pair in front.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let _ = match p.text("interpolation") {
                "step" if vertical => write!(d, " L {bx} {ay} L {bx} {by}"),
                "step" => write!(d, " L {ax} {by} L {bx} {by}"),
                "peak" => write!(d, " L {bx} {by}"),
                "zigzag" => {
                    let push = if l % 2 == 0 { 30.0 } else { -30.0 };
                    let (px, py) = if vertical { (0.0, push) } else { (push, 0.0) };
                    write!(d, " L {} {} L {bx} {by}", (ax + bx) / 2.0 + px, (ay + by) / 2.0 + py)
                }
                _ => {
                    let cx = ax + (bx - ax) * 0.5;
                    write!(d, " C {cx} {ay}, {cx} {by}, {bx} {by}")
                }
            };
        }
        let (dx, dy) = match anchor {
            "top" => (0.0, -bleed),
            "left" => (-bleed, 0.0),
            "right" => (bleed, 0.0),
            _ => (0.0, bleed),
        };
        let back: Vec<Pt> = if shared && l > 0 {
            fronts[l - 1].iter().rev().map(|(x, y)| (x + dx, y + dy)).collect()
        } else {
            match anchor {
                "top" => vec![(w, -bleed), (0.0, -bleed)],
                "left" => vec![(-bleed, h), (-bleed, 0.0)],
                "right" => vec![(w + bleed, h), (w + bleed, 0.0)],
                _ => vec![(w, h + bleed), (0.0, h + bleed)],
            }
        };
        let _ = write!(
            out,
            r#"<path d="{d} L {} Z" fill="{color}" stroke="{color}" stroke-width="0.5" stroke-linejoin="round" stroke-linecap="round"/>"#,
            join(&back)
        );
    }
    out
}

fn scatter(p: &Params, ctx: &mut Ctx) -> String {
    let count = p.num("count", 1.0, 40.0, 3.0) as usize;
    let min = p.num("sizeMin", 10.0, f64::MAX, 60.0);
    let max = p.num("sizeMax", 10.0, f64::MAX, 180.0).max(min);
    let distance = p.num("minDistance", 0.0, f64::MAX, 40.0);
    let mut placed: Vec<(f64, f64, f64)> = Vec::new();
    for _ in 0..count * 50 {
        if placed.len() == count {
            break;
        }
        let (x, y) = (ctx.rng.next() * ctx.w, ctx.rng.next() * ctx.h);
        let r = lerp(min, max, ctx.rng.next());
        if placed.iter().all(|(a, b, s)| (x - a).hypot(y - b) >= s + r + distance) {
            placed.push((x, y, r));
        }
    }
    let mut out = String::new();
    for (i, (x, y, r)) in placed.iter().enumerate() {
        let color = ctx.ramp(i, placed.len());
        let _ = if p.text("element") == "petal" {
            write!(
                out,
                r#"<path d="M {x} {y} C {} {}, {} {y}, {x} {} Z" fill="{color}" stroke="{color}" opacity="0.85"/>"#,
                x + r,
                y - r * 1.5,
                x + r * 2.0,
                y + r * 2.0
            )
        } else {
            write!(out, r#"<circle cx="{x}" cy="{y}" r="{r}" fill="{color}" opacity="0.85"/>"#)
        };
    }
    out
}

/// A smooth closed curve through the middles of the sides of a polygon.
fn smooth(points: &[Pt]) -> String {
    let mid = |a: Pt, b: Pt| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let start = mid(points[points.len() - 1], points[0]);
    let mut d = format!("M{} {}", start.0, start.1);
    for (i, a) in points.iter().enumerate() {
        let m = mid(*a, points[(i + 1) % points.len()]);
        let _ = write!(d, "Q{} {} {} {}", a.0, a.1, m.0, m.1);
    }
    d + "Z"
}

fn blob(p: &Params, ctx: &mut Ctx) -> String {
    let count = p.num("count", 1.0, 6.0, 1.0) as usize;
    let corners = p.num("points", 5.0, 14.0, 8.0) as usize;
    let irregularity = p.num("irregularity", 0.0, 1.0, 0.5);
    let base = (ctx.w.min(ctx.h) * 0.45).max(100.0);
    let (tx, ty) = match p.text("anchor") {
        "corner-tl" => (0.0, 0.0),
        "corner-tr" => (ctx.w, 0.0),
        "corner-bl" => (0.0, ctx.h),
        "corner-br" => (ctx.w, ctx.h),
        _ => (ctx.w / 2.0, ctx.h / 2.0),
    };
    let mut out = String::new();
    for b in 0..count {
        let size = base * (1.0 - b as f64 * 0.15);
        let points: Vec<Pt> = (0..corners)
            .map(|i| {
                let angle = i as f64 * (TAU / corners as f64);
                let r = (size + (ctx.rng.next() - 0.5) * size * irregularity).max(20.0);
                (angle.cos() * r, angle.sin() * r)
            })
            .collect();
        // Core starts at the first corner, not at a middle.
        let d = smooth(&points);
        let d = format!("M{} {}{}", points[0].0, points[0].1, &d[d.find('Q').unwrap_or(0)..]);
        let _ = write!(
            out,
            r#"<g transform="translate({tx}, {ty})"><path d="{d}" fill="{}" opacity="{}"/></g>"#,
            ctx.ramp(b, count),
            0.9 - b as f64 * 0.1
        );
    }
    out
}

fn mesh(p: &Params, ctx: &mut Ctx) -> String {
    let cols = p.num("resolution", 3.0, 20.0, 8.0) as usize;
    let distortion = p.num("distortion", 0.0, 1.0, 0.6);
    let border = p.num("borderWidth", 0.0, 4.0, 0.5);
    let rows = round(cols as f64 * (ctx.h / ctx.w)).clamp(3.0, MAX_ROWS) as usize;
    let (sx, sy) = (ctx.w / cols as f64, ctx.h / rows as f64);
    let mut grid = Vec::with_capacity(rows + 1);
    for r in 0..=rows {
        let mut row: Vec<Pt> = Vec::with_capacity(cols + 1);
        for c in 0..=cols {
            let (mut x, mut y) = (c as f64 * sx, r as f64 * sy);
            if r > 0 && r < rows && c > 0 && c < cols {
                x += (ctx.rng.next() - 0.5) * sx * distortion;
                y += (ctx.rng.next() - 0.5) * sy * distortion;
            }
            row.push((x, y));
        }
        grid.push(row);
    }
    let total = rows * cols * 2;
    let mut out = String::new();
    for r in 0..rows {
        for c in 0..cols {
            let at = (r * cols + c) * 2;
            let (a, b) = (grid[r][c], grid[r][c + 1]);
            let (d, e) = (grid[r + 1][c], grid[r + 1][c + 1]);
            let color = ctx.ramp(at, total);
            let stroke = if border > 0.0 {
                format!(r#" stroke="{color}" stroke-width="{border}" stroke-linejoin="bevel""#)
            } else {
                String::new()
            };
            out += &polygon(&[a, b, d], &format!(r#"fill="{color}"{stroke}"#));
            out += &polygon(&[b, e, d], &format!(r#"fill="{}"{stroke}"#, ctx.ramp(at + 1, total)));
        }
    }
    out
}

fn radial(p: &Params, ctx: &mut Ctx) -> String {
    let count = p.num("count", 3.0, 48.0, 16.0) as usize;
    let distortion = p.num("distortion", 0.0, 1.0, 0.0);
    let (cx, cy) = (ctx.w / 2.0, ctx.h / 2.0);
    let mut out = String::new();
    if p.text("kind") == "rays" {
        let step = TAU / count as f64;
        let reach = ctx.w.hypot(ctx.h);
        for i in 0..count {
            let point = |angle: f64| (cx + angle.cos() * reach, cy + angle.sin() * reach);
            let ray = [(cx, cy), point(i as f64 * step), point((i as f64 + 0.5) * step)];
            out += &polygon(&ray, &format!(r#"fill="{}" opacity="0.85""#, ctx.ramp(i, count)));
        }
    } else {
        let reach = cx.hypot(cy);
        for i in (1..=count).rev() {
            let r = reach * (i as f64 / count as f64).powf(1.2);
            let color = ctx.ramp(i, count);
            if distortion > 0.0 {
                let ring: Vec<Pt> = (0..12)
                    .map(|k| {
                        let (sin, cos) = (k as f64 * (TAU / 12.0)).sin_cos();
                        let r = r + (ctx.rng.next() - 0.5) * r * distortion * 0.3;
                        (cx + cos * r, cy + sin * r)
                    })
                    .collect();
                out += &polygon(&ring, &format!(r#"fill="{color}" opacity="0.85""#));
                continue;
            }
            let _ = write!(
                out,
                r#"<circle cx="{cx}" cy="{cy}" r="{r}" fill="{color}" opacity="0.85"/>"#
            );
        }
    }
    out
}

fn axis(x1: f64, y1: f64, x2: f64, y2: f64) -> String {
    format!(r#"x1="{x1}%" y1="{y1}%" x2="{x2}%" y2="{y2}%""#)
}

fn gradient(p: &Params, ctx: &mut Ctx) -> String {
    let stop = |offset, color| Stop { offset, color, opacity: 1.0 };
    let soft = round(p.num("softness", 0.0, 1.0, 0.8) * 100.0);
    let stops = [stop(0.0, ctx.ramp(0, 2)), stop(soft, ctx.ramp(1, 2))];
    let id = if p.text("kind") == "radial" {
        ctx.gradient("radialGradient", r#"cx="50%" cy="50%" r="70%""#, &stops)
    } else {
        let (sin, cos) = (p.num("angle", 0.0, 360.0, 135.0) * PI / 180.0).sin_cos();
        let at = |v: f64| round(50.0 + v * 50.0);
        ctx.gradient("linearGradient", &axis(at(-cos), at(-sin), at(cos), at(sin)), &stops)
    };
    format!(r#"<rect width="{}" height="{}" fill="url(#d{id})"/>"#, ctx.w, ctx.h)
}

fn iso_grid(p: &Params, ctx: &mut Ctx) -> String {
    let cols = p.num("cols", 4.0, 20.0, 8.0) as usize;
    let extrude = p.num("extrude", 0.0, 1.0, 0.6);
    let rows = round(cols as f64 * (ctx.h / ctx.w)).clamp(3.0, MAX_ROWS) as usize;
    let (sx, sy) = (ctx.w / cols as f64, ctx.h / rows as f64);
    let (start, end) = (ctx.ramp(0, 2), ctx.ramp(1, 2));
    let stops = [
        Stop { offset: 0.0, color: start, opacity: 1.0 },
        Stop { offset: 100.0, color: end.clone(), opacity: 1.0 },
    ];
    let id = ctx.gradient("linearGradient", &axis(0.0, 0.0, 100.0, 100.0), &stops);
    let mut out = String::new();
    for r in 0..rows {
        for c in 0..cols {
            let face = ctx.ramp(r * cols + c, rows * cols);
            let (x, y) = (c as f64 * sx, r as f64 * sy);
            let e = (0.2 + ctx.rng.next() * 0.8) * 24.0 * extrude;
            let cell = format!(r#"<rect x="{x}" y="{y}" width="{sx}" height="{sy}" stroke="{end}""#);
            if p.on("hollow") {
                let inset = sx * 0.2;
                let _ = write!(out, r#"{cell} fill="none"/>"#);
                // A cell too flat for its frame has no inside.
                if sy > inset * 2.0 {
                    let _ = write!(
                        out,
                        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{face}" opacity="0.65"/>"#,
                        x + inset,
                        y + inset,
                        sx - inset * 2.0,
                        sy - inset * 2.0
                    );
                }
            } else {
                let _ = write!(out, r#"{cell} fill="url(#d{id})"/>"#);
                let top = [(x, y), (x + e, y - e), (x + sx + e, y - e), (x + sx, y)];
                out += &polygon(&top, &format!(r#"fill="{face}" opacity="0.75""#));
                let side = [(x + sx, y), (x + sx + e, y - e), (x + sx + e, y + sy - e), (x + sx, y + sy)];
                out += &polygon(&side, r##"fill="#000000" opacity="0.35""##);
            }
        }
    }
    out
}

fn field(p: &Params, ctx: &mut Ctx) -> String {
    let (w, h) = (ctx.w, ctx.h);
    let bands = round(p.num("bands", 3.0, 12.0, 8.0)) as usize;
    let blur = p.num("blur", 0.0, 80.0, 32.0) * w / 1080.0;
    let spread = p.num("spread", 0.0, 1.0, 0.9);
    let o = 2.0 * blur;
    let anchor = p.text("anchor");
    let (along, deep) = if matches!(anchor, "left" | "right") { (h, w) } else { (w, h) };
    // From (along the anchored edge, depth into the canvas) to the canvas.
    let place = |(u, v): Pt| match anchor {
        "top" => (u, v),
        "left" => (v, u),
        "right" => (w - v, u),
        _ => (u, h - v),
    };
    let circle = |cx: f64, cy: f64, r: f64| {
        let (a, b) = (cx - r, cx + r);
        format!("M{a} {cy}A{r} {r} 0 1 0 {b} {cy}A{r} {r} 0 1 0 {a} {cy}Z")
    };
    let mut paths = String::new();
    for i in 0..bands {
        let t = i as f64 / bands as f64;
        let shrink = |max: f64| lerp(max, max * (1.0 - spread), t);
        let d = match p.text("kind") {
            // The outermost band is the whole canvas: an outline would leave the corners bare.
            _ if i == 0 => format!("M{0} {0}H{1}V{2}H{0}Z", -o, w + o, h + o),
            "waves" => {
                let frequency = p.num("frequency", 1.0, 8.0, 2.0);
                let amplitude = p.num("amplitude", 0.0, 1.0, 0.3) * deep / bands as f64;
                let depth = (deep + o) * (1.0 - t * spread);
                let phase = ctx.rng.next() * TAU;
                let mut points = vec![(-o, -o)];
                points.extend((0..=32).map(|s| {
                    let u = lerp(-o, along + o, s as f64 / 32.0);
                    (u, depth + amplitude * ((u / along) * frequency * TAU + phase).sin())
                }));
                points.push((along + o, -o));
                format!("M{}Z", join(&points.into_iter().map(place).collect::<Vec<_>>()))
            }
            "blobs" => {
                let wobble = p.num("wobble", 0.0, 1.0, 0.4);
                let r = shrink((w.hypot(h) / 2.0 + o) * (1.0 + wobble / 2.0));
                let points: Vec<Pt> = (0..8)
                    .map(|k| {
                        let (sin, cos) = (k as f64 / 8.0 * TAU).sin_cos();
                        let rr = r * (1.0 + (ctx.rng.next() - 0.5) * wobble * 0.5);
                        (w / 2.0 + cos * rr, h / 2.0 + sin * rr)
                    })
                    .collect();
                smooth(&points)
            }
            "fan" => {
                let blades = round(p.num("count", 3.0, 16.0, 7.0)) as usize * 2;
                let r = shrink(along.hypot(deep) + o);
                let mut points = vec![(along / 2.0, -o)];
                points.extend((0..=blades).map(|k| {
                    let (sin, cos) = (PI * (k as f64 / blades as f64)).sin_cos();
                    let rr = if k % 2 == 1 { r } else { r * 0.75 };
                    (along / 2.0 - cos * rr, sin * rr - o)
                }));
                format!("M{}Z", join(&points.into_iter().map(place).collect::<Vec<_>>()))
            }
            "portal" => {
                let inset = lerp(-o, p.num("inset", 0.0, 1.0, 0.8) * spread * w.min(h) / 2.0, t);
                let (x1, y1) = (w - inset, h - inset);
                let side = (x1 - inset).min(y1 - inset);
                let r = (p.num("radius", 0.0, 1.0, 0.5) * side).min(side / 2.0);
                let turn = format!("A{r} {r} 0 0 1");
                format!(
                    "M{} {inset}H{}{turn} {x1} {}V{}{turn} {} {y1}H{}{turn} {inset} {}V{}{turn} {} {inset}Z",
                    inset + r,
                    x1 - r,
                    inset + r,
                    y1 - r,
                    x1 - r,
                    inset + r,
                    y1 - r,
                    inset + r,
                    inset + r
                )
            }
            _ => {
                let cx = p.num("centerX", 0.0, 1.0, 0.5) * w;
                let cy = p.num("centerY", 0.0, 1.0, 0.5) * h;
                circle(cx, cy, shrink(cx.max(w - cx).hypot(cy.max(h - cy)) + o))
            }
        };
        let _ = write!(paths, r#"<path d="{d}" fill="{}"/>"#, ctx.ramp(i, bands));
    }
    if blur <= 0.0 {
        return paths;
    }
    let id = ctx.blur(blur);
    format!(r#"<g filter="url(#d{id})">{paths}</g>"#)
}

fn bar_stops(colors: &[String], share: f64, center: bool) -> Vec<Stop> {
    let last = (colors.len() - 1) as f64;
    let tenth = |v: f64| round(v * 10.0) / 10.0;
    let stop = |offset: f64, at: usize, clear: bool| Stop {
        offset,
        color: colors[at].clone(),
        opacity: if clear { 0.0 } else { 1.0 },
    };
    let mut out = Vec::new();
    if center {
        let half = (share * 0.5).clamp(0.05, 0.5);
        let start = tenth((0.5 - half) * 100.0);
        let end = tenth((0.5 + half) * 100.0);
        if start > 0.0 {
            out.push(stop(0.0, 0, true));
        }
        for s in 0..colors.len() {
            out.push(stop(tenth(start + s as f64 / last * half * 100.0), s, s == 0 && start > 0.0));
        }
        for s in (0..colors.len() - 1).rev() {
            let t = (last - s as f64) / last;
            out.push(stop(tenth(50.0 + t * half * 100.0), s, s == 0 && end < 100.0));
        }
        if end < 100.0 {
            out.push(stop(100.0, 0, true));
        }
        return out;
    }
    let start = tenth((1.0 - share.clamp(0.08, 1.0)) * 100.0);
    // The empty part of each bar is clear, so the background shows through.
    if start > 0.0 {
        out.push(stop(0.0, 0, true));
    }
    for s in 0..colors.len() {
        out.push(stop(tenth(start + s as f64 / last * (100.0 - start)), s, s == 0 && start > 0.0));
    }
    out
}

fn bars(p: &Params, ctx: &mut Ctx) -> String {
    const SAMPLES: usize = 6;
    let (w, h) = (ctx.w, ctx.h);
    let envelope = p.text("envelope");
    let vertical = p.text("orientation") != "horizontal";
    let anchor = p.text("anchor");
    let count = round(p.num("count", 4.0, 32.0, 12.0)) as usize;
    let spread = p.num("spread", -1.0, 1.0, 0.65);
    let gap = p.num("gap", 0.0, 0.4, 0.0);
    let blur = p.num("softness", 0.0, 40.0, 0.0) * w.min(h) / 1080.0;
    let pad = (blur * 2.0).ceil();
    let colors: Vec<String> = (0..SAMPLES).map(|s| ctx.ramp(s, SAMPLES)).collect();
    let strength = spread.abs();
    let reversed = p.on("flip") != (spread < 0.0);
    let axis = match (vertical, anchor == "start") {
        (true, true) => axis(0.0, 100.0, 0.0, 0.0),
        (true, false) => axis(0.0, 0.0, 0.0, 100.0),
        (false, true) => axis(100.0, 0.0, 0.0, 0.0),
        (false, false) => axis(0.0, 0.0, 100.0, 0.0),
    };
    let step = (if vertical { w } else { h } + pad * 2.0) / count as f64;
    let thick = step * (1.0 - gap);
    // Without a gap, bars overlap a little: no seam between neighbours.
    let seam = if gap == 0.0 { 0.6 } else { 0.0 };
    let mut out = String::new();
    for i in 0..count {
        let raw = i as f64 / (count - 1) as f64;
        let u = if reversed { 1.0 - raw } else { raw };
        let random = ctx.rng.next();
        let e = match envelope {
            "crest" => 1.0 - (2.0 * u - 1.0).abs(),
            "valley" => (2.0 * u - 1.0).abs(),
            "wave" => 0.5 + 0.5 * (u * TAU - PI / 2.0).sin(),
            "pulse" => 0.15 + 0.85 * random,
            _ => u,
        };
        let share = if envelope == "flat" {
            lerp(1.0, 0.55, strength * 0.4)
        } else {
            lerp(1.0 - strength * 0.8, 1.0, e)
        };
        let stops = bar_stops(&colors, share, anchor == "center");
        let id = ctx.gradient("linearGradient", &axis, &stops);
        let at = i as f64 * step + (step - thick) / 2.0 - pad;
        let size = thick + if i < count - 1 { seam } else { 0.0 };
        let (x, y, bw, bh) = if vertical {
            (at, -pad, size, h + ctx.bleed + pad * 2.0)
        } else {
            (-pad, at, w + pad * 2.0, size)
        };
        let _ = write!(
            out,
            r#"<rect x="{x}" y="{y}" width="{bw}" height="{bh}" fill="url(#d{id})"/>"#
        );
    }
    if blur <= 0.0 {
        return out;
    }
    let id = ctx.blur(blur);
    format!(r#"<g filter="url(#d{id})">{out}</g>"#)
}

/// The drawing of a `generative` fill for a box of `w` by `h`, as SVG. It is one unit taller than
/// the box, as the core's: the caller centres it.
pub fn generative_svg(config: &Value, colors: &ColorContext, w: f32, h: f32) -> String {
    let id = config.get("generatorId").and_then(Value::as_str).unwrap_or("");
    let spec = CATALOG.get(id).unwrap_or(&CATALOG["stacked-waves"]);
    let given = config.get("colors");
    let color_field = |key: &str| {
        given.and_then(|c| c.get(key)).or_else(|| spec.get("colors")?.get(key))
    };
    // A colour reaches the markup: only what reads as one gets there.
    let safe = |v: &Value| {
        colors.resolve_str(v).filter(|s| is_markup_color(s)).map(ToString::to_string)
    };
    let mut stops: Vec<String> = color_field("stops")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(safe).collect())
        .unwrap_or_default();
    if stops.is_empty() {
        stops = vec!["#3b82f6".into(), "#0f172a".into()];
    }
    let word = |key: &str, default: &str| {
        color_field(key).and_then(Value::as_str).unwrap_or(default).to_string()
    };
    let seed = number(config.get("seed")).filter(|s| *s != 0.0).unwrap_or(42.0);
    let mut ctx = Ctx {
        w: w as f64,
        h: h as f64,
        bleed: 1.0,
        rng: Mulberry32::new(seed as i64 as u32),
        defs: String::new(),
        ids: HashMap::new(),
        stops,
        mode: word("mode", "monochrome"),
        direction: word("direction", "forward"),
    };

    let mut body = String::new();
    if given.and_then(|c| c.get("backgroundVisible")).and_then(Value::as_bool) != Some(false)
        && let Some(bg) = given.and_then(|c| c.get("background")).and_then(safe)
    {
        let _ = write!(body, r#"<rect width="100%" height="100%" fill="{bg}"/>"#);
    }
    for layer in spec["layers"].as_array().into_iter().flatten() {
        let p = Params::new(spec, layer, config);
        let marks = match layer["primitive"].as_str() {
            Some("scatter") => scatter(&p, &mut ctx),
            Some("blob") => blob(&p, &mut ctx),
            Some("mesh") => mesh(&p, &mut ctx),
            Some("radial") => radial(&p, &mut ctx),
            Some("gradient") => gradient(&p, &mut ctx),
            Some("iso-grid") => iso_grid(&p, &mut ctx),
            Some("field") => field(&p, &mut ctx),
            Some("bars") => bars(&p, &mut ctx),
            _ => layer_stack(&p, &mut ctx),
        };
        let mut attrs = String::new();
        if let Some(blend) = layer["blend"].as_str() {
            let _ = write!(attrs, r#" style="mix-blend-mode:{blend}""#);
        }
        if let Some(opacity) = layer["opacity"].as_f64() {
            let _ = write!(attrs, r#" opacity="{opacity}""#);
        }
        if let Some(px) = layer["blur"].as_f64() {
            let _ = write!(attrs, r#" filter="url(#d{})""#, ctx.blur(px));
        }
        let _ = write!(body, "<g{attrs}>{marks}</g>");
    }
    if let Some(grain) = spec["grain"].as_f64() {
        ctx.defs += r#"<filter id="noise"><feTurbulence type="fractalNoise" baseFrequency="0.8" numOctaves="3"/></filter><pattern id="grain" width="128" height="128" patternUnits="userSpaceOnUse"><rect width="128" height="128" filter="url(#noise)"/></pattern>"#;
        let _ = write!(body, r#"<rect width="100%" height="100%" fill="url(#grain)" opacity="{grain}"/>"#);
    }
    let tall = ctx.h + ctx.bleed;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{tall}" viewBox="0 0 {w} {tall}"><defs>{}</defs>{body}</svg>"#,
        ctx.defs
    )
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use resvg::usvg::roxmltree::{Document, Node};

    /// The box of the points and control points of a mark, moved by its group.
    fn box_of(node: Node<'_, '_>) -> [f64; 4] {
        let n = |k: &str| node.attribute(k).map_or(0.0, |v| v.parse::<f64>().unwrap());
        let mut pts: Vec<Pt> = Vec::new();
        match node.tag_name().name() {
            "circle" => {
                pts.push((n("cx") - n("r"), n("cy") - n("r")));
                pts.push((n("cx") + n("r"), n("cy") + n("r")));
            }
            "rect" => {
                pts.push((n("x"), n("y")));
                pts.push((n("x") + n("width"), n("y") + n("height")));
            }
            _ => {
                let d = node.attribute("d").unwrap();
                let (mut x, mut y) = (0.0, 0.0);
                for (at, cmd) in d.match_indices(|c: char| "MLHVCQA".contains(c)) {
                    let rest = &d[at + 1..];
                    let end = rest.find(|c: char| c.is_ascii_uppercase()).unwrap_or(rest.len());
                    let v: Vec<f64> = rest[..end]
                        .split([' ', ','])
                        .filter(|s| !s.is_empty())
                        .map(|s| s.parse().unwrap())
                        .collect();
                    match cmd {
                        "H" => x = v[0],
                        "V" => y = v[0],
                        "A" => {
                            if v[3] == 1.0 {
                                pts.extend([(x, y - v[0]), (x, y + v[0])]);
                            }
                            (x, y) = (v[5], v[6]);
                        }
                        _ => {
                            pts.extend(v.chunks(2).map(|p| (p[0], p[1])));
                            (x, y) = *pts.last().unwrap();
                        }
                    }
                    pts.push((x, y));
                }
            }
        }
        let moved = node.parent().and_then(|g| g.attribute("transform")).map_or((0.0, 0.0), |t| {
            let (a, b) = t["translate(".len()..t.len() - 1].split_once(", ").unwrap();
            (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap())
        });
        let edge = |pick: fn(f64, f64) -> f64, of: fn(&Pt) -> f64, start| {
            pts.iter().map(of).fold(start, pick)
        };
        [
            edge(f64::min, |p| p.0, f64::MAX) + moved.0,
            edge(f64::min, |p| p.1, f64::MAX) + moved.1,
            edge(f64::max, |p| p.0, f64::MIN) + moved.0,
            edge(f64::max, |p| p.1, f64::MIN) + moved.1,
        ]
    }

    fn close(a: f64, b: f64, by: f64, what: &str) {
        assert!((a - b).abs() <= by, "{what}: {a} is not {b}");
    }

    #[test]
    fn draws_what_the_cases_shared_with_the_other_players_say() {
        let cases: Value =
            serde_json::from_str(include_str!("../tests/data/generative-cases.json")).unwrap();
        let (w, h) = (cases["width"].as_f64().unwrap(), cases["height"].as_f64().unwrap());
        let colors = ColorContext::from_document(&Value::Null, None);
        for case in cases["cases"].as_array().unwrap() {
            let name = case["config"].to_string();
            let svg = generative_svg(&case["config"], &colors, w as f32, h as f32);
            let doc = Document::parse(&svg).unwrap();
            let by_id = |url: &str| {
                let id = &url["url(#".len()..url.len() - 1];
                doc.descendants().find(|n| n.attribute("id") == Some(id)).unwrap()
            };
            let layers: Vec<Node<'_, '_>> =
                doc.root_element().children().filter(|n| n.has_tag_name("g")).collect();
            let expected = case["layers"].as_array().unwrap();
            assert_eq!(layers.len(), expected.len(), "{name}");
            for (layer, want) in layers.iter().zip(expected) {
                let style = layer.attribute("style").and_then(|s| s.split(':').nth(1));
                assert_eq!(style, want["blend"].as_str(), "{name}");
                assert_eq!(number(layer.attribute("opacity").map(Value::from).as_ref()), want["opacity"].as_f64(), "{name}");
                let blur = layer.descendants().find_map(|n| n.attribute("filter")).map(|f| {
                    by_id(f).first_child().unwrap().attribute("stdDeviation").unwrap().parse::<f64>().unwrap()
                });
                close(blur.unwrap_or(0.0), want["blur"].as_f64().unwrap_or(0.0), 0.051, &name);

                let mut marks: Vec<Node<'_, '_>> =
                    layer.descendants().filter(|n| n.attribute("fill").is_some()).collect();
                assert_eq!(marks.len() as u64, want["count"].as_u64().unwrap(), "{name}");
                if marks.len() > 10 {
                    marks.drain(5..marks.len() - 5);
                }
                for (mark, want) in marks.iter().zip(want["marks"].as_array().unwrap()) {
                    for (got, want) in box_of(*mark).iter().zip(want["box"].as_array().unwrap()) {
                        close(*got, want.as_f64().unwrap(), 0.06, &name);
                    }
                    let alpha = mark.attribute("opacity").map_or(1.0, |v| v.parse().unwrap());
                    close(alpha, want["alpha"].as_f64().unwrap_or(1.0), 1e-9, &name);
                    assert_eq!(mark.attribute("stroke").map(str::to_lowercase).as_deref(), want["stroke"].as_str().map(str::to_lowercase).as_deref(), "{name}");
                    let fill = mark.attribute("fill").unwrap();
                    match &want["fill"] {
                        Value::Null => assert_eq!(fill, "none", "{name}"),
                        Value::String(color) => assert!(fill.eq_ignore_ascii_case(color), "{name}: {fill} {color}"),
                        ramp => {
                            let node = by_id(fill);
                            let keys: &[&str] = if ramp["kind"] == "linear" { &["x1", "y1", "x2", "y2"] } else { &["cx", "cy", "r"] };
                            for (key, want) in keys.iter().zip(ramp["axis"].as_array().unwrap()) {
                                let got = node.attribute(*key).unwrap().trim_end_matches('%').parse().unwrap();
                                close(got, want.as_f64().unwrap(), 1e-9, &name);
                            }
                            let stops: Vec<_> = node.children().collect();
                            assert_eq!(stops.len(), ramp["stops"].as_array().unwrap().len(), "{name}");
                            for (stop, want) in stops.iter().zip(ramp["stops"].as_array().unwrap()) {
                                let at = stop.attribute("offset").unwrap().trim_end_matches('%').parse().unwrap();
                                close(at, want[0].as_f64().unwrap(), 1e-9, &name);
                                assert!(stop.attribute("stop-color").unwrap().eq_ignore_ascii_case(want[1].as_str().unwrap()), "{name}");
                                close(stop.attribute("stop-opacity").unwrap().parse().unwrap(), want[2].as_f64().unwrap(), 1e-9, &name);
                            }
                        }
                    }
                }
            }
            assert_eq!(svg.contains("url(#grain)"), case.get("grain").is_some(), "{name}");
        }
    }

    /// The shared cases leave the waves out: these come from the core, made with a script.
    #[test]
    fn waves_peaks_and_steps_are_the_core_s() {
        let cases: Value =
            serde_json::from_str(include_str!("../tests/data/layer-stack-cases.json")).unwrap();
        let colors = ColorContext::from_document(&Value::Null, None);
        for case in cases.as_array().unwrap() {
            let svg = generative_svg(&case["config"], &colors, 200.0, 300.0);
            let doc = Document::parse(&svg).unwrap();
            let got: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("path")).collect();
            let want = case["paths"].as_array().unwrap();
            assert_eq!(got.len(), want.len());
            for (path, want) in got.iter().zip(want) {
                assert_eq!(path.attribute("fill"), want[0].as_str());
                let words = |d: &str| -> Vec<String> {
                    d.split([' ', ',']).filter(|w| !w.is_empty()).map(Into::into).collect()
                };
                let (a, b) = (words(path.attribute("d").unwrap()), words(want[1].as_str().unwrap()));
                assert_eq!(a.len(), b.len(), "{}", case["config"]);
                for (a, b) in a.iter().zip(&b) {
                    match (a.parse::<f64>(), b.parse::<f64>()) {
                        (Ok(x), Ok(y)) => close(x, y, 0.006, &case["config"].to_string()),
                        _ => assert_eq!(a, b),
                    }
                }
            }
        }
    }

    #[test]
    fn hostile_values_neither_hang_nor_leave_the_markup() {
        let colors = ColorContext::from_document(&Value::Null, None);
        for id in CATALOG.as_object().unwrap().keys() {
            let config = serde_json::json!({
                "generatorId": id, "seed": -1e300,
                "params": { "count": 1e300, "layers": "x", "cols": -5, "sizeMin": 1e300 },
                "colors": { "stops": ["\"/><image href=\"a"], "background": "rgba(0,0,0,1,\"/><image/>)" },
            });
            for (w, h) in [(1.0, 100_000.0), (100_000.0, 1.0)] {
                let svg = generative_svg(&config, &colors, w, h);
                assert!(!svg.contains("image"));
                assert!(Document::parse(&svg).is_ok(), "{id}");
            }
        }
    }
}
