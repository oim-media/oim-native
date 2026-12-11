# C# (.NET / WinForms / WPF / WinUI / Unity) Sample

Demonstrates consuming **`oim.dll`** directly via P/Invoke (`[DllImport]`) with zero WebView and zero NuGet dependencies.

## Run

1. Build `oim.dll` once from the repository root:
   ```powershell
   cargo build --release --package oim-ffi
   ```
2. Run the native Windows sample:
   ```powershell
   cd examples/csharp
   dotnet run
   ```

## Reuse in your own app

Copy [`OimNative.cs`](OimNative.cs) alongside `oim.dll` into any **WinForms, WPF, WinUI 3, or Unity** project:

```csharp
using var doc = OimDocument.Open(File.ReadAllBytes("promo.oim.png"));
byte[] rgba = doc.RenderRgba(lang: "es", palette: "dark");
```
