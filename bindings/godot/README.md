# OIM Native for Godot 4 (.NET)

Render signed, multilingual, animated **`.oim.png`** interactive images directly onto Godot 4 **`TextureRect`** and **`ImageTexture`** nodes — **zero WebView, 48/48 OIM 2.0 visual parity, Windows / Linux / macOS**.

Because Godot 4 (.NET) uses standard `.csproj` packages, installing **`OimMedia.Native`** from NuGet automatically bundles `oim.dll`, `liboim.so`, and `liboim.dylib` with **zero manual native binary setup**.

---

## Installation (3 Steps)

1. In your Godot 4 (.NET) project directory, add the official NuGet package:
   ```bash
   dotnet add package OimMedia.Native
   ```
2. Copy `addons/oim_native/` from this directory into your Godot project's `res://addons/oim_native/`.
3. Rebuild C# in Godot (**Project → Tools → C# → Build**) and enable **OIM Native** under **Project → Project Settings → Plugins**.

*(Tip: Keep `.oim.png` files with `Import → Keep File (No Import)` or read them from `res://` / `user://` with `FileAccess.GetFileAsBytes` so Godot does not re-encode the PNG and strip the signed `OIM_Data` metadata chunk!)*

---

## Quick Start (`OimTextureRect`)

1. Add an **`OimTextureRect`** node to any `Control` / UI scene.
2. Set **Oim File Path** to `res://assets/banner.oim.png` and leave **Auto Detect Locale** enabled.
3. Switch language or theme at runtime from **C#** or **GDScript**:

```csharp
// C#
GetNode<Oim.Godot.OimTextureRect>("PromoBanner").SetLanguage("es");
GetNode<Oim.Godot.OimTextureRect>("PromoBanner").SetPalette("dark");
```

```gdscript
# GDScript (interoperating with the C# node)
$PromoBanner.Call("SetLanguage", "ja")
$PromoBanner.Call("SetPalette", "dark")
```

## Low-Level `ImageTexture` API

```csharp
using Godot;
using Oim.Native;

byte[] bytes = FileAccess.GetFileAsBytes("res://assets/poster.oim.png");
using var doc = OimDocument.Open(bytes); // verifies ECDSA P-256 signature + image seal
byte[] rgba = doc.RenderRgba(lang: "es", palette: "dark");

using var img = Image.CreateFromData((int)doc.Width, (int)doc.Height, false, Image.Format.Rgba8, rgba);
var tex = ImageTexture.CreateFromImage(img);
```
