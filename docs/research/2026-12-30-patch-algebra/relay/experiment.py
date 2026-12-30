"""Compile both studies and the original model in a disposable directory."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "rejoin"))
from run import build, probe


def prepare(root):
    args = build(root)
    probe(root, *args)
    return args


def run(root, args):
    probe(root, *args, src=HERE / "probe.rs")
    probe(root, *args, src=HERE / "exposure.rs")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with TemporaryDirectory(dir=HERE) as folder:
        root = Path(folder)
        run(root, prepare(root))
