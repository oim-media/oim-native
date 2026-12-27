// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::expect_used, clippy::unwrap_used)]

use oim_render::{OimDocument, RenderError, RenderOptions, SecurityStatus};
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

#[test]
fn refuses_every_tampered_vector() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/vectors/tampered");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).expect("tampered vectors").flatten() {
        seen += 1;
        let bytes = std::fs::read(entry.path()).expect("read");
        let err = OimDocument::from_bytes(&bytes).err();
        assert!(matches!(err, Some(RenderError::Refused(_))), "{:?}", entry.path());
    }
    assert_eq!(seen, 5);
}

/// A red 40 x 30 picture that carries `document` as its OIM metadata.
fn red_picture_with(document: &str) -> Vec<u8> {
    let mut picture = tiny_skia::Pixmap::new(40, 30).expect("pixmap");
    picture.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
    let mut png = picture.encode_png().expect("png");
    let mut body = b"tEXtOIM_Data\0".to_vec();
    body.extend_from_slice(document.as_bytes());
    let mut crc = flate2::Crc::new();
    crc.update(&body);
    let mut chunk = (body.len() as u32 - 4).to_be_bytes().to_vec();
    chunk.extend_from_slice(&body);
    chunk.extend_from_slice(&crc.sum().to_be_bytes());
    let end = png.len() - 12;
    png.splice(end..end, chunk);
    png
}

const BLUE_OVER_ALL: &str = r##"{"oim":"2.0.0","canvas":{"width":80,"height":80},"layers":[
    {"id":"a","type":"shape","box":{"x":0,"y":0,"width":80,"height":80},
     "geometry":{"kind":"rect"},"fills":[{"kind":"color","value":"#0000ff"}]}]"##;

#[test]
fn an_unsigned_file_shows_its_picture_and_none_of_its_layers() {
    let bytes = red_picture_with(&format!("{BLUE_OVER_ALL}}}"));
    let doc = OimDocument::from_bytes(&bytes).expect("opens as a picture");
    assert_eq!(doc.security_status(), SecurityStatus::Unsigned);
    assert_eq!((doc.width(), doc.height()), (40, 30), "the size of the picture");
    let image = doc.render(&RenderOptions::default()).expect("render");
    assert!(image.rgba.chunks(4).all(|p| p == [255, 0, 0, 255]));

    // The caller that asks for it still gets the layers.
    let doc = OimDocument::from_bytes_with_policy(&bytes, false).expect("open");
    let image = doc.render(&RenderOptions::default()).expect("render");
    assert!(image.rgba.chunks(4).all(|p| p == [0, 0, 255, 255]));
}

#[test]
fn refuses_a_file_signed_with_an_unknown_key() {
    let signed = r#","signature":"AAAA","key_version":"nobody"}"#;
    let err = OimDocument::from_bytes(&red_picture_with(&format!("{BLUE_OVER_ALL}{signed}"))).err();
    assert!(matches!(err, Some(RenderError::Refused(SecurityStatus::UnknownKey))), "{err:?}");
}
