// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System.Runtime.InteropServices;
using System.Text;

namespace OimDemo;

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

/// <summary>
/// Safe, reusable .NET wrapper around native <c>oim.dll</c> (C ABI).
/// Drop this single file alongside <c>oim.dll</c> into WinForms, WPF, WinUI 3, or Unity.
/// </summary>
public sealed class OimDocument : IDisposable
{
    private IntPtr _handle;

    public uint Width { get; }
    public uint Height { get; }
    public IReadOnlyList<string> Languages { get; }

    private OimDocument(IntPtr handle)
    {
        _handle = handle;
        Width = Native.oim_width(handle);
        Height = Native.oim_height(handle);

        var count = Native.oim_language_count(handle).ToUInt64();
        var langs = new List<string>((int)count);
        for (ulong i = 0; i < count; i++)
        {
            var ptr = Native.oim_language_at(handle, new UIntPtr(i));
            var tag = PtrToUtf8(ptr);
            if (!string.IsNullOrEmpty(tag))
            {
                langs.Add(tag);
            }
        }
        Languages = langs;
    }

    public static OimDocument Open(byte[] oimPngBytes)
    {
        var handle = Native.oim_open_bytes(oimPngBytes, new UIntPtr((ulong)oimPngBytes.Length), out var status);
        if (handle == IntPtr.Zero || status != OimStatus.Ok)
        {
            throw new InvalidOperationException($"oim_open_bytes failed: {status}");
        }
        return new OimDocument(handle);
    }

    public byte[] RenderRgba(string? lang = null, string? palette = null, uint width = 0, uint height = 0)
    {
        ObjectDisposedException.ThrowIf(_handle == IntPtr.Zero, this);
        var w = width == 0 ? Width : width;
        var h = height == 0 ? Height : height;
        var rgba = new byte[checked((int)(w * h * 4))];
        var st = Native.oim_render_rgba(_handle, lang, palette, w, h, rgba, new UIntPtr((ulong)rgba.Length));
        if (st != OimStatus.Ok)
        {
            throw new InvalidOperationException($"oim_render_rgba failed: {st}");
        }
        return rgba;
    }

    public byte[] RenderPng(string? lang = null, string? palette = null, uint width = 0, uint height = 0)
    {
        ObjectDisposedException.ThrowIf(_handle == IntPtr.Zero, this);
        var st = Native.oim_render_png(_handle, lang, palette, width, height, out var ptr, out var len);
        if (st != OimStatus.Ok || ptr == IntPtr.Zero)
        {
            throw new InvalidOperationException($"oim_render_png failed: {st}");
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
            Native.oim_free_buffer(ptr, len);
        }
    }

    public void Dispose()
    {
        if (_handle != IntPtr.Zero)
        {
            Native.oim_free(_handle);
            _handle = IntPtr.Zero;
        }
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

    private static class Native
    {
        private const string DllName = "oim";

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern IntPtr oim_open_bytes(byte[] data, UIntPtr len, out OimStatus outStatus);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern void oim_free(IntPtr doc);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern uint oim_width(IntPtr doc);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern uint oim_height(IntPtr doc);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern UIntPtr oim_language_count(IntPtr doc);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern IntPtr oim_language_at(IntPtr doc, UIntPtr index);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern OimStatus oim_render_rgba(
            IntPtr doc,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string? lang,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string? palette,
            uint width,
            uint height,
            byte[] outRgba,
            UIntPtr outRgbaLen);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern OimStatus oim_render_png(
            IntPtr doc,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string? lang,
            [MarshalAs(UnmanagedType.LPUTF8Str)] string? palette,
            uint width,
            uint height,
            out IntPtr outPtr,
            out UIntPtr outLen);

        [DllImport(DllName, CallingConvention = CallingConvention.Cdecl)]
        public static extern void oim_free_buffer(IntPtr ptr, UIntPtr len);
    }
}
