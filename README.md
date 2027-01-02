# OIM Native (`oim-render` & `liboim`)

[![ci](https://github.com/oim-media/oim-native/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/oim-media/oim-native/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/oim-render)](https://crates.io/crates/oim-render)
[![nuget](https://img.shields.io/nuget/v/OimMedia.Native)](https://www.nuget.org/packages/OimMedia.Native)
[![pypi](https://img.shields.io/pypi/v/oim-render)](https://pypi.org/project/oim-render/)
[![release](https://img.shields.io/github/v/release/oim-media/oim-native?label=release)](https://github.com/oim-media/oim-native/releases)
[![binary](https://img.shields.io/badge/liboim-~5%20MB%20%C2%B7%200%20WebView-f59e0b)](https://github.com/oim-media/oim-native/releases)
[![parity](https://img.shields.io/badge/web%20parity-checked%20on%20every%20change-10b981)](crates/oim-render/tests/parity.rs)
[![license](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

**Stop shipping 10 localized PNGs per banner in native PC apps.**

Render **one signed, multilingual `.oim.png`** directly to **`RGBA8`** GPU textures or **PNG** on Windows, macOS, and Linux — **zero WebView, zero browser, zero extra network requests**.

<p align="center">
  <img src="docs/oim-native-demo.gif" alt="One .oim.png rendered natively in Spanish, English, French, German, and Portuguese by oim-render with zero WebView" width="380" />
  <br />
  <sub><em>One single <code>.oim.png</code> file rendered in 5 languages directly by <code>oim-render</code> (pure Rust CPU renderer, zero browser).</em></sub>
</p>

## Why OIM Native?

| | Traditional localized banners | With OIM Native (`oim-render` / `liboim`) |
|---|---|---|
| **Assets per promo card** | 10 languages × 2 themes = **20 PNGs** | **1 signed `.oim.png`** |
| **Runtime footprint** | Electron / CEF / WebView2 (~100+ MB) | **`~5 MB` DLL/SO/DYLIB, 0 WebView** |
| **Open & frame time** | Extra CDN fetch + browser startup | **5.4 ms open · 7.7 ms/frame (~130 FPS at 1080×1350)** |
| **Integrity** | Unsigned pixels | **Offline ECDSA P-256 + image seal** |
| **Fallback** | — | Valid standard PNG anywhere |

Built for native desktop launchers, storefronts, game engines, and tools in **Rust, C, C++, C# (.NET / WinUI / WPF / Unity), Swift, Python, Qt, Unreal, and Godot**.

---

## Packages & Prebuilt Binaries

| Target | Artifact | Where to get it |
|---|---|---|
| **Rust** | [`oim-render`](crates/oim-render) | `cargo add oim-render` (built on [`oim-media`](https://crates.io/crates/oim-media), `tiny-skia`, `cosmic-text`, `resvg`) |
| **C# / .NET** | [`OimMedia.Native`](bindings/dotnet/Oim.Native) | `dotnet add package OimMedia.Native` (`netstandard2.0` + `net8.0`, bundles `oim.dll` / `.so` / `.dylib`) |
| **Unity (UPM)** | [`com.oim.native`](bindings/unity) | Add via Git URL: `https://github.com/oim-media/oim-native.git?path=/bindings/unity` (`OimRawImage` + `Texture2D`) |
| **Godot 4 (.NET)** | [`oim-media/oim-godot`](https://github.com/oim-media/oim-godot) | `dotnet add package OimMedia.Native` + Godot Asset Library addon (`OimTextureRect` & `OimSprite2D`) |
| **Python** | [`oim-render`](bindings/python) | `pip install oim-render` (prebuilt wheels for Windows/Linux/macOS, Pillow & NumPy helpers) |
| **C / C++ / Swift** | [`liboim`](crates/oim-ffi) + [`include/oim.h`](include/oim.h) | Prebuilt `oim.dll`, `liboim.so`, `liboim.dylib` + `CMakeLists.txt` in [GitHub Releases](https://github.com/oim-media/oim-native/releases) |

---

## Quick Start — Rust

```rust
use oim_render::{OimDocument, RenderOptions};

let bytes = std::fs::read("promo-card.oim.png")?;
let doc = OimDocument::from_bytes(&bytes)?; // verifies ECDSA P-256 signature + image seal

// Render the same file in any embedded language & palette — 0 extra downloads
let es = doc.render(&RenderOptions {
    language: Some("es".into()),
    palette: Some("dark".into()),
    ..Default::default()
})?;

// `es.rgba` is straight RGBA8 (width * height * 4 bytes) ready for
// DirectX, Vulkan, Metal, wgpu, Qt, WinUI, or PNG encoding:
std::fs::write("promo-es.png", es.encode_png()?)?;
```

---

## Quick Start — C / C++

Include [`include/oim.h`](include/oim.h) and link against `oim.dll.lib` / `liboim.so` / `liboim.dylib` (or CMake target `oim::oim`):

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

---

## Runnable Samples

- **[`examples/c/render_card.c`](examples/c/render_card.c)** — minimal C CLI program.
- **[`examples/csharp/`](examples/csharp/README.md)** — reusable single-file `IDisposable` C# wrapper ([`OimNative.cs`](examples/csharp/OimNative.cs)) + native Windows WinForms app consuming `oim.dll` via `[DllImport]` (zero NuGets).
- **[`examples/store-demo/`](examples/store-demo/README.md)** — cross-platform native desktop viewer (`eframe`/`egui`, zero WebView) with an optional masonry **Public Library** browser connected to `library.oim.media`.

---

## Supported OIM 2.0 Features

`cargo test` renders every canonical vector and compares it with the picture of the web player. CI does it on
Linux, Windows and macOS for every change. The vectors that do not match yet are listed in `KNOWN_GAPS`, in
[`parity.rs`](crates/oim-render/tests/parity.rs), with the most each one may differ.

- Offline **ECDSA P-256 signature** & **image seal** verification (via `oim-media`): an altered file is refused, and an unsigned one shows only its picture, none of its layers
- **Base image** (`oim:base`), `document.resources` references, and embedded **PNG / JPEG / WebP** layers (`cover`, `contain`, `fill`, `flipX`/`flipY`, `letterbox`)
- **Multilingual text** with embedded **WOFF / WOFF2 / TTF / OTF** fonts (a bold or italic the font lacks is faked, as browsers do, and colour fonts keep their gradients), per-language scalar font sizes, letter spacing, gradient fills, 3D extrusion, inline `{mark}` spans, highlights, and decorations
- **All 22 canonical preset shapes** (`burst`, `star`, `cloud`, `arch`, `heart`, `pill`, `bubble`, etc.), rounded rects, ellipses, linear/radial/conic gradients + named presets, strokes, blend modes, and SVG paths (`resvg`)
- **Animated icons** (`lottie` layers made of paths, strokes, fills and trims, as OIM Studio writes them). A Lottie file with anything else is not drawn
- **The 27 generated backgrounds** and the **patterns** of the specification, stored tiles included. Figures written with letters or an emoji use the font of the system, as the web does. Patterns move as the file says
- **Texture fills**: dots, lines and crossed lines, rings and grain
- **Texture effects** (the 8 presets of the specification: film grain, paper, dots, lines…) or the author's own picture, with their blend, intensity, scale and colour
- **Masks** (`window` and `cutout`), **palettes / modes** (`light`, `dark`, variable bindings)
- **Gaussian blur** (layers and drop shadows) and the **15 named image filters** of the specification, with `brightness`, `contrast`, `saturate`, `hueRotate` and `blur`, on pictures and on what is behind a layer (which also takes `duotone`)
- **Keyframe animations & hit-testing** (without a time, animations are at rest as in the web player: a loop where it is most visible, an entrance at its end; `RenderOptions.time_ms` / `oim_render_rgba_at` with cubic-bezier easing, `oim_has_animations`, and `oim_hit_test`)

---

## Building from source

```bash
cargo test --workspace
cargo build --release --workspace
```

---

## License

Apache License 2.0 — see [LICENSE](LICENSE) and [NOTICE](NOTICE).
