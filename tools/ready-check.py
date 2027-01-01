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
  - every test64 part named in tools/test-map.txt, the map a branch's
    quick test reads (tools/quick-test.py --check-map, quick-tests-1);
  - every Cargo.lock in step with its Cargo.toml: a build that has to
    write one leaves the tree changed, and merge-item.py merges nothing
    (devices-audio: a new dependency of `devices`, libc/Cargo.lock);
  - the tools' own host tests (`--self-test`): boot-timeline.py;
  - one Rust for the tree (toolchain-check-1): every rust-toolchain.toml
    but fuzz/'s - the top's, user/'s, libc/'s, the kernel's - names the
    same `channel`. They say "raised only on purpose, in all at once",
    and a file left behind builds that part with another compiler
    without a word (toolchain-pin-1). fuzz/ keeps its own: cargo-fuzz
    wants a nightly of its own choosing;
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
import tomllib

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
        # The testing note: tools/journal-check.py's, below (merge-stop-1:
        # merge-item.py runs that one before anything changes).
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


# Its own: cargo-fuzz needs a nightly, so fuzz/ may name another Rust.
TOOLCHAIN_APART = {"fuzz/rust-toolchain.toml"}


def channels(files, read):
    """The problems in `files` (paths from the root), each read by
    `read(path) -> text`: one without a channel, one that is not TOML,
    or more than one channel among them - each named with its files."""
    found, said = {}, []
    for path in sorted(set(files) - TOOLCHAIN_APART):
        try:
            channel = tomllib.loads(read(path)).get("toolchain", {}).get("channel")
        except (OSError, tomllib.TOMLDecodeError) as error:
            said.append(f"rust-toolchain: {path} could not be read ({error})")
            continue
        if not isinstance(channel, str) or not channel:
            said.append(f"rust-toolchain: {path} names no [toolchain] channel")
            continue
        found.setdefault(channel, []).append(path)
    if len(found) > 1:
        each = "; ".join(f"{channel} in {', '.join(paths)}" for channel, paths in sorted(found.items()))
        said.append(f"rust-toolchain: not one Rust for the tree - {each} (raise them all at once; fuzz/ is apart)")
    return said


def toolchains():
    files = subprocess.run(["git", "ls-files", "--recurse-submodules", "*rust-toolchain.toml"], cwd=ROOT,
                           capture_output=True, text=True, check=True).stdout.split()
    problems.extend(channels(files, lambda path: open(os.path.join(ROOT, path), encoding="utf-8").read()))


def channels_self_test():
    """`channels` on made-up files: --self-test, and every run."""
    def check(files, want):
        got = channels(list(files), lambda path: files[path])
        assert len(got) == len(want) and all(w in g for g, w in zip(got, want)), (files, got)
    same = 'channel = "1.100.0"\n'
    pin = lambda text: "[toolchain]\n" + text
    check({"rust-toolchain.toml": pin(same), "user/rust-toolchain.toml": pin(same)}, [])
    check({"rust-toolchain.toml": pin(same), "fuzz/rust-toolchain.toml": pin('channel = "nightly"\n')}, [])
    check({"rust-toolchain.toml": pin(same), "libc/rust-toolchain.toml": pin('channel = "1.101.0"\n')},
          ["1.100.0 in rust-toolchain.toml; 1.101.0 in libc/rust-toolchain.toml"])
    check({"rust-toolchain.toml": pin(same), "user/rust-toolchain.toml": pin('profile = "minimal"\n')},
          ["user/rust-toolchain.toml names no [toolchain] channel"])
    check({"user/rust-toolchain.toml": 'channel = "1.100.0"\n'}, ["names no [toolchain] channel"])
    check({"user/rust-toolchain.toml": "[toolchain\n"}, ["user/rust-toolchain.toml could not be read"])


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


def test_map():
    """Every test64 part is named in tools/test-map.txt, and every target
    the map names is a Makefile target (tools/quick-test.py --check-map,
    quick-tests-1): a new part left out of the map would never be chosen
    by a branch's quick test. Where the branch has no quick-test.py yet,
    nothing to check."""
    if not os.path.exists(os.path.join(ROOT, "tools", "quick-test.py")):
        return
    done = subprocess.run(["python3", "-I", "tools/quick-test.py", "--check-map"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        said = [l for l in (done.stdout + done.stderr).splitlines() if l.strip()]
        problems.append(" / ".join(said[-4:]))


def unsafe():
    done = subprocess.run(["make", "--no-print-directory", "unsafe-check"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        said = [l for l in (done.stdout + done.stderr).splitlines() if l.strip()]
        # The lines naming an error first, then the end: night-b2's third
        # try (2026-12-12) kept only the last six, "1 error generated" and
        # a build script's panic - the compiler's own message was lost.
        errors = [l.strip() for l in said if "error:" in l or "error[" in l][:4]
        problems.append("unsafe-check: " + " / ".join(errors + said[-6:]))


if "--self-test" in sys.argv[1:]:
    channels_self_test()
    print("ready-check: self-test passed")
    sys.exit(0)
entry()
lanes()
markers()
makefile_order()
locks()
self_tests()
test_map()
channels_self_test()
toolchains()
if FULL:
    unsafe()
for problem in problems:
    print(f"ready-check: {problem}")
if problems:
    sys.exit(1)
print(f"ready-check: ready{' (with unsafe-check)' if FULL else ' (without unsafe-check: --full)'}")
