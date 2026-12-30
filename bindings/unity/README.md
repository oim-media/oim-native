# OIM Native for Unity (`com.oim.native`)

Render signed, multilingual, animated **`.oim.png`** interactive images directly onto Unity **`Texture2D`** and **`RawImage`** components — **zero WebView, zero per-frame GC allocations**. The engine is [compared with the web player on every change](https://github.com/oim-media/oim-native/blob/main/crates/oim-render/tests/parity.rs).

Instead of bundling 10 localized PNGs per in-game banner, store card, or promo poster, ship **one signed `.oim.png`** and switch languages or themes at runtime in milliseconds.

---

## Installation (Unity Package Manager)

1. Open **Window → Package Manager** in Unity (`2021.3 LTS` or newer, including Unity 6).
2. Click **+** → **Add package from git URL...**
3. Paste:
   ```text
   https://github.com/oim-media/oim-native.git?path=/bindings/unity
   ```
4. Install the native `liboim` plugin for your target platform:
   - **Windows x64 (1 click):** in Unity's top menu, click **Tools → OIM Native → Download Windows x64 Binary**.
   - **macOS (arm64) & Linux (x64):** download `liboim-macos-arm64.tar.gz` / `liboim-linux-x64.tar.gz` from [GitHub Releases](https://github.com/oim-media/oim-native/releases) and drop `liboim.dylib` / `liboim.so` into `Assets/Plugins/OimNative/`.
   - *(Alternatively, if you use NuGetForUnity, install `OimMedia.Native` directly from NuGet.org.)*

---

## Quick Start (Drop-in UI Component)

1. Place a signed `.oim.png` in `Assets/StreamingAssets/banners/promo.oim.png`.
2. Create a UI **RawImage** on your Canvas and add the **`OIM → OIM Raw Image`** component (`OimRawImage`).
3. Set **Streaming Assets Path** to `banners/promo.oim.png` and leave **Auto Detect System Language** checked.
4. Switch languages or palettes anytime from code:

```csharp
using Oim.Unity;

public class StoreBanner : MonoBehaviour
{
    [SerializeField] private OimRawImage banner;

    public void OnLanguageChanged(string isoCode) => banner.SetLanguage(isoCode);
    public void OnThemeChanged(bool dark) => banner.SetPalette(dark ? "dark" : "light");
}
```

## Low-Level `Texture2D` API (Materials / 3D Billboards / Custom UI)

```csharp
using System.IO;
using UnityEngine;
using Oim.Unity;

byte[] bytes = File.ReadAllBytes(Path.Combine(Application.streamingAssetsPath, "poster.oim.png"));
using var doc = OimNativeDocument.Open(bytes); // verifies ECDSA P-256 signature + image seal

Texture2D tex = null;
byte[] scratchA = null;
byte[] scratchB = null;

OimTexture.RenderToTexture2D(doc, ref tex, ref scratchA, ref scratchB, language: "es", maxWidth: 1024);
GetComponent<Renderer>().material.mainTexture = tex;
```

## Features

- **Automatic OS language detection** (`Application.systemLanguage` → `es`, `en`, `fr`, `de`, `it`, `pt`, `ja`, `ko`, `zh`, `ar`, `ru`).
- **Zero-GC animation playback** via `RenderRgbaInto` + reusable scratch buffers and single `Texture2D` upload.
- **Automatic row flip** from `liboim` top-down RGBA8 to Unity bottom-up `TextureFormat.RGBA32`.
- **SafeHandle GC protection** (no premature finalization during P/Invoke).
- **Hit-testing** (`HitTestNormalized(uv)`) for interactive OIM layers inside Unity UI.
