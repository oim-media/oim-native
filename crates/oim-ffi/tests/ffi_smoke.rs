// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oim::{
    OimStatus, oim_free, oim_free_buffer, oim_height, oim_language_at, oim_language_count,
    oim_open_bytes, oim_render_png, oim_render_rgba, oim_width,
};
use std::ffi::{CStr, CString};
use std::path::Path;
use std::ptr;

#[test]
fn c_abi_opens_queries_and_renders_rgba_and_png() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/mark_card.oim.png");
    let bytes = std::fs::read(&path).expect("fixture");

    let mut status = OimStatus::ErrNullPtr;
    let doc = unsafe { oim_open_bytes(bytes.as_ptr(), bytes.len(), &mut status) };
    assert_eq!(status, OimStatus::Ok);
    assert!(!doc.is_null());

    let w = unsafe { oim_width(doc) };
    let h = unsafe { oim_height(doc) };
    assert_eq!((w, h), (800, 800));

    let count = unsafe { oim_language_count(doc) };
    assert!(count >= 2);
    let first_lang = unsafe { CStr::from_ptr(oim_language_at(doc, 0)) }
        .to_str()
        .expect("utf8");
    assert!(!first_lang.is_empty());

    // Render RGBA at 400x400
    let lang = CString::new("es").expect("cstring");
    let mut rgba = vec![0u8; 400 * 400 * 4];
    let st = unsafe {
        oim_render_rgba(
            doc,
            lang.as_ptr(),
            ptr::null(),
            400,
            400,
            rgba.as_mut_ptr(),
            rgba.len(),
        )
    };
    assert_eq!(st, OimStatus::Ok);
    assert!(rgba.iter().any(|&b| b != 0));

    // Render PNG
    let mut png_ptr: *mut u8 = ptr::null_mut();
    let mut png_len: usize = 0;
    let st_png = unsafe {
        oim_render_png(
            doc,
            lang.as_ptr(),
            ptr::null(),
            0,
            0,
            &mut png_ptr,
            &mut png_len,
        )
    };
    assert_eq!(st_png, OimStatus::Ok);
    assert!(!png_ptr.is_null());
    assert!(png_len > 1024);

    unsafe {
        oim_free_buffer(png_ptr, png_len);
        oim_free(doc);
    }
}
