// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Cross-platform native PC store/launcher demo using `oim-render` + `eframe`/`egui`.
//!
//! Demonstrates how a native desktop launcher (Windows, macOS, Linux — zero WebView)
//! loads ONE signed `.oim.png` per store card and switches all cards across languages
//! and palettes instantaneously in pure native RGBA8 GPU textures.

use eframe::egui;
use oim_render::{OimDocument, RenderOptions};
use std::path::PathBuf;
use std::time::Instant;

struct CardEntry {
    title: String,
    file_kb: usize,
    doc: OimDocument,
    texture: Option<egui::TextureHandle>,
    last_render_ms: f32,
}

struct StoreDemoApp {
    cards: Vec<CardEntry>,
    selected_lang: String,
    selected_palette: Option<String>,
    all_languages: Vec<String>,
    total_render_ms: f32,
    dirty: bool,
}

impl StoreDemoApp {
    fn new() -> Self {
        let fixtures = find_fixtures_dir();
        let files = [
            ("Mark Encyclopedia", "mark_card.oim.png"),
            ("La Luz (10 languages)", "la-luz.oim.png"),
            ("0-Request Benchmark", "bench_card.oim.png"),
        ];

        let mut cards = Vec::new();
        let mut all_languages: Vec<String> = Vec::new();

        for (title, fname) in files {
            let path = fixtures.join(fname);
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(doc) = OimDocument::from_bytes(&bytes)
            {
                for lang in doc.languages() {
                    if !all_languages.iter().any(|l| l.eq_ignore_ascii_case(lang)) {
                        all_languages.push(lang.clone());
                    }
                }
                cards.push(CardEntry {
                    title: title.to_string(),
                    file_kb: bytes.len().div_ceil(1024),
                    doc,
                    texture: None,
                    last_render_ms: 0.0,
                });
            }
        }

        if all_languages.is_empty() {
            all_languages.push("en".to_string());
        }

        Self {
            cards,
            selected_lang: "es".to_string(),
            selected_palette: None,
            all_languages,
            total_render_ms: 0.0,
            dirty: true,
        }
    }

    fn rerender_all(&mut self, ctx: &egui::Context) {
        let mut total = 0.0f32;
        for (idx, card) in self.cards.iter_mut().enumerate() {
            let start = Instant::now();
            // Render at crisp preview size (max 640px wide) to upload directly to GPU texture
            let w = card.doc.width().min(640);
            let h = ((card.doc.height() as f32 / card.doc.width().max(1) as f32) * w as f32)
                .round()
                .max(1.0) as u32;
            let opts = RenderOptions {
                language: Some(self.selected_lang.clone()),
                palette: self.selected_palette.clone(),
                width: Some(w),
                height: Some(h),
            };
            if let Ok(rendered) = card.doc.render(&opts) {
                let elapsed = start.elapsed().as_secs_f32() * 1000.0;
                card.last_render_ms = elapsed;
                total += elapsed;

                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                    [rendered.width as usize, rendered.height as usize],
                    &rendered.rgba,
                );
                let tex = ctx.load_texture(
                    format!("oim-card-{idx}"),
                    color_img,
                    egui::TextureOptions::LINEAR,
                );
                card.texture = Some(tex);
            }
        }
        self.total_render_ms = total;
        self.dirty = false;
    }
}

impl eframe::App for StoreDemoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.dirty {
            self.rerender_all(ctx);
        }

        egui::TopBottomPanel::top("launcher_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("OIM Native Store Demo");
                ui.separator();
                ui.label("Global Language:");
                for lang in &self.all_languages {
                    let active = self.selected_lang.eq_ignore_ascii_case(lang);
                    if ui
                        .selectable_label(active, lang.to_uppercase())
                        .clicked()
                        && !active
                    {
                        self.selected_lang = lang.clone();
                        self.dirty = true;
                    }
                }
                ui.separator();
                ui.label("Palette:");
                for (label, val) in [
                    ("Default", None),
                    ("Light", Some("light".to_string())),
                    ("Dark", Some("dark".to_string())),
                ] {
                    let active = self.selected_palette == val;
                    if ui.selectable_label(active, label).clicked() && !active {
                        self.selected_palette = val;
                        self.dirty = true;
                    }
                }
            });
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("metrics_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Pure Rust + RGBA8 GPU textures (0 WebView, 0 extra HTTP requests) | {} cards rendered in {:.1} ms",
                    self.cards.len(),
                    self.total_render_ms
                ));
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(8.0);
                ui.columns(self.cards.len().clamp(1, 3), |cols| {
                    for (i, card) in self.cards.iter().enumerate() {
                        let col = &mut cols[i % cols.len()];
                        egui::Frame::group(col.style())
                            .inner_margin(10.0)
                            .corner_radius(8.0)
                            .show(col, |ui| {
                                ui.strong(&card.title);
                                ui.add_space(6.0);
                                if let Some(tex) = &card.texture {
                                    let avail_w = ui.available_width().max(120.0);
                                    let aspect = tex.size_vec2().y / tex.size_vec2().x.max(1.0);
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(egui::vec2(avail_w, avail_w * aspect))
                                            .corner_radius(6.0),
                                    );
                                }
                                ui.add_space(8.0);
                                ui.monospace(format!(
                                    "{}x{} · {} KB · {:.1} ms",
                                    card.doc.width(),
                                    card.doc.height(),
                                    card.file_kb,
                                    card.last_render_ms
                                ));
                                ui.small(format!(
                                    "Security: {:?} | Re-edit: {:?}",
                                    card.doc.security_status(),
                                    card.doc.reedit_permission()
                                ));
                                ui.small(format!(
                                    "Languages ({}): {}",
                                    card.doc.languages().len(),
                                    card.doc.languages().join(", ")
                                ));
                            });
                    }
                });
            });
        });
    }
}

fn find_fixtures_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.join("../../tests/fixtures")
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 680.0])
            .with_title("OIM Native Store Demo — Pure Rust (Zero WebView)"),
        ..Default::default()
    };
    eframe::run_native(
        "OIM Native Store Demo",
        options,
        Box::new(|_cc| Ok(Box::new(StoreDemoApp::new()))),
    )
}
