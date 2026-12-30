"""Run one changed rule at a time in disposable copies of the unit model.

Run from the model directory with gtimeout 300 python3 -B amendment_mutants.py.
A build error, timeout or empty test selection never counts as detection.
"""
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent
RULES = "rules2.rs"
CASES = [
    # independent names, exactly one matching site in the unmodified model
    ("premature wake", "rules2/delivery.rs", "script[i].deps.within(book.all())", "true"),
    ("partial trial", RULES, "let mut next = self.clone();\n        next.stage(f)?;",
     "self.stage(f)?;\n        let next = self.clone();"),
    ("wrong projection", RULES, "let parents = self.h.in_dag(self.slots(ids), dag);",
     "let parents = self.slots(ids);"),
    ("drop sibling", RULES, "slots = slots.with(i);", "slots = Set::one(i);"),
    ("address aliases zero", RULES, ".nth(k as usize)", ".next()"),
    ("no order", RULES, "|| !rows.windows(2).all(|w| w[0] < w[1])", ""),
    ("duplicate cancel", RULES, "|| !names.windows(2).all(|w| w[0] < w[1])", ""),
    ("split mask", RULES, "p.k + 1 >= *lo", "p.k >= *lo"),
    ("foreign mask", "judge.rs", "&& self.op(p.op).branch == op.branch", ""),
    ("no grant", RULES, "if !f.grant.caps.covers(self.h.needs(i))", "if false"),
    ("wrong actor", RULES, "if f.grant.actor != f.key.author", "if false"),
    ("unguarded chain", "rights.rs", "proposal || targets.iter().any(|t| h.control(t).guarded)", "proposal"),
    ("first show skipped", RULES, "&& next.first_show(f.id)", "&& false"),
    ("first show at receiver", RULES, "if signing\n", "if true\n"),
    ("fork follows main", RULES, "if b != MAIN && creation(b).is_none()", "if b != MAIN"),
    ("all evidence becomes data", RULES, "let mut data = self.native(v, b);", "let mut data = self.slots(v);"),
    ("no start witness", RULES, "!start && !self.known(past, f.line)", "false"),
    ("legacy scope widens", RULES, "creation(b).is_none() && b == f.line", "b == f.line"),
    ("all forks belong to actor", RULES, "self.events[&i].author == f.key.author", "true"),
    ("any named fork", RULES, "!start && f.line == fork(id)", "!start"),
    ("text-only start", RULES, "if !grant.covers(Caps::TEXT.and(Caps::TREE))", "if false"),
    ("source out of past", RULES, "!frontier.within(past) || source == f.line", "source == f.line"),
    ("self import", RULES, "|| source == f.line", ""),
    ("no proposal evidence", RULES, "self.native(source_cut, source)", "self.native(frontier, source)"),
    ("new MAIN by relay", RULES, "if source != MAIN && delta.iter()", "if false && delta.iter()"),
    ("no import write bit", RULES, "if !grant.covers(cap)", "if false"),
    ("no fork recheck", RULES, "delta.filter(|i| self.h.op(i).is_control())", "Set::EMPTY"),
    ("charge old fork controls", RULES, "delta.filter(|i| self.h.op(i).is_control())",
     "incoming.filter(|i| self.h.op(i).is_control())"),
    ("only new MAIN crossings", RULES, "incoming.filter(|i| self.h.op(i).branch != MAIN", "delta.filter(|i| self.h.op(i).branch != MAIN"),
    ("anchor accepts chains", RULES, ".any(|i| self.events[&i].past.meets(frontier))", ".any(|_| false)"),
    ("retry at new tip", RULES, "let generators = v.filter", "let generators = self.all().filter"),
    ("unstable explicit cut", RULES, "s - self.events[&i].past", "s"),
    ("no approval for MAIN", RULES, "if !grant.covers(Caps::ADOPT)", "if false"),
    ("forget earlier undo level", "rights.rs", "h.level(t)", "Caps::UNDO_OWN"),
]


def run(root, executable):
    subprocess.run(["rustc", "--test", "--edition=2024", "lib.rs", "-o", executable],
                   cwd=root, check=True, timeout=60, capture_output=True)
    return subprocess.run([executable, "rules2::", "--test-threads=1"], timeout=30,
                          cwd=root, capture_output=True, text=True)


def main():
    output = ROOT / "target"
    output.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as temp:
        src = Path(temp) / "src"
        shutil.copytree(ROOT / "src", src)
        binary = Path(temp) / "model"
        control = run(src, binary)
        assert control.returncode == 0 and " ... ok" in control.stdout, control.stdout
        for name, path, old, new in CASES:
            original = (ROOT / "src" / path).read_text()
            assert original.count(old) == 1, (name, old)
            (src / path).write_text(original.replace(old, new))
            trial = run(src, binary)
            (src / path).write_text(original)
            failures = [s for s in trial.stdout.splitlines() if s.endswith(" ... FAILED")]
            assert trial.returncode == 101 and failures, (name, trial.stdout, trial.stderr)
            print(name, failures[0])
    print(f"{len(CASES)} changes detected")


if __name__ == "__main__":
    main()
