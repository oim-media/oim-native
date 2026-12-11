// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Cross-platform native PC store/launcher demo using `oim-render` + `eframe`/`egui`.
//!
//! Includes two tabs:
//! - **Local Fixtures**: 3 bundled signed `.oim.png` cards rendered in a store grid.
//! - **Public Library**: browses `https://library.oim.media/v1/showcase`, downloads any public
//!   `.oim.png` once, verifies ECDSA offline, and renders it natively with live language switching.

use eframe::egui;
use oim_render::{OimDocument, RenderOptions};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

const SHOWCASE_URL: &str = "https://library.oim.media/v1/showcase?limit=24";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Local,
    Library,
}

#[derive(Clone)]
struct LibraryItem {
    title: String,
    category: String,
    media_url: String,
}

struct CardEntry {
    title: String,
    file_kb: usize,
    doc: OimDocument,
    texture: Option<egui::TextureHandle>,
    last_render_ms: f32,
}

enum BgEvent {
    CatalogLoaded(Result<Vec<LibraryItem>, String>),
    WorkLoaded {
        title: String,
        result: Result<(Vec<u8>, OimDocument), String>,
    },
}

struct StoreDemoApp {
    tab: Tab,
    cards: Vec<CardEntry>,
    selected_lang: String,
    selected_palette: Option<String>,
    all_languages: Vec<String>,
    total_render_ms: f32,
    dirty: bool,

    // Public Library state
    library_items: Vec<LibraryItem>,
    library_loading: bool,
    library_error: Option<String>,
    library_filter: String,
    active_library_card: Option<CardEntry>,
    loading_work_title: Option<String>,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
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

        let (tx, rx) = mpsc::channel();
        Self {
            tab: Tab::Local,
            cards,
            selected_lang: "es".to_string(),
            selected_palette: None,
            all_languages,
            total_render_ms: 0.0,
            dirty: true,
            library_items: Vec::new(),
            library_loading: false,
            library_error: None,
            library_filter: String::new(),
            active_library_card: None,
            loading_work_title: None,
            tx,
            rx,
        }
    }

    fn fetch_catalog(&mut self, ctx: egui::Context) {
        if self.library_loading {
            return;
        }
        self.library_loading = true;
        self.library_error = None;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<Vec<LibraryItem>, String> {
                let mut resp = ureq::get(SHOWCASE_URL)
                    .call()
                    .map_err(|e| format!("HTTP error: {e}"))?;
                let body = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Read error: {e}"))?;
                let json: Value =
                    serde_json::from_str(&body).map_err(|e| format!("JSON error: {e}"))?;
                let items = json
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|it| it.get("type").and_then(Value::as_str) == Some("image"))
                            .filter_map(|it| {
                                let title = it
                                    .get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Untitled")
                                    .to_string();
                                let category = it
                                    .get("category")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let media_url = it.get("media_url")?.as_str()?.to_string();
                                Some(LibraryItem {
                                    title,
                                    category,
                                    media_url,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(items)
            })();
            let _ = tx.send(BgEvent::CatalogLoaded(res));
            ctx.request_repaint();
        });
    }

    fn load_library_item(&mut self, item: &LibraryItem, ctx: egui::Context) {
        self.loading_work_title = Some(item.title.clone());
        self.library_error = None;
        let tx = self.tx.clone();
        let url = item.media_url.clone();
        let title = item.title.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<(Vec<u8>, OimDocument), String> {
                let mut resp = ureq::get(&url)
                    .call()
                    .map_err(|e| format!("Download failed: {e}"))?;
                let bytes = resp
                    .body_mut()
                    .with_config()
                    .limit(25 * 1024 * 1024)
                    .read_to_vec()
                    .map_err(|e| format!("Body read failed: {e}"))?;
                // Open with security policy (or fallback to unverified if a legacy/unsigned work)
                let doc = OimDocument::from_bytes(&bytes)
                    .or_else(|_| OimDocument::from_bytes_with_policy(&bytes, false))
                    .map_err(|e| format!("OIM decode failed: {e}"))?;
                Ok((bytes, doc))
            })();
            let _ = tx.send(BgEvent::WorkLoaded { title, result });
            ctx.request_repaint();
        });
    }

    fn poll_bg(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::CatalogLoaded(Ok(items)) => {
                    self.library_loading = false;
                    self.library_items = items;
                }
                BgEvent::CatalogLoaded(Err(e)) => {
                    self.library_loading = false;
                    self.library_error = Some(e);
                }
                BgEvent::WorkLoaded { title, result } => {
                    self.loading_work_title = None;
                    match result {
                        Ok((bytes, doc)) => {
                            for lang in doc.languages() {
                                if !self
                                    .all_languages
                                    .iter()
                                    .any(|l| l.eq_ignore_ascii_case(lang))
                                {
                                    self.all_languages.push(lang.clone());
                                }
                            }
                            self.active_library_card = Some(CardEntry {
                                title,
                                file_kb: bytes.len().div_ceil(1024),
                                doc,
                                texture: None,
                                last_render_ms: 0.0,
                            });
                            self.dirty = true;
                        }
                        Err(e) => {
                            self.library_error = Some(e);
                        }
                    }
                }
            }
        }
    }

    fn render_card(
        card: &mut CardEntry,
        tex_name: &str,
        lang: &str,
        palette: &Option<String>,
        max_w: u32,
        ctx: &egui::Context,
    ) -> f32 {
        let start = Instant::now();
        let w = card.doc.width().min(max_w);
        let h = ((card.doc.height() as f32 / card.doc.width().max(1) as f32) * w as f32)
            .round()
            .max(1.0) as u32;
        let opts = RenderOptions {
            language: Some(lang.to_string()),
            palette: palette.clone(),
            width: Some(w),
            height: Some(h),
        };
        if let Ok(rendered) = card.doc.render(&opts) {
            let elapsed = start.elapsed().as_secs_f32() * 1000.0;
            card.last_render_ms = elapsed;
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [rendered.width as usize, rendered.height as usize],
                &rendered.rgba,
            );
            let tex = ctx.load_texture(tex_name, color_img, egui::TextureOptions::LINEAR);
            card.texture = Some(tex);
            return elapsed;
        }
        0.0
    }

    fn rerender_visible(&mut self, ctx: &egui::Context) {
        let mut total = 0.0f32;
        match self.tab {
            Tab::Local => {
                for (idx, card) in self.cards.iter_mut().enumerate() {
                    total += Self::render_card(
                        card,
                        &format!("oim-card-{idx}"),
                        &self.selected_lang,
                        &self.selected_palette,
                        640,
                        ctx,
                    );
                }
            }
            Tab::Library => {
                if let Some(card) = self.active_library_card.as_mut() {
                    total += Self::render_card(
                        card,
                        "oim-library-active",
                        &self.selected_lang,
                        &self.selected_palette,
                        900,
                        ctx,
                    );
                }
            }
        }
        self.total_render_ms = total;
        self.dirty = false;
    }
}

impl eframe::App for StoreDemoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bg();
        if self.dirty {
            self.rerender_visible(ctx);
        }

        egui::TopBottomPanel::top("launcher_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("OIM Native Store");
                ui.separator();
                if ui
                    .selectable_label(self.tab == Tab::Local, "Local Fixtures")
                    .clicked()
                {
                    self.tab = Tab::Local;
                    self.dirty = true;
                }
                if ui
                    .selectable_label(self.tab == Tab::Library, "Public Library")
                    .clicked()
                {
                    self.tab = Tab::Library;
                    if self.library_items.is_empty() && !self.library_loading {
                        self.fetch_catalog(ctx.clone());
                    }
                    self.dirty = true;
                }
                ui.separator();
                ui.label("Lang:");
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
                    "Pure Rust + RGBA8 GPU textures (0 WebView) | Render: {:.1} ms",
                    self.total_render_ms
                ));
            });
        });

        match self.tab {
            Tab::Local => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add_space(8.0);
                        ui.columns(self.cards.len().clamp(1, 3), |cols| {
                            for (i, card) in self.cards.iter().enumerate() {
                                let col = &mut cols[i % cols.len()];
                                draw_card_panel(col, card);
                            }
                        });
                    });
                });
            }
            Tab::Library => {
                let mut clicked_item: Option<LibraryItem> = None;
                egui::SidePanel::left("library_list")
                    .default_width(300.0)
                    .show(ctx, |ui| {
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.strong("library.oim.media");
                            if ui.button("Refresh").clicked() {
                                self.fetch_catalog(ctx.clone());
                            }
                        });
                        ui.add(
                            egui::TextEdit::singleline(&mut self.library_filter)
                                .hint_text("Filter works..."),
                        );
                        ui.separator();
                        if self.library_loading {
                            ui.label("Loading public catalog...");
                        }
                        if let Some(err) = &self.library_error {
                            ui.colored_label(egui::Color32::LIGHT_RED, err);
                        }
                        let q = self.library_filter.to_lowercase();
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for item in &self.library_items {
                                if !q.is_empty()
                                    && !item.title.to_lowercase().contains(&q)
                                    && !item.category.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                let resp = ui.group(|ui| {
                                    ui.set_width(ui.available_width());
                                    ui.strong(&item.title);
                                    if !item.category.is_empty() {
                                        ui.small(&item.category);
                                    }
                                    if ui.button("Open in Native Renderer").clicked() {
                                        clicked_item = Some(item.clone());
                                    }
                                });
                                let _ = resp;
                            }
                        });
                    });

                if let Some(item) = clicked_item {
                    self.load_library_item(&item, ctx.clone());
                }

                egui::CentralPanel::default().show(ctx, |ui| {
                    if let Some(title) = &self.loading_work_title {
                        ui.centered_and_justified(|ui| {
                            ui.heading(format!("Downloading & verifying '{title}'..."));
                        });
                    } else if let Some(card) = &self.active_library_card {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            draw_card_panel(ui, card);
                        });
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                "Select any public .oim.png from library.oim.media on the left to test native parity.",
                            );
                        });
                    }
                });
            }
        }
    }
}

fn draw_card_panel(ui: &mut egui::Ui, card: &CardEntry) {
    egui::Frame::group(ui.style())
        .inner_margin(10.0)
        .corner_radius(8.0)
        .show(ui, |ui| {
            ui.strong(&card.title);
            ui.add_space(6.0);
            if let Some(tex) = &card.texture {
                let avail_w = ui.available_width().clamp(120.0, 680.0);
                let aspect = tex.size_vec2().y / tex.size_vec2().x.max(1.0);
                let max_h = 560.0;
                let (w, h) = if avail_w * aspect > max_h {
                    (max_h / aspect, max_h)
                } else {
                    (avail_w, avail_w * aspect)
                };
                ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(egui::vec2(w, h))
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

fn find_fixtures_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.join("../../tests/fixtures")
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 740.0])
            .with_title("OIM Native Store Demo — Pure Rust (Zero WebView)"),
        ..Default::default()
    };
    eframe::run_native(
        "OIM Native Store Demo",
        options,
        Box::new(|_cc| Ok(Box::new(StoreDemoApp::new()))),
    )
}
