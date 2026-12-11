# Native Store / Launcher Demo (Rust + `egui` / `eframe`)

Cross-platform desktop launcher demo (Windows, macOS, Linux — **zero WebView**) showing 3 real signed `.oim.png` cards rendered straight to `RGBA8` GPU textures with global language switching, palette selection, ECDSA security status, and live per-card render timings.

## Run

```bash
cargo run --manifest-path examples/store-demo/Cargo.toml --release
```
