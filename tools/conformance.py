#!/usr/bin/env python3
"""conformance.py - libc-test (ports/libc-test) for TheTaaJ (J89).

  conformance.py build ARCH OUT    every test built for ARCH (x86_64 or
                                   aarch64) into OUT: OUT/ct/<dir>_<name>,
                                   OUT/list (what ctrun runs), OUT/build.txt
  conformance.py report LOG ARCH OUT BASELINE
                                   the run's results (LOG, ctrun's lines on
                                   TheTaaJ's serial log), with the build's,
                                   written to OUT/results.txt and compared
                                   with BASELINE (tools/conformance-ARCH.txt,
                                   the results kept); exit 1 if a test that
                                   passed there fails now. With
                                   CONFORMANCE_UPDATE=1 in the environment,
                                   BASELINE becomes these results.

The tests are libc-test's, unchanged, built as its Makefile builds their
static variants, with TheTaaJ's C library: the compiler and flags come
from the environment (CC, CFLAGS, LD, LDFLAGS, LIBC - the Makefile's
TAAJ_CFLAGS and the rest), with libc-test's own warnings in place of
TheTaaJ's -Werror. A test that does not build is a result too: it fails,
and the compiler's first complaint says why (a missing header or
function is what this suite is for finding).

Results, one line a test, `<dir>/<name> <result> <detail>`:
  pass                exited 0
  fail CODE           exited with CODE (what it printed is in the log)
  crash SIGNAL        ended by a signal
  timeout             still running after ctrun's limit, killed
  build               did not compile or link
  dynamic             needs shared objects (dlopen, -rdynamic): no dynamic
                      linker on TheTaaJ - left out of the rate
  api                 the header test compiled (src/api: compile only)
"""

import concurrent.futures
import os
import re
import shlex
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SUITE = os.path.join(ROOT, "ports", "libc-test")
SRC = os.path.join(SUITE, "src")
RUN_DIRS = ["functional", "regression", "math", "musl"]
# Tests libc-test builds only dynamically (their .mk names only .exe).
DYNAMIC_ONLY = {"functional/dlopen", "functional/tls_align_dlopen", "functional/tls_init_dlopen", "regression/tls_get_new-dtv"}
# Static tests that link a helper object (their .mk's -static.LDLIBS).
EXTRA = {"functional/tls_align": ["functional/tls_align_dso.c"], "functional/tls_init": []}
# Tests that exhaust memory on purpose (run last; see `runnable`).
LAST = {"regression/malloc-brk-fail", "regression/malloc-oom", "regression/pthread_create-oom", "regression/setenv-oom"}
# libc-test's own flags (config.mak.def), for every test.
SUITE_FLAGS = [
    "-std=c99", "-D_POSIX_C_SOURCE=200809L", "-Wall", "-Wno-unused-function", "-Wno-missing-braces", "-Wno-unused",
    "-Wno-overflow", "-Wno-unknown-pragmas", "-fno-builtin", "-frounding-math", "-Werror=implicit-function-declaration",
    "-Werror=implicit-int", "-Werror=pointer-sign", "-Werror=pointer-arith",
]
# The header tests' flags (libc-test's Makefile), and one more: each test
# is `static void f()`, which clang 15 on calls an error under -Werror
# (-Wstrict-prototypes) - the test's own style, not the header's fault.
# And `switch (S_ISBLK(0))`, the test's way of asking for an integer
# constant: clang calls a switch on a comparison an error under -Werror
# (-Wswitch-bool), and S_ISBLK, WIFEXITED and `not_eq` are comparisons
# in every C library, musl's included.
API_FLAGS = ["-pedantic-errors", "-Werror", "-Wno-unused", "-D_XOPEN_SOURCE=700", "-Wno-strict-prototypes", "-Wno-switch-bool"]


def environment():
    cc = os.environ.get("CC", "clang")
    # TheTaaJ's flags, but its warnings are not this suite's business.
    cflags = [f for f in shlex.split(os.environ["CFLAGS"]) if f not in ("-Werror", "-Wall", "-Wextra") and not f.startswith("-std=")]
    return cc, cflags, os.environ.get("LD", "ld.lld"), shlex.split(os.environ["LDFLAGS"]), os.environ["LIBC"]


def first_error(text):
    for line in text.splitlines():
        if "error" in line:
            return re.sub(r"^.*?(src/)", r"\1", line).strip()[:200]
    return (text.strip().splitlines() or ["(no message)"])[-1][:200]


def build(arch, out):
    cc, cflags, ld, ldflags, libc = environment()
    os.makedirs(os.path.join(out, "obj"), exist_ok=True)
    os.makedirs(os.path.join(out, "ct"), exist_ok=True)
    common = os.path.join(SRC, "common")
    # options.h, as libc-test's Makefile makes it: what unistd.h says.
    pre = subprocess.run([cc, *cflags, "-E", "-"], input=open(os.path.join(common, "options.h.in")).read(), capture_output=True, text=True, check=True).stdout
    after, lines = False, []
    for line in pre.splitlines():
        if "optiongroups_unistd_end" in line:
            after = True
            continue
        if after and line.strip() and not line.startswith("#"):
            lines.append("#define " + line.strip())
    open(os.path.join(out, "obj", "options.h"), "w").write("\n".join(lines) + "\n")
    out = os.path.abspath(out)
    include = ["-I" + os.path.join(out, "obj"), "-I" + os.path.relpath(common, ROOT)]
    flags = [*cflags, *SUITE_FLAGS, *include]

    def compile_one(source, obj, extra=()):
        # From the root, by a relative path: the tests print __FILE__, and
        # it should not be this machine's home directory.
        done = subprocess.run([cc, *flags, *extra, "-c", os.path.relpath(source, ROOT), "-o", os.path.abspath(obj)], capture_output=True, text=True, cwd=ROOT)
        return done.returncode == 0, done.stderr

    # The common library, as libtest.a (its runner, which forks, left out).
    objects = []
    for name in sorted(os.listdir(common)):
        if name.endswith(".c") and name != "runtest.c":
            obj = os.path.join(out, "obj", "common_" + name[:-2] + ".o")
            ok, err = compile_one(os.path.join(common, name), obj)
            if ok:
                objects.append(obj)
            else:
                # Left out: the tests that need it then fail to build, and
                # say why (mtest.c needs <fenv.h>, for one).
                print(f"conformance: {arch}: common/{name} does not build: {first_error(err)}")
    libtest = os.path.join(out, "obj", "libtest.a")
    if os.path.exists(libtest):
        os.remove(libtest)
    subprocess.run(["llvm-ar", "crs", libtest, *objects], check=True)

    tests = []
    for directory in ["api", *RUN_DIRS]:
        for name in sorted(os.listdir(os.path.join(SRC, directory))):
            if name.endswith(".c") and not name.endswith("_dso.c"):
                tests.append(f"{directory}/{name[:-2]}")

    def one(test):
        directory, name = test.split("/")
        source = os.path.join(SRC, test + ".c")
        flat = f"{directory}_{name}"
        obj = os.path.join(out, "obj", flat + ".o")
        if directory == "api":
            ok, err = compile_one(source, obj, API_FLAGS)
            return test, ("api", "") if ok else ("build", first_error(err))
        if test in DYNAMIC_ONLY:
            return test, ("dynamic", "")
        ok, err = compile_one(source, obj)
        if not ok:
            return test, ("build", first_error(err))
        extra_objects = []
        for helper in EXTRA.get(test, []):
            helper_obj = os.path.join(out, "obj", helper.replace("/", "_")[:-2] + ".o")
            ok, err = compile_one(os.path.join(SRC, helper), helper_obj)
            if not ok:
                return test, ("build", first_error(err))
            extra_objects.append(helper_obj)
        program = os.path.join(out, "ct", flat)
        done = subprocess.run([ld, *ldflags, obj, *extra_objects, libtest, libc, "-o", program], capture_output=True, text=True)
        if done.returncode != 0:
            return test, ("build", first_error(done.stderr))
        return test, ("built", "")

    with concurrent.futures.ThreadPoolExecutor(max_workers=os.cpu_count() or 4) as pool:
        results = dict(pool.map(one, tests))
    with open(os.path.join(out, "build.txt"), "w") as f:
        for test in tests:
            kind, detail = results[test]
            f.write(f"{test} {kind} {detail}".rstrip() + "\n")
    # The tests that use up memory on purpose run last: on AArch64 one
    # took the disk driver down with it (J89's journal entry), and every
    # test after it could not be started - their results would say
    # nothing about them.
    runnable = [t for t in tests if results[t][0] == "built" and t not in LAST] + [t for t in tests if results[t][0] == "built" and t in LAST]
    with open(os.path.join(out, "list"), "w") as f:
        f.write("".join(t.replace("/", "_") + "\n" for t in runnable))
    counts = {}
    for kind, _ in results.values():
        counts[kind] = counts.get(kind, 0) + 1
    print(f"conformance: {arch}: {len(tests)} tests - " + ", ".join(f"{n} {k}" for k, n in sorted(counts.items())))


def report(log, arch, out, baseline_path):
    built = {}
    for line in open(os.path.join(out, "build.txt")):
        test, kind, *detail = line.rstrip("\n").split(" ", 2)
        built[test] = (kind, detail[0] if detail else "")
    text = open(log, errors="replace").read().replace("\r", "")
    ran = {}
    for match in re.finditer(r"^ct: (\w+?)_(\S+) (pass|fail|crash|timeout|nostart)(?: (.*))?$", text, re.M):
        ran[f"{match.group(1)}/{match.group(2)}"] = (match.group(3), (match.group(4) or "").strip())
    done = re.search(r"^ct: done (\d+)", text, re.M)
    if not done:
        sys.exit(f"conformance: {arch}: ctrun did not finish (no 'ct: done' in {log})")
    listed = sum(1 for line in open(os.path.join(out, "list")) if line.strip())
    if int(done.group(1)) != listed:
        sys.exit(f"conformance: {arch}: ctrun ran {done.group(1)} of the {listed} tests listed (log: {log})")
    final = {}
    for test, (kind, detail) in built.items():
        if kind == "built":
            final[test] = ran.get(test, ("missing", "ctrun never reported it"))
        else:
            final[test] = (kind, detail)
    before = {}
    if os.path.exists(baseline_path):
        for line in open(baseline_path):
            if line.strip() and not line.startswith("#"):
                test, kind, *_ = line.rstrip("\n").split(" ", 2)
                before[test] = kind
    good = ("pass", "api")
    worse = [t for t, (k, _) in final.items() if before.get(t) in good and k not in good]
    better = [t for t, (k, _) in final.items() if t in before and before[t] not in good and k in good]
    results_path = os.path.join(out, "results.txt")
    with open(results_path, "w") as f:
        f.write(f"# libc-test on TheTaaJ ({arch}): tools/conformance.py's results, one line a test.\n")
        for test in sorted(final):
            kind, detail = final[test]
            f.write(f"{test} {kind} {detail}".rstrip() + "\n")
    if os.environ.get("CONFORMANCE_UPDATE") == "1" or not os.path.exists(baseline_path):
        with open(baseline_path, "w") as f:
            f.write(open(results_path).read())
        print(f"conformance: {arch}: {baseline_path} written")
    # The rate, by directory: dynamic-only tests left out.
    print(f"| {arch} | Tests | Pass | Fail | Crash | Timeout | Build | Rate |")
    print("|---|---|---|---|---|---|---|---|")
    for directory in ["api", *RUN_DIRS, "all"]:
        rows = [(t, k) for t, (k, _) in final.items() if (directory == "all" or t.startswith(directory + "/")) and k != "dynamic"]
        if not rows:
            continue
        n = lambda *kinds: sum(1 for _, k in rows if k in kinds)
        passed = n("pass", "api")
        print(f"| {directory} | {len(rows)} | {passed} | {n('fail', 'missing', 'nostart')} | {n('crash')} | {n('timeout')} | {n('build')} | {100 * passed / len(rows):.1f}% |")
    dynamic = sum(1 for k, _ in final.values() if k == "dynamic")
    print(f"\n{dynamic} tests need a dynamic linker and are left out.")
    if better:
        print(f"Passing now, not before: {' '.join(sorted(better))}")
    if worse:
        print(f"conformance: {arch}: passed before, not now: {' '.join(sorted(worse))}")
        sys.exit(1)


def main():
    if len(sys.argv) >= 4 and sys.argv[1] == "build":
        build(sys.argv[2], sys.argv[3])
    elif len(sys.argv) == 6 and sys.argv[1] == "report":
        report(*sys.argv[2:6])
    else:
        sys.exit(__doc__)


main()
