import contextlib
import io
from pathlib import Path
import runpy
import unittest

import transcripts


class Vectors(unittest.TestCase):
    def test_regenerate(self):
        here = Path(__file__).parent
        with contextlib.redirect_stdout(io.StringIO()) as out:
            runpy.run_path(str(here / "wire.py"), run_name="__main__")
        self.assertEqual((here / "wire.jsonl").read_text(), out.getvalue())
        self.assertEqual((here / "transcripts.jsonl").read_text().splitlines(), list(transcripts.generate()))
