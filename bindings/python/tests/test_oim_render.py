# Copyright (c) 2026 Xue Studios LLC
# SPDX-License-Identifier: Apache-2.0

import unittest
from pathlib import Path

from oim_render import OimDocument, OimError, OimStatus

FIXTURES = Path(__file__).resolve().parents[3] / "tests" / "fixtures"


class OimRenderTests(unittest.TestCase):
    def test_opens_and_renders_multilingual_rgba_and_png(self) -> None:
        with OimDocument.open_file(FIXTURES / "mark_card.oim.png") as doc:
            self.assertEqual(doc.width, 800)
            self.assertEqual(doc.height, 800)
            self.assertIn("es", doc.languages)
            self.assertIn("en", doc.languages)

            es = doc.render_rgba(lang="es", width=200, height=200)
            en = doc.render_rgba(lang="en", width=200, height=200)
            self.assertEqual(len(es.rgba), 200 * 200 * 4)
            self.assertNotEqual(es.rgba, en.rgba)

            anim = doc.render_rgba_at(250.0, lang="es", width=100, height=100)
            self.assertEqual(len(anim.rgba), 100 * 100 * 4)

            png = doc.render_png(lang="en", width=100, height=100)
            self.assertGreater(len(png), 64)
            self.assertTrue(png.startswith(b"\x89PNG\r\n\x1a\n"))

    def test_refuses_tampered_bytes(self) -> None:
        with self.assertRaises(OimError) as ctx:
            OimDocument.open(b"not an oim file")
        self.assertNotEqual(ctx.exception.status, OimStatus.OK)


if __name__ == "__main__":
    unittest.main()
