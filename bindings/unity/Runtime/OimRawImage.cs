// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System;
using System.IO;
using UnityEngine;
using UnityEngine.UI;

namespace Oim.Unity
{
    /// <summary>
    /// Drop-in Unity UI component that renders a signed, multilingual, animated <c>.oim.png</c>
    /// directly onto a <see cref="RawImage"/> using native <c>liboim</c> (zero WebView).
    /// </summary>
    [RequireComponent(typeof(RawImage))]
    [AddComponentMenu("OIM/OIM Raw Image")]
    public sealed class OimRawImage : MonoBehaviour
    {
        [Header("Source")]
        [Tooltip("Optional TextAsset (.bytes) containing a signed .oim.png file.")]
        [SerializeField] private TextAsset oimAsset;

        [Tooltip("Optional relative path inside Application.streamingAssetsPath (e.g. 'banners/promo.oim.png').")]
        [SerializeField] private string streamingAssetsPath = "";

        [Tooltip("Verify ECDSA P-256 signature and image seal when opening the .oim.png file.")]
        [SerializeField] private bool verifySignature = true;

        [Header("Localization & Theme")]
        [Tooltip("Automatically pick the player's OS language from Application.systemLanguage on load.")]
        [SerializeField] private bool autoDetectSystemLanguage = true;

        [SerializeField] private string language = "en";
        [SerializeField] private string palette = "";

        [Header("Rendering & Animation")]
        [Tooltip("Maximum render width in pixels (0 = native canvas width).")]
        [SerializeField] private int maxWidth = 1024;

        [Tooltip("Automatically play embedded OIM animations if present.")]
        [SerializeField] private bool playAnimations = true;

        private RawImage _rawImage;
        private OimNativeDocument _doc;
        private Texture2D _texture;
        private byte[] _topDownScratch;
        private byte[] _flippedScratch;
        private bool _playing;
        private double _animElapsedMs;
        private bool _dirty;

        public OimNativeDocument Document => _doc;
        public string ActiveLanguage => language;
        public string ActivePalette => palette;
        public bool IsPlaying => _playing;

        private void Awake()
        {
            _rawImage = GetComponent<RawImage>();
        }

        private void Start()
        {
            if (oimAsset != null && oimAsset.bytes != null && oimAsset.bytes.Length > 0)
            {
                LoadFromBytes(oimAsset.bytes);
            }
            else if (!string.IsNullOrWhiteSpace(streamingAssetsPath))
            {
                string fullPath = Path.Combine(Application.streamingAssetsPath, streamingAssetsPath);
                if (File.Exists(fullPath))
                {
                    LoadFromBytes(File.ReadAllBytes(fullPath));
                }
                else
                {
                    Debug.LogWarning($"[OimRawImage] StreamingAssets file not found: {fullPath}", this);
                }
            }
        }

        private void Update()
        {
            if (_doc == null) return;
            if (_playing && _doc.HasAnimations)
            {
                _animElapsedMs += Time.unscaledDeltaTime * 1000.0;
                RenderCurrentFrame(_animElapsedMs);
            }
            else if (_dirty)
            {
                RenderCurrentFrame(null);
            }
        }

        private void OnDestroy()
        {
            _doc?.Dispose();
            _doc = null;
            if (_texture != null)
            {
                Destroy(_texture);
                _texture = null;
            }
        }

        /// <summary>Load an <c>.oim.png</c> byte array and immediately render it.</summary>
        public void LoadFromBytes(byte[] oimPngBytes)
        {
            _doc?.Dispose();
            _doc = OimNativeDocument.Open(oimPngBytes, verifySignature);

            if (autoDetectSystemLanguage)
            {
                string sys = OimTexture.ToIsoLanguage(Application.systemLanguage);
                language = ResolveLanguage(_doc, sys);
            }
            else
            {
                language = ResolveLanguage(_doc, language);
            }

            _playing = playAnimations && _doc.HasAnimations;
            _animElapsedMs = 0.0;
            RenderCurrentFrame(_playing ? 0.0 : (double?)null);
        }

        /// <summary>Switch active language with zero extra network calls or texture allocations.</summary>
        public void SetLanguage(string newLanguage)
        {
            if (string.IsNullOrWhiteSpace(newLanguage)) return;
            language = _doc != null ? ResolveLanguage(_doc, newLanguage) : newLanguage;
            _dirty = true;
            if (_doc != null && !_playing)
            {
                RenderCurrentFrame(null);
            }
        }

        /// <summary>Switch active OIM color palette (e.g. "light", "dark", or empty for default).</summary>
        public void SetPalette(string newPalette)
        {
            palette = newPalette ?? "";
            _dirty = true;
            if (_doc != null && !_playing)
            {
                RenderCurrentFrame(null);
            }
        }

        public void Play()
        {
            if (_doc != null && _doc.HasAnimations)
            {
                _playing = true;
            }
        }

        public void Pause()
        {
            _playing = false;
        }

        /// <summary>
        /// Hit-test normalized coordinates <c>(u, v)</c> in <c>[0, 1]</c> (Unity UV space: bottom-left origin)
        /// and return the topmost matching OIM layer ID, or <c>null</c>.
        /// </summary>
        public string HitTestNormalized(Vector2 uv, bool interactiveOnly = true)
        {
            if (_doc == null) return null;
            float px = Mathf.Clamp01(uv.x) * _doc.Width;
            float py = (1f - Mathf.Clamp01(uv.y)) * _doc.Height;
            return _doc.HitTest(px, py, interactiveOnly);
        }

        private void RenderCurrentFrame(double? timeMs)
        {
            if (_doc == null) return;
            if (_rawImage == null) _rawImage = GetComponent<RawImage>();

            _texture = OimTexture.RenderToTexture2D(
                _doc,
                ref _texture,
                ref _topDownScratch,
                ref _flippedScratch,
                language: language,
                palette: string.IsNullOrEmpty(palette) ? null : palette,
                maxWidth: maxWidth,
                timeMs: timeMs);

            _rawImage.texture = _texture;
            _dirty = false;
        }

        private static string ResolveLanguage(OimNativeDocument doc, string preferred)
        {
            if (doc.Languages == null || doc.Languages.Count == 0) return preferred;
            for (int i = 0; i < doc.Languages.Count; i++)
            {
                if (string.Equals(doc.Languages[i], preferred, StringComparison.OrdinalIgnoreCase))
                {
                    return doc.Languages[i];
                }
            }
            return doc.Languages[0];
        }
    }
}
