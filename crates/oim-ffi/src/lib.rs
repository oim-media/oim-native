// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

//! C ABI bindings (`liboim` + `oim.h`) for [`oim_render`].

use oim_render::{OimDocument, OimError, RenderError, RenderOptions};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::ptr;
use std::slice;

/// Status codes returned by `liboim` C API functions.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OimStatus {
    Ok = 0,
    ErrNullPtr = 1,
    ErrNotOim = 2,
    ErrCorrupt = 3,
    ErrRefused = 4,
    ErrInvalidCanvas = 5,
    ErrBufferTooSmall = 6,
    ErrEncode = 7,
}

/// Opaque handle to a parsed and verified `.oim.png` document.
pub struct OimDoc {
    inner: OimDocument,
    langs_c: Vec<CString>,
}

fn write_status(out: *mut OimStatus, status: OimStatus) {
    if !out.is_null() {
        // SAFETY: caller guarantees `out` points to a valid `OimStatus` when non-null.
        unsafe { *out = status };
    }
}

fn map_error(err: RenderError) -> OimStatus {
    match err {
        RenderError::Extract(OimError::NotOim) => OimStatus::ErrNotOim,
        RenderError::Extract(_) | RenderError::Unpaintable => OimStatus::ErrCorrupt,
        RenderError::Refused(_) => OimStatus::ErrRefused,
        RenderError::InvalidCanvas => OimStatus::ErrInvalidCanvas,
        RenderError::PngEncode(_) => OimStatus::ErrEncode,
    }
}

unsafe fn opt_cstr(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller guarantees `ptr` is a valid NUL-terminated UTF-8 string when non-null.
    let s = unsafe { CStr::from_ptr(ptr) }.to_str().ok()?;
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn open_internal(
    data: *const u8,
    len: usize,
    enforce_security: bool,
    out_status: *mut OimStatus,
) -> *mut OimDoc {
    if data.is_null() || len == 0 {
        write_status(out_status, OimStatus::ErrNullPtr);
        return ptr::null_mut();
    }
    // SAFETY: caller guarantees `data` is valid for `len` bytes.
    let slice = unsafe { std::slice::from_raw_parts(data, len) };
    match OimDocument::from_bytes_with_policy(slice, enforce_security) {
        Ok(inner) => {
            let langs_c = inner
                .languages()
                .iter()
                .filter_map(|l| CString::new(l.as_str()).ok())
                .collect();
            write_status(out_status, OimStatus::Ok);
            Box::into_raw(Box::new(OimDoc { inner, langs_c }))
        }
        Err(e) => {
            write_status(out_status, map_error(e));
            ptr::null_mut()
        }
    }
}

/// Open and cryptographically verify an `.oim.png` document from memory. An altered file is
/// refused; an unsigned one opens as its plain picture, with none of its layers.
///
/// # Safety
/// `data` must point to `len` readable bytes. `out_status` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_open_bytes(
    data: *const u8,
    len: usize,
    out_status: *mut OimStatus,
) -> *mut OimDoc {
    open_internal(data, len, true, out_status)
}

/// Open an `.oim.png` document without refusing unverified/unsigned files.
///
/// # Safety
/// `data` must point to `len` readable bytes. `out_status` may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_open_bytes_unverified(
    data: *const u8,
    len: usize,
    out_status: *mut OimStatus,
) -> *mut OimDoc {
    open_internal(data, len, false, out_status)
}

/// Free a document previously returned by `oim_open_bytes`. Safe to call with NULL.
///
/// # Safety
/// `doc` must be NULL or a pointer previously returned by `oim_open_bytes*` and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_free(doc: *mut OimDoc) {
    if !doc.is_null() {
        // SAFETY: `doc` was allocated by `Box::into_raw`.
        unsafe { drop(Box::from_raw(doc)) };
    }
}

/// Native canvas width in pixels (0 if `doc` is NULL).
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_width(doc: *const OimDoc) -> u32 {
    if doc.is_null() {
        return 0;
    }
    // SAFETY: `doc` is valid and non-null.
    unsafe { (*doc).inner.width() }
}

/// Native canvas height in pixels (0 if `doc` is NULL).
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_height(doc: *const OimDoc) -> u32 {
    if doc.is_null() {
        return 0;
    }
    // SAFETY: `doc` is valid and non-null.
    unsafe { (*doc).inner.height() }
}

/// Number of languages declared in `doc` (0 if `doc` is NULL).
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_language_count(doc: *const OimDoc) -> usize {
    if doc.is_null() {
        return 0;
    }
    // SAFETY: `doc` is valid and non-null.
    unsafe { (*doc).langs_c.len() }
}

/// Borrowed NUL-terminated language tag at `index`, valid for the lifetime of `doc` (NULL if out of bounds).
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_language_at(doc: *const OimDoc, index: usize) -> *const c_char {
    if doc.is_null() {
        return ptr::null();
    }
    // SAFETY: `doc` is valid and non-null.
    let doc_ref = unsafe { &*doc };
    doc_ref
        .langs_c
        .get(index)
        .map_or(ptr::null(), |s| s.as_ptr())
}

/// Render `doc` into a caller-allocated straight `RGBA8` buffer (`width * height * 4` bytes).
///
/// Pass `width == 0` / `height == 0` to use the native canvas dimensions.
/// Pass `lang == NULL` / `palette == NULL` for document defaults.
///
/// # Safety
/// `doc` must be a valid `OimDoc*`, and `out_rgba` must be writable for `out_rgba_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_render_rgba(
    doc: *const OimDoc,
    lang: *const c_char,
    palette: *const c_char,
    width: u32,
    height: u32,
    out_rgba: *mut u8,
    out_rgba_len: usize,
) -> OimStatus {
    if doc.is_null() || out_rgba.is_null() {
        return OimStatus::ErrNullPtr;
    }
    // SAFETY: `doc` is valid and non-null.
    let inner = unsafe { &(*doc).inner };
    let target_w = if width == 0 { inner.width() } else { width };
    let target_h = if height == 0 { inner.height() } else { height };
    let Some(needed) = (target_w as usize)
        .checked_mul(target_h as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n <= isize::MAX as usize)
    else {
        return OimStatus::ErrInvalidCanvas;
    };
    if out_rgba_len < needed {
        return OimStatus::ErrBufferTooSmall;
    }

    let opts = RenderOptions {
        // SAFETY: `opt_cstr` checks for null.
        language: unsafe { opt_cstr(lang) },
        palette: unsafe { opt_cstr(palette) },
        width: Some(target_w),
        height: Some(target_h),
        letterbox: false,
        time_ms: None,
    };

    // SAFETY: caller guarantees `out_rgba` is writable for `out_rgba_len >= needed`.
    let out_slice = unsafe { slice::from_raw_parts_mut(out_rgba, needed) };
    match inner.render_into(&opts, out_slice) {
        Ok(_) => OimStatus::Ok,
        Err(e) => map_error(e),
    }
}

/// Render `doc` to a newly allocated PNG byte buffer. Free the buffer with `oim_free_buffer`.
///
/// # Safety
/// `doc`, `out_ptr`, and `out_len` must be valid non-null pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_render_png(
    doc: *const OimDoc,
    lang: *const c_char,
    palette: *const c_char,
    width: u32,
    height: u32,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> OimStatus {
    if doc.is_null() || out_ptr.is_null() || out_len.is_null() {
        return OimStatus::ErrNullPtr;
    }
    // SAFETY: `doc` is valid and non-null.
    let inner = unsafe { &(*doc).inner };
    let opts = RenderOptions {
        language: unsafe { opt_cstr(lang) },
        palette: unsafe { opt_cstr(palette) },
        width: (width > 0).then_some(width),
        height: (height > 0).then_some(height),
        letterbox: false,
        time_ms: None,
    };

    match inner.render_png(&opts) {
        Ok(png_bytes) => {
            let boxed = png_bytes.into_boxed_slice();
            let len = boxed.len();
            let ptr = if len == 0 {
                ptr::null_mut()
            } else {
                Box::into_raw(boxed) as *mut u8
            };
            // SAFETY: `out_ptr` and `out_len` are valid non-null pointers.
            unsafe {
                *out_ptr = ptr;
                *out_len = len;
            }
            OimStatus::Ok
        }
        Err(e) => map_error(e),
    }
}

/// Free a buffer previously returned by `oim_render_png`. Safe to call with NULL.
///
/// # Safety
/// `ptr` and `len` must match a buffer returned by `oim_render_png`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_free_buffer(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        // SAFETY: `ptr` came from `Box::into_raw` on a `Box<[u8]>` of length `len`.
        unsafe { drop(Box::from_raw(ptr::slice_from_raw_parts_mut(ptr, len))) };
    }
}

/// Returns `1` if `doc` contains animation tracks, `0` otherwise.
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_has_animations(doc: *const OimDoc) -> i32 {
    if doc.is_null() {
        return 0;
    }
    // SAFETY: `doc` is valid and non-null.
    i32::from(unsafe { (*doc).inner.has_animations() })
}

/// Render `doc` at animation timestamp `time_ms` into a caller-allocated straight `RGBA8` buffer.
///
/// # Safety
/// `doc` must be a valid `OimDoc*`, and `out_rgba` must be writable for `out_rgba_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_render_rgba_at(
    doc: *const OimDoc,
    lang: *const c_char,
    palette: *const c_char,
    width: u32,
    height: u32,
    time_ms: f64,
    out_rgba: *mut u8,
    out_rgba_len: usize,
) -> OimStatus {
    if doc.is_null() || out_rgba.is_null() {
        return OimStatus::ErrNullPtr;
    }
    // SAFETY: `doc` is valid and non-null.
    let inner = unsafe { &(*doc).inner };
    let target_w = if width == 0 { inner.width() } else { width };
    let target_h = if height == 0 { inner.height() } else { height };
    let Some(needed) = (target_w as usize)
        .checked_mul(target_h as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n <= isize::MAX as usize)
    else {
        return OimStatus::ErrInvalidCanvas;
    };
    if out_rgba_len < needed {
        return OimStatus::ErrBufferTooSmall;
    }

    let opts = RenderOptions {
        // SAFETY: `opt_cstr` checks for null.
        language: unsafe { opt_cstr(lang) },
        palette: unsafe { opt_cstr(palette) },
        width: Some(target_w),
        height: Some(target_h),
        letterbox: false,
        time_ms: Some(time_ms),
    };

    // SAFETY: caller guarantees `out_rgba` is writable for `out_rgba_len >= needed`.
    let out_slice = unsafe { slice::from_raw_parts_mut(out_rgba, needed) };
    match inner.render_into(&opts, out_slice) {
        Ok(_) => OimStatus::Ok,
        Err(e) => map_error(e),
    }
}

/// Hit-test `(x, y)` in native canvas pixel coordinates.
/// Returns a newly allocated NUL-terminated layer ID string (free with `oim_free_string`), or NULL if no hit.
///
/// # Safety
/// `doc` must be NULL or a valid `OimDoc*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_hit_test(
    doc: *const OimDoc,
    x: f32,
    y: f32,
    interactive_only: i32,
) -> *mut c_char {
    if doc.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `doc` is valid and non-null.
    let inner = unsafe { &(*doc).inner };
    match inner.hit_test(x, y, interactive_only != 0) {
        Some(id) => CString::new(id).map_or(ptr::null_mut(), CString::into_raw),
        None => ptr::null_mut(),
    }
}

/// Free a string previously returned by `oim_hit_test`. Safe to call with NULL.
///
/// # Safety
/// `ptr` must be NULL or a pointer previously returned by `oim_hit_test`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn oim_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: `ptr` came from `CString::into_raw`.
        unsafe { drop(CString::from_raw(ptr)) };
    }
}
