// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Batch renderer for visual parity testing against `@oim-media/spec` golden vectors.
//!
//! Usage:
//!   cargo run --release -p oim-render --example parity_render -- <vectors-dir> <out-dir>
//!
//! Then compare against web goldens using `oim-open/packages/spec/tools/parity.mjs`:
//!   node ../oim-open/packages/spec/tools/parity.mjs <out-dir> --renderer native \
//!     --golden-dir ../oim-open/packages/spec/vectors-2/golden \
//!     --vectors-dir ../oim-open/packages/spec/vectors-2

use oim_render::{OimDocument, RenderOptions};
use std::env;
use std::fs;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: parity_render <vectors-dir> <out-dir>");
        std::process::exit(1);
    }
    let vectors_dir = Path::new(&args[1]);
    let out_dir = Path::new(&args[2]);
    fs::create_dir_all(out_dir)?;

    let mut entries: Vec<_> = fs::read_dir(vectors_dir)?
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(".oim.png"))
        })
        .collect();
    entries.sort_by_key(|e| e.file_name());

    let mut ok = 0usize;
    let mut failed = 0usize;

    for entry in entries {
        let path = entry.path();
        let fname = entry.file_name();
        let Some(name) = fname.to_str() else {
            continue;
        };
        let stem = name.trim_end_matches(".oim.png");
        let bytes = fs::read(&path)?;

        // Conformance vectors include unsigned/synthetic tests, so open without refusing unsigned
        match OimDocument::from_bytes_with_policy(&bytes, false) {
            Ok(doc) => {
                // Match web golden viewport: 800x600 letterboxed when canvas exceeds 800x600
                let opts = if doc.width() > 800 || doc.height() > 600 {
                    RenderOptions {
                        width: Some(800),
                        height: Some(600),
                        letterbox: true,
                        ..Default::default()
                    }
                } else {
                    RenderOptions::default()
                };
                match doc.render_png(&opts) {
                    Ok(png) => {
                        let out_path = out_dir.join(format!("{stem}.png"));
                        fs::write(&out_path, &png)?;
                        ok += 1;
                    }
                    Err(e) => {
                        eprintln!("FAIL render {stem}: {e}");
                        failed += 1;
                    }
                }
            }
            Err(e) => {
                eprintln!("FAIL open {stem}: {e}");
                failed += 1;
            }
        }
    }

    println!("Rendered {ok} vectors ({failed} failed) into {}", out_dir.display());
    Ok(())
}
