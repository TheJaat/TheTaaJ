#!/usr/bin/env python3
"""repeat.py - test parts run many times over, to find the flaky ones
before a night does (J95). Run by `make repeat PARTS="..." TIMES=N`,
which gives MAKE, TEST_JOBS and TEST64_SHARED.

    make repeat PARTS="crash64-test aarch64-thread-test" TIMES=20

1. the shared builds once (test64-shared);
2. the parts, all of them at once (TEST_JOBS at a time, as make test64
   runs them - the load is part of what makes a part flaky), TIMES rounds,
   each round under the machine's test64 lock: a night test waiting for
   it gets its turn between two rounds;
3. a part that failed in a round: its FAIL lines kept, and that round's
   logs of it, in build/repeat/ROUND/ (the next round writes over
   build/);
4. build/repeat/report.md: each part's runs, failures and rate, and the
   failures' first lines - what to look at first.

Exit status 0 if no part failed in any round. A night's flaky parts (the
runner's "passed on a retry ... (failed once: flaky?)") are the ones to
give it; every part of test64 at once (PARTS=all) is an hour a round.
"""
import fcntl
import os
import re
import shutil
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "build/repeat")
LOCK = "/tmp/taaj-test64.lock"
# A part's own logs up to this size are kept; disk images never.
KEPT_MAX = 16 << 20
NOT_LOGS = (".disk", ".img", ".iso", ".ppm", ".qcow2", ".elf", ".bin")


def failed_parts(output, parts, level):
    """The parts make says failed (make -k, at the parts' own level), as
    tools/test64.sh reads them."""
    failed = set()
    # A make started at level 0 says "make:", deeper ones "make[N]:".
    who = r"^make\[" + str(level) + r"\]" if level else r"^make"
    error = re.compile(who + r": \*\*\* \[[^]]*: ([^]]*)\] Error")
    stopped = re.compile(who + r": Target '([^']*)' not remade because of errors")
    for line in output.splitlines():
        found = error.match(line) or stopped.match(line)
        if found and found.group(1) in parts:
            failed.add(found.group(1))
    return failed


def why(output, part):
    """The FAIL lines of `part`'s block: with --output-sync each part's
    output comes whole, and its error line after it."""
    lines = output.splitlines()
    end = next((n for n in range(len(lines) - 1, -1, -1) if f": {part}] Error" in lines[n]), None)
    if end is None:
        return []
    found = []
    for n in range(end - 1, max(-1, end - 400), -1):
        if re.search(r"\] Error \d|passed$", lines[n]):
            break
        if "FAIL" in lines[n]:
            found.append(lines[n].strip()[:200])
    return list(reversed(found))[:3]


def keep_logs(since, where):
    build = os.path.join(ROOT, "build")
    kept = 0
    for root, _, names in os.walk(build):
        if root.startswith(OUT):
            continue
        for name in names:
            path = os.path.join(root, name)
            if ".log" not in name or any(part in name for part in NOT_LOGS):
                continue
            try:
                info = os.stat(path)
            except OSError:
                continue
            if info.st_mtime < since or info.st_size > KEPT_MAX:
                continue
            target = os.path.join(where, os.path.relpath(path, build))
            os.makedirs(os.path.dirname(target), exist_ok=True)
            shutil.copy2(path, target)
            kept += 1
    return kept


def report(parts, runs, failures, reasons, seconds):
    lines = ["# Parts run again and again (J95)", "",
             f"{runs} rounds of {len(parts)} parts, {int(seconds) // 60} min in all; {os.environ.get('TEST_JOBS', '?')} at a time.", "",
             "| Part | Runs | Failed | Rate | First failure |", "|---|---|---|---|---|"]
    for part in sorted(parts, key=lambda p: (-failures.get(p, 0), p)):
        failed = failures.get(part, 0)
        first = reasons.get(part, [("", [])])[0]
        said = f"round {first[0]}: {'; '.join(first[1]) or 'no FAIL line (see its logs)'}" if failed else ""
        lines.append(f"| `{part}` | {runs} | {failed} | {100 * failed / max(runs, 1):.0f}% | {said} |")
    lines += ["", "A failed round's logs: build/repeat/ROUND/."]
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, "report.md"), "w") as out:
        out.write("\n".join(lines) + "\n")
    return lines


def main():
    make = os.environ.get("MAKE", "make")
    parts = os.environ.get("PARTS", "").split()
    if parts == ["all"]:
        parts = os.environ.get("TEST64_PARTS", "").split()
    try:
        times = int(os.environ.get("TIMES", "10"))
    except ValueError:
        times = 0
    if not parts or not 1 <= times <= 1000:
        print('usage: make repeat PARTS="PART ..." TIMES=N (1 to 1000); PARTS=all for every part of test64')
        return 2
    shared = os.environ.get("TEST64_SHARED", "").split()
    jobs = os.environ.get("TEST_JOBS", "12")
    # The level the parts' make says it is at: MAKELEVEL as this script
    # was given it (make has counted itself in already), as test64.sh
    # reads it. One more, as before, never matched: a failed round
    # stopped everything with "no part is named".
    level = int(os.environ.get("MAKELEVEL", "0"))
    shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT)
    if subprocess.run([make, "--no-print-directory", "test64-shared"], cwd=ROOT).returncode != 0:
        print("repeat: the shared builds failed - nothing was run")
        return 1
    skip = [flag for target in shared for flag in ("-o", target)]
    failures, reasons = {}, {}
    start = time.time()
    for round_ in range(1, times + 1):
        since = time.time()
        command = [make, "--no-print-directory", "-k", f"-j{jobs}", "--output-sync=target"] + skip + parts
        with open(LOCK, "w") as lock:

            fcntl.flock(lock, fcntl.LOCK_EX)
            done = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
        failed = failed_parts(done.stdout, parts, level)
        if done.returncode != 0 and not failed:
            # Not a part's failure make could name: a build, or make itself.
            print(f"repeat: round {round_}: make failed, and no part is named - stopping (its output: build/repeat/{round_}/make.log)")
            os.makedirs(os.path.join(OUT, str(round_)), exist_ok=True)
            with open(os.path.join(OUT, str(round_), "make.log"), "w") as out:
                out.write(done.stdout)
            print(done.stdout[-2000:])
            return 1
        for part in sorted(failed):
            failures[part] = failures.get(part, 0) + 1
            reasons.setdefault(part, []).append((round_, why(done.stdout, part)))
        if failed:
            # What make said of the round: each failure's FAIL line. The report
            # comes only after the last round, and the logs alone do not say
            # which check it was.
            os.makedirs(os.path.join(OUT, str(round_)), exist_ok=True)
            with open(os.path.join(OUT, str(round_), "make.log"), "w") as out:
                out.write(done.stdout)
            kept = keep_logs(since, os.path.join(OUT, str(round_)))
            print(f"repeat: round {round_}/{times}: failed: {' '.join(sorted(failed))} ({kept} logs kept in build/repeat/{round_})", flush=True)
        else:
            print(f"repeat: round {round_}/{times}: all {len(parts)} passed ({int(time.time() - since)} s)", flush=True)
    for line in report(parts, times, failures, reasons, time.time() - start)[2:]:
        print(line)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
