# oim-render

Pure-native Python renderer for signed, multilingual `.oim.png` interactive images — **zero WebView, zero browser, zero Playwright, zero extra HTTP requests**.

Prebuilt wheels bundle the Rust `liboim` engine (~5 MB) for **Windows x64**, **Linux x64**, and **macOS arm64**, with zero required Python dependencies. The engine is [compared with the web player on every change](https://github.com/oim-media/oim-native/blob/main/crates/oim-render/tests/parity.rs).

## Install

```bash
pip install oim-render
```

## Quick Start

```python
from oim_render import OimDocument

with OimDocument.open_file("promo-card.oim.png") as doc:
    print(f"{doc.width}x{doc.height}, languages: {doc.languages}")

    # Render directly to PNG bytes in any embedded language & palette
    png_es = doc.render_png(lang="es", palette="dark")
    with open("promo-es.png", "wb") as f:
        f.write(png_es)

    # Render straight RGBA8 buffer (with optional Pillow / NumPy helpers)
    frame = doc.render_rgba(lang="en", palette="light")
    img = frame.to_pil()     # PIL.Image.Image (if Pillow is installed)
    arr = frame.to_numpy()   # numpy.ndarray (H, W, 4) uint8 (if NumPy is installed)

    # Keyframe animations & hit-testing
    if doc.has_animations:
        frame_500ms = doc.render_rgba_at(500.0, lang="es")
    layer_id = doc.hit_test(400.0, 300.0)
```
