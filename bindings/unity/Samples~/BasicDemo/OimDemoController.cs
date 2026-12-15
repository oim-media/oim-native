// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using UnityEngine;
using Oim.Unity;

namespace Oim.Unity.Samples
{
    /// <summary>
    /// Minimal sample controller demonstrating runtime language and palette switching on an <see cref="OimRawImage"/>.
    /// </summary>
    public sealed class OimDemoController : MonoBehaviour
    {
        [SerializeField] private OimRawImage targetBanner;
        [SerializeField] private string[] languages = { "en", "es", "fr", "de", "ja" };

        private int _index;

        public void CycleLanguage()
        {
            if (targetBanner == null || languages == null || languages.Length == 0) return;
            _index = (_index + 1) % languages.Length;
            targetBanner.SetLanguage(languages[_index]);
        }

        public void SetDarkTheme() => targetBanner?.SetPalette("dark");
        public void SetLightTheme() => targetBanner?.SetPalette("light");
    }
}
