"""Pinned read of a two-document join. Trusted study inputs, no product wire format."""
import json
import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory

from moves import ROOT, components, parents, project
from narrow import maxima


# Two declared folders, and a third node used as a disjoint component.
# r and t are concurrent. Their global tie break puts r before t.
R, T = (0, 1), (1, 0)
OLD = {"left": [], "right": [["j", 0, "附"]], "tree": [1, ROOT],
       "version": "before", "result": "none"}
# Target lengths, origins, roles and dependencies are visible study fields.
# Each Undo names a frozen primary past, never the merged tip.
PACKETS = {
    "order": ["ux", "uy", "ur"],
    "ux": ["left", "P", 7, ["a"]],
    "uy": ["right", "Q", 8, ["j"]],
    "ur": ["tree", "P", 7, ["r"]],
    "earlier": [["i", 0, "仍"], ["i", 1, "乙"]],
    "a": ["P", 7, "i", 0, 2],
    "b": ["P", 7, "i", 0, 1],
    "j": ["Q", 8, "附"],
    "t": [1, 0],
    # Signer, acting author, granted level, revoked in this group's past.
    "grant": ["device", "P", 2, False],
}
FIELDS = tuple(OLD)
OWN, ANY = 1, 2


def letters(text):
    return [["i", offset, c] for offset, c in enumerate(text)]


def full(pos, redo=False):
    # Full-history reference. Replay deletion positions at i, then the
    # frozen Undo of a, j and r. b and t are outside that selection.
    before = letters("仍乙")
    erased = {"a": before[:2], "b": before[pos:pos + 1]}
    hidden = ("a", "b") if redo else ("b",)
    visible = [c for c in before if not any(c in erased[k] for k in hidden)]
    tree, applied = parents(((0, R), (1, T)) if redo else ((1, T),))
    assert applied[1] != redo
    return {"left": visible, "right": [["j", 0, "附"]] if redo else [],
            "tree": [tree.get(x, (ROOT,))[0] for x in (0, 1)],
            "version": "redone" if redo else "joined", "result": "committed"}


def joined(known, redo=False):
    if not PACKETS.keys() <= known.keys():
        return None
    order = known["order"]
    if order != ["ux", "uy", "ur"]:
        return {**OLD, "result": "bad-group"}
    # The giver supplies its earlier start i, a and j. The receiver's two
    # starts end after a and after j. The existing tree and r were retained.
    base, a, b, j = (known[k] for k in ("earlier", "a", "b", "j"))
    if (len(base) != 2 or a[2:] != ["i", 0, 2] or b[2] != "i" or b[3] not in (0, 1)
            or b[4] != 1 or [["j", 0, j[2]]] != OLD["right"] or base[a[4]:] != OLD["left"]):
        return {**OLD, "result": "bad-start"}
    # Group admission for this fragment: unguarded MAIN Undo only.
    slots = [known[k] for k in order]
    rows = {"a": ["left", *a[:2]], "j": ["right", *j[:2]], "r": ["tree", "P", 7]}
    if [s[3] for s in slots] != [["a"], ["j"], ["r"]] or any(
            s[:3] != rows[s[3][0]] for s in slots):
        return {**OLD, "result": "bad-group"}
    signer, actor, level, revoked = known["grant"]
    need = max(OWN if item[1] == actor else ANY for item in slots)
    if (signer, actor) != ("device", "P") or revoked or level < need:
        return {**OLD, "result": "unauthorized"}

    # Derive the missing targets from each original parent version.
    target = set() if redo else {slot[3][0] for slot in slots}
    masked = int("a" in target) | (int("b" in target) << 1)
    left = []
    for index, identity in enumerate(base):
        hits = int(a[3] <= index < a[3] + a[4]) | (int(b[3] == index) << 1)
        if not maxima((0, 0), hits) & ~masked:
            left.append(identity)
    right = [] if "j" in target else OLD["right"]
    log = (R, tuple(known["t"]))
    active = tuple((i, move) for i, move in enumerate(log) if ("r", "t")[i] not in target)
    tree, _ = project(active, components(log))
    return {"left": left, "right": right,
            "tree": [tree.get(x, (ROOT,))[0] for x in (0, 1)],
            "version": "redone" if redo else "joined", "result": "committed"}


def examples():
    for pos in (0, 1):
        pieces = {**PACKETS, "b": ["P", 7, "i", pos, 1]}
        assert joined(pieces) == full(pos)
        assert joined(pieces, True) == full(pos, True)
        # Start matching is only a consistency check. A false earlier
        # start can agree at a while changing the recovered character.
        altered = {**pieces, "earlier": letters("错字")}
        assert joined(altered)["left"] != full(pos)["left"]
        wrong = {**pieces, "j": ["Q", 8, "错"]}
        assert joined(wrong)["result"] == "bad-start"
        assert joined({**pieces, "order": ["uy", "ux", "ur"]})["result"] == "bad-group"

    # Each possible prefix set of the ten packets, with one valid grant,
    # missing level, in-past revocation and a different signing device.
    total = 0
    for grant in (PACKETS["grant"], ["device", "P", 1, False],
                  ["device", "P", 2, True], ["other", "P", 2, False]):
        pieces = {**PACKETS, "grant": grant}
        for mask in range(1 << len(pieces)):
            prefix = {k: v for i, (k, v) in enumerate(pieces.items()) if mask >> i & 1}
            result = joined(prefix)
            if prefix != pieces:
                assert result is None
            elif grant == PACKETS["grant"]:
                assert result == full(0)
            else:
                assert result == {**OLD, "result": "unauthorized"}
            total += 1
    print("pinned evidence", total, "prefixes; bad starts, false starts, bad order")


def read_table(db, name):
    assert name in ("frames", "screen")
    return {k: json.loads(v) for k, v in db.execute(f"select k, v from {name}")}


def put(db, k, v):
    previous = db.execute("select v from frames where k=?", (k,)).fetchone()
    if previous:
        if json.loads(previous[0]) != v:
            raise ValueError("inconsistent repeated packet")
        return False
    db.execute("insert into frames values (?,?)", (k, json.dumps(v)))
    return True


def publish(path, stop):
    with closing(sqlite3.connect(path)) as db:
        db.execute("begin immediate")
        if read_table(db, "screen")["result"] != "none":
            return "settled"
        after = joined(read_table(db, "frames"))
        if after is None:
            return "waiting"
        for i, key in enumerate(FIELDS, 1):
            db.execute("update screen set v=? where k=?", (json.dumps(after[key]), key))
            if stop == i:
                return "closed"  # Connection close rolls back the open transaction.
        db.commit()
        return "reply-lost"


def durable(root, rejected, reverse):
    source = root / "giver.db"
    target = root / "reader.db"
    data = dict(PACKETS)
    if rejected:
        data["grant"] = ["device", "P", OWN, False]
    with closing(sqlite3.connect(source)) as a, closing(sqlite3.connect(target)) as b:
        for db in (a, b):
            db.execute("create table frames(k text primary key, v text not null)")
        b.execute("create table screen(k text primary key, v text not null)")
        b.executemany("insert into screen values (?,?)", [(k, json.dumps(v)) for k, v in OLD.items()])
        for k, v in data.items():
            assert put(a, k, v)
        a.commit()
        b.commit()
    with closing(sqlite3.connect(source)) as a:
        packets = list(read_table(a, "frames").items())
    if reverse:
        packets.reverse()
    for k, v in packets:
        assert publish(target, 0) == "waiting"
        with closing(sqlite3.connect(target)) as b:
            assert read_table(b, "screen") == OLD
            assert put(b, k, v) and not put(b, k, v)
            b.commit()
    for i in range(1, len(FIELDS) + 1):
        assert publish(target, i) == "closed"
        with closing(sqlite3.connect(target)) as b:
            assert read_table(b, "screen") == OLD
            assert read_table(b, "frames") == data
    assert publish(target, 0) == "reply-lost"
    assert publish(target, 0) == "settled"
    with closing(sqlite3.connect(target)) as b:
        expected = {**OLD, "result": "unauthorized"} if rejected else full(0)
        assert read_table(b, "screen") == expected
        try:
            put(b, "a", ["different"])
        except ValueError:
            pass
        else:
            raise AssertionError("conflicting duplicate was accepted")


def check():
    examples()
    for rejected in (False, True):
        for reverse in (False, True):
            with TemporaryDirectory(dir=".") as scratch:
                durable(Path(scratch), rejected, reverse)
    print("four SQLite routes: 40 prefix waits, 20 rollbacks, 4 lost replies")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("assertions required")
    check()
