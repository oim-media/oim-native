// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use flate2::read::ZlibDecoder;
use std::io::Read;

/// Convert a WOFF 1.0 font buffer into a raw SFNT (TTF/OTF) font buffer for `cosmic-text`/`fontdb`.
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
