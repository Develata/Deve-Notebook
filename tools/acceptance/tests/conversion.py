"""Run with Python 3.11+ from anywhere. All writes are to disposable copies."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2] / "scripts"
NEW = (HERE / "fixtures/valid.toml").read_text(encoding="utf-8")
BASE = NEW.replace('artifact = "evidence/', 'artifact = "target/acceptance/')
OLD = BASE.replace('surface = ', 'audience = "both"\nphase = "2"\nsurface = ').replace(
    "tests = [", 'mode = "automated"\ntests = [\n  '
).replace(" }]", " },\n]")


class Conversion(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.before = Path(folder.name) / "before.toml"
        self.after = Path(folder.name) / "after.toml"
        self.before.write_text(OLD, encoding="utf-8")

    def script(self, name, *args, ok=True):
        proc = subprocess.run(
            [sys.executable, "-I", SCRIPTS / f"{name}-flows.py", *args],
            capture_output=True, text=True, timeout=15, check=False,
        )
        self.assertEqual(proc.returncode, 0 if ok else 1, proc.stderr)
        return proc.stdout

    def test_example_and_fixed_point(self):
        self.assertEqual(self.script("compact", self.before), BASE)
        self.assertEqual(self.before.read_text(encoding="utf-8"), OLD)
        self.after.write_text(OLD, encoding="utf-8")
        for _ in range(2):
            self.script("compact", "--write", self.after)
            self.assertEqual(self.after.read_text(encoding="utf-8"), BASE)
            self.script("compare", self.before, self.after)

    def test_evidence_is_an_independent_prefix_only(self):
        for source in (OLD, BASE, NEW):
            text = 'target/acceptance/keep'
            self.before.write_text(source.replace('outcome = "', 'outcome = "' + text), encoding="utf-8")
            output = self.script("compact", "--evidence", self.before)
            self.assertEqual(output, NEW.replace('outcome = "', 'outcome = "' + text))
            self.after.write_text(output, encoding="utf-8")
            self.script("compare", "--evidence", self.before, self.after)
            self.script("compare", self.before, self.after, ok=source == NEW)
            self.after.write_text(output.replace("script.json", "other.json"), encoding="utf-8")
            self.script("compare", "--evidence", self.before, self.after, ok=False)
        self.before.write_text(BASE.replace("target/acceptance/", "other/"), encoding="utf-8")
        self.script("compact", "--evidence", self.before, ok=False)
        self.after.write_text(NEW, encoding="utf-8")
        self.script("compare", "--evidence", self.before, self.after, ok=False)

    def test_refusal_is_lossless(self):
        for bad in [
            OLD.replace('mode = "automated"', 'mode = "manual"'),
            OLD.replace('mode = "automated"', ""),
            OLD.replace('mode = "agent"', ""),
            OLD.replace('phase = "2"', ""),
            OLD.replace('phase = "2"', 'phase = "2" # keep'),
            OLD.replace('audience = "both"', 'audience = "unknown"'),
            OLD.replace("verified_shape", "future_script"),
            OLD.replace("tests = [", "tests = [ # keep"),
            OLD.replace("test =", "unknown ="),
            OLD.replace("control = {", "control = { extra = 1,"),
            OLD.replace("covers = [\"A1\"]", 'covers = "A1"'),
            OLD.replace("artifact =", "unknown ="),
            OLD.replace('state = "required"', 'state = "passed"'),
            OLD.replace("due = [", "other = [", 1),
            OLD + "unknown = true\n",
            OLD + "[broken",
        ]:
            self.assertNotEqual(bad, OLD)
            self.after.write_text(bad, encoding="utf-8")
            self.script("compact", "--write", self.after, ok=False)
            self.assertEqual(self.after.read_text(encoding="utf-8"), bad)

    def test_compare_finds_semantic_and_layout_changes(self):
        head, first, second, *tail = BASE.split("[[flows]]")
        for bad in [
            "[[flows]]".join([head, second, first, *tail]),
            "[[flows]]".join([head, second, *tail]),
            BASE.replace('closed = []', 'closed = ["P6"]'),
            BASE.replace("verified_shape", "another_shape"),
            BASE.replace("transaction::example", "new_test"),
            BASE.replace('mode = "agent"', 'mode = "review"'),
            BASE.replace("control =", "other ="),
            BASE.replace('quote = "', 'quote = "text '),
            BASE.replace('outcome = "', 'outcome = "text '),
            BASE.replace("tests = [", "tests = [\n"),
            BASE.replace("tests = [", 'mode = "automated"\ntests = ['),
            BASE.replace("required.json", "other.json"),
        ]:
            self.assertNotEqual(bad, BASE)
            self.after.write_text(bad, encoding="utf-8")
            self.script("compare", self.before, self.after, ok=False)

    def test_bool_and_int_are_distinct(self):
        self.before.write_text(OLD.replace("tests =", "heavy = true\ntests ="), encoding="utf-8")
        self.after.write_text(BASE.replace("tests =", "heavy = 1\ntests ="), encoding="utf-8")
        self.script("compare", self.before, self.after, ok=False)


if __name__ == "__main__":
    unittest.main()
