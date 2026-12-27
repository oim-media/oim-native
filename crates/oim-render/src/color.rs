// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use serde_json::Value;
use std::collections::HashMap;
use tiny_skia::Color;

/// Resolved palette variables for a document + active mode (e.g. "light" / "dark").
#[derive(Debug, Default, Clone)]
pub struct ColorContext {
    pub vars: HashMap<String, String>,
    pub mode: Option<String>,
}

impl ColorContext {
    pub fn from_document(meta: &Value, requested_palette: Option<&str>) -> Self {
        let mut ctx = Self {
            vars: HashMap::new(),
            mode: requested_palette.map(|s| s.to_string()),
        };

        // OIM 2.0 `variables` block:
        // { defaults?: { palette?: "dark" }, modes?: { palette?: ["dark","light"] },
        //   values?: { "surface": { "dark": "#18181b", "light": "#fafafa" } } }
        if let Some(vars) = meta.get("variables").and_then(Value::as_object) {
            let palette_modes = vars
                .get("modes")
                .and_then(|m| m.get("palette"))
                .and_then(Value::as_array);
            let default_pal = vars
                .get("defaults")
                .and_then(|d| d.get("palette"))
                .and_then(Value::as_str)
                .or_else(|| vars.get("defaultMode").and_then(Value::as_str));

            let has_light_and_dark = palette_modes.is_some_and(|arr| {
                arr.iter().any(|v| v.as_str() == Some("light"))
                    && arr.iter().any(|v| v.as_str() == Some("dark"))
            });

            let active_pal = requested_palette
                .filter(|p| {
                    palette_modes
                        .is_none_or(|arr| arr.iter().any(|v| v.as_str() == Some(*p)))
                })
                .or(if has_light_and_dark { Some("light") } else { None })
                .or(default_pal);

            if let Some(ap) = active_pal {
                ctx.mode = Some(ap.to_string());
            }

            if let Some(values) = vars.get("values").and_then(Value::as_object) {
                for (var_name, val) in values {
                    match val {
                        Value::String(s) => {
                            ctx.vars.insert(var_name.clone(), s.clone());
                        }
                        Value::Object(mode_map) => {
                            // With no active palette, each colour paints its own `fallback`.
                            let resolved =
                                active_pal.and_then(|p| mode_map.get(p).and_then(Value::as_str));
                            if let Some(s) = resolved {
                                ctx.vars.insert(var_name.clone(), s.to_string());
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        // Legacy / named `palettes` block: { dark: { colors: {...} }, ... }
        if let Some(palettes) = meta.get("palettes").and_then(Value::as_object) {
            let pal_key = requested_palette
                .filter(|p| palettes.contains_key(*p))
                .or_else(|| meta.get("defaultPalette").and_then(Value::as_str));
            if let Some(pk) = pal_key
                && let Some(pal) = palettes.get(pk).and_then(Value::as_object)
            {
                let colors = pal.get("colors").and_then(Value::as_object).unwrap_or(pal);
                for (k, v) in colors {
                    if let Some(s) = v.as_str() {
                        ctx.vars.insert(k.clone(), s.to_string());
                    }
                }
            }
        }

        ctx
    }

    /// Resolve a scalar color value: literal string, `{ var, fallback }`, or `{ value, modes }`.
    pub fn resolve_str<'a>(&'a self, val: &'a Value) -> Option<&'a str> {
        match val {
            Value::String(s) => Some(s.as_str()),
            Value::Object(obj) => {
                if let Some(var_name) = obj.get("var").and_then(Value::as_str) {
                    if let Some(resolved) = self.vars.get(var_name) {
                        return Some(resolved.as_str());
                    }
                    return obj.get("fallback").and_then(Value::as_str);
                }
                if let Some(modes) = obj.get("modes").and_then(Value::as_object)
                    && let Some(mode) = self.mode.as_deref()
                    && let Some(mv) = modes.get(mode).and_then(Value::as_str)
                {
                    return Some(mv);
                }
                obj.get("value").and_then(Value::as_str)
            }
            _ => None,
        }
    }

    pub fn resolve_color(&self, val: &Value, opacity_mul: f32) -> Option<Color> {
        let s = self.resolve_str(val)?;
        let mut c = parse_css_color(s)?;
        if opacity_mul < 1.0 {
            c.set_alpha((c.alpha() * opacity_mul).clamp(0.0, 1.0));
        }
        Some(c)
    }
}

/// Parse common CSS colors: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `transparent`, `black`, `white`.
/// Whether a colour of the file can go inside markup: the parser reads some that carry more than a colour.
pub fn is_markup_color(raw: &str) -> bool {
    raw.len() <= 64 && parse_css_color(raw).is_some() && !raw.contains(['"', '\'', '<', '>', '&'])
}

pub fn parse_css_color(raw: &str) -> Option<Color> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("transparent") || s.eq_ignore_ascii_case("none") {
        return Some(Color::TRANSPARENT);
    }
    if s.eq_ignore_ascii_case("black") {
        return Some(Color::BLACK);
    }
    if s.eq_ignore_ascii_case("white") {
        return Some(Color::WHITE);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner
            .split([',', '/', ' '])
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() >= 3 {
            let r = parse_channel(parts.first()?)?;
            let g = parse_channel(parts.get(1)?)?;
            let b = parse_channel(parts.get(2)?)?;
            let a = match parts.get(3) {
                Some(alpha) => parse_alpha(alpha)?,
                None => 255,
            };
            return Some(Color::from_rgba8(r, g, b, a));
        }
    }
    None
}

fn parse_hex(hex: &str) -> Option<Color> {
    let b = hex.as_bytes();
    let (r, g, bl, a) = match b.len() {
        3 => (
            hex_nibble(b[0])? * 17,
            hex_nibble(b[1])? * 17,
            hex_nibble(b[2])? * 17,
            255,
        ),
        4 => (
            hex_nibble(b[0])? * 17,
            hex_nibble(b[1])? * 17,
            hex_nibble(b[2])? * 17,
            hex_nibble(b[3])? * 17,
        ),
        6 => (
            hex_byte(b[0], b[1])?,
            hex_byte(b[2], b[3])?,
            hex_byte(b[4], b[5])?,
            255,
        ),
        8 => (
            hex_byte(b[0], b[1])?,
            hex_byte(b[2], b[3])?,
            hex_byte(b[4], b[5])?,
            hex_byte(b[6], b[7])?,
        ),
        _ => return None,
    };
    Some(Color::from_rgba8(r, g, bl, a))
}

fn hex_nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some((hex_nibble(hi)? << 4) | hex_nibble(lo)?)
}

fn parse_channel(s: &str) -> Option<u8> {
    let v: f32 = s.trim().trim_end_matches('%').parse().ok()?;
    if s.ends_with('%') {
        Some(((v / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8)
    } else {
        Some(v.round().clamp(0.0, 255.0) as u8)
    }
}

fn parse_alpha(s: &str) -> Option<u8> {
    let t = s.trim();
    if let Some(pct) = t.strip_suffix('%') {
        let v: f32 = pct.parse().ok()?;
        Some(((v / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8)
    } else {
        let v: f32 = t.parse().ok()?;
        Some((v * 255.0).round().clamp(0.0, 255.0) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn without_an_active_palette_a_colour_paints_its_fallback() {
        let mut doc = json!({ "variables": {
            "modes": { "palette": ["night", "pumpkin"] },
            "values": { "outline": { "night": "#111111", "pumpkin": "#222222" } } } });
        let bound = json!({ "var": "outline", "fallback": "#333333" });
        let color = |doc: &Value, asked: Option<&str>| {
            ColorContext::from_document(doc, asked).resolve_str(&bound).map(str::to_string)
        };
        assert_eq!(color(&doc, None).as_deref(), Some("#333333"));
        assert_eq!(color(&doc, Some("pumpkin")).as_deref(), Some("#222222"));
        doc["variables"]["defaults"] = json!({ "palette": "night" });
        assert_eq!(color(&doc, None).as_deref(), Some("#111111"));
    }
}
