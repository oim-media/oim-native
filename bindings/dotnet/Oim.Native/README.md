# OimMedia.Native

Pure-native .NET renderer for signed, multilingual `.oim.png` interactive images — **zero WebView, zero browser, zero extra HTTP requests**.

Bundles prebuilt `liboim` native libraries for **Windows x64**, **Linux x64**, and **macOS arm64**, targeting `netstandard2.0` and `net8.0` (WinUI 3, WPF, WinForms, Unity, Godot, ASP.NET, and console apps).

## Quick Start

```csharp
using Oim.Native;

using var doc = OimDocument.OpenFile("promo-card.oim.png");

Console.WriteLine($"{doc.Width}x{doc.Height}, languages: {string.Join(", ", doc.Languages)}");

// Render straight RGBA8 (width * height * 4 bytes) in any embedded language & palette
byte[] rgba = doc.RenderRgba(lang: "es", palette: "dark");

// Or encode directly to PNG
byte[] png = doc.RenderPng(lang: "en", palette: "light");
File.WriteAllBytes("promo-en.png", png);

// Keyframe animations & hit-testing
if (doc.HasAnimations)
{
    byte[] frame = doc.RenderRgbaAt(timeMs: 500.0, lang: "es");
}
string? hitLayer = doc.HitTest(x: 400f, y: 300f);
```
