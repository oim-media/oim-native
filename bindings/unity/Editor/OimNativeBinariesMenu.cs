// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

#if UNITY_EDITOR
using System;
using System.IO;
using System.IO.Compression;
using System.Net.Http;
using UnityEditor;
using UnityEngine;

namespace Oim.Unity.Editor
{
    /// <summary>
    /// Unity Editor utility to fetch the matching prebuilt <c>liboim</c> native plugin
    /// (<c>oim.dll</c> for Windows x64) from GitHub Releases into <c>Assets/Plugins/OimNative</c>.
    /// </summary>
    public static class OimNativeBinariesMenu
    {
        private const string VersionTag = "v0.2.6";
        private const string ReleaseBaseUrl = "https://github.com/oim-media/oim-native/releases/download/" + VersionTag;

        [MenuItem("Tools/OIM Native/Download Windows x64 Binary (" + VersionTag + ")")]
        public static void DownloadWindowsBinary()
        {
            string url = $"{ReleaseBaseUrl}/liboim-windows-x64.zip";
            string destDir = Path.Combine(Application.dataPath, "Plugins", "OimNative", "x86_64");
            string destDll = Path.Combine(destDir, "oim.dll");

            try
            {
                EditorUtility.DisplayProgressBar("OIM Native", $"Downloading {url}...", 0.3f);
                using (var http = new HttpClient { Timeout = TimeSpan.FromSeconds(60) })
                {
                    http.DefaultRequestHeaders.UserAgent.ParseAdd("OimNativeUnityEditor/0.2.6");
                    byte[] zipBytes = http.GetByteArrayAsync(url).GetAwaiter().GetResult();
                    EditorUtility.DisplayProgressBar("OIM Native", "Extracting oim.dll...", 0.8f);

                    Directory.CreateDirectory(destDir);
                    using (var ms = new MemoryStream(zipBytes))
                    using (var archive = new ZipArchive(ms, ZipArchiveMode.Read))
                    {
                        var entry = archive.GetEntry("lib/oim.dll");
                        if (entry == null)
                        {
                            throw new FileNotFoundException("lib/oim.dll not found inside release archive.");
                        }
                        using (var src = entry.Open())
                        using (var dst = File.Create(destDll))
                        {
                            src.CopyTo(dst);
                        }
                    }
                }

                AssetDatabase.Refresh();
                var importer = AssetImporter.GetAtPath("Assets/Plugins/OimNative/x86_64/oim.dll") as PluginImporter;
                if (importer != null)
                {
                    importer.SetCompatibleWithAnyPlatform(false);
                    importer.SetCompatibleWithEditor(true);
                    importer.SetCompatibleWithPlatform(BuildTarget.StandaloneWindows64, true);
                    importer.SaveAndReimport();
                }

                Debug.Log($"[OIM Native] Installed {destDll} ({VersionTag}).");
            }
            catch (Exception ex)
            {
                Debug.LogError($"[OIM Native] Download failed: {ex.Message}");
            }
            finally
            {
                EditorUtility.ClearProgressBar();
            }
        }

        [MenuItem("Tools/OIM Native/Open GitHub Releases (macOS & Linux Binaries)")]
        public static void OpenReleasesPage()
        {
            Application.OpenURL("https://github.com/oim-media/oim-native/releases/tag/" + VersionTag);
        }
    }
}
#endif
