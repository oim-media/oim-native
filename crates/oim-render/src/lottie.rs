// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! The animated icons of a `lottie` layer: shape layers with paths, strokes, fills and trims.
//! shortcut: a file with anything else (masks, precomps, gradients, expressions) is not painted at
//! all, add a Lottie library when works bring more than the icons of the editor.

use crate::animate::cubic_bezier;
use base64::Engine as _;
use serde_json::Value;
use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint,
    Stroke, StrokeDash, Transform,
};

/// The most curves an icon may paint, counted once per stroke or fill that draws them: the icons
/// of the editor have a few hundred.
const MAX_CURVES: usize = 20_000;
/// What a stroke or a fill counts for besides its curves, as each one may cover the whole icon.
const STYLE_COST: usize = 32;

/// Paint the icon in a box of that size. Without a time it rests on its middle frame, as the web
/// does: most start empty.
pub fn render_lottie_layer(
    pixmap: &mut Pixmap,
    layer: &Value,
    (w, h): (f32, f32),
    transform: Transform,
    opacity: f32,
    time_ms: Option<f64>,
) -> Option<()> {
    let lottie = layer.get("lottie")?;
    let data = parse(lottie.get("src")?.as_str()?)?;
    let (start, end) = (number(&data, "ip")?, number(&data, "op")?);
    let total = end - start;
    let (iw, ih) = (number(&data, "w")? as f32, number(&data, "h")? as f32);
    if total.is_nan() || total <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return None;
    }
    let frame = match time_ms {
        None => ((total - 1.0) / 2.0).floor().max(0.0),
        Some(t) => {
            let at = (t / 1000.0 * number(&data, "fr")?).max(0.0);
            let looped = lottie.get("loop").and_then(Value::as_bool).unwrap_or(true);
            if looped { at.rem_euclid(total) } else { at.min(total - 0.001) }
        }
    };

    // No sharper than the picture it goes in.
    let most = pixmap.width().max(pixmap.height()).min(4096) as f32;
    let side = |size: f32, a: f32, b: f32| (size * a.hypot(b)).ceil().clamp(1.0, most);
    let (pw, ph) = (side(w, transform.sx, transform.ky), side(h, transform.kx, transform.sy));
    let mut icon = Pixmap::new(pw as u32, ph as u32)?;
    // Whole and centred in its box, in canvas units, and from there to pixels.
    let fit = (w / iw).min(h / ih);
    let root = Transform::from_scale(pw / w, ph / h)
        .pre_translate((w - iw * fit) * 0.5, (h - ih * fit) * 0.5)
        .pre_scale(fit, fit);
    let mut left = MAX_CURVES;
    for part in data.get("layers")?.as_array()?.iter().rev() {
        paint_layer(&mut icon, part, start + frame, root, &mut left)?;
    }
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let place = transform.pre_scale(w / pw, h / ph);
    pixmap.draw_pixmap(0, 0, icon.as_ref(), &paint, place, None);
    Some(())
}

/// Only what the file carries: a reader never loads a Lottie from an address.
fn parse(src: &str) -> Option<Value> {
    let src = src.trim();
    if let Some(data) = src.strip_prefix("data:application/json;base64,") {
        let raw = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
        return serde_json::from_slice(&raw).ok();
    }
    serde_json::from_str(src).ok()
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64()
}

fn paint_layer(
    icon: &mut Pixmap,
    layer: &Value,
    frame: f64,
    root: Transform,
    left: &mut usize,
) -> Option<()> {
    let is = |key, value| layer.get(key).is_none_or(|v| v.as_f64() == Some(value));
    let extras = ["parent", "masksProperties", "ef", "tt", "tm", "sy"];
    if layer.get("ty")?.as_f64() != Some(4.0)
        || !(is("ddd", 0.0) && is("ao", 0.0) && is("sr", 1.0) && is("bm", 0.0))
        || extras.iter().any(|key| layer.get(*key).is_some())
    {
        return None;
    }
    if frame < number(layer, "ip")? || frame >= number(layer, "op")? {
        return Some(());
    }
    let frame = frame - number(layer, "st").unwrap_or(0.0);
    let (place, opacity) = transform_at(layer.get("ks")?, frame)?;
    paint_items(icon, layer.get("shapes")?.as_array()?, frame, root.pre_concat(place), opacity, left)
}

/// The matrix of a layer or of a group, and its opacity.
fn transform_at(ks: &Value, frame: f64) -> Option<(Transform, f64)> {
    let of = |key: &str, default: [f64; 2]| match ks.get(key) {
        Some(property) => value_at(property, frame).map(|v| {
            let x = v.first().copied().unwrap_or(default[0]);
            [x, v.get(1).copied().unwrap_or(x)]
        }),
        None => Some(default),
    };
    if of("sk", [0.0; 2])?[0] != 0.0 {
        return None;
    }
    let (p, a, s) = (of("p", [0.0; 2])?, of("a", [0.0; 2])?, of("s", [100.0; 2])?);
    let place = Transform::from_translate(p[0] as f32, p[1] as f32)
        .pre_rotate(of("r", [0.0; 2])?[0] as f32)
        .pre_scale(s[0] as f32 / 100.0, s[1] as f32 / 100.0)
        .pre_translate(-a[0] as f32, -a[1] as f32);
    Some((place, of("o", [100.0; 2])?[0] / 100.0))
}

/// The items of a layer or of a group: a style paints the paths before it, and the first is on top.
fn paint_items(
    icon: &mut Pixmap,
    items: &[Value],
    frame: f64,
    place: Transform,
    opacity: f64,
    left: &mut usize,
) -> Option<()> {
    let of = |item: &Value, key: &str| value_at(item.get(key)?, frame)?.first().copied();
    let mut paths = Vec::new();
    let mut trim: Option<(f64, f64)> = None;
    let mut has_group = false;
    let mut jobs: Vec<(&Value, usize)> = Vec::new();
    for item in items {
        if item.get("hd").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        match item.get("ty")?.as_str()? {
            "sh" => paths.push(path_of(item.get("ks")?)?),
            "gr" => {
                has_group = true;
                jobs.push((item, 0));
            }
            // A style over the paths of a group is not supported.
            "st" | "fl" if has_group => return None,
            "st" | "fl" => jobs.push((item, paths.len())),
            "tm" if trim.is_none() && !has_group && (paths.len() < 2 || number(item, "m")? == 1.0) => {
                let (a, b) = (of(item, "s")? / 100.0, of(item, "e")? / 100.0);
                let turn = of(item, "o")? / 360.0;
                trim = Some((a.min(b) + turn, (a.max(b) - a.min(b)).clamp(0.0, 1.0)));
            }
            "tr" => {}
            _ => return None,
        }
    }
    for (item, count) in jobs.into_iter().rev() {
        let kind = item.get("ty")?.as_str()?;
        if kind == "gr" {
            let inner = item.get("it")?.as_array()?;
            let own = inner.iter().find(|i| i.get("ty").and_then(Value::as_str) == Some("tr"));
            let (moved, faded) = own.map_or(Some((Transform::identity(), 1.0)), |t| transform_at(t, frame))?;
            paint_items(icon, inner, frame, place.pre_concat(moved), opacity * faded, left)?;
            continue;
        }
        let curves: usize = paths[..count].iter().map(Path::len).sum();
        // A trimmed stroke is painted path by path.
        let paints = if trim.is_some() { count.max(1) } else { 1 };
        *left = left.checked_sub(curves + paints * STYLE_COST)?;
        let rgb = value_at(item.get("c")?, frame)?;
        let channel = |i: usize| rgb.get(i).map(|v| v.clamp(0.0, 1.0) as f32);
        let alpha = (of(item, "o")? / 100.0 * opacity).clamp(0.0, 1.0) as f32;
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba(channel(0)?, channel(1)?, channel(2)?, alpha)?);
        if kind == "fl" {
            if trim.is_some() {
                return None;
            }
            let even = number(item, "r") == Some(2.0);
            let rule = if even { FillRule::EvenOdd } else { FillRule::Winding };
            if let Some(path) = joined(&paths[..count]) {
                icon.fill_path(&path, &paint, rule, place, None);
            }
            continue;
        }
        if item.get("d").is_some() {
            return None;
        }
        let mut stroke = Stroke {
            width: of(item, "w")? as f32,
            miter_limit: number(item, "ml").unwrap_or(4.0) as f32,
            line_cap: match number(item, "lc") {
                Some(2.0) => LineCap::Round,
                Some(3.0) => LineCap::Square,
                _ => LineCap::Butt,
            },
            line_join: match number(item, "lj") {
                Some(2.0) => LineJoin::Round,
                Some(3.0) => LineJoin::Bevel,
                _ => LineJoin::Miter,
            },
            dash: None,
        };
        match trim {
            Some((from, shown)) if shown < 1.0 => {
                for path in &paths[..count] {
                    let length = length_of(path);
                    let ink = shown as f32 * length;
                    if ink <= 0.0 {
                        continue;
                    }
                    let from = from.rem_euclid(1.0);
                    // Past the end it goes on from the start; if not, a long gap leaves the end clean.
                    let gap = if from + shown > 1.0 { length - ink } else { length * 2.0 };
                    stroke.dash = StrokeDash::new(vec![ink, gap], -(from as f32) * length);
                    icon.stroke_path(path, &paint, &stroke, place, None);
                }
            }
            _ => {
                if let Some(path) = joined(&paths[..count]) {
                    icon.stroke_path(&path, &paint, &stroke, place, None);
                }
            }
        }
    }
    Some(())
}

fn joined(paths: &[Path]) -> Option<Path> {
    let mut all = PathBuilder::new();
    paths.iter().for_each(|p| all.push_path(p));
    all.finish()
}

/// A path of points with the handles that enter and leave each one. shortcut: a path that changes
/// shape is not supported.
fn path_of(ks: &Value) -> Option<Path> {
    let shape = ks.get("k")?;
    let points = |key: &str| -> Option<Vec<[f32; 2]>> {
        let list = shape.get(key)?.as_array()?;
        list.iter().map(|p| Some([p.get(0)?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])).collect()
    };
    let (v, i, o) = (points("v")?, points("i")?, points("o")?);
    if v.is_empty() || v.len() != i.len() || v.len() != o.len() {
        return None;
    }
    let closed = shape.get("c").and_then(Value::as_bool).unwrap_or(false);
    let mut path = PathBuilder::new();
    path.move_to(v[0][0], v[0][1]);
    for n in 1..v.len() + usize::from(closed) {
        let (a, b) = (n - 1, n % v.len());
        path.cubic_to(
            v[a][0] + o[a][0],
            v[a][1] + o[a][1],
            v[b][0] + i[b][0],
            v[b][1] + i[b][1],
            v[b][0],
            v[b][1],
        );
    }
    if closed {
        path.close();
    }
    path.finish()
}

fn length_of(path: &Path) -> f32 {
    let mut length = 0.0;
    let mut last = tiny_skia::Point::zero();
    for segment in path.segments() {
        match segment {
            tiny_skia::PathSegment::MoveTo(p) => last = p,
            tiny_skia::PathSegment::CubicTo(a, b, p) => {
                let from = last;
                for step in 1..=32 {
                    let t = step as f32 / 32.0;
                    let u = 1.0 - t;
                    let at = |p0: f32, p1: f32, p2: f32, p3: f32| {
                        u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
                    };
                    let next = tiny_skia::Point::from_xy(
                        at(from.x, a.x, b.x, p.x),
                        at(from.y, a.y, b.y, p.y),
                    );
                    length += last.distance(next);
                    last = next;
                }
            }
            _ => {}
        }
    }
    length
}

/// A property at a frame: fixed, or between two keyframes with their easing.
fn value_at(property: &Value, frame: f64) -> Option<Vec<f64>> {
    let numbers = |v: &Value| -> Option<Vec<f64>> {
        match v.as_array() {
            Some(list) => list.iter().map(Value::as_f64).collect(),
            None => Some(vec![v.as_f64()?]),
        }
    };
    let k = property.get("k")?;
    let Some(keys) = k.as_array().filter(|list| list.first().is_some_and(Value::is_object)) else {
        return numbers(k);
    };
    let after = keys.iter().position(|key| number(key, "t").is_some_and(|t| t > frame));
    let (from, to) = match after {
        Some(0) => return numbers(keys[0].get("s")?),
        Some(n) => (&keys[n - 1], &keys[n]),
        None => return numbers(keys.last()?.get("s")?),
    };
    let (start, end) = (numbers(from.get("s")?)?, numbers(to.get("s")?)?);
    if number(from, "h") == Some(1.0) {
        return Some(start);
    }
    let (t0, t1) = (number(from, "t")?, number(to, "t")?);
    let handle = |key: &str, axis: &str, straight: f64| {
        let v = from.get(key).and_then(|h| h.get(axis));
        v.and_then(numbers).and_then(|n| n.first().copied()).unwrap_or(straight)
    };
    let eased = cubic_bezier(
        handle("o", "x", 0.0).clamp(0.0, 1.0),
        handle("o", "y", 0.0),
        handle("i", "x", 1.0).clamp(0.0, 1.0),
        handle("i", "y", 1.0),
        (frame - t0) / (t1 - t0),
    );
    Some(start.iter().zip(&end).map(|(a, b)| a + (b - a) * eased).collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A line across a 10 x 10 icon, with those extras in its layer and in its group.
    fn icon(layer: Value, items: &[Value]) -> Value {
        let mut group = vec![json!({ "ty": "sh", "ks": { "a": 0, "k": {
            "c": false, "v": [[0, 5], [10, 5]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]],
        } } })];
        group.extend_from_slice(items);
        group.push(json!({ "ty": "st", "c": { "k": [1, 0, 0, 1] }, "o": { "k": 100 }, "w": { "k": 2 } }));
        let mut part = json!({
            "ty": 4, "ip": 0, "op": 60, "ks": {}, "shapes": [{ "ty": "gr", "it": group }],
        });
        for (key, value) in layer.as_object().unwrap() {
            part[key] = value.clone();
        }
        json!({ "fr": 60, "ip": 0, "op": 60, "w": 10, "h": 10, "layers": [part] })
    }

    /// The red pixels, as the columns and the rows they take: `(first x, last x, first y, last y)`.
    fn painted(data: &Value, looped: bool, time_ms: Option<f64>) -> Option<(u32, u32, u32, u32)> {
        let layer = json!({ "lottie": { "src": data.to_string(), "loop": looped } });
        let mut pixmap = Pixmap::new(200, 100).unwrap();
        render_lottie_layer(&mut pixmap, &layer, (200.0, 100.0), Transform::identity(), 1.0, time_ms)?;
        let ink: Vec<(u32, u32)> = (0..20_000)
            .filter(|n| pixmap.pixels()[*n as usize].red() > 128)
            .map(|n| (n % 200, n / 200))
            .collect();
        let (xs, ys) = (ink.iter().map(|p| p.0), ink.iter().map(|p| p.1));
        Some((xs.clone().min()?, xs.max()?, ys.clone().min()?, ys.max()?))
    }

    fn grows() -> Value {
        let ease = json!({ "x": [0.42], "y": [0] });
        let trim = json!({ "a": 1, "k": [
            { "t": 0, "s": [0], "o": ease, "i": { "x": [0.58], "y": [1] } }, { "t": 60, "s": [100] },
        ] });
        icon(json!({}), &[json!({ "ty": "tm", "m": 1, "s": { "k": 0 }, "o": { "k": 0 }, "e": trim })])
    }

    #[test]
    fn it_fits_whole_and_centred_in_its_box() {
        assert_eq!(painted(&icon(json!({}), &[]), true, None), Some((50, 149, 40, 59)));
    }

    #[test]
    fn a_trimmed_line_grows_with_its_easing() {
        let end = |ms: f64| painted(&grows(), true, Some(ms)).map(|p| p.1);
        assert_eq!(end(0.0), None);
        // A quarter of the time, but an eighth of the way: it starts slowly.
        assert!((61..=64).contains(&end(250.0).unwrap()), "{:?}", end(250.0));
        assert_eq!(end(500.0), Some(99));
    }

    #[test]
    fn without_a_time_it_rests_on_its_middle_frame() {
        assert_eq!(painted(&grows(), true, None), painted(&grows(), true, Some(29.0 / 0.06)));
    }

    #[test]
    fn it_repeats_only_when_it_loops() {
        assert_eq!(painted(&grows(), true, Some(1500.0)), painted(&grows(), true, Some(500.0)));
        assert_eq!(painted(&grows(), false, Some(1500.0)).map(|p| p.1), Some(149));
    }

    #[test]
    fn the_layer_moves_turns_and_scales_around_its_anchor() {
        let ks = json!({ "ks": {
            "a": { "k": [5, 5] }, "p": { "k": [5, 5] }, "r": { "k": 90 }, "s": { "k": [50, 50] },
        } });
        assert_eq!(painted(&icon(ks, &[]), true, None), Some((95, 104, 25, 74)));
    }

    #[test]
    fn what_it_does_not_know_is_left_out() {
        assert_eq!(painted(&icon(json!({ "ty": 2 }), &[]), true, None), None);
        assert_eq!(painted(&icon(json!({ "masksProperties": [] }), &[]), true, None), None);
        assert_eq!(painted(&icon(json!({}), &[json!({ "ty": "rp" })]), true, None), None);
    }

    #[test]
    fn an_icon_with_too_much_to_paint_is_left_out() {
        let stroke = json!({ "ty": "st", "c": { "k": [1, 0, 0, 1] }, "o": { "k": 100 }, "w": { "k": 2 } });
        // The line has two verbs, and the icon brings a stroke of its own.
        let most = MAX_CURVES / (STYLE_COST + 2);
        let with = |n: usize| painted(&icon(json!({}), &vec![stroke.clone(); n]), true, None);
        assert!(with(most - 1).is_some());
        assert!(with(most).is_none());
        // Few strokes over a long path weigh as much.
        let long = json!({ "ty": "sh", "ks": { "k": {
            "c": false, "v": vec![[5, 5]; 3000], "i": vec![[0, 0]; 3000], "o": vec![[0, 0]; 3000],
        } } });
        let with = |n: usize| {
            let items = [vec![long.clone()], vec![stroke.clone(); n]].concat();
            painted(&icon(json!({}), &items), true, None)
        };
        assert!(with(4).is_some());
        assert!(with(6).is_none());
        // And so do many short paths, trimmed one by one.
        let trim = |n: usize| {
            let line = json!({ "ty": "sh", "ks": { "k": {
                "c": false, "v": [[0, 5], [10, 5]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]],
            } } });
            let cut = json!({ "ty": "tm", "m": 1, "s": { "k": 0 }, "o": { "k": 0 }, "e": { "k": 50 } });
            painted(&icon(json!({}), &[vec![line; n], vec![cut]].concat()), true, None)
        };
        assert!(trim(most - 1).is_some());
        assert!(trim(most).is_none());
    }
}
