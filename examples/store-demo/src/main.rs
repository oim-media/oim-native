// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! Native PC OIM Viewer (`oim-render` + `eframe`/`egui`, zero WebView).
//!
//! - **Main view:** focused viewer for the currently open `.oim.png` with live language & palette switching.
//! - **Optional Library view:** masonry grid of public works from `https://library.oim.media/v1/showcase`
//!   displaying every thumbnail at its real `aspect_ratio`, with search and pagination (`next_cursor`).

use eframe::egui;
use oim_render::{OimDocument, RenderOptions};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

const SHOWCASE_API: &str = "https://library.oim.media/v1/showcase?limit=24";

#[derive(Clone)]
struct LibraryItem {
    id: String,
    title: String,
    category: String,
    aspect_ratio: f32,
    thumbnail_url: String,
    media_url: String,
}

struct ActiveWork {
    title: String,
    file_kb: usize,
    doc: OimDocument,
    texture: Option<egui::TextureHandle>,
    last_render_ms: f32,
}

enum BgEvent {
    CatalogPage {
        append: bool,
        result: Result<(Vec<LibraryItem>, Option<String>), String>,
    },
    ThumbLoaded {
        id: String,
        rgba: Vec<u8>,
        width: usize,
        height: usize,
    },
    WorkLoaded {
        seq: u64,
        title: String,
        result: Result<(usize, Box<OimDocument>, oim_render::RenderedImage, f32), String>,
    },
}

struct NativeViewerApp {
    // Active viewer state
    work: Option<ActiveWork>,
    selected_lang: String,
    selected_palette: Option<String>,
    playing: bool,
    anim_start: Option<Instant>,
    last_hit_layer: Option<String>,
    dirty: bool,
    loading_work: Option<String>,
    preview_tex: Option<egui::TextureHandle>,
    lang_blur_start: Option<Instant>,
    lang_blur_tex: Option<egui::TextureHandle>,
    frame_buf: Vec<u8>,
    last_viewport_px: (u32, u32),
    load_seq: u64,
    error_banner: Option<String>,

    // Optional Library view (toggleable like viewer-desktop)
    show_library: bool,
    library_items: Vec<LibraryItem>,
    library_next_cursor: Option<String>,
    library_loading: bool,
    library_filter: String,
    thumbs: HashMap<String, egui::TextureHandle>,
    thumbs_requested: HashSet<String>,

    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

impl NativeViewerApp {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            work: None,
            selected_lang: "es".to_string(),
            selected_palette: None,
            playing: false,
            anim_start: None,
            last_hit_layer: None,
            dirty: false,
            loading_work: None,
            preview_tex: None,
            lang_blur_start: None,
            lang_blur_tex: None,
            frame_buf: Vec::new(),
            last_viewport_px: (1120, 680),
            load_seq: 0,
            error_banner: None,
            show_library: false,
            library_items: Vec::new(),
            library_next_cursor: None,
            library_loading: false,
            library_filter: String::new(),
            thumbs: HashMap::new(),
            thumbs_requested: HashSet::new(),
            tx,
            rx,
        }
    }

    fn open_local_path(&mut self, path: &std::path::Path, ctx: egui::Context) {
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("local.oim.png")
            .to_string();
        self.loading_work = Some(title.clone());
        self.preview_tex = None;
        self.show_library = false;
        self.error_banner = None;
        let tx = self.tx.clone();
        let path_buf = path.to_path_buf();
        let preferred_lang = self.selected_lang.clone();
        let preferred_palette = self.selected_palette.clone();
        let avail_px = self.last_viewport_px;
        std::thread::spawn(move || {
            let result = (|| -> Result<(usize, Box<OimDocument>, oim_render::RenderedImage, f32), String> {
                let bytes = std::fs::read(&path_buf)
                    .map_err(|e| format!("Failed to read {title}: {e}"))?;
                hydrate_oim_bytes(&bytes, &preferred_lang, preferred_palette, avail_px)
            })();
            let _ = tx.send(BgEvent::WorkLoaded { seq, title, result });
            ctx.request_repaint();
        });
    }

    fn set_active_work(&mut self, title: String, byte_len: usize, doc: OimDocument) {
        if !doc
            .languages()
            .iter()
            .any(|l| l.eq_ignore_ascii_case(&self.selected_lang))
            && let Some(first) = doc.languages().first()
        {
            self.selected_lang = first.clone();
        }
        let auto_play = doc.has_animations();
        self.work = Some(ActiveWork {
            title,
            file_kb: byte_len.div_ceil(1024),
            doc,
            texture: None,
            last_render_ms: 0.0,
        });
        self.playing = auto_play;
        self.anim_start = if auto_play { Some(Instant::now()) } else { None };
        self.last_hit_layer = None;
        self.show_library = false;
        self.dirty = true;
    }

    fn rerender_work(&mut self, ctx: &egui::Context) {
        let Some(work) = self.work.as_mut() else {
            self.dirty = false;
            return;
        };
        let start = Instant::now();
        let (w, h) = target_render_size(&work.doc, self.last_viewport_px);
        let time_ms = if self.playing {
            Some(
                self.anim_start
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    .as_secs_f64()
                    * 1000.0,
            )
        } else {
            None
        };
        let opts = RenderOptions {
            language: Some(self.selected_lang.clone()),
            palette: self.selected_palette.clone(),
            width: Some(w),
            height: Some(h),
            letterbox: false,
            time_ms,
        };
        let needed = (w as usize) * (h as usize) * 4;
        if self.frame_buf.len() != needed {
            self.frame_buf.resize(needed, 0);
        }
        if let Ok((rw, rh)) = work.doc.render_into(&opts, &mut self.frame_buf) {
            work.last_render_ms = start.elapsed().as_secs_f32() * 1000.0;
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [rw as usize, rh as usize],
                &self.frame_buf[..(rw as usize) * (rh as usize) * 4],
            );
            if let Some(tex) = work.texture.as_mut() {
                tex.set(color_img, egui::TextureOptions::LINEAR);
            } else {
                let tex = ctx.load_texture("oim-viewer-main", color_img, egui::TextureOptions::LINEAR);
                work.texture = Some(tex);
            }
        }
        self.dirty = false;
    }

    fn fetch_catalog(&mut self, cursor: Option<String>, ctx: egui::Context) {
        if self.library_loading {
            return;
        }
        self.library_loading = true;
        self.error_banner = None;
        let append = cursor.is_some();
        let tx = self.tx.clone();
        let url = match cursor {
            Some(c) => format!("{SHOWCASE_API}&cursor={c}"),
            None => SHOWCASE_API.to_string(),
        };
        std::thread::spawn(move || {
            let result = (|| -> Result<(Vec<LibraryItem>, Option<String>), String> {
                let mut resp = ureq::get(&url)
                    .call()
                    .map_err(|e| format!("HTTP error: {e}"))?;
                let body = resp
                    .body_mut()
                    .read_to_string()
                    .map_err(|e| format!("Read error: {e}"))?;
                let json: Value =
                    serde_json::from_str(&body).map_err(|e| format!("JSON error: {e}"))?;
                let next_cursor = json
                    .get("next_cursor")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let items = json
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|it| it.get("type").and_then(Value::as_str) == Some("image"))
                            .filter_map(|it| {
                                let id = it.get("id")?.as_str()?.to_string();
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
                                let aspect_ratio = it
                                    .get("aspect_ratio")
                                    .and_then(Value::as_str)
                                    .and_then(parse_aspect_ratio)
                                    .unwrap_or(1.0);
                                let thumbnail_url = it
                                    .get("thumbnail_url")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let media_url = it.get("media_url")?.as_str()?.to_string();
                                Some(LibraryItem {
                                    id,
                                    title,
                                    category,
                                    aspect_ratio,
                                    thumbnail_url,
                                    media_url,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok((items, next_cursor))
            })();
            let _ = tx.send(BgEvent::CatalogPage { append, result });
            ctx.request_repaint();
        });
    }

    fn request_thumbnail(&mut self, item: &LibraryItem, ctx: egui::Context) {
        if item.thumbnail_url.is_empty()
            || self.thumbs.contains_key(&item.id)
            || !self.thumbs_requested.insert(item.id.clone())
        {
            return;
        }
        let tx = self.tx.clone();
        let id = item.id.clone();
        let url = item.thumbnail_url.clone();
        std::thread::spawn(move || {
            if let Ok(mut resp) = ureq::get(&url).call()
                && let Ok(bytes) = resp
                    .body_mut()
                    .with_config()
                    .limit(10 * 1024 * 1024)
                    .read_to_vec()
                && let Ok(img) = image::load_from_memory(&bytes)
            {
                let rgba_img = img.to_rgba8();
                let (w, h) = rgba_img.dimensions();
                let _ = tx.send(BgEvent::ThumbLoaded {
                    id,
                    rgba: rgba_img.into_raw(),
                    width: w as usize,
                    height: h as usize,
                });
                ctx.request_repaint();
            }
        });
    }

    fn open_library_item(&mut self, item: &LibraryItem, ctx: egui::Context) {
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        self.loading_work = Some(item.title.clone());
        // Progressive load: show static thumbnail immediately (0 ms) while live .oim.png hydrates in background
        self.preview_tex = self.thumbs.get(&item.id).cloned();
        self.show_library = false;
        self.error_banner = None;
        let tx = self.tx.clone();
        let url = item.media_url.clone();
        let title = item.title.clone();
        let preferred_lang = self.selected_lang.clone();
        let preferred_palette = self.selected_palette.clone();
        let avail_px = self.last_viewport_px;
        std::thread::spawn(move || {
            let result = (|| -> Result<(usize, Box<OimDocument>, oim_render::RenderedImage, f32), String> {
                let mut resp = ureq::get(&url)
                    .call()
                    .map_err(|e| format!("Download failed: {e}"))?;
                let bytes = resp
                    .body_mut()
                    .with_config()
                    .limit(25 * 1024 * 1024)
                    .read_to_vec()
                    .map_err(|e| format!("Read failed: {e}"))?;
                hydrate_oim_bytes(&bytes, &preferred_lang, preferred_palette, avail_px)
            })();
            let _ = tx.send(BgEvent::WorkLoaded { seq, title, result });
            ctx.request_repaint();
        });
    }

    fn poll_bg(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::CatalogPage { append, result } => {
                    self.library_loading = false;
                    match result {
                        Ok((items, next)) => {
                            if append {
                                self.library_items.extend(items);
                            } else {
                                self.library_items = items;
                            }
                            self.library_next_cursor = next;
                        }
                        Err(e) => self.error_banner = Some(e),
                    }
                }
                BgEvent::ThumbLoaded {
                    id,
                    rgba,
                    width,
                    height,
                } => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
                    let tex = ctx.load_texture(
                        format!("thumb-{id}"),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(id, tex);
                }
                BgEvent::WorkLoaded { seq, title, result } => {
                    if seq != self.load_seq {
                        continue;
                    }
                    self.loading_work = None;
                    self.preview_tex = None;
                    match result {
                        Ok((file_len, doc, rendered, render_ms)) => {
                            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                [rendered.width as usize, rendered.height as usize],
                                &rendered.rgba,
                            );
                            let tex = ctx.load_texture(
                                "oim-viewer-main",
                                color_img,
                                egui::TextureOptions::LINEAR,
                            );
                            self.set_active_work(title, file_len, *doc);
                            if let Some(work) = self.work.as_mut() {
                                work.texture = Some(tex);
                                work.last_render_ms = render_ms;
                            }
                            // Already rendered off-thread: zero CPU work on UI thread!
                            self.dirty = false;
                        }
                        Err(e) => self.error_banner = Some(e),
                    }
                }
            }
        }
    }
}

impl eframe::App for NativeViewerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bg(ctx);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        if self.playing && !minimized && !self.show_library && self.work.is_some() {
            self.dirty = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        if let Some(t0) = self.lang_blur_start {
            if t0.elapsed().as_millis() < 180 {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            } else {
                self.lang_blur_start = None;
                self.lang_blur_tex = None;
            }
        }
        if self.dirty {
            self.rerender_work(ctx);
        }

        // Handle drag & drop of .oim.png files onto the native viewer window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if let Some(first) = dropped.first() {
            self.open_local_path(first, ctx.clone());
        }

        // Top toolbar (minimal, Tauri-viewer style)
        egui::TopBottomPanel::top("viewer_toolbar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.strong("OIM Native Viewer");
                ui.separator();

                if ui.button("Open File...").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("OIM Image", &["png", "oim"])
                        .pick_file()
                {
                    self.open_local_path(&path, ctx.clone());
                }

                let lib_btn = ui.selectable_label(self.show_library, "Library");
                if lib_btn.clicked() {
                    self.show_library = !self.show_library;
                    if self.show_library && self.library_items.is_empty() && !self.library_loading {
                        self.fetch_catalog(None, ctx.clone());
                    }
                }

                if !self.show_library
                    && let Some(work) = &self.work
                {
                    let langs: Vec<String> = work.doc.languages().to_vec();
                    if !langs.is_empty() {
                        ui.separator();
                        egui::ComboBox::from_id_salt("oim_lang_popup")
                            .width(72.0)
                            .selected_text(self.selected_lang.to_uppercase())
                            .show_ui(ui, |ui| {
                                for lang in &langs {
                                    let active = self.selected_lang.eq_ignore_ascii_case(lang);
                                    if ui
                                        .selectable_label(active, lang.to_uppercase())
                                        .clicked()
                                        && !active
                                    {
                                        // Soft blur transition (matching web <oim-player> language switch)
                                        if let Ok(low) = work.doc.render(&RenderOptions {
                                            language: Some(self.selected_lang.clone()),
                                            palette: self.selected_palette.clone(),
                                            width: Some(96),
                                            height: Some(
                                                ((work.doc.height() as f32 / work.doc.width().max(1) as f32) * 96.0)
                                                    .round()
                                                    .max(1.0) as u32,
                                            ),
                                            letterbox: false,
                                            time_ms: None,
                                        }) {
                                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                                [low.width as usize, low.height as usize],
                                                &low.rgba,
                                            );
                                            self.lang_blur_tex = Some(ctx.load_texture(
                                                "oim-lang-blur",
                                                img,
                                                egui::TextureOptions::LINEAR,
                                            ));
                                            self.lang_blur_start = Some(Instant::now());
                                        }
                                        self.selected_lang = lang.clone();
                                        self.dirty = true;
                                    }
                                }
                            });
                    }

                    ui.separator();
                    let palette_label = match self.selected_palette.as_deref() {
                        Some("light") => "Light",
                        Some("dark") => "Dark",
                        _ => "Auto",
                    };
                    egui::ComboBox::from_id_salt("oim_palette_popup")
                        .width(76.0)
                        .selected_text(palette_label)
                        .show_ui(ui, |ui| {
                            for (label, val) in [
                                ("Auto", None),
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
                    if work.doc.has_animations() {
                        ui.separator();
                        let label = if self.playing { "Pause" } else { "Play" };
                        if ui.selectable_label(self.playing, label).clicked() {
                            self.playing = !self.playing;
                            if self.playing {
                                self.anim_start = Some(Instant::now());
                            }
                            self.dirty = true;
                        }
                    }
                }
            });
            ui.add_space(4.0);
        });

        // Bottom status bar
        egui::TopBottomPanel::bottom("viewer_status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(err) = &self.error_banner {
                    ui.colored_label(egui::Color32::LIGHT_RED, err);
                } else if let Some(title) = &self.loading_work {
                    ui.spinner();
                    ui.label(format!("{title} · Static preview — hydrating live OIM in background..."));
                } else if self.show_library {
                    ui.label(format!(
                        "Public Library (library.oim.media) · {} works loaded",
                        self.library_items.len()
                    ));
                } else if let Some(work) = &self.work {
                    let hit_suffix = self
                        .last_hit_layer
                        .as_deref()
                        .map(|id| format!(" · hit: {id}"))
                        .unwrap_or_default();
                    ui.label(format!(
                        "{} · {}×{} · {} KB · {:?} · {:.1} ms (0 WebView){hit_suffix}",
                        work.title,
                        work.doc.width(),
                        work.doc.height(),
                        work.file_kb,
                        work.doc.security_status(),
                        work.last_render_ms
                    ));
                } else {
                    ui.label("Drop an .oim.png file here, click Open File, or browse Library.");
                }
            });
        });

        // Main canvas: either optional Library masonry grid or focused Viewer
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.show_library {
                self.draw_library_grid(ui, ctx);
            } else {
                self.draw_viewer_canvas(ui);
            }
        });
    }
}

impl NativeViewerApp {
    fn draw_viewer_canvas(&mut self, ui: &mut egui::Ui) {
        if let Some(title) = &self.loading_work {
            if let Some(preview) = &self.preview_tex {
                let avail = ui.available_size();
                let pad = 16.0;
                let max_w = (avail.x - pad * 2.0).max(64.0);
                let max_h = (avail.y - pad * 2.0).max(64.0);
                let tex_size = preview.size_vec2();
                let scale = (max_w / tex_size.x).min(max_h / tex_size.y);
                let draw_size = egui::vec2(tex_size.x * scale, tex_size.y * scale);
                ui.centered_and_justified(|ui| {
                    ui.add(
                        egui::Image::new(preview)
                            .fit_to_exact_size(draw_size)
                            .corner_radius(6.0),
                    );
                });
            } else {
                ui.centered_and_justified(|ui| {
                    ui.heading(format!("Loading '{title}'..."));
                });
            }
            return;
        }
        let Some(work) = &self.work else {
            ui.centered_and_justified(|ui| {
                ui.label("Drop an .oim.png file here or click Library.");
            });
            return;
        };
        let Some(tex) = &work.texture else {
            return;
        };

        let avail = ui.available_size();
        let pad = 16.0;
        let max_w = (avail.x - pad * 2.0).max(64.0);
        let max_h = (avail.y - pad * 2.0).max(64.0);
        let dpr = ui.ctx().pixels_per_point().max(1.0);
        let vp_px = (
            ((max_w * dpr).round() as u32).max(64),
            ((max_h * dpr).round() as u32).max(64),
        );
        if vp_px.0.abs_diff(self.last_viewport_px.0) >= 16
            || vp_px.1.abs_diff(self.last_viewport_px.1) >= 16
        {
            self.last_viewport_px = vp_px;
            self.dirty = true;
        }
        let tex_size = tex.size_vec2();
        let scale = (max_w / tex_size.x).min(max_h / tex_size.y);
        let draw_size = egui::vec2(tex_size.x * scale, tex_size.y * scale);

        let mut clicked_canvas: Option<(f32, f32)> = None;
        ui.centered_and_justified(|ui| {
            let resp = ui.add(
                egui::Image::new(tex)
                    .fit_to_exact_size(draw_size)
                    .corner_radius(6.0)
                    .sense(egui::Sense::click()),
            );
            if let (Some(t0), Some(blur_tex)) = (self.lang_blur_start, &self.lang_blur_tex) {
                let p = (t0.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0);
                // Smooth ease-out fade from blurred previous language into sharp new language
                let alpha = ((1.0 - p) * (1.0 - p) * 230.0).round() as u8;
                if alpha > 0 {
                    ui.painter().image(
                        blur_tex.id(),
                        resp.rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                    );
                }
            }
            if resp.clicked()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let rel_x = (pos.x - resp.rect.left()) / resp.rect.width().max(1.0);
                let rel_y = (pos.y - resp.rect.top()) / resp.rect.height().max(1.0);
                clicked_canvas = Some((
                    rel_x * work.doc.width() as f32,
                    rel_y * work.doc.height() as f32,
                ));
            }
        });
        if let Some((cx, cy)) = clicked_canvas {
            self.last_hit_layer = work
                .doc
                .hit_test(cx, cy, true)
                .or_else(|| work.doc.hit_test(cx, cy, false));
        }
    }

    fn draw_library_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.library_filter)
                    .desired_width(280.0)
                    .hint_text("Search public OIM library..."),
            );
            if ui.button("Refresh").clicked() {
                self.library_items.clear();
                self.library_next_cursor = None;
                self.fetch_catalog(None, ctx.clone());
            }
            if self.library_loading {
                ui.spinner();
            }
        });
        ui.add_space(8.0);

        let q = self.library_filter.to_lowercase();
        let filtered: Vec<LibraryItem> = self
            .library_items
            .iter()
            .filter(|it| {
                q.is_empty()
                    || it.title.to_lowercase().contains(&q)
                    || it.category.to_lowercase().contains(&q)
            })
            .cloned()
            .collect();

        // Adaptive masonry columns based on window width (thumbnails load lazily per visible viewport)
        let avail_w = ui.available_width();
        let num_cols = ((avail_w / 240.0).floor() as usize).clamp(2, 5);

        // Balance items across columns using each item's real aspect ratio (shortest-column masonry)
        let mut col_heights = vec![0.0f32; num_cols];
        let mut cols_items: Vec<Vec<LibraryItem>> = vec![Vec::new(); num_cols];
        for item in filtered {
            let best_col = col_heights
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(b.1))
                .map_or(0, |(idx, _)| idx);
            let inv_ar = (1.0 / item.aspect_ratio.clamp(0.4, 2.5)) + 0.18;
            col_heights[best_col] += inv_ar;
            cols_items[best_col].push(item);
        }

        let mut clicked: Option<LibraryItem> = None;
        let mut lazy_fetch: Vec<LibraryItem> = Vec::new();
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.columns(num_cols, |cols| {
                for (col_idx, col_ui) in cols.iter_mut().enumerate() {
                    for item in &cols_items[col_idx] {
                        let card_w = (col_ui.available_width() - 4.0).max(120.0);
                        let card_h = (card_w / item.aspect_ratio.clamp(0.4, 2.5)).clamp(90.0, 420.0);

                        egui::Frame::group(col_ui.style())
                            .inner_margin(6.0)
                            .corner_radius(8.0)
                            .show(col_ui, |ui| {
                                let img_resp = if let Some(tex) = self.thumbs.get(&item.id) {
                                    ui.add(
                                        egui::Image::new(tex)
                                            .fit_to_exact_size(egui::vec2(card_w - 12.0, card_h))
                                            .corner_radius(5.0)
                                            .sense(egui::Sense::click()),
                                    )
                                } else {
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(card_w - 12.0, card_h),
                                        egui::Sense::click(),
                                    );
                                    if ui.is_rect_visible(rect.expand(240.0)) {
                                        lazy_fetch.push(item.clone());
                                    }
                                    ui.painter().rect_filled(
                                        rect,
                                        5.0,
                                        egui::Color32::from_rgb(30, 33, 40),
                                    );
                                    resp
                                };

                                ui.add_space(4.0);
                                let title_resp = ui.add(
                                    egui::Label::new(egui::RichText::new(&item.title).strong())
                                        .truncate()
                                        .sense(egui::Sense::click()),
                                );
                                if !item.category.is_empty() {
                                    ui.small(&item.category);
                                }
                                if img_resp.clicked() || title_resp.clicked() {
                                    clicked = Some(item.clone());
                                }
                            });
                        col_ui.add_space(8.0);
                    }
                }
            });

            if let Some(next) = self.library_next_cursor.clone() {
                ui.add_space(8.0);
                ui.centered_and_justified(|ui| {
                    if ui.button("Load more").clicked() {
                        self.fetch_catalog(Some(next), ctx.clone());
                    }
                });
            }
        });

        for item in lazy_fetch {
            self.request_thumbnail(&item, ctx.clone());
        }

        if let Some(item) = clicked {
            self.open_library_item(&item, ctx.clone());
        }
    }
}

fn target_render_size(doc: &OimDocument, avail_px: (u32, u32)) -> (u32, u32) {
    let dw = doc.width().max(1) as f32;
    let dh = doc.height().max(1) as f32;
    let max_w = (avail_px.0.max(64) as f32).min(dw).min(1280.0);
    let max_h = (avail_px.1.max(64) as f32).min(dh).min(1280.0);
    let scale = (max_w / dw).min(max_h / dh).min(1.0);
    let w = ((dw * scale).round() as u32).max(1);
    let h = ((dh * scale).round() as u32).max(1);
    (w, h)
}

fn hydrate_oim_bytes(
    bytes: &[u8],
    preferred_lang: &str,
    preferred_palette: Option<String>,
    avail_px: (u32, u32),
) -> Result<(usize, Box<OimDocument>, oim_render::RenderedImage, f32), String> {
    let file_len = bytes.len();
    let doc = OimDocument::from_bytes(bytes)
        .or_else(|_| OimDocument::from_bytes_with_policy(bytes, false))
        .map_err(|e| format!("OIM decode failed: {e}"))?;
    let lang = if doc
        .languages()
        .iter()
        .any(|l| l.eq_ignore_ascii_case(preferred_lang))
    {
        preferred_lang.to_string()
    } else {
        doc.languages()
            .first()
            .cloned()
            .unwrap_or_else(|| "es".to_string())
    };
    let (w, h) = target_render_size(&doc, avail_px);
    let t0 = Instant::now();
    let rendered = doc
        .render(&RenderOptions {
            language: Some(lang),
            palette: preferred_palette,
            width: Some(w),
            height: Some(h),
            letterbox: false,
            time_ms: None,
        })
        .map_err(|e| format!("Initial render failed: {e}"))?;
    let render_ms = t0.elapsed().as_secs_f32() * 1000.0;
    Ok((file_len, Box::new(doc), rendered, render_ms))
}

fn parse_aspect_ratio(s: &str) -> Option<f32> {
    let (a, b) = s.split_once('/').or_else(|| s.split_once(':'))?;
    let w: f32 = a.trim().parse().ok()?;
    let h: f32 = b.trim().parse().ok()?;
    if w > 0.0 && h > 0.0 {
        Some(w / h)
    } else {
        None
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1160.0, 760.0])
            .with_title("OIM Native Viewer — Pure Rust (Zero WebView)"),
        ..Default::default()
    };
    eframe::run_native(
        "OIM Native Viewer",
        options,
        Box::new(|_cc| Ok(Box::new(NativeViewerApp::new()))),
    )
}
