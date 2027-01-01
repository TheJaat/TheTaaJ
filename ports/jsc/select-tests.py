#!/usr/bin/env python3
"""select-tests.py - the slices of JSC's stress tests and of test262 that
jsc's boot test runs (ports/jsc, webkit-1; docs/design/jsc.md section 7),
each test's expected result taken from the host's jsc, built the same way.

    usage: select-tests.py WEBKIT HOST_JSC OUT

WEBKIT is a checkout of WebKit at the release's tag (JSTests/); HOST_JSC
the host's jsc (tools/build-jsc.sh host); OUT gets stress/, test262/ and
manifest.txt, one line per test:

    KIND <tab> EXPECT <tab> SECONDS <tab> FILE <tab> LABEL [<tab> ARGUMENT...]

KIND stress or test262; EXPECT pass, or fail when the host's jsc fails it
too (the boot must fail it the same way); SECONDS its time limit in the
boot; FILE its name on the disk; LABEL where it came from.

Stress tests: those with no //@ line or only "//@ runDefault" with no
options (run with --useDollarVM=1, as WebKit's runner does), that load
no other file. test262: tests of the directories below, not modules,
not raw, not negative, with no feature test262's config.yaml skips; each
written out as one file with its harness in front ("use strict" first
for onlyStrict). Every kept test ran on the host within 10 seconds with
at most 32 threads (the budget, docs/design/jsc.md section 5); a test
whose result differs between two host runs is left out.
"""

import os
import re
import shutil
import subprocess
import sys
import threading
import time

import yaml

STRESS_COUNT = 300
TEST262_DIRS = ["built-ins/Array", "built-ins/Promise", "built-ins/RegExp", "built-ins/TypedArray",
                "built-ins/Date", "language/expressions", "intl402/DateTimeFormat"]
TEST262_PER_DIR = 90
HOST_SECONDS = 10
BOOT_SECONDS = 60
THREADS_MAX = 32


def fail(message):
    sys.exit(f"select-tests: {message}")


def run_host(jsc, directory, name, arguments):
    """The host's result (True for a pass), its time, its peak threads."""
    env = {"TZ": "UTC", "PATH": "/usr/bin:/bin"}
    start = time.monotonic()
    process = subprocess.Popen([jsc] + arguments + [name], cwd=directory, env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    peak = [1]

    def watch():
        path = f"/proc/{process.pid}/status"
        while process.poll() is None:
            try:
                with open(path) as status:
                    for line in status:
                        if line.startswith("Threads:"):
                            peak[0] = max(peak[0], int(line.split()[1]))
            except OSError:
                return
            time.sleep(0.005)

    watcher = threading.Thread(target=watch)
    watcher.start()
    try:
        output, _ = process.communicate(timeout=HOST_SECONDS * 3)
    except subprocess.TimeoutExpired:
        process.kill()
        process.communicate()
        watcher.join()
        return None, HOST_SECONDS * 3, peak[0]
    watcher.join()
    seconds = time.monotonic() - start
    text = output.decode("utf-8", "replace")
    ok = process.returncode == 0
    if "Test262:AsyncTestFailure" in text:
        ok = False
    if name.startswith("a") and "Test262:AsyncTestComplete" not in text:
        ok = False
    return ok, seconds, peak[0]


def stress_candidates(webkit):
    directory = os.path.join(webkit, "JSTests", "stress")
    chosen = []
    for name in sorted(os.listdir(directory)):
        if not name.endswith(".js"):
            continue
        with open(os.path.join(directory, name), encoding="utf-8", errors="replace") as source:
            text = source.read()
        lines = [line.strip() for line in text.splitlines() if line.strip().startswith("//@")]
        if any(line != "//@ runDefault" for line in lines):
            continue
        if re.search(r"\bload\s*\(|\bloadModule\s*\(|\bimport\s*\(|^\s*import\b|\bopen\s*\(|\breadFile\s*\(", text, re.M):
            continue
        chosen.append(name)
    # Spread over the whole list, not its first letters.
    step = max(1, len(chosen) // (STRESS_COUNT * 2))
    return [os.path.join(directory, name) for name in chosen[::step]]


def frontmatter(text):
    match = re.search(r"/\*---(.*?)---\*/", text, re.S)
    if not match:
        return None
    try:
        return yaml.safe_load(match.group(1)) or {}
    except yaml.YAMLError:
        return None


def test262_candidates(webkit):
    root = os.path.join(webkit, "JSTests", "test262")
    with open(os.path.join(root, "config.yaml")) as config:
        skipped = set(yaml.safe_load(config)["skip"]["features"])
    result = []
    for sub in TEST262_DIRS:
        found = []
        for top, _, files in os.walk(os.path.join(root, "test", sub)):
            for name in files:
                if name.endswith(".js") and "_FIXTURE" not in name:
                    found.append(os.path.join(top, name))
        found.sort()
        kept = []
        for path in found:
            with open(path, encoding="utf-8", errors="replace") as source:
                text = source.read()
            meta = frontmatter(text)
            if meta is None or "negative" in meta:
                continue
            flags = set(meta.get("flags") or [])
            if flags & {"module", "raw", "CanBlockIsTrue", "CanBlockIsFalse"}:
                continue
            if set(meta.get("features") or []) & skipped:
                continue
            kept.append((path, text, meta, flags))
        step = max(1, len(kept) // TEST262_PER_DIR)
        result.extend(kept[::step][:TEST262_PER_DIR])
    return root, result


def main():
    if len(sys.argv) != 4:
        fail("usage: select-tests.py WEBKIT HOST_JSC OUT")
    webkit, jsc, out = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
    for sub in ("stress", "test262"):
        shutil.rmtree(os.path.join(out, sub), ignore_errors=True)
        os.makedirs(os.path.join(out, sub))
    manifest = []

    def keep(kind, directory, name, label, arguments):
        results = [run_host(jsc, directory, name, arguments) for _ in range(2)]
        if any(ok is None for ok, _, _ in results) or results[0][0] != results[1][0]:
            return False
        if max(seconds for _, seconds, _ in results) > HOST_SECONDS:
            return False
        if max(peak for _, _, peak in results) > THREADS_MAX:
            return False
        expect = "pass" if results[0][0] else "fail"
        manifest.append("\t".join([kind, expect, str(BOOT_SECONDS), f"{kind}/{name}", label] + arguments))
        return True

    count = 0
    for path in stress_candidates(webkit):
        if count == STRESS_COUNT:
            break
        name = f"s{count:04d}.js"
        shutil.copy(path, os.path.join(out, "stress", name))
        if keep("stress", os.path.join(out, "stress"), name, "stress/" + os.path.basename(path), ["--useDollarVM=1"]):
            count += 1
        else:
            os.remove(os.path.join(out, "stress", name))

    root, tests = test262_candidates(webkit)
    harness = os.path.join(root, "harness")
    config = yaml.safe_load(open(os.path.join(root, "config.yaml")))
    option_of = config.get("flags", {})
    number = 0
    for path, text, meta, flags in tests:
        includes = ["assert.js", "sta.js"]
        if "async" in flags:
            includes.append("doneprintHandle.js")
        includes += [name for name in (meta.get("includes") or []) if name not in includes]
        parts = []
        if "onlyStrict" in flags:
            parts.append('"use strict";\n')
        try:
            for include in includes:
                with open(os.path.join(harness, include), encoding="utf-8") as source:
                    parts.append(source.read() + "\n")
        except OSError:
            continue
        parts.append(text)
        # "a" for an asynchronous test: run_host and the boot look for
        # its completion line.
        name = f"{'a' if 'async' in flags else 't'}{number:04d}.js"
        with open(os.path.join(out, "test262", name), "w", encoding="utf-8") as output:
            output.write("".join(parts))
        arguments = sorted({f"--{option_of[f]}=1" for f in (meta.get("features") or []) if f in option_of})
        if keep("test262", os.path.join(out, "test262"), name, os.path.relpath(path, root), arguments):
            number += 1
        else:
            os.remove(os.path.join(out, "test262", name))

    with open(os.path.join(out, "manifest.txt"), "w") as output:
        output.write("\n".join(manifest) + "\n")
    kinds = {}
    for line in manifest:
        kind, expect = line.split("\t")[:2]
        kinds.setdefault(kind, [0, 0])[expect == "fail"] += 1
    for kind, (passed, failed) in sorted(kinds.items()):
        print(f"select-tests: {kind}: {passed} pass on the host, {failed} fail there too")


main()
