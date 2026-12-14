// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using Oim.Native;
using Xunit;

namespace Oim.Native.Tests;

public sealed class OimDocumentTests
{
    private static string FixturePath(string name)
    {
        var dir = new DirectoryInfo(AppContext.BaseDirectory);
        while (dir != null && !File.Exists(Path.Combine(dir.FullName, "Cargo.toml")))
        {
            dir = dir.Parent;
        }
        Assert.NotNull(dir);
        return Path.Combine(dir!.FullName, "tests", "fixtures", name);
    }

    [Fact]
    public void OpensRendersMultilingualRgbaAndPng()
    {
        using var doc = OimDocument.OpenFile(FixturePath("mark_card.oim.png"));

        Assert.Equal(800u, doc.Width);
        Assert.Equal(800u, doc.Height);
        Assert.Contains("es", doc.Languages);
        Assert.Contains("en", doc.Languages);

        var es = doc.RenderRgba(lang: "es", width: 200, height: 200);
        var en = doc.RenderRgba(lang: "en", width: 200, height: 200);
        Assert.Equal(200 * 200 * 4, es.Length);
        Assert.NotEqual(es, en);

        var anim = doc.RenderRgbaAt(timeMs: 250.0, lang: "es", width: 100, height: 100);
        Assert.Equal(100 * 100 * 4, anim.Length);

        var png = doc.RenderPng(lang: "en", width: 100, height: 100);
        Assert.True(png.Length > 64);
        Assert.Equal((byte)0x89, png[0]);
        Assert.Equal((byte)'P', png[1]);
        Assert.Equal((byte)'N', png[2]);
        Assert.Equal((byte)'G', png[3]);
    }

    [Fact]
    public void RefusesTamperedBytes()
    {
        var ex = Assert.Throws<OimException>(() => OimDocument.Open(new byte[] { 1, 2, 3, 4 }));
        Assert.NotEqual(OimStatus.Ok, ex.Status);
    }
}
