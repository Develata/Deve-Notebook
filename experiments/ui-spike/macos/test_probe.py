"""Offline, synthetic rejection tests only. No GUI or input posting."""
import unittest

from analyze import pair, stats, verify_saved
from check_ime import check_case
from load import gate
from run import CORPUS, FIXTURES, pack


class Probe(unittest.TestCase):
    log = """stickymd-input-latency 5
dropped 0 0
presenter 3 0 1 0
key 9 10
wheel 11 14
wheel 16 17
frame 18 6
frame 22 4
frame 29 5"""
    driver = "window 10 30\ninjected 10 15"
    trace = ('M1 0 rect_px 0 1 2 3 scale 2\n'
             'M1 1 ime Preedit("ni", Some((2, 2))) selection_bytes 2 2\n'
             'M1 2 ime Preedit("", None) selection_bytes 2 2\n')
    commit = 'M1 3 ime Commit("你好") selection_bytes 2 2\n'

    def test_load_window(self):
        rows = [f"{t} 3.9" for t in range(0, 121, 2)]
        self.assertTrue(gate(121, rows))
        self.assertFalse(gate(121, rows[1:]))
        self.assertFalse(gate(126, rows))
        self.assertFalse(gate(121, rows[:20]+rows[24:]))
        rows[30] = "60 4.0"
        self.assertFalse(gate(121, rows))

    def test_frames(self):
        samples, meta = pair(self.log, self.driver, "wheel", 2)
        self.assertEqual(samples, [(3,4,4,8,11), (1,1,4,5,6)])
        self.assertEqual(meta["unique_frames"], 1)
        self.assertEqual(stats(samples)["total"], [6e-6,11e-6,11e-6,11e-6])

    def test_reject(self):
        for row in ("key 11 14", "wheel 11 10", "wheel 11 90", "wheel 2 3"):
            with self.assertRaises(ValueError):
                pair(self.log.replace("wheel 11 14", row), self.driver, "wheel", 2)
        with self.assertRaises(ValueError):
            pair(self.log.replace("dropped 0", "dropped 1"), self.driver, "wheel", 2)
        with self.assertRaises(ValueError):
            pair(self.log.replace("wheel", "key"), self.driver, "idle", 2)

    def test_doc(self):
        d = CORPUS.read_bytes()
        self.assertEqual((len(d), len(d.decode()), d.count(b"x")), (166526, 100000, 175))
        self.assertEqual(d.decode().lower().count("te-feat-03"), 1)
        self.assertEqual(d.decode()[49933:49943].lower(), "te-feat-03")
        verify_saved(d, d[:86809]+b"x"*120+d[86809:], "", "typing", 120)
        with self.assertRaises(ValueError):
            verify_saved(d, d+b"x"*120, "", "typing", 120)
        with self.assertRaises(ValueError):
            verify_saved(d, d, "prefix_bytes 86809", "wheel", 120)

    def test_ime(self):
        after = "P|你好".encode()
        check_case("commit", self.trace+self.commit, b"P|", after)
        check_case("cancel", self.trace, b"P|", b"P|")
        check_case("undo", self.trace+self.commit, b"P|", b"P|", after)
        with self.assertRaises(ValueError):
            check_case("commit", self.trace+self.commit*2, b"P|", after)
        with self.assertRaises(ValueError):
            check_case("cancel", self.trace, b"P|", after)

    def test_unicode(self):
        doc = FIXTURES["unicode"]
        self.assertEqual(len(doc[:8].encode()), 16)
        self.assertEqual(len(doc[:8].encode("utf-16-le"))//2, 9)
        trace = (self.trace+self.commit).replace("bytes 2 2", "bytes 28 16")
        check_case("unicode", trace, doc.encode(), (doc[:8]+"你好").encode())
        with self.assertRaises(UnicodeDecodeError):
            check_case("unicode", trace.replace('"ni"', '"😀"'), doc.encode(), (doc[:8]+"你好").encode())

    def test_pack(self):
        for kind, case in [("S","wheel"), ("IME","commit"), ("client","bad"), ("winit","accent")]:
            _, manifest = pack(kind, case)
            self.assertIn("  driver\n", manifest)


if __name__ == "__main__":
    unittest.main()
