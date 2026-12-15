// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Oim.Unity
{
    /// <summary>Status codes returned by native <c>liboim</c>.</summary>
    public enum OimStatus
    {
        Ok = 0,
        ErrNullPtr = 1,
        ErrNotOim = 2,
        ErrCorrupt = 3,
        ErrRefused = 4,
        ErrInvalidCanvas = 5,
        ErrBufferTooSmall = 6,
        ErrEncode = 7,
    }

    /// <summary>Exception thrown when native <c>liboim</c> rejects or fails to render a document.</summary>
    public sealed class OimException : Exception
    {
        public OimStatus Status { get; }

        public OimException(OimStatus status, string operation)
            : base($"liboim {operation} failed with status {status} ({(int)status}).")
        {
            Status = status;
        }
    }

    /// <summary>
    /// Thread-safe, GC-safe managed wrapper around native <c>liboim</c> (<c>oim.dll</c> / <c>liboim.so</c> / <c>liboim.dylib</c>)
    /// for Unity. Uses <see cref="SafeHandle"/> to prevent premature finalization during P/Invoke.
    /// </summary>
    public sealed class OimNativeDocument : IDisposable
    {
        private readonly SafeOimHandle _handle;

        public uint Width { get; }
        public uint Height { get; }
        public bool HasAnimations { get; }
        public IReadOnlyList<string> Languages { get; }

        private OimNativeDocument(IntPtr rawHandle)
        {
            _handle = new SafeOimHandle(rawHandle);
            Width = NativeMethods.oim_width(_handle);
            Height = NativeMethods.oim_height(_handle);
            HasAnimations = NativeMethods.oim_has_animations(_handle) != 0;

            var count = NativeMethods.oim_language_count(_handle).ToUInt64();
            var langs = new List<string>(checked((int)count));
            for (ulong i = 0; i < count; i++)
            {
                var ptr = NativeMethods.oim_language_at(_handle, new UIntPtr(i));
                var tag = PtrToUtf8(ptr);
                if (!string.IsNullOrEmpty(tag))
                {
                    langs.Add(tag);
                }
            }
            Languages = langs;
        }

        /// <summary>Open and cryptographically verify an <c>.oim.png</c> file from memory.</summary>
        public static OimNativeDocument Open(byte[] oimPngBytes, bool verifySignature = true)
        {
            if (oimPngBytes == null) throw new ArgumentNullException(nameof(oimPngBytes));
            if (oimPngBytes.Length == 0) throw new OimException(OimStatus.ErrNotOim, "open");

            var ptr = verifySignature
                ? NativeMethods.oim_open_bytes(oimPngBytes, new UIntPtr((ulong)oimPngBytes.Length), out var status)
                : NativeMethods.oim_open_bytes_unverified(oimPngBytes, new UIntPtr((ulong)oimPngBytes.Length), out status);

            if (ptr == IntPtr.Zero || status != OimStatus.Ok)
            {
                throw new OimException(status, verifySignature ? "oim_open_bytes" : "oim_open_bytes_unverified");
            }
            return new OimNativeDocument(ptr);
        }

        /// <summary>
        /// Zero-allocation render directly into caller-provided straight-alpha RGBA8 buffer (top-to-bottom).
        /// </summary>
        public void RenderRgbaInto(
            byte[] destination,
            uint width,
            uint height,
            string language = null,
            string palette = null,
            double? timeMs = null)
        {
            ThrowIfDisposed();
            if (destination == null) throw new ArgumentNullException(nameof(destination));

            var w = width > 0 ? width : Width;
            var h = height > 0 ? height : Height;
            var needed = checked((int)((ulong)w * h * 4UL));
            if (destination.Length < needed)
            {
                throw new ArgumentException($"Destination buffer too small: need {needed} bytes, got {destination.Length}.");
            }

            var langBytes = ToUtf8NullTerminated(language);
            var palBytes = ToUtf8NullTerminated(palette);
            var status = timeMs.HasValue
                ? NativeMethods.oim_render_rgba_at(_handle, langBytes, palBytes, w, h, timeMs.Value, destination, new UIntPtr((ulong)needed))
                : NativeMethods.oim_render_rgba(_handle, langBytes, palBytes, w, h, destination, new UIntPtr((ulong)needed));

            if (status != OimStatus.Ok)
            {
                throw new OimException(status, timeMs.HasValue ? "oim_render_rgba_at" : "oim_render_rgba");
            }
        }

        /// <summary>Hit-test canvas coordinates in native pixel space (origin top-left).</summary>
        public string HitTest(float x, float y, bool interactiveOnly = true)
        {
            ThrowIfDisposed();
            var ptr = NativeMethods.oim_hit_test(_handle, x, y, interactiveOnly ? 1 : 0);
            if (ptr == IntPtr.Zero) return null;
            try
            {
                return PtrToUtf8(ptr);
            }
            finally
            {
                NativeMethods.oim_free_string(ptr);
            }
        }

        public void Dispose()
        {
            _handle.Dispose();
        }

        private void ThrowIfDisposed()
        {
            if (_handle.IsInvalid || _handle.IsClosed)
            {
                throw new ObjectDisposedException(nameof(OimNativeDocument));
            }
        }

        private static byte[] ToUtf8NullTerminated(string s)
        {
            if (string.IsNullOrEmpty(s)) return null;
            var count = Encoding.UTF8.GetByteCount(s);
            var buf = new byte[count + 1];
            Encoding.UTF8.GetBytes(s, 0, s.Length, buf, 0);
            buf[count] = 0;
            return buf;
        }

        private static string PtrToUtf8(IntPtr ptr)
        {
            if (ptr == IntPtr.Zero) return string.Empty;
            int len = 0;
            while (Marshal.ReadByte(ptr, len) != 0) len++;
            var buf = new byte[len];
            Marshal.Copy(ptr, buf, 0, len);
            return Encoding.UTF8.GetString(buf);
        }

        private sealed class SafeOimHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            public SafeOimHandle(IntPtr handle) : base(ownsHandle: true)
            {
                SetHandle(handle);
            }

            protected override bool ReleaseHandle()
            {
                NativeMethods.oim_free(handle);
                return true;
            }
        }

        private static class NativeMethods
        {
            private const string DllName = "oim";

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern IntPtr oim_open_bytes(byte[] data, UIntPtr len, out OimStatus outStatus);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern IntPtr oim_open_bytes_unverified(byte[] data, UIntPtr len, out OimStatus outStatus);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern void oim_free(IntPtr doc);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern uint oim_width(SafeOimHandle doc);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern uint oim_height(SafeOimHandle doc);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern UIntPtr oim_language_count(SafeOimHandle doc);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern IntPtr oim_language_at(SafeOimHandle doc, UIntPtr index);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern int oim_has_animations(SafeOimHandle doc);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern OimStatus oim_render_rgba(
                SafeOimHandle doc,
                byte[] lang,
                byte[] palette,
                uint width,
                uint height,
                byte[] outRgba,
                UIntPtr outRgbaLen);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern OimStatus oim_render_rgba_at(
                SafeOimHandle doc,
                byte[] lang,
                byte[] palette,
                uint width,
                uint height,
                double timeMs,
                byte[] outRgba,
                UIntPtr outRgbaLen);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern IntPtr oim_hit_test(SafeOimHandle doc, float x, float y, int interactiveOnly);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern void oim_free_string(IntPtr ptr);
        }
    }
}
