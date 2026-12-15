// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.SafeDirectories)]

namespace Oim.Native
{
    /// <summary>
    /// Status codes returned by the native <c>liboim</c> C ABI.
    /// </summary>
    public enum OimStatus
    {
        /// <summary>Operation succeeded.</summary>
        Ok = 0,
        /// <summary>A required pointer argument was null.</summary>
        ErrNullPtr = 1,
        /// <summary>Input bytes are not a valid OIM file.</summary>
        ErrNotOim = 2,
        /// <summary>OIM metadata chunk is corrupt or unreadable.</summary>
        ErrCorrupt = 3,
        /// <summary>Cryptographic ECDSA P-256 signature or image seal check failed.</summary>
        ErrRefused = 4,
        /// <summary>Canvas or output dimensions are invalid.</summary>
        ErrInvalidCanvas = 5,
        /// <summary>Caller-provided RGBA output buffer is smaller than width * height * 4.</summary>
        ErrBufferTooSmall = 6,
        /// <summary>PNG encoding failed.</summary>
        ErrEncode = 7,
    }

    /// <summary>
    /// Exception thrown when a native <c>liboim</c> operation fails.
    /// </summary>
    public sealed class OimException : Exception
    {
        /// <summary>The native <see cref="OimStatus"/> code returned by <c>liboim</c>.</summary>
        public OimStatus Status { get; }

        /// <summary>Creates a new <see cref="OimException"/> for the given native status code.</summary>
        public OimException(OimStatus status, string operation)
            : base($"{operation} failed with status {status}")
        {
            Status = status;
        }
    }

    /// <summary>
    /// Safe, cross-platform .NET wrapper around native <c>liboim</c> (<c>oim.dll</c> / <c>liboim.so</c> / <c>liboim.dylib</c>).
    /// Renders signed, multilingual <c>.oim.png</c> interactive images directly to straight <c>RGBA8</c> or <c>PNG</c>
    /// with zero WebView dependency.
    /// </summary>
    public sealed class OimDocument : IDisposable
    {
        private readonly SafeOimHandle _handle;

        /// <summary>Native canvas width in pixels.</summary>
        public uint Width { get; }

        /// <summary>Native canvas height in pixels.</summary>
        public uint Height { get; }

        /// <summary>Languages declared or detected inside the document.</summary>
        public IReadOnlyList<string> Languages { get; }

        /// <summary>Returns <c>true</c> if any layer in the document declares animation tracks.</summary>
        public bool HasAnimations { get; }

        private OimDocument(IntPtr rawHandle)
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

        /// <summary>
        /// Opens and cryptographically verifies an <c>.oim.png</c> file from memory.
        /// Throws <see cref="OimException"/> with <see cref="OimStatus.ErrRefused"/> if the file is tampered.
        /// </summary>
        public static OimDocument Open(byte[] oimPngBytes)
        {
            if (oimPngBytes == null) throw new ArgumentNullException(nameof(oimPngBytes));
            var handle = NativeMethods.oim_open_bytes(
                oimPngBytes,
                new UIntPtr((ulong)oimPngBytes.Length),
                out var status);
            if (handle == IntPtr.Zero || status != OimStatus.Ok)
            {
                throw new OimException(status, nameof(NativeMethods.oim_open_bytes));
            }
            return new OimDocument(handle);
        }

        /// <summary>
        /// Opens an <c>.oim.png</c> file from memory without refusing unsigned or unverified files.
        /// </summary>
        public static OimDocument OpenUnverified(byte[] oimPngBytes)
        {
            if (oimPngBytes == null) throw new ArgumentNullException(nameof(oimPngBytes));
            var handle = NativeMethods.oim_open_bytes_unverified(
                oimPngBytes,
                new UIntPtr((ulong)oimPngBytes.Length),
                out var status);
            if (handle == IntPtr.Zero || status != OimStatus.Ok)
            {
                throw new OimException(status, nameof(NativeMethods.oim_open_bytes_unverified));
            }
            return new OimDocument(handle);
        }

        /// <summary>
        /// Reads and cryptographically verifies an <c>.oim.png</c> file from disk.
        /// </summary>
        public static OimDocument OpenFile(string path)
        {
            if (string.IsNullOrEmpty(path)) throw new ArgumentNullException(nameof(path));
            return Open(File.ReadAllBytes(path));
        }

        /// <summary>
        /// Renders the document into a straight-alpha <c>RGBA8</c> byte array (<c>width * height * 4</c> bytes).
        /// Pass <c>0</c> for <paramref name="width"/> or <paramref name="height"/> to use native canvas dimensions.
        /// </summary>
        public byte[] RenderRgba(string? lang = null, string? palette = null, uint width = 0, uint height = 0)
        {
            ThrowIfDisposed();
            var w = width == 0 ? Width : width;
            var h = height == 0 ? Height : height;
            var rgba = new byte[checked((int)(w * h * 4))];
            var st = NativeMethods.oim_render_rgba(
                _handle,
                ToUtf8NullTerminated(lang),
                ToUtf8NullTerminated(palette),
                w,
                h,
                rgba,
                new UIntPtr((ulong)rgba.Length));
            if (st != OimStatus.Ok)
            {
                throw new OimException(st, nameof(NativeMethods.oim_render_rgba));
            }
            return rgba;
        }

        /// <summary>
        /// Renders the document at animation timestamp <paramref name="timeMs"/> into a straight-alpha <c>RGBA8</c> byte array.
        /// </summary>
        public byte[] RenderRgbaAt(double timeMs, string? lang = null, string? palette = null, uint width = 0, uint height = 0)
        {
            ThrowIfDisposed();
            var w = width == 0 ? Width : width;
            var h = height == 0 ? Height : height;
            var rgba = new byte[checked((int)(w * h * 4))];
            var st = NativeMethods.oim_render_rgba_at(
                _handle,
                ToUtf8NullTerminated(lang),
                ToUtf8NullTerminated(palette),
                w,
                h,
                timeMs,
                rgba,
                new UIntPtr((ulong)rgba.Length));
            if (st != OimStatus.Ok)
            {
                throw new OimException(st, nameof(NativeMethods.oim_render_rgba_at));
            }
            return rgba;
        }

        /// <summary>
        /// Renders the document directly to an encoded PNG byte array.
        /// </summary>
        public byte[] RenderPng(string? lang = null, string? palette = null, uint width = 0, uint height = 0)
        {
            ThrowIfDisposed();
            var st = NativeMethods.oim_render_png(
                _handle,
                ToUtf8NullTerminated(lang),
                ToUtf8NullTerminated(palette),
                width,
                height,
                out var ptr,
                out var len);
            if (st != OimStatus.Ok || ptr == IntPtr.Zero)
            {
                throw new OimException(st, nameof(NativeMethods.oim_render_png));
            }
            try
            {
                var n = checked((int)len.ToUInt64());
                var png = new byte[n];
                Marshal.Copy(ptr, png, 0, n);
                return png;
            }
            finally
            {
                NativeMethods.oim_free_buffer(ptr, len);
            }
        }

        /// <summary>
        /// Hit-tests native canvas coordinates (<paramref name="x"/>, <paramref name="y"/>) and returns
        /// the topmost matching layer ID, or <c>null</c> if none matched.
        /// </summary>
        public string? HitTest(float x, float y, bool interactiveOnly = true)
        {
            ThrowIfDisposed();
            var ptr = NativeMethods.oim_hit_test(_handle, x, y, interactiveOnly ? 1 : 0);
            if (ptr == IntPtr.Zero)
            {
                return null;
            }
            try
            {
                return PtrToUtf8(ptr);
            }
            finally
            {
                NativeMethods.oim_free_string(ptr);
            }
        }

        /// <summary>Releases the native <c>OimDoc</c> handle.</summary>
        public void Dispose()
        {
            _handle.Dispose();
        }

        private void ThrowIfDisposed()
        {
            if (_handle.IsInvalid || _handle.IsClosed)
            {
                throw new ObjectDisposedException(nameof(OimDocument));
            }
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

        private static byte[]? ToUtf8NullTerminated(string? s)
        {
            if (s == null) return null;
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
                byte[]? lang,
                byte[]? palette,
                uint width,
                uint height,
                byte[] outRgba,
                UIntPtr outRgbaLen);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern OimStatus oim_render_rgba_at(
                SafeOimHandle doc,
                byte[]? lang,
                byte[]? palette,
                uint width,
                uint height,
                double timeMs,
                byte[] outRgba,
                UIntPtr outRgbaLen);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern OimStatus oim_render_png(
                SafeOimHandle doc,
                byte[]? lang,
                byte[]? palette,
                uint width,
                uint height,
                out IntPtr outPtr,
                out UIntPtr outLen);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern void oim_free_buffer(IntPtr ptr, UIntPtr len);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern IntPtr oim_hit_test(SafeOimHandle doc, float x, float y, int interactiveOnly);

            [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
            public static extern void oim_free_string(IntPtr ptr);
        }
    }
}
