"""Offline controls for container-common.sh and run-p5-container.sh.

Only the fake docker in the temporary PATH can run. Signal controls target
the test's own runner shell. No image, host probes or traces are needed.
"""
import errno
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

BENCH = Path(__file__).resolve().parents[1]
BASH = os.environ.get("TEST_BASH", "/bin/bash")
MEMORY = "768000000"
COMMIT = "a" * 40
FRAMES = "c" * 64
DUMP = """== memory.max
768000000
== memory.swap.max
0
== memory.events
oom 0
oom_kill 0
== memory.stat
anon 17
== cpuset.cpus.effective
0-1
"""
# Model each phase with a different full ID. The only signals go to the
# verified parent of this fixture, while the script owns that process.
DOCKER = r'''#!/bin/bash
set -eu
[[ $1 != --context ]] || shift 2
cmd=$1; shift
echo "$cmd $*" >> calls
interrupt() {
    [[ $fault = "$1" ]] || return 0
    [[ $PPID = "$test_pid" ]] || exit 45
    kill -s "$2" "$test_pid"
}
case $cmd in
    context|info|version|run|volume|image) echo '{}' ;;
    ps) [[ $1 != -aq ]] || cat left ;;
    create)
        for arg; do
            case $arg in
                --memory=*) [[ $arg = "--memory=$P5_MEMORY" ]] ;;
                --memory-swap=*) [[ $arg = "--memory-swap=$P5_MEMORY" ]] ;;
            esac
        done
        while [[ $1 != --cidfile ]]; do shift; done
        file=$2
        label=${4#deve.p5=}
        phase=${label##*-}
        case $phase in
            saturation) id=$writer ;;
            load) id=$load ;;
            *) exit 39 ;;
        esac
        [[ $fault != conflict ]] || exit 38
        printf %s "$id" > "$file"
        [[ $fault != foreign ]] || label=unrelated
        echo "$label" > "$id.label"
        interrupt "$phase-create" TERM
        echo "$id"
        [[ $fault != lost-reply ]] || exit 37
        ;;
    inspect)
        if [[ $1 = --format ]]; then
            echo "$3 $(cat "$3.label")"
        else
            [[ $fault != wrong-container ]] || set -- "$writer"
            printf '[{"Id":"%s"}]\n' "$1"
        fi ;;
    start) ;;
    wait)
        if [[ $1 = "$writer" ]]; then interrupt saturation-wait INT
        else interrupt load-wait TERM; fi
        if [[ $1 = "$load" && $fault = scenario ]]; then echo 9
        elif [[ $1 = "$writer" && $fault = saturation ]]; then echo 7
        else echo 0; fi ;;
    stop) [[ $fault != stop ]] ;;
    logs)
        if [[ $1 = "$writer" && $fault != empty ]]; then cat saturation; fi
        [[ $fault != logs ]] ;;
    cp)
        [[ $1 = "$load:/data/results/"* ]]
        path=${1#*:}
        file=${path%/.}/$scenario.json
        [[ $fault != stale ]] || file=/data/results/earlier/$scenario.json
        jq --arg path "$file" '.command[-1] = $path' result > actual
        [[ $fault != no-dump ]] && cp dump "$2/cgroup.txt"
        if [[ $fault = no-result ]]; then
            # Only the older local copy exists. The CLI itself returned 0.
            cp actual "$2/../../$scenario.json"
        else
            cp actual "$2/$scenario.json"
        fi
        if [[ $fault = scenario || $fault = unfinished ]]; then
            echo failed > "$2/$scenario.json.cases.jsonl"
        fi
        [[ $fault != multiple ]] || cat result >> "$2/$scenario.json"
        interrupt export TERM
        [[ $fault != copy ]] ;;
    rm) [[ $fault != remove ]] ;;
    *) exit 40 ;;
esac
'''


class Container(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name).resolve()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for tool in ["awk", "cat", "cp", "date", "dirname", "git", "grep", "jq", "mkdir", "mktemp", "mv", "sed"]:
            (self.bin / tool).symlink_to(shutil.which(tool))
        self.exe("docker", DOCKER)
        self.exe("sleep", "#!/bin/sh\nexec /bin/sleep 0.05\n")
        for tool in ["pmset", "sysctl", "uname", "uptime"]:
            self.exe(tool, "#!/bin/sh\necho 'lowpowermode 0'\n")
        (self.bin / "python3").symlink_to(sys.executable)
        self.dir = self.root / "run dir"
        self.dir.mkdir()
        (self.dir / "ready").touch()
        self.repo = self.root / "linked checkout"
        subprocess.run(["git", "init", "-q", "--template=", self.root], check=True, timeout=15)
        subprocess.run(["git", "-C", self.root, "worktree", "add", "-q", "--orphan",
                        "-b", "test", self.repo], check=True, timeout=15)
        data = dict(repo=str(self.repo), commit=COMMIT, name="p5-1-2")
        (self.dir / "run.json").write_text(json.dumps(data))
        (self.dir / "setup.json").write_text(json.dumps(dict(content_digest=FRAMES)))
        self.evidence = self.root / ".git/deve/evidence" / COMMIT / "p5"
        self.result = self.evidence / "nv1.json"
        self.writer, self.load = "a" * 64, "b" * 64
        self.env = dict(PATH=str(self.bin), P2D_AC_POWER="yes", P2D_NO_POWER_AUTOMATION="yes",
                        writer=self.writer, load=self.load, P5_MEMORY=MEMORY, PYTHONDONTWRITEBYTECODE="1")
        (self.root / "dump").write_text(DUMP)
        (self.root / "left").touch()
        (self.root / "calls").touch()

    def exe(self, tool, source):
        path = self.bin / tool
        path.write_text(source)
        path.chmod(0o700)

    def shell(self, script, **values):
        return subprocess.run([BASH, "-ec", script], cwd=self.root, capture_output=True,
                              text=True, env={**self.env, **values}, timeout=15)

    def runner(self, fault="", mode="full", scenario="nv1", remove=False):
        source = dict(commit=COMMIT, working_tree_diff_sha256=None)
        rates = dict(count=20, p50=0, p95=0, p99=1, max=1, sum=1)
        saturation = dict(schema="deve-proto-bench/spike2-saturation/v1",
                          platform=["linux", "aarch64"], profile="release", source=source.copy(),
                          setup_frames_sha256=FRAMES, prepared_request_ids_and_digests_sha256="f" * 64,
                          seconds=20, transactions=2, prepared=25000, backend_data_sync_calls=2,
                          elapsed_ns_including_final_transaction=20000000001,
                          transaction_latency=dict(count=2, p50_ns=1, p95_ns=2, p99_ns=2, max_ns=2, sum_ns=3),
                          transactions_per_second=rates, fsyncs_per_second=rates)
        if fault == "object":
            saturation = {}
        elif fault == "diagnostic":
            saturation["source"]["working_tree_diff_sha256"] = "b" * 64
        elif fault == "other-setup":
            saturation["setup_frames_sha256"] = "d" * 64
        elif fault == "bad-count":
            saturation["transactions"] = "2"
        (self.root / "saturation").write_text(json.dumps(saturation))
        corpus = {key: FRAMES for key in ["ledger-setup.frames", "imports.frames",
                                         "ledger-setup.json", "ledger.redb"]}
        command = ["p5", scenario, "--seed", "182"]
        if mode == "smoke":
            corpus["ledger-setup.frames"] = "e" * 64
            command += ["--smoke"]
        else:
            command += ["--corpus", "/data/corpus"]
            if mode == "rehearsal":
                command += ["--rehearse"]
        peak = "1" if fault == "string" else 1
        latency = dict(undo=dict(count=1))
        case = dict(case="spike2", findings=[], VmHWM=peak, inputs_sha256=corpus, latency=latency)
        inputs = {**corpus, "docs/research/2026-12-14-p2d-spike2.json": "d" * 64}
        data = dict(source_sha=COMMIT, scale=mode, scenario=scenario, exit_code=0, seed=182,
                    vmhwm=dict(source="VmHWM", bytes=peak), source=source, profile="release",
                    command=command + ["--out", "pending"], machine=dict(source=source),
                    inputs_sha256=inputs, binary_identity="b" * 64, cases=[case], latency=latency,
                    child_exit_codes=dict(spike2=0))
        if fault == "no-source":
            del data["source"]
        elif fault == "no-diff":
            del source["working_tree_diff_sha256"]
        elif fault == "wrong-commit":
            source["commit"] = "b" * 40
        elif fault == "wrong-frames":
            inputs["ledger-setup.frames"] = corpus["ledger-setup.frames"] = "e" * 64
        (self.root / "result").write_text(json.dumps(data))
        args = 'remove "$dir"' if remove else 'run "$dir" "$scenario" "$mode"'
        script = 'export test_pid=$$; exec "$bash" "$runner" ' + args
        run = self.shell(script, bash=BASH, runner=str(BENCH / "run-p5-container.sh"),
                         dir=str(self.dir), scenario=scenario, mode=mode, fault=fault)
        self.calls = (self.root / "calls").read_text()
        return run

    def common(self, action):
        return self.shell('source "$lib"; fail() { exit 7; }; ' + action,
                          lib=str(BENCH / "container-common.sh"))

    def test_cgroup(self):
        for before, after in [("0-1", "2-3"), ("0-1", ""), (MEMORY, "512000000"),
                              ("max\n0", "max\nmax"), ("max\n0", "max\n1"),
                              ("oom_kill 0", "oom_kill 1\noom_kill 0"),
                              ("oom_kill 0", ""), ("memory.events", "other")]:
            (self.root / "dump").write_text(DUMP.replace(before, after))
            self.assertNotEqual(self.common("check_cgroup dump 768000000 p5 0-1").returncode, 0, after)
        # Wire A and P5 bind the whole container. B-D place processes inside it.
        wire = DUMP.replace(MEMORY, "512000000")
        (self.root / "dump").write_text(wire)
        self.assertEqual(self.common("check_cgroup dump 512000000 wire").returncode, 0)
        (self.root / "dump").write_text(wire.replace("0-1", "0-7"))
        self.assertEqual(self.common("check_cgroup dump 512000000 rows").returncode, 0)
        (self.root / "dump").write_text(wire.replace("max\n0", "max\n1"))
        self.assertNotEqual(self.common("check_cgroup dump 512000000 rows").returncode, 0)

    def test_existing_evidence(self):
        self.evidence.mkdir(parents=True)
        for name in ["nv1.json", "nv1.json.part", "nv1.json.cases.jsonl", "nv1-container"]:
            path = self.evidence / name
            path.write_text("older")
            self.assertNotEqual(self.runner().returncode, 0)
            self.assertEqual(path.read_text(), "older")
            path.unlink()
            path.symlink_to("absent")
            self.assertNotEqual(self.runner().returncode, 0)
            self.assertTrue(path.is_symlink())
            path.unlink()
        self.assertNotIn("create ", self.calls)

    def test_redirected_publication(self):
        (self.root / "dir").mkdir()
        (self.root / "alias").symlink_to("dir", target_is_directory=True)
        self.assertNotEqual(self.common("refuse_published alias nv1").returncode, 0)
        self.assertNotEqual(self.common("publish alias/nested nv1 dump").returncode, 0)
        self.assertFalse(list((self.root / "dir").iterdir()))

    def test_no_fallback_or_redirect(self):
        old = self.repo / "target/acceptance" / COMMIT / "p5"
        old.mkdir(parents=True)
        self.evidence.parent.mkdir(parents=True)
        self.evidence.symlink_to(old, target_is_directory=True)
        self.assertNotEqual(self.runner().returncode, 0)
        self.assertNotIn("create ", self.calls)
        self.assertFalse(list(old.iterdir()))
        self.evidence.unlink()
        self.evidence.parent.rename(self.root / "saved")
        self.evidence.parent.symlink_to(self.root / "saved", target_is_directory=True)
        self.assertNotEqual(self.common(f"evidence_dir . {COMMIT} p5").returncode, 0)
        self.evidence.parent.unlink()
        (self.bin / "git").unlink()
        self.assertNotEqual(self.runner().returncode, 0)
        self.assertNotIn("create ", self.calls)
        self.assertFalse(list(old.iterdir()))
        self.assertFalse(self.evidence.exists())
        self.exe("git", "#!/bin/sh\nprintf 'relative\\n'\n")
        self.assertNotEqual(self.common("evidence_dir . c1 p6").returncode, 0)

    def test_full(self):
        old = self.repo / "target/acceptance" / COMMIT / "p5/nv1.json"
        old.parent.mkdir(parents=True)
        old.write_bytes(b"legacy")
        run = self.runner()
        self.assertEqual(old.read_bytes(), b"legacy")
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(self.result.read_bytes(), (self.root / "actual").read_bytes())
        self.assertFalse(self.result.with_suffix(".json.part").exists())
        beside = self.evidence / "nv1-container"
        self.assertEqual((beside / "cgroup.txt").read_text(), DUMP)
        self.assertTrue((beside / "saturation.json").is_file())
        for flag in ["--cpuset-cpus=0,1", "--memory=" + MEMORY, "--memory-swap=" + MEMORY]:
            self.assertEqual(self.calls.count(flag), 2)
        self.assertIn("rm " + self.writer, self.calls)
        self.assertIn("rm " + self.load, self.calls)

    def test_no_python(self):
        (self.bin / "python3").unlink()
        self.assertNotEqual(self.runner().returncode, 0)
        self.assertNotIn("create ", self.calls)
        self.env["P5_MEMORY"] = "512000000"
        (self.root / "dump").write_text(DUMP.replace(MEMORY, "512000000"))
        for mode in ("smoke", "rehearsal"):
            run = self.runner(mode=mode, scenario="keystroke")
            self.assertEqual(run.returncode, 0, run.stderr)
        self.assertFalse(self.evidence.exists())

    def test_copy_failure(self):
        self.assertNotEqual(self.runner("copy").returncode, 0)
        self.assertNotIn("rm " + self.load, self.calls)
        self.assertFalse(self.result.exists())
        (self.root / "left").write_text(self.load)
        self.assertNotEqual(self.runner(remove=True).returncode, 0)
        self.assertNotIn("rm " + self.load, self.calls)
        self.assertNotIn("volume rm", self.calls)

    def test_remove_only_after_export(self):
        self.assertNotEqual(self.runner("remove").returncode, 0)
        (self.root / "left").write_text(self.writer)
        self.assertEqual(self.runner(remove=True).returncode, 0)
        self.assertIn("volume rm p5-1-2-data", self.calls)
        self.assertNotIn("rm -f", self.calls)

    def test_failed_scenario(self):
        self.assertNotEqual(self.runner("scenario").returncode, 0)
        journal, = self.dir.glob("*/nv1.json.cases.jsonl")
        self.assertEqual(journal.read_text(), "failed\n")
        self.assertFalse(self.result.exists())
        self.assertIn("rm " + self.load, self.calls)

    def retained(self, fault, phase="load"):
        cid = self.writer if phase == "saturation" else self.load
        run = self.runner(fault)
        self.assertNotEqual(run.returncode, 0, run.stderr)
        self.assertIn(f"Recover {phase} from {cid}", run.stderr)
        self.assertNotIn("rm " + cid, self.calls)
        self.assertFalse(list(self.dir.glob(f"*/containers.*/{phase}.copied")))
        self.assertFalse(self.result.exists())
        if phase == "saturation":
            self.assertNotIn("start " + self.load, self.calls)

    def test_empty_saturation_log(self):
        self.retained("empty", "saturation")

    def test_placeholder_saturation(self):
        self.retained("object", "saturation")

    def test_diagnostic_saturation(self):
        self.retained("diagnostic", "saturation")

    def test_wrong_saturation_corpus(self):
        self.retained("other-setup", "saturation")

    def test_malformed_saturation_count(self):
        self.retained("bad-count", "saturation")

    def test_load_wrong_output_path(self):
        self.retained("stale")

    def test_load_ignores_file_outside_fresh_copy(self):
        self.retained("no-result")
        older, = self.dir.glob("*/nv1.json")
        self.assertEqual(older.read_bytes(), (self.root / "actual").read_bytes())

    def test_load_no_source(self):
        self.retained("no-source")

    def test_load_absent_diff_is_not_null(self):
        self.retained("no-diff")

    def test_load_wrong_source_commit(self):
        self.retained("wrong-commit")

    def test_load_wrong_setup(self):
        self.retained("wrong-frames")

    def test_load_string_peak(self):
        self.retained("string")

    def test_load_other_container(self):
        self.retained("wrong-container")

    def test_load_missing_dump(self):
        self.retained("no-dump")

    def test_complete_dump_with_wrong_limits(self):
        (self.root / "dump").write_text(DUMP.replace("0-1", "2-3"))
        run = self.runner()
        self.assertNotEqual(run.returncode, 0)
        self.assertIn("rm " + self.load, self.calls)
        self.assertTrue(list(self.dir.glob("*/containers.*/load.copied")))
        self.assertFalse(self.result.exists())

    def test_native_claim_after_shell_preflight(self):
        # Insert a native journal after the shell guard but before open("xb").
        (self.bin / "python3").rename(self.bin / "real-python")
        self.exe("python3", """#!/bin/sh
if [ "$2" = - ]; then printf native > row.json.cases.jsonl; fi
exec real-python "$@"
""")
        (self.root / "artifact").write_text("{}")
        run = self.common("publish . row artifact dump")
        self.assertNotEqual(run.returncode, 0)
        self.assertEqual((self.root / "row.json.cases.jsonl").read_text(), "native")
        for name in ["row.json", "row.json.part", "row-container"]:
            self.assertFalse((self.root / name).exists())

    def test_interleaved_writers(self):
        # A pipe holds publication while records are being copied, after the
        # .part claim. No polling race with a fast copy of an ordinary file.
        (self.root / "artifact").write_text('{"complete":true}')
        os.mkfifo(self.root / "gate")
        for late in ["file", "directory", "cases", "native", "part"]:
            folder = self.root / late
            command = 'source "$lib"; publish "$folder" row artifact gate'
            env = dict(self.env, lib=str(BENCH / "container-common.sh"), folder=str(folder))
            with subprocess.Popen([BASH, "-ec", command], cwd=self.root, env=env,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                try:
                    until = time.monotonic() + 10
                    while True:
                        try:
                            fd = os.open(self.root / "gate", os.O_WRONLY | os.O_NONBLOCK)
                            break
                        except OSError as e:
                            if e.errno != errno.ENXIO or proc.poll() is not None or time.monotonic() > until:
                                raise
                            time.sleep(.01)
                    with os.fdopen(fd, "wb") as gate:
                        final = folder / "row.json"
                        part = folder / "row.json.part"
                        cases = folder / "row.json.cases.jsonl"
                        self.assertFalse(final.exists())
                        self.assertEqual(part.read_bytes(), (self.root / "artifact").read_bytes())
                        if late == "file":
                            final.write_text("older")
                        elif late == "directory":
                            final.mkdir()
                        elif late == "part":
                            part.rename(folder / "original")
                            part.write_text("foreign")
                        else:
                            cases.touch(exist_ok=False)
                            if late == "native":
                                # A cooperating native writer checks .part, then
                                # the final name, and releases its empty claim.
                                self.assertTrue(part.exists())
                                cases.unlink()
                            else:
                                cases.write_text("unfinished")
                        gate.write(b"record")
                    _, errors = proc.communicate(timeout=10)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                self.assertEqual(proc.returncode == 0, late == "native", (late, errors))
                if late == "file":
                    self.assertEqual(final.read_text(), "older")
                elif late == "directory":
                    self.assertEqual(list(final.iterdir()), [])
                elif late == "native":
                    self.assertEqual(final.read_bytes(), (self.root / "artifact").read_bytes())
                    self.assertFalse(part.exists())
                else:
                    self.assertFalse(final.exists())
                    if late == "part":
                        self.assertEqual(part.read_text(), "foreign")
                    else:
                        self.assertEqual(cases.read_text(), "unfinished")

    def test_unfinished_journal_blocks_success(self):
        self.retained("unfinished")

    def test_multiple_documents(self):
        self.retained("multiple")

    def test_failed_logs(self):
        self.assertNotEqual(self.runner("logs").returncode, 0)
        self.assertNotIn("rm " + self.writer, self.calls)
        self.assertNotIn("start " + self.load, self.calls)

    def test_saturation_failure(self):
        self.assertNotEqual(self.runner("saturation").returncode, 0)
        self.assertNotIn("start " + self.load, self.calls)
        self.assertTrue(list(self.dir.glob("*/saturation.json")))

    def test_conflict(self):
        self.assertNotEqual(self.runner("conflict").returncode, 0)
        self.assertNotIn("stop ", self.calls)
        self.assertNotRegex(self.calls, r"(?m)^rm ")

    def test_foreign_receipt(self):
        self.assertNotEqual(self.runner("foreign").returncode, 0)
        self.assertNotIn("start ", self.calls)
        self.assertNotIn("stop ", self.calls)
        self.assertNotRegex(self.calls, r"(?m)^rm ")

    def test_lost_reply(self):
        self.assertNotEqual(self.runner("lost-reply").returncode, 0)
        self.assertNotIn("start " + self.writer, self.calls)
        self.assertIn("rm " + self.writer, self.calls)

    def interrupted(self, fault, code, cid):
        run = self.runner(fault)
        self.assertEqual(run.returncode, code, run.stderr)
        self.assertEqual(self.calls.count("stop -t 5 " + cid), 1)
        self.assertEqual(self.calls.count("rm " + cid), 1)
        self.assertFalse(self.result.exists())
        if cid == self.writer:
            self.assertNotIn("start " + self.load, self.calls)
        else:
            self.assertEqual(self.calls.count("cp " + cid), 1)

    def test_saturation_signal(self):
        self.interrupted("saturation-wait", 130, self.writer)

    def test_cid_signal(self):
        self.assertEqual(self.runner("load-create").returncode, 143)
        self.assertNotIn("start " + self.load, self.calls)
        self.assertIn("rm " + self.load, self.calls)
        self.assertNotIn("cp " + self.load, self.calls)
        self.assertFalse(self.result.exists())

    def test_wait_signal(self):
        self.interrupted("load-wait", 143, self.load)

    def test_export_signal(self):
        self.interrupted("export", 143, self.load)


if __name__ == "__main__":
    unittest.main()
