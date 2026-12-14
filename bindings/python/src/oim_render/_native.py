# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

"""ctypes loader and C ABI declarations for liboim."""

from __future__ import annotations

import ctypes
import os
import platform
import sys
from pathlib import Path
from typing import Optional

_LIB: Optional[ctypes.CDLL] = None


def _lib_filename() -> str:
    if sys.platform == "win32":
        return "oim.dll"
    if sys.platform == "darwin":
        return "liboim.dylib"
    return "liboim.so"


def _find_library() -> Path:
    env_path = os.environ.get("OIM_LIB_PATH")
    if env_path:
        p = Path(env_path)
        if p.is_file():
            return p

    fname = _lib_filename()
    pkg_dir = Path(__file__).resolve().parent
    bundled = pkg_dir / "_lib" / fname
    if bundled.is_file():
        return bundled

    # Repo development fallback: bindings/python/src/oim_render -> target/release/<lib>
    for parent in pkg_dir.parents:
        candidate = parent / "target" / "release" / fname
        if candidate.is_file():
            return candidate
        if (parent / "Cargo.toml").is_file():
            break

    raise OSError(
        f"Could not locate native {fname} for {sys.platform}/{platform.machine()}. "
        "Reinstall the platform wheel for oim-render or set OIM_LIB_PATH."
    )


def load_lib() -> ctypes.CDLL:
    global _LIB
    if _LIB is not None:
        return _LIB

    lib_path = _find_library()
    lib = ctypes.CDLL(str(lib_path))

    c_uint8_p = ctypes.POINTER(ctypes.c_uint8)
    c_size_p = ctypes.POINTER(ctypes.c_size_t)
    c_int32_p = ctypes.POINTER(ctypes.c_int32)

    lib.oim_open_bytes.argtypes = [c_uint8_p, ctypes.c_size_t, c_int32_p]
    lib.oim_open_bytes.restype = ctypes.c_void_p

    lib.oim_open_bytes_unverified.argtypes = [c_uint8_p, ctypes.c_size_t, c_int32_p]
    lib.oim_open_bytes_unverified.restype = ctypes.c_void_p

    lib.oim_free.argtypes = [ctypes.c_void_p]
    lib.oim_free.restype = None

    lib.oim_width.argtypes = [ctypes.c_void_p]
    lib.oim_width.restype = ctypes.c_uint32

    lib.oim_height.argtypes = [ctypes.c_void_p]
    lib.oim_height.restype = ctypes.c_uint32

    lib.oim_language_count.argtypes = [ctypes.c_void_p]
    lib.oim_language_count.restype = ctypes.c_size_t

    lib.oim_language_at.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    lib.oim_language_at.restype = ctypes.c_char_p

    lib.oim_has_animations.argtypes = [ctypes.c_void_p]
    lib.oim_has_animations.restype = ctypes.c_int32

    lib.oim_render_rgba.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        c_uint8_p,
        ctypes.c_size_t,
    ]
    lib.oim_render_rgba.restype = ctypes.c_int32

    lib.oim_render_rgba_at.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.c_double,
        c_uint8_p,
        ctypes.c_size_t,
    ]
    lib.oim_render_rgba_at.restype = ctypes.c_int32

    lib.oim_render_png.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_uint32,
        ctypes.c_uint32,
        ctypes.POINTER(ctypes.c_void_p),
        c_size_p,
    ]
    lib.oim_render_png.restype = ctypes.c_int32

    lib.oim_free_buffer.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    lib.oim_free_buffer.restype = None

    lib.oim_hit_test.argtypes = [
        ctypes.c_void_p,
        ctypes.c_float,
        ctypes.c_float,
        ctypes.c_int32,
    ]
    lib.oim_hit_test.restype = ctypes.c_void_p

    lib.oim_free_string.argtypes = [ctypes.c_void_p]
    lib.oim_free_string.restype = None

    _LIB = lib
    return lib
