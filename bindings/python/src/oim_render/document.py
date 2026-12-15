# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

"""High-level Python API for rendering signed .oim.png interactive images."""

from __future__ import annotations

import ctypes
import threading
from dataclasses import dataclass
from enum import IntEnum
from pathlib import Path
from typing import Any, Optional, Tuple, Union

from ._native import load_lib


class OimStatus(IntEnum):
    """Status codes returned by the native liboim C ABI."""

    OK = 0
    ERR_NULL_PTR = 1
    ERR_NOT_OIM = 2
    ERR_CORRUPT = 3
    ERR_REFUSED = 4
    ERR_INVALID_CANVAS = 5
    ERR_BUFFER_TOO_SMALL = 6
    ERR_ENCODE = 7


class OimError(RuntimeError):
    """Exception raised when a native liboim operation fails."""

    def __init__(self, status: int, operation: str) -> None:
        try:
            self.status: Union[OimStatus, int] = OimStatus(status)
        except ValueError:
            self.status = status
        super().__init__(f"{operation} failed with status {self.status!r}")


@dataclass(frozen=True)
class RenderedImage:
    """Straight-alpha RGBA8 rendered image."""

    width: int
    height: int
    rgba: bytes

    def to_pil(self) -> Any:
        """Convert this RGBA8 buffer into a ``PIL.Image.Image`` (requires Pillow)."""
        try:
            from PIL import Image  # type: ignore[import-not-found]
        except ImportError as exc:
            raise ImportError(
                "Pillow is required for RenderedImage.to_pil(); install it with `pip install pillow`."
            ) from exc
        return Image.frombytes("RGBA", (self.width, self.height), self.rgba)

    def to_numpy(self) -> Any:
        """Convert this RGBA8 buffer into a ``(height, width, 4)`` uint8 NumPy array."""
        try:
            import numpy as np  # type: ignore[import-not-found]
        except ImportError as exc:
            raise ImportError(
                "NumPy is required for RenderedImage.to_numpy(); install it with `pip install numpy`."
            ) from exc
        return np.frombuffer(self.rgba, dtype=np.uint8).reshape((self.height, self.width, 4))


def _encode_opt(value: Optional[str]) -> Optional[bytes]:
    return value.encode("utf-8") if value is not None else None


class OimDocument:
    """Verified, in-memory ``.oim.png`` document backed by native ``liboim``."""

    def __init__(self, handle: int) -> None:
        self._lib = load_lib()
        self._lock = threading.RLock()
        self._handle: Optional[int] = handle
        self._width: int = int(self._lib.oim_width(handle))
        self._height: int = int(self._lib.oim_height(handle))
        self._has_animations: bool = bool(self._lib.oim_has_animations(handle))

        count = int(self._lib.oim_language_count(handle))
        langs = []
        for i in range(count):
            raw = self._lib.oim_language_at(handle, i)
            if raw:
                langs.append(raw.decode("utf-8"))
        self._languages: Tuple[str, ...] = tuple(langs)

    @classmethod
    def open(cls, data: Union[bytes, bytearray, memoryview]) -> "OimDocument":
        """Open and cryptographically verify an ``.oim.png`` file from memory."""
        return cls._open_impl(data, verify=True)

    @classmethod
    def open_unverified(cls, data: Union[bytes, bytearray, memoryview]) -> "OimDocument":
        """Open an ``.oim.png`` file from memory without refusing unsigned/unverified files."""
        return cls._open_impl(data, verify=False)

    @classmethod
    def open_file(cls, path: Union[str, Path]) -> "OimDocument":
        """Read and cryptographically verify an ``.oim.png`` file from disk."""
        return cls.open(Path(path).read_bytes())

    @classmethod
    def _open_impl(cls, data: Union[bytes, bytearray, memoryview], verify: bool) -> "OimDocument":
        lib = load_lib()
        raw = bytes(data)
        buf = (ctypes.c_uint8 * len(raw)).from_buffer_copy(raw)
        status = ctypes.c_int32(0)
        fn = lib.oim_open_bytes if verify else lib.oim_open_bytes_unverified
        handle = fn(buf, len(raw), ctypes.byref(status))
        if not handle or status.value != OimStatus.OK:
            raise OimError(status.value, fn.__name__)
        return cls(handle)

    @property
    def width(self) -> int:
        """Native canvas width in pixels."""
        return self._width

    @property
    def height(self) -> int:
        """Native canvas height in pixels."""
        return self._height

    @property
    def languages(self) -> Tuple[str, ...]:
        """Languages declared or detected in this document."""
        return self._languages

    @property
    def has_animations(self) -> bool:
        """True if any layer declares animation tracks."""
        return self._has_animations

    def _require_handle(self) -> int:
        if self._handle is None:
            raise ValueError("OimDocument is closed")
        return self._handle

    def render_rgba(
        self,
        lang: Optional[str] = None,
        palette: Optional[str] = None,
        width: int = 0,
        height: int = 0,
    ) -> RenderedImage:
        """Render the document into a straight-alpha RGBA8 :class:`RenderedImage`."""
        with self._lock:
            handle = self._require_handle()
            w = width if width > 0 else self._width
            h = height if height > 0 else self._height
            if not (1 <= w <= 8192 and 1 <= h <= 8192):
                raise OimError(OimStatus.ERR_INVALID_CANVAS, "oim_render_rgba")
            nbytes = w * h * 4
            out = (ctypes.c_uint8 * nbytes)()
            st = self._lib.oim_render_rgba(
                handle,
                _encode_opt(lang),
                _encode_opt(palette),
                w,
                h,
                out,
                nbytes,
            )
            if st != OimStatus.OK:
                raise OimError(st, "oim_render_rgba")
            return RenderedImage(width=w, height=h, rgba=bytes(out))

    def render_rgba_at(
        self,
        time_ms: float,
        lang: Optional[str] = None,
        palette: Optional[str] = None,
        width: int = 0,
        height: int = 0,
    ) -> RenderedImage:
        """Render the document at animation timestamp ``time_ms`` into RGBA8."""
        with self._lock:
            handle = self._require_handle()
            w = width if width > 0 else self._width
            h = height if height > 0 else self._height
            if not (1 <= w <= 8192 and 1 <= h <= 8192):
                raise OimError(OimStatus.ERR_INVALID_CANVAS, "oim_render_rgba_at")
            nbytes = w * h * 4
            out = (ctypes.c_uint8 * nbytes)()
            st = self._lib.oim_render_rgba_at(
                handle,
                _encode_opt(lang),
                _encode_opt(palette),
                w,
                h,
                float(time_ms),
                out,
                nbytes,
            )
            if st != OimStatus.OK:
                raise OimError(st, "oim_render_rgba_at")
            return RenderedImage(width=w, height=h, rgba=bytes(out))

    def render_png(
        self,
        lang: Optional[str] = None,
        palette: Optional[str] = None,
        width: int = 0,
        height: int = 0,
    ) -> bytes:
        """Render the document directly to encoded PNG bytes."""
        with self._lock:
            handle = self._require_handle()
            out_ptr = ctypes.c_void_p(0)
            out_len = ctypes.c_size_t(0)
            st = self._lib.oim_render_png(
                handle,
                _encode_opt(lang),
                _encode_opt(palette),
                width,
                height,
                ctypes.byref(out_ptr),
                ctypes.byref(out_len),
            )
            if st != OimStatus.OK or not out_ptr.value:
                raise OimError(st, "oim_render_png")
            try:
                return ctypes.string_at(out_ptr.value, out_len.value)
            finally:
                self._lib.oim_free_buffer(out_ptr, out_len)

    def hit_test(self, x: float, y: float, interactive_only: bool = True) -> Optional[str]:
        """Hit-test canvas coordinates ``(x, y)`` and return the topmost matching layer ID."""
        with self._lock:
            handle = self._require_handle()
            ptr = self._lib.oim_hit_test(handle, float(x), float(y), 1 if interactive_only else 0)
            if not ptr:
                return None
            try:
                raw = ctypes.cast(ptr, ctypes.c_char_p).value
                return raw.decode("utf-8") if raw is not None else None
            finally:
                self._lib.oim_free_string(ptr)

    def close(self) -> None:
        """Release the native OimDoc handle."""
        with self._lock:
            handle = self._handle
            self._handle = None
            if handle is not None:
                self._lib.oim_free(handle)

    def __enter__(self) -> "OimDocument":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass
