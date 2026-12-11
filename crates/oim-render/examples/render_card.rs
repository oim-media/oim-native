// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

use oim_render::{OimDocument, RenderOptions};
use std::env;
use std::fs;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 4 {
        eprintln!("Usage: render_card <input.oim.png> <lang> <output.png>");
        std::process::exit(1);
    }
    let bytes = fs::read(&args[1])?;
    let doc = OimDocument::from_bytes(&bytes)?;
    println!(
        "Opened {}x{} OIM (security={:?}, languages={:?})",
        doc.width(),
        doc.height(),
        doc.security_status(),
        doc.languages()
    );

    let png = doc.render_png(&RenderOptions {
        language: Some(args[2].clone()),
        ..Default::default()
    })?;
    fs::write(&args[3], &png)?;
    println!("Wrote {} ({} bytes)", args[3], png.len());
    Ok(())
}
