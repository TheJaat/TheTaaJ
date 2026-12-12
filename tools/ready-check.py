#!/usr/bin/env python3
"""tools/ready-check.py [--full] - is this branch ready for its night test?

The checks that merge-item.py, or the full make test64, would otherwise
make only at the end: on 2026-12-01 four full runs (about 95 minutes)
were lost to them, each found after its 25-minute test (entry 283):
  - the journal entry: docs/journal/NNN-*.md, with its "## Bugs" and
    "## Testing note" (tools/testing-notes.py stops on an entry without
    the note, and merge-item.py with it - desktop-rest); one for an item,
    several for a night batch (merge-item.py --batch), each checked, and
    tools/journal-check.py: no two entries of one name, none holding two;
  - tools/lanes-check.py, which merge-item.py runs before merging;
  - no conflict marker line left in any tracked file
    (tools/marker-check.py; boot-arch-join's stray rows markers);
  - every Cargo.lock in step with its Cargo.toml: a build that has to
    write one leaves the tree changed, and merge-item.py merges nothing
    (devices-audio: a new dependency of `devices`, libc/Cargo.lock);
  - the tools' own host tests (`--self-test`): boot-timeline.py;
  - with --full, make unsafe-check: an `unsafe` block without its
    `// SAFETY:` comment (devices-audio's driver). It builds with
    clippy - minutes, not seconds - so run it under the test64 lock:
        flock /tmp/taaj-test64.lock python3 tools/ready-check.py --full

The rest take about a second. Run it before pushing a branch for its
night test; the night runner runs it too, before make test64, and a
branch that is not ready waits for its fix without the 25 minutes.
Prints each problem; exit status 1 if there is any.
"""
import glob
import os
import subprocess
import sys

ROOT = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True,
                      check=True).stdout.strip()
FULL = "--full" in sys.argv[1:]
MARK = "NN" + "N"  # written so, or the numbering at merge would rename this word too
problems = []


def entry():
    entries = sorted(glob.glob(os.path.join(ROOT, "docs/journal", MARK + "-*.md")))
    if not entries:
        problems.append(f"journal: want a docs/journal/{MARK}-*.md, found none")
        return
    if len(entries) > 1:
        # A night batch: merge-item.py --batch numbers them all.
        print(f"ready-check: a batch of {len(entries)} entries: "
              + ", ".join(os.path.basename(e)[len(MARK) + 1:-3] for e in entries) + " (merge-item.py --batch)")
    for path in entries:
        text = open(path).read()
        name = os.path.relpath(path, ROOT)
        # What testing-notes.py takes: the text after this exact line.
        if "\n## Testing note\n" not in text:
            problems.append(f"journal: {name} has no '## Testing note' section (testing-notes.py and merge-item.py need it)")
        if "\n## Bugs" not in text:
            problems.append(f"journal: {name} has no '## Bugs' section (every bug found, with evidence, cause, fix and proof)")
    done = subprocess.run(["python3", "tools/journal-check.py"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        problems.extend(l for l in done.stdout.splitlines() if l.strip())


def makefile_order():
    """A Makefile `ifeq`/`ifneq` on a HAVE_ variable above the line that
    defines it reads it empty: the part says its tools are missing and
    passes, untested (aarch64-stall-test, the night of 2026-12-04, and
    the AArch64 parts of arch-3 the night before)."""
    lines = open(os.path.join(ROOT, "Makefile")).read().split("\n")
    defined = {}
    for n, line in enumerate(lines):
        name = line.split(" ", 1)[0].split("\t", 1)[0]
        if name.startswith("HAVE_") and ("=" in line.split("#", 1)[0]) and name not in defined:
            defined[name] = n
    for n, line in enumerate(lines):
        stripped = line.strip()
        if not (stripped.startswith("ifeq") or stripped.startswith("ifneq")):
            continue
        for name, at in defined.items():
            if f"$({name})" in stripped and n < at:
                problems.append(f"Makefile:{n + 1}: {name} is tested before it is defined (line {at + 1}): the part would be skipped")


def lanes():
    done = subprocess.run(["python3", "tools/lanes-check.py"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        said = (done.stdout + done.stderr).strip().splitlines()
        problems.append("lanes-check: " + " / ".join(said[-3:]))


def locks():
    files = subprocess.run(["git", "ls-files", "--recurse-submodules", "*Cargo.lock"], cwd=ROOT,
                           capture_output=True, text=True, check=True).stdout.split()
    for lock in files:
        crate = os.path.join(ROOT, os.path.dirname(lock))
        if not os.path.exists(os.path.join(crate, "Cargo.toml")):
            continue
        # --locked: an error instead of writing the file; --offline: every
        # dependency is a path in the tree, nothing is fetched.
        done = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--offline"],
                              cwd=crate, capture_output=True, text=True)
        if done.returncode != 0:
            said = [l for l in done.stderr.splitlines() if l.startswith("error")][:1]
            problems.append(f"Cargo.lock: {lock} is not in step with its Cargo.toml - run "
                            f"`cargo metadata --offline >/dev/null` in {os.path.dirname(lock)} and commit it"
                            + (f" ({said[0][:120]})" if said else ""))


def markers():
    """A marker line a hand merge left behind (tools/marker-check.py):
    in a table or a document nothing else would notice it."""
    done = subprocess.run(["python3", "tools/marker-check.py"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        said = [l for l in (done.stdout + done.stderr).splitlines() if l.strip()]
        problems.append(" / ".join(said[-4:]))  # each line says marker-check: already


# The tools whose host part checks itself (`--self-test`), in a moment:
# boot-timeline.py reads init's start times (K259) - a change to that
# line in init, or to the tool, is caught here, not by a night's chart.
SELF_TESTED = ["tools/boot-timeline.py"]


def self_tests():
    for tool in SELF_TESTED:
        done = subprocess.run(["python3", "-I", tool, "--self-test"], cwd=ROOT, capture_output=True, text=True)
        if done.returncode != 0:
            said = (done.stdout + done.stderr).strip().splitlines()
            problems.append(f"{tool} --self-test: " + " / ".join(said[-3:]))


def unsafe():
    done = subprocess.run(["make", "--no-print-directory", "unsafe-check"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        said = [l for l in (done.stdout + done.stderr).splitlines() if l.strip()]
        # The lines naming an error first, then the end: night-b2's third
        # try (2026-12-12) kept only the last six, "1 error generated" and
        # a build script's panic - the compiler's own message was lost.
        errors = [l.strip() for l in said if "error:" in l or "error[" in l][:4]
        problems.append("unsafe-check: " + " / ".join(errors + said[-6:]))


entry()
lanes()
markers()
makefile_order()
locks()
self_tests()
if FULL:
    unsafe()
for problem in problems:
    print(f"ready-check: {problem}")
if problems:
    sys.exit(1)
print(f"ready-check: ready{' (with unsafe-check)' if FULL else ' (without unsafe-check: --full)'}")
