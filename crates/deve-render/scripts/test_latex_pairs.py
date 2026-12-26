"""Controls for the picture comparison. No TeX installation needed."""
import hashlib
import json
import runpy
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

pairs = runpy.run_path(str(Path(__file__).with_name("latex-pairs.py")))


class Pairs(unittest.TestCase):
    def test_all_formulas_reach_tex(self):
        for name, count in [("commands", 88), ("corpus", 115)]:
            samples = list(pairs["cases"](name))
            self.assertEqual(len(samples), count)
            for i, (formula, _) in enumerate(samples):
                key = f"{name}-{i:03}"
                engine, extra, tex = pairs["document"](key, formula)
                preamble, body = tex.split(r"\begin{document}")
                if formula.startswith(r"\Declare"):
                    declaration = preamble.splitlines()[-1]
                    self.assertTrue(declaration.startswith(r"\Declare"))
                    self.assertTrue(formula.startswith(declaration))
                    formula = formula[len(declaration):]
                self.assertIn(formula, body, key)
                if key in {"corpus-067", "corpus-073", "corpus-108", "corpus-114"}:
                    self.assertTrue(extra)
                    self.assertIn(extra, preamble)
                    self.assertEqual(engine, "pdflatex" if i == 114 else "xelatex")
                else:
                    self.assertEqual((engine, extra), ("pdflatex", ""))

    def test_packages_and_displays(self):
        def source(group, i):
            formula, _ = list(pairs["cases"](group))[i]
            return pairs["document"](f"{group}-{i:03}", formula)[2]

        self.assertNotIn("physics", source("corpus", 95))
        self.assertIn("physics", source("commands", 70))
        self.assertIn(r"\[a=b\tag{$*$}\]", source("corpus", 32))
        self.assertIn(r"\par \begin{align}", source("corpus", 20))
        self.assertIn(r"$\displaystyle \begin{aligned}", source("corpus", 19))

    def test_capture(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ["corpus", "commands"]:
                (root / name).mkdir()
                lines = []
                for i, (formula, state) in enumerate(pairs["cases"](name)):
                    lines.append(f"{i:03} {state} {formula}")
                    pixel = 255 if state in {"Failed", "Blank"} else 0
                    (root / name / f"{i:03}.ppm").write_bytes(b"P6 1 1 255\n" + bytes([pixel]) * 3)
                text = "test math::tests::picture::pictures ... " + "\n".join(lines)
                text += "\nok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored;\n"
                (root / f"{name}.log").write_text(text, encoding="utf-8")
            capture = pairs["capture"]
            rows, digest = capture(root)
            self.assertEqual(len(rows), 203)
            log = root / "commands.log"
            text = log.read_text(encoding="utf-8")
            for old, new in [("000 Clean", "001 Clean"), ("000 Clean", "000 Failed"),
                             (r"\mathbf{a+b}", r"\mathbf{a-b}"), ("1 passed", "0 passed")]:
                log.write_text(text.replace(old, new), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "log"):
                    capture(root)
            log.write_text(text, encoding="utf-8")
            sample = root / "commands/000.ppm"
            sample.write_bytes(b"P6 1 1 255\nabc")
            self.assertNotEqual(capture(root)[1], digest)
            with patch("sys.argv", ["pairs", str(root), str(root / "out"), "--expect", digest]), \
                    patch("sys.stderr"), self.assertRaises(SystemExit) as error:
                pairs["main"]()
            self.assertEqual(error.exception.code, 2)
            self.assertFalse((root / "out").exists())
            for data in [b"P6 1 1 255\n\xff\xff\xff", b"P6 2 1 255\nabc", b""]:
                sample.write_bytes(data)
                with self.assertRaises(ValueError):
                    capture(root)
            sample.unlink()
            with self.assertRaisesRegex(ValueError, "set of pictures"):
                capture(root)
            with self.assertRaises(FileExistsError):
                pairs["compare"](rows, digest, root)

    def test_manifest_keeps_the_two_images_and_their_source_together(self):
        def reference(folder, engine, source):
            self.assertEqual(engine, "pdflatex")
            (folder / "ref.tex").write_text(source, encoding="utf-8")
            (folder / "ref.ppm").write_bytes(b"P6 1 1 255\nred")
            return ["test warning"]

        compare = pairs["compare"]
        rows = [("commands-000", r"\mathbf{a+b}", "Clean", (1, 1, b"ink"))]
        with tempfile.TemporaryDirectory() as tmp, patch.dict(
                compare.__globals__, reference=reference):
            out = Path(tmp) / "pairs"
            compare(rows, "digest", out)
            record = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(record["capture"], "digest")
            digest = hashlib.sha256((out / "index.html").read_bytes()).hexdigest()
            self.assertEqual(record["index_sha256"], digest)
            case, = record["cases"]
            self.assertEqual((case["id"], case["formula"], case["state"]), rows[0][:3])
            self.assertEqual(case["warnings"][0], "test warning")
            self.assertEqual(set(case["sha256"]), {"deve.png", "ref.png", "ref.tex"})
            self.assertNotEqual(case["sha256"]["deve.png"], case["sha256"]["ref.png"])
            for name, expected in case["sha256"].items():
                data = (out / case["id"] / name).read_bytes()
                self.assertEqual(hashlib.sha256(data).hexdigest(), expected)

        broken = Mock(side_effect=ValueError("no page"))
        with tempfile.TemporaryDirectory() as tmp, patch.dict(compare.__globals__, reference=broken):
            out = Path(tmp) / "pairs"
            with self.assertRaisesRegex(ValueError, "no page"):
                compare(rows, "digest", out)
            self.assertFalse((out / "manifest.json").exists())

    def test_bad_reference_stops_before_rasterizing(self):
        with tempfile.TemporaryDirectory() as tmp, patch("subprocess.run") as run:
            folder = Path(tmp)
            (folder / "ref.log").write_text("Missing character: no x")
            with self.assertRaisesRegex(ValueError, "incomplete"):
                pairs["reference"](folder, "pdflatex", "")
            self.assertEqual(run.call_count, 1)
            self.assertIn("-no-shell-escape", run.call_args.args[0])
            (folder / "ref.log").write_text("No errors.")
            with patch("subprocess.check_output", return_value=b"Pages: 2\n"), \
                    self.assertRaisesRegex(ValueError, "one page"):
                pairs["reference"](folder, "pdflatex", "")
            self.assertEqual(run.call_count, 2)

    def test_ink_on_each_edge(self):
        for index in range(27):
            pixels = bytearray([255] * 27)
            pixels[index] = 0
            self.assertEqual(pairs["at_edge"]((3, 3, pixels)), index // 3 != 4)


if __name__ == "__main__":
    unittest.main()
