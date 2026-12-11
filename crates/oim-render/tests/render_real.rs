// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oim_render::{OimDocument, RenderError, RenderOptions};
use std::path::Path;

fn fixture(name: &str) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("failed to read {}: {e}", p.display()))
}

#[test]
fn renders_mark_card_in_spanish_and_english_with_distinct_pixels() {
    let bytes = fixture("mark_card.oim.png");
    let doc = OimDocument::from_bytes(&bytes).expect("signed mark_card.oim.png must open");

    assert_eq!(doc.width(), 800);
    assert_eq!(doc.height(), 800);
    assert!(doc.languages().iter().any(|l| l == "es"));
    assert!(doc.languages().iter().any(|l| l == "en"));

    let es = doc
        .render(&RenderOptions {
            language: Some("es".into()),
            ..Default::default()
        })
        .expect("es render");
    let en = doc
        .render(&RenderOptions {
            language: Some("en".into()),
            ..Default::default()
        })
        .expect("en render");

    assert_eq!(es.rgba.len(), 800 * 800 * 4);
    assert_eq!(en.rgba.len(), 800 * 800 * 4);
    assert_ne!(
        es.rgba, en.rgba,
        "ES and EN renders must differ because text layers are localized"
    );

    let png_es = es.encode_png().expect("encode es png");
    let png_en = en.encode_png().expect("encode en png");
    assert_eq!(&png_es[0..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png_en[0..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn renders_la_luz_with_base_layer_and_scaled_dimensions() {
    let bytes = fixture("la-luz.oim.png");
    let doc = OimDocument::from_bytes(&bytes).expect("signed la-luz.oim.png must open");

    let half_w = (doc.width() / 2).max(1);
    let half_h = (doc.height() / 2).max(1);

    let img_es = doc
        .render(&RenderOptions {
            language: Some("es".into()),
            width: Some(half_w),
            height: Some(half_h),
            ..Default::default()
        })
        .expect("scaled es render");
    let img_en = doc
        .render(&RenderOptions {
            language: Some("en".into()),
            width: Some(half_w),
            height: Some(half_h),
            ..Default::default()
        })
        .expect("scaled en render");

    assert_eq!(img_es.rgba.len(), (half_w * half_h * 4) as usize);
    assert_ne!(img_es.rgba, img_en.rgba);
}

#[test]
fn refuses_non_oim_or_tampered_bytes() {
    let err = OimDocument::from_bytes(b"not a png").err().expect("must fail");
    assert!(matches!(err, RenderError::Extract(_)));
}
