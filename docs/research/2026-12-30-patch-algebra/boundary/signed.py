"""Use the same offline, temporary testkit build and public B5 inputs as the joint study."""
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "joint"))
import ledger

if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    with tempfile.TemporaryDirectory(dir=HERE) as path:
        ledger.run(Path(path), HERE / "signed.rs")
