# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

"""Pure-native CPU renderer for signed, multilingual .oim.png interactive images."""

from .document import OimDocument, OimError, OimStatus, RenderedImage

__version__ = "0.2.3"
__all__ = ["OimDocument", "OimError", "OimStatus", "RenderedImage", "__version__"]
