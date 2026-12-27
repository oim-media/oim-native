// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Pure-Rust OIM 2.0 keyframe animation evaluator (`time_ms`) and pointer hit-testing.

use crate::fill::moves;
use serde_json::Value;

/// Evaluated transform & opacity deltas for a layer at a given `time_ms`.
#[derive(Debug, Clone, Copy)]
pub struct AnimValues {
    pub opacity: Option<f32>,
    pub dx: f32,
    pub dy: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_deg: f32,
}

impl Default for AnimValues {
    fn default() -> Self {
        Self {
            opacity: None,
            dx: 0.0,
            dy: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
        }
    }
}

/// Evaluate all `load` / `loop` keyframe tracks on `layer` at `time_ms`. Without a time they are
/// at rest, as in the web player: a loop where it is most visible, anything else at its end.
pub fn evaluate_layer_animation(layer: &Value, time_ms: Option<f64>) -> AnimValues {
    let mut out = AnimValues::default();
    let Some(anims) = layer.get("animations").and_then(Value::as_array) else {
        return out;
    };

    for anim in anims {
        let on = anim.get("on").and_then(Value::as_str).unwrap_or("");
        if on != "loop" && on != "load" && on != "enter" {
            continue;
        }
        let duration = anim.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        if duration <= 0.0 {
            continue;
        }
        let Some(tracks) = anim.get("tracks").and_then(Value::as_array) else {
            continue;
        };
        let forever = anim.get("repeat").and_then(Value::as_str).map_or(on == "loop", |r| r == "forever");
        let delay = anim.get("delay").and_then(Value::as_f64).unwrap_or(0.0);
        let norm_t = match time_ms.map(|t| (t - delay).max(0.0) / duration) {
            Some(t) if forever => t % 1.0,
            Some(t) => t.min(1.0),
            None if forever => most_visible(tracks),
            None => 1.0,
        };
        for track in tracks {
            let Some(prop) = track.get("property").and_then(Value::as_str) else {
                continue;
            };
            let Some(kfs) = track.get("keyframes").and_then(Value::as_array) else {
                continue;
            };
            let Some(val) = sample_track(kfs, norm_t) else {
                continue;
            };
            let v = val as f32;
            match prop {
                "opacity" => out.opacity = Some(v.clamp(0.0, 1.0)),
                "x" | "translateX" => out.dx += v,
                "y" | "translateY" => out.dy += v,
                "scale" => {
                    out.scale_x *= v;
                    out.scale_y *= v;
                }
                "scaleX" => out.scale_x *= v,
                "scaleY" => out.scale_y *= v,
                "rotation" => out.rotation_deg += v,
                _ => {}
            }
        }
    }

    out
}

/// Where in its run (0..1) a loop is first at full opacity, or nearest to it; its start without opacity.
fn most_visible(tracks: &[Value]) -> f64 {
    let opacity = tracks.iter().find(|t| t.get("property").and_then(Value::as_str) == Some("opacity"));
    let keyframes = opacity.and_then(|t| t.get("keyframes")).and_then(Value::as_array);
    let away = |k: &Value| Some(((1.0 - k.get("v")?.as_f64()?).abs(), k.get("t")?.as_f64()?));
    let nearest = keyframes.into_iter().flatten().filter_map(away).min_by(|a, b| a.0.total_cmp(&b.0));
    // The end of a loop is its start.
    nearest.map_or(0.0, |(_, t)| t % 1.0)
}

fn sample_track(kfs: &[Value], t: f64) -> Option<f64> {
    if kfs.is_empty() {
        return None;
    }
    let first_t = kfs.first()?.get("t")?.as_f64()?;
    let first_v = kfs.first()?.get("v")?.as_f64()?;
    if t <= first_t || kfs.len() == 1 {
        return Some(first_v);
    }
    let last_t = kfs.last()?.get("t")?.as_f64()?;
    let last_v = kfs.last()?.get("v")?.as_f64()?;
    if t >= last_t {
        return Some(last_v);
    }

    for pair in kfs.windows(2) {
        let t0 = pair[0].get("t")?.as_f64()?;
        let t1 = pair[1].get("t")?.as_f64()?;
        if t >= t0 && t <= t1 {
            let v0 = pair[0].get("v")?.as_f64()?;
            let v1 = pair[1].get("v")?.as_f64()?;
            let span = (t1 - t0).max(1e-9);
            let local_t = ((t - t0) / span).clamp(0.0, 1.0);
            let eased = apply_easing(pair[0].get("e"), local_t);
            return Some(v0 + (v1 - v0) * eased);
        }
    }
    Some(last_v)
}

fn apply_easing(easing: Option<&Value>, t: f64) -> f64 {
    match easing {
        Some(Value::String(s)) => match s.as_str() {
            "linear" => t,
            "ease-in" => cubic_bezier(0.42, 0.0, 1.0, 1.0, t),
            "ease-out" => cubic_bezier(0.0, 0.0, 0.58, 1.0, t),
            "ease-in-out" => cubic_bezier(0.42, 0.0, 0.58, 1.0, t),
            "ease" => cubic_bezier(0.25, 0.1, 0.25, 1.0, t),
            _ => t,
        },
        Some(Value::Array(arr)) if arr.len() == 4 => {
            let x1 = arr[0].as_f64().unwrap_or(0.0);
            let y1 = arr[1].as_f64().unwrap_or(0.0);
            let x2 = arr[2].as_f64().unwrap_or(1.0);
            let y2 = arr[3].as_f64().unwrap_or(1.0);
            cubic_bezier(x1, y1, x2, y2, t)
        }
        _ => t,
    }
}

/// Evaluate 1D CSS `cubic-bezier(x1, y1, x2, y2)` via Newton-Raphson + bisection fallback.
pub fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let mut u = x.clamp(0.0, 1.0);
    for _ in 0..8 {
        let bx = bezier_sample(x1, x2, u) - x;
        if bx.abs() < 1e-6 {
            break;
        }
        let dbx = bezier_deriv(x1, x2, u);
        if dbx.abs() < 1e-6 {
            break;
        }
        u = (u - bx / dbx).clamp(0.0, 1.0);
    }
    bezier_sample(y1, y2, u)
}

fn bezier_sample(p1: f64, p2: f64, u: f64) -> f64 {
    let inv = 1.0 - u;
    3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
}

fn bezier_deriv(p1: f64, p2: f64, u: f64) -> f64 {
    let inv = 1.0 - u;
    3.0 * inv * inv * p1 + 6.0 * inv * u * (p2 - p1) + 3.0 * u * u * (1.0 - p2)
}

/// Top-most hit-test in native canvas coordinates `(x, y)`.
/// Returns the `id` of the top-most visible layer at `(x, y)` (preferring layers with `interactions`
/// when `interactive_only` is `true`).
pub fn hit_test_layers(
    layers: &[Value],
    px: f32,
    py: f32,
    canvas_w: f32,
    canvas_h: f32,
    interactive_only: bool,
) -> Option<String> {
    for layer in layers.iter().rev() {
        if layer.get("visible").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if layer.get("mask").is_some() {
            continue;
        }
        if layer.get("type").and_then(Value::as_str) == Some("group") {
            if let Some(children) = layer.get("children").and_then(Value::as_array)
                && let Some(hit) =
                    hit_test_layers(children, px, py, canvas_w, canvas_h, interactive_only)
            {
                return Some(hit);
            }
            continue;
        }
        let id = layer.get("id").and_then(Value::as_str).unwrap_or("");
        if id == "oim:base" || id == "oim-base" {
            continue;
        }
        if interactive_only
            && layer
                .get("interactions")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
        {
            continue;
        }
        if let Some(b) = layer.get("box") {
            let bx = b.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let by = b.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let bw = b.get("width").and_then(Value::as_f64).unwrap_or(canvas_w as f64) as f32;
            let bh = b.get("height").and_then(Value::as_f64).unwrap_or(canvas_h as f64) as f32;
            if px >= bx && px <= bx + bw && py >= by && py <= by + bh {
                return Some(id.to_string());
            }
        }
    }
    None
}

/// Returns `true` if any layer has an animation track, a pattern that moves or is an animated icon.
pub fn has_animations(layers: &[Value], resources: Option<&Value>) -> bool {
    layers.iter().any(|l| {
        if l.get("animations")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
            || l.get("lottie").is_some()
            || l.get("fills").and_then(Value::as_array).is_some_and(|f| moves(f, resources))
        {
            return true;
        }
        l.get("children")
            .and_then(Value::as_array)
            .is_some_and(|c| has_animations(c, resources))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn without_a_time_an_animation_is_at_rest() {
        let layer = |on: &str, extras: Value, opacity: [f64; 3]| {
            let [a, b, c] = opacity;
            let mut anim = json!({ "on": on, "duration": 1000, "tracks": [
                { "property": "x", "keyframes": [{ "t": 0.0, "v": 10.0 }, { "t": 0.4, "v": 20.0 }, { "t": 1.0, "v": 30.0 }] },
                { "property": "opacity", "keyframes": [{ "t": 0.0, "v": a }, { "t": 0.4, "v": b }, { "t": 1.0, "v": c }] },
            ] });
            anim.as_object_mut().unwrap().extend(extras.as_object().unwrap().clone());
            json!({ "animations": [anim] })
        };
        let x = |layer: &Value| evaluate_layer_animation(layer, None).dx;
        // A loop, where it is first nearest to full opacity; more than full is further.
        assert_eq!(x(&layer("loop", json!({}), [0.0, 1.0, 1.0])), 20.0);
        assert_eq!(x(&layer("loop", json!({}), [0.9, 1.4, 0.0])), 10.0);
        assert_eq!(x(&layer("load", json!({ "repeat": "forever" }), [0.0, 1.0, 1.0])), 20.0);
        // The end of a loop is its start.
        assert_eq!(x(&layer("loop", json!({}), [0.0, 0.5, 1.0])), 10.0);
        // An entrance has ended; a loop with no opacity has not begun.
        assert_eq!(x(&layer("load", json!({}), [0.0, 1.0, 1.0])), 30.0);
        let mut plain = layer("loop", json!({}), [0.0, 1.0, 1.0]);
        plain["animations"][0]["tracks"].as_array_mut().unwrap().pop();
        assert_eq!(x(&plain), 10.0);
        // With a time, `forever` goes round and an entrance stays at its end.
        let at = |on: &str, extras: Value| evaluate_layer_animation(&layer(on, extras, [1.0; 3]), Some(1400.0)).dx;
        assert_eq!(at("load", json!({ "repeat": "forever" })), 20.0);
        assert_eq!(at("load", json!({})), 30.0);
    }

    #[test]
    fn evaluates_loop_rotation_and_opacity_tracks() {
        let layer = json!({
            "id": "seal",
            "animations": [{
                "on": "loop",
                "duration": 1000,
                "tracks": [
                    { "property": "rotation", "keyframes": [{ "t": 0.0, "v": 0.0 }, { "t": 1.0, "v": 360.0 }] },
                    { "property": "opacity", "keyframes": [{ "t": 0.0, "v": 0.2 }, { "t": 1.0, "v": 1.0 }] }
                ]
            }]
        });
        let mid = evaluate_layer_animation(&layer, Some(500.0));
        assert!((mid.rotation_deg - 180.0).abs() < 1e-2);
        assert!((mid.opacity.unwrap_or(0.0) - 0.6).abs() < 1e-2);
    }

    #[test]
    fn an_animated_icon_keeps_the_document_moving() {
        assert!(has_animations(&[json!({ "children": [{ "lottie": { "src": "{}" } }] })], None));
        assert!(!has_animations(&[json!({ "children": [{ "id": "still" }] })], None));
    }

    #[test]
    fn hit_test_returns_topmost_layer_id() {
        let layers = vec![
            json!({ "id": "bg", "type": "shape", "box": { "x": 0, "y": 0, "width": 800, "height": 600 } }),
            json!({ "id": "cta", "type": "shape", "box": { "x": 100, "y": 100, "width": 200, "height": 60 }, "interactions": [{ "on": "press", "actions": [] }] }),
        ];
        assert_eq!(hit_test_layers(&layers, 150.0, 120.0, 800.0, 600.0, true).as_deref(), Some("cta"));
        assert_eq!(hit_test_layers(&layers, 50.0, 50.0, 800.0, 600.0, true), None);
        assert_eq!(hit_test_layers(&layers, 50.0, 50.0, 800.0, 600.0, false).as_deref(), Some("bg"));
    }
}
