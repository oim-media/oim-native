// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System;
using UnityEngine;

namespace Oim.Unity
{
    /// <summary>
    /// Utilities for rendering <see cref="OimNativeDocument"/> directly into Unity <see cref="Texture2D"/>
    /// with reusable buffers (zero per-frame GC allocations) and automatic top-to-bottom -> bottom-to-top row flip.
    /// </summary>
    public static class OimTexture
    {
        /// <summary>
        /// Renders <paramref name="doc"/> into <paramref name="texture"/> (creating or resizing it only if needed).
        /// Pass reusable <paramref name="topDownScratch"/> and <paramref name="flippedScratch"/> arrays for zero-GC animation loops.
        /// </summary>
        public static Texture2D RenderToTexture2D(
            OimNativeDocument doc,
            ref Texture2D texture,
            ref byte[] topDownScratch,
            ref byte[] flippedScratch,
            string language = null,
            string palette = null,
            int maxWidth = 1024,
            double? timeMs = null)
        {
            if (doc == null) throw new ArgumentNullException(nameof(doc));

            uint w = doc.Width;
            uint h = doc.Height;
            if (maxWidth > 0 && w > (uint)maxWidth)
            {
                float scale = maxWidth / (float)w;
                w = (uint)Mathf.Max(1, Mathf.RoundToInt(w * scale));
                h = (uint)Mathf.Max(1, Mathf.RoundToInt(h * scale));
            }

            int byteLen = checked((int)((ulong)w * h * 4UL));
            if (topDownScratch == null || topDownScratch.Length < byteLen)
            {
                topDownScratch = new byte[byteLen];
            }
            if (flippedScratch == null || flippedScratch.Length < byteLen)
            {
                flippedScratch = new byte[byteLen];
            }

            doc.RenderRgbaInto(topDownScratch, w, h, language, palette, timeMs);

            // Unity Texture2D expects row 0 at the bottom; flip rows from liboim's top-down RGBA8 buffer.
            int rowBytes = (int)(w * 4U);
            int heightInt = (int)h;
            for (int y = 0; y < heightInt; y++)
            {
                Buffer.BlockCopy(
                    topDownScratch,
                    y * rowBytes,
                    flippedScratch,
                    (heightInt - 1 - y) * rowBytes,
                    rowBytes);
            }

            if (texture == null || texture.width != (int)w || texture.height != (int)h)
            {
                if (texture != null)
                {
                    UnityEngine.Object.Destroy(texture);
                }
                texture = new Texture2D((int)w, (int)h, TextureFormat.RGBA32, mipChain: false, linear: false)
                {
                    wrapMode = TextureWrapMode.Clamp,
                    filterMode = FilterMode.Bilinear,
                    name = "OimTexture2D",
                };
            }

            texture.LoadRawTextureData(flippedScratch);
            texture.Apply(updateMipmaps: false, makeNoLongerReadable: false);
            return texture;
        }

        /// <summary>Map Unity's <see cref="SystemLanguage"/> to an ISO 639-1 two-letter OIM language code.</summary>
        public static string ToIsoLanguage(SystemLanguage lang)
        {
            switch (lang)
            {
                case SystemLanguage.Spanish: return "es";
                case SystemLanguage.French: return "fr";
                case SystemLanguage.German: return "de";
                case SystemLanguage.Italian: return "it";
                case SystemLanguage.Portuguese: return "pt";
                case SystemLanguage.Japanese: return "ja";
                case SystemLanguage.Korean: return "ko";
                case SystemLanguage.Chinese:
                case SystemLanguage.ChineseSimplified:
                case SystemLanguage.ChineseTraditional: return "zh";
                case SystemLanguage.Arabic: return "ar";
                case SystemLanguage.Russian: return "ru";
                default: return "en";
            }
        }
    }
}
