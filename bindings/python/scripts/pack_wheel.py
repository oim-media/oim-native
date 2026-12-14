# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

"""Zero-dependency PEP 427 platform wheel packer for oim-render.

Bundles ``src/oim_render`` together with a single native ``liboim`` shared library
into ``oim_render-<version>-py3-none-<platform_tag>.whl`` with valid SHA-256 RECORD.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import zipfile
from pathlib import Path

DIST_NAME = "oim_render"
PKG_NAME = "oim-render"


def _sha256_b64(data: bytes) -> str:
    digest = hashlib.sha256(data).digest()
    return "sha256=" + base64.urlsafe_b64encode(digest).rstrip(b"=").decode("ascii")


def build_wheel(version: str, platform_tag: str, lib_path: Path, out_dir: Path) -> Path:
    py_root = Path(__file__).resolve().parents[1]
    repo_root = py_root.parents[1]
    src_pkg = py_root / "src" / DIST_NAME
    readme = (py_root / "README.md").read_text(encoding="utf-8")
    license_bytes = (repo_root / "LICENSE").read_bytes()

    dist_info = f"{DIST_NAME}-{version}.dist-info"
    tag = f"py3-none-{platform_tag}"
    out_dir.mkdir(parents=True, exist_ok=True)
    wheel_path = out_dir / f"{DIST_NAME}-{version}-{tag}.whl"

    metadata = (
        "Metadata-Version: 2.1\n"
        f"Name: {PKG_NAME}\n"
        f"Version: {version}\n"
        "Summary: Pure-native CPU renderer for signed, multilingual .oim.png interactive images (RGBA8, PNG, Pillow, NumPy) — zero WebView, zero browser.\n"
        "Home-page: https://oim.media\n"
        "Author: Xue Studios LLC\n"
        "Author-email: support@oim.media\n"
        "License: Apache-2.0\n"
        "Project-URL: Homepage, https://oim.media\n"
        "Project-URL: Repository, https://github.com/oim-media/oim-native\n"
        "Project-URL: Documentation, https://oim.media/docs\n"
        "Project-URL: Issues, https://github.com/oim-media/oim-native/issues\n"
        "Keywords: oim,image,multilingual,renderer,png,rgba,pillow,numpy,graphics\n"
        "Classifier: Development Status :: 4 - Beta\n"
        "Classifier: Intended Audience :: Developers\n"
        "Classifier: License :: OSI Approved :: Apache Software License\n"
        "Classifier: Operating System :: MacOS :: MacOS X\n"
        "Classifier: Operating System :: Microsoft :: Windows\n"
        "Classifier: Operating System :: POSIX :: Linux\n"
        "Classifier: Programming Language :: Python :: 3\n"
        "Classifier: Programming Language :: Python :: 3.9\n"
        "Classifier: Programming Language :: Python :: 3.10\n"
        "Classifier: Programming Language :: Python :: 3.11\n"
        "Classifier: Programming Language :: Python :: 3.12\n"
        "Classifier: Programming Language :: Python :: 3.13\n"
        "Classifier: Programming Language :: Rust\n"
        "Classifier: Topic :: Multimedia :: Graphics\n"
        "Classifier: Typing :: Typed\n"
        "Requires-Python: >=3.9\n"
        "Description-Content-Type: text/markdown\n"
        "\n"
        f"{readme}"
    ).encode("utf-8")

    wheel_meta = (
        "Wheel-Version: 1.0\n"
        "Generator: oim-native-pack-wheel\n"
        "Root-Is-Purelib: false\n"
        f"Tag: {tag}\n"
    ).encode("utf-8")

    records: list[tuple[str, str, int]] = []

    def add_bytes(zf: zipfile.ZipFile, arcname: str, data: bytes) -> None:
        info = zipfile.ZipInfo(arcname, date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        zf.writestr(info, data)
        records.append((arcname, _sha256_b64(data), len(data)))

    with zipfile.ZipFile(wheel_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(src_pkg.rglob("*")):
            if file_path.is_file() and "__pycache__" not in file_path.parts:
                rel = file_path.relative_to(py_root / "src").as_posix()
                data = file_path.read_bytes()
                if file_path.name == "__init__.py":
                    import re
                    text = re.sub(r'__version__ = "[^"]+"', f'__version__ = "{version}"', data.decode("utf-8"))
                    data = text.encode("utf-8")
                add_bytes(zf, rel, data)

        lib_data = lib_path.read_bytes()
        lib_arc = f"{DIST_NAME}/_lib/{lib_path.name}"
        info = zipfile.ZipInfo(lib_arc, date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o755 << 16
        zf.writestr(info, lib_data)
        records.append((lib_arc, _sha256_b64(lib_data), len(lib_data)))

        add_bytes(zf, f"{dist_info}/METADATA", metadata)
        add_bytes(zf, f"{dist_info}/WHEEL", wheel_meta)
        add_bytes(zf, f"{dist_info}/licenses/LICENSE", license_bytes)

        record_arc = f"{dist_info}/RECORD"
        record_lines = [f"{name},{digest},{size}" for name, digest, size in records]
        record_lines.append(f"{record_arc},,")
        zf.writestr(record_arc, ("\n".join(record_lines) + "\n").encode("utf-8"))

    return wheel_path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--platform-tag", required=True)
    parser.add_argument("--lib", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    whl = build_wheel(args.version, args.platform_tag, args.lib, args.out)
    print(f"Built {whl} ({whl.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
