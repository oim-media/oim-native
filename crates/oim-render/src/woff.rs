// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use crate::color_font::{has_bounded_colors, hide_svg_glyphs};
use base64::Engine as _;
use flate2::read::ZlibDecoder;
use serde_json::Value;
use std::io::Read;

/// The fonts of a document as SFNT, each with the family it declares.
pub fn embedded_fonts(meta: &Value) -> Vec<(&str, Vec<u8>)> {
    let fonts = meta.get("fonts").and_then(Value::as_array).into_iter().flatten();
    fonts
        .filter_map(|font| {
            let data = font.get("data")?.as_str()?.trim();
            let raw = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
            let mut sfnt = decode_font_to_sfnt(&raw)?;
            // A collection of fonts could bring one that the check below does not see.
            let single = [&b"\x00\x01\x00\x00"[..], b"OTTO", b"true"].contains(&sfnt.get(..4)?);
            // Before the check, so that what is checked is what is painted.
            hide_svg_glyphs(&mut sfnt);
            if !single || !has_bounded_colors(&sfnt) {
                return None;
            }
            Some((font.get("family")?.as_str()?, sfnt))
        })
        .collect()
}

/// Add the document's fonts to a `fontdb::Database` in place of the installed ones of the same
/// family, as `@font-face` does. One that does not load, or that is of another family than it
/// declares, takes nobody's place: a file cannot leave the text without fonts. A macro because the two text engines use different `fontdb` versions.
macro_rules! load_embedded_fonts {
    ($db:expr, $meta:expr) => {
        let installed: std::collections::HashSet<_> = $db.faces().map(|f| f.id).collect();
        for (family, sfnt) in crate::woff::embedded_fonts($meta) {
            $db.load_font_data(sfnt);
            let (old, new): (Vec<_>, Vec<_>) = $db
                .faces()
                .filter(|f| f.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(family)))
                .map(|f| f.id)
                .partition(|id| installed.contains(id));
            if !new.is_empty() {
                old.into_iter().for_each(|id| $db.remove_face(id));
            }
        }
    };
}
pub(crate) use load_embedded_fonts;

/// Convert a WOFF or WOFF2 font buffer into a raw SFNT (TTF/OTF) font buffer for `cosmic-text`/`fontdb`.
/// If the input is already TTF/OTF, returns it unchanged. Returns `None` on unsupported/corrupt input.
pub fn decode_font_to_sfnt(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 12 {
        return None;
    }
    let sig = &data[0..4];
    // Already TrueType / OpenType SFNT
    if sig == b"\x00\x01\x00\x00" || sig == b"OTTO" || sig == b"true" {
        return Some(data.to_vec());
    }
    if sig == b"wOF2" {
        // It refuses fonts that say, or turn out, to be huge.
        return wuff::decompress_woff2(data).ok();
    }
    // WOFF 1.0 magic "wOFF"
    if sig != b"wOFF" || data.len() < 44 {
        return None;
    }

    let flavor = &data[4..8];
    let num_tables = u16::from_be_bytes([data[12], data[13]]) as usize;
    let total_sfnt_size = u32::from_be_bytes([data[16], data[17], data[18], data[19]]) as usize;

    let dir_end = 44usize.checked_add(num_tables.checked_mul(20)?)?;
    if num_tables == 0 || num_tables > 256 || dir_end > data.len() || total_sfnt_size > 32 * 1024 * 1024 {
        return None;
    }

    // Compute SFNT header fields
    let mut entry_selector: u16 = 0;
    let mut search_range: u16 = 1;
    while (search_range as usize) * 2 <= num_tables {
        search_range *= 2;
        entry_selector += 1;
    }
    search_range = search_range.saturating_mul(16);
    let range_shift = (num_tables as u16)
        .saturating_mul(16)
        .saturating_sub(search_range);

    let mut out = Vec::with_capacity(total_sfnt_size.max(12 + num_tables * 16));
    out.extend_from_slice(flavor);
    out.extend_from_slice(&(num_tables as u16).to_be_bytes());
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());

    let table_records_start = out.len();
    out.resize(table_records_start + num_tables * 16, 0);

    for i in 0..num_tables {
        let entry = &data[44 + i * 20..44 + (i + 1) * 20];
        let tag = &entry[0..4];
        let offset = u32::from_be_bytes([entry[4], entry[5], entry[6], entry[7]]) as usize;
        let comp_len = u32::from_be_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let orig_len = u32::from_be_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let orig_checksum = &entry[16..20];

        let end = offset.checked_add(comp_len)?;
        if end > data.len()
            || orig_len > 16 * 1024 * 1024
            || out.len().checked_add(orig_len)? > 32 * 1024 * 1024
        {
            return None;
        }
        let table_src = &data[offset..end];
        let sfnt_offset = out.len() as u32;

        if comp_len < orig_len {
            let decoder = ZlibDecoder::new(table_src);
            let mut decompressed = Vec::with_capacity(orig_len.min(1024 * 1024));
            decoder
                .take((orig_len as u64).saturating_add(1))
                .read_to_end(&mut decompressed)
                .ok()?;
            if decompressed.len() != orig_len {
                return None;
            }
            out.extend_from_slice(&decompressed);
        } else {
            out.extend_from_slice(table_src);
        }

        // Pad to 4-byte boundary as required by SFNT
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }

        let rec = &mut out[table_records_start + i * 16..table_records_start + (i + 1) * 16];
        rec[0..4].copy_from_slice(tag);
        rec[4..8].copy_from_slice(orig_checksum);
        rec[8..12].copy_from_slice(&sfnt_offset.to_be_bytes());
        rec[12..16].copy_from_slice(&(orig_len as u32).to_be_bytes());
    }

    Some(out)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use cosmic_text::fontdb::Database;
    use serde_json::json;

    const WOFF2: &[u8] = include_bytes!("../tests/data/fraunces.woff2");
    const TTF: &[u8] = include_bytes!("../tests/data/fraunces.ttf");

    fn tables(sfnt: &[u8]) -> Vec<(&[u8], &[u8])> {
        let count = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
        let int = |at: usize| u32::from_be_bytes(sfnt[at..at + 4].try_into().unwrap()) as usize;
        let mut out: Vec<_> = (0..count)
            .map(|i| 12 + i * 16)
            .map(|r| (&sfnt[r..r + 4], &sfnt[int(r + 8)..int(r + 8) + int(r + 12)]))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn woff2_gives_the_tables_of_the_font() {
        let decoded = decode_font_to_sfnt(WOFF2).unwrap();
        let (got, want) = (tables(&decoded), tables(TTF));
        assert_eq!(got.len(), want.len());
        for ((tag, got), (_, want)) in got.iter().zip(&want) {
            // The outlines may be packed another way, and `head` holds a checksum of the file.
            if ![b"glyf", b"loca", b"head"].map(|t| &t[..]).contains(tag) {
                assert!(got == want, "{}", String::from_utf8_lossy(tag));
            }
        }
        assert_eq!(decode_font_to_sfnt(&WOFF2[..WOFF2.len() / 2]), None);
    }

    #[test]
    fn a_font_of_the_document_takes_the_place_of_the_installed_one() {
        let mut db = Database::new();
        db.load_font_data(TTF.to_vec());
        let installed = db.faces().next().unwrap().id;
        let family = db.faces().next().unwrap().families[0].0.clone();
        let encode = |font: &[u8]| base64::engine::general_purpose::STANDARD.encode(font);
        let broken = json!({ "fonts": [{ "family": family, "data": encode(b"OTTO, and no tables") }] });
        load_embedded_fonts!(db, &broken);
        assert_eq!(db.faces().next().unwrap().id, installed);

        let data = encode(WOFF2);
        let document = json!({ "fonts": [{ "family": family, "data": data }] });
        load_embedded_fonts!(db, &document);
        assert_eq!(db.len(), 1);
        assert!(db.face(installed).is_none());
    }

    #[test]
    fn a_font_of_the_document_brings_neither_a_collection_nor_svg_glyphs() {
        let embedded = |sfnt: &[u8]| {
            // As WOFF without compression, which says itself what kind of font it carries.
            let tables = u16::from_be_bytes([sfnt[4], sfnt[5]]) as usize;
            let mut woff = b"wOFF".to_vec();
            woff.extend(&sfnt[..4]);
            woff.extend([0, 0, 0, 0]);
            woff.extend(&sfnt[4..6]);
            woff.resize(44, 0);
            for record in sfnt[12..12 + tables * 16].chunks(16) {
                let at = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
                woff.extend(&record[..4]);
                woff.extend(((44 + tables * 20 + at) as u32).to_be_bytes());
                woff.extend(&record[12..16]);
                woff.extend(&record[12..16]);
                woff.extend(&record[4..8]);
            }
            woff.extend(sfnt);
            let data = base64::engine::general_purpose::STANDARD.encode(woff);
            let meta = serde_json::json!({ "fonts": [{ "family": "Fraunces", "data": data }] });
            embedded_fonts(&meta).pop().map(|(_, sfnt)| sfnt)
        };
        let mut font = include_bytes!("../tests/data/fraunces.ttf").to_vec();
        font[12..16].copy_from_slice(b"SVG ");
        let got = embedded(&font).unwrap();
        assert_eq!(&got[12..16], b"SVG!");
        font[..4].copy_from_slice(b"ttcf");
        assert_eq!(embedded(&font), None);
    }
}
