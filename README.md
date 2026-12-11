# OIM Native (`oim-render` & `liboim`)

[![license](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

Native PC and systems SDK for **[OIM (Object Interactive Media)](https://github.com/oim-media/oim)** — render signed, multilingual `.oim.png` cards, banners, and diagrams directly to **`RGBA8`** or **PNG** on Windows, macOS, and Linux with **zero WebView, zero browser, and zero extra network requests**.

Ship **one signed `.oim.png`** per promotional card or banner for every country and theme, and render it natively in **Rust, C, C++, C# (.NET/WinUI/WPF/Unity), Swift, Python, Qt, Unreal, or Godot**.

---

## Packages in this repository

| Target | Artifact | What it provides |
|---|---|---|
| **Rust** | [`oim-render`](crates/oim-render) | Pure-Rust CPU renderer built on [`oim-media`](https://crates.io/crates/oim-media), `tiny-skia`, `cosmic-text`, and `resvg`. |
| **C / C++ / C# / Swift / Python** | [`liboim`](crates/oim-ffi) + [`include/oim.h`](include/oim.h) | Stable C ABI shared/static library (`oim.dll`, `liboim.so`, `liboim.dylib`) + CMake target `oim::oim`. |

---

## Quick Start — Rust

```bash
cargo add oim-render
```

```rust
use oim_render::{OimDocument, RenderOptions};

let bytes = std::fs::read("promo-card.oim.png")?;
let doc = OimDocument::from_bytes(&bytes)?; // verifies ECDSA P-256 signature + image seal

// Render the same file in Spanish and English — 0 extra downloads
let es = doc.render(&RenderOptions {
    language: Some("es".into()),
    palette: Some("dark".into()),
    ..Default::default()
})?;

// `es.rgba` is straight RGBA8 (es.width * es.height * 4 bytes) ready for
// DirectX, Vulkan, Metal, wgpu, Qt, WinUI, or PNG encoding:
std::fs::write("promo-es.png", es.encode_png()?)?;
```

---

## Quick Start — C / C++

Include [`include/oim.h`](include/oim.h) and link against `oim.dll.lib` / `liboim.so` / `liboim.dylib` (or use `CMakeLists.txt` target `oim::oim`):

```c
#include "oim.h"

OimStatus status = OIM_OK;
OimDoc* doc = oim_open_bytes(file_bytes, file_len, &status);
if (!doc) { /* handle status */ }

uint32_t w = oim_width(doc);
uint32_t h = oim_height(doc);
uint8_t* rgba = malloc((size_t)w * h * 4);

// Render directly into your RGBA8 texture buffer in the user's language
oim_render_rgba(doc, "es", "dark", w, h, rgba, (size_t)w * h * 4);

// Upload `rgba` to ID3D11Texture2D / Vulkan / Metal / QImage / WriteableBitmap...
free(rgba);
oim_free(doc);
```

See [`examples/c/render_card.c`](examples/c/render_card.c) for a minimal C CLI program, [`examples/csharp/`](examples/csharp/README.md) for a reusable C# `.NET` wrapper (`OimNative.cs` + WinForms app consuming `oim.dll`), and [`examples/store-demo/`](examples/store-demo/README.md) for a cross-platform native store/launcher demo (Rust + `egui`, zero WebView).

---

## What Phase 1 renders today

- Offline **ECDSA P-256 signature** & **image seal** verification (via `oim-media`)
- **Base image** (`oim:base`) and embedded `data:image/png` layers (`cover`, `contain`, `fill`)
- **Multilingual text** with embedded **WOFF 1.0 / TTF / OTF** fonts, alignment, weight, italic, line height, and text transforms
- **Shapes**: rounded rectangles, ellipses, lines, polygons, stars, presets (`circle`, `pill`, `diamond`, `triangle`, `hexagon`), linear/radial gradients, strokes, drop shadows, rotation, and opacity
- **SVG vector paths** (`geometry.kind == "paths"`) rendered via `resvg`
- **Palettes / modes** (`light`, `dark`, custom variable modes)

> **Planned for Phase 2:** keyframe/preset animation evaluation (`time_ms`), pointer hit-testing (`oim_hit_test`), and C# NuGet / Python bindings on top of `liboim`.

---

## Building from source

```bash
cargo test --workspace
cargo build --release --workspace
```

Release artifacts:
- Windows: `target/release/oim.dll`, `target/release/oim.dll.lib`, `target/release/oim.lib`
- macOS: `target/release/liboim.dylib`, `target/release/liboim.a`
- Linux: `target/release/liboim.so`, `target/release/liboim.a`
- Header: `include/oim.h`

---

## License

Apache License 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
