# python-suite-compare.py - CPython's tests on TheTaaJ beside the same
# CPython's on the Linux host (K264, k264-4): what python-suite.sh's
# suite.py counted for each module, side by side, and the totals.
#
#   usage: python3 -I tools/python-suite-compare.py TAAJ_COUNTS HOST_COUNTS [--markdown]
#
# Each COUNTS file holds suite.py's lines ("suite: NAME: ran R, failures
# F, errors E, skipped S, expected failures X; result ..., exit C, T s"),
# from one run or from several batches put together (cat). A module in
# the host's list and not in TheTaaJ's was not run there (a batch cut
# short); one TheTaaJ ran with no count line of its own is "none".
#
# A test passed if it ran and neither failed, nor erred, nor was
# skipped (an expected failure that failed as expected is a pass, as
# unittest says OK for it). A module is "as the host" if as many of its
# tests passed as on the host, or more. One regrtest skipped whole
# (ran nothing, and said SUCCESS or NO TESTS RAN: a module it needs is
# not built, say) is "skipped whole"; one whose run hung or crashed
# before unittest counted anything has "no counts": its tests passed
# none.
import re, sys

LINE = re.compile(r"^suite: (\S+): ran (\d+), failures (\d+), errors (\d+), skipped (\d+), "
                  r"expected failures (\d+); result (.*), exit (.*), (\d+) s$")


def read(path):
    modules = {}
    for line in open(path, errors="replace"):
        m = LINE.match(line.rstrip("\n"))
        if m:
            name = m.group(1)
            ran, failures, errors, skipped, expected = (int(m.group(i)) for i in range(2, 7))
            modules[name] = dict(ran=ran, failures=failures, errors=errors, skipped=skipped,
                                 passed=max(0, ran - failures - errors - skipped), result=m.group(7),
                                 exit=m.group(8), seconds=int(m.group(9)))
    return modules


def main(argv):
    if len(argv) < 3:
        sys.exit("usage: python-suite-compare.py TAAJ_COUNTS HOST_COUNTS [--markdown]")
    taaj, host = read(argv[1]), read(argv[2])
    markdown = "--markdown" in argv[3:]
    names = sorted(set(taaj) | set(host))
    total = dict(host_passed=0, taaj_passed=0, host_ran=0, taaj_ran=0, taaj_failed=0, taaj_skipped=0,
                 same=0, fewer=0, missing=0, hung=0, skipped_whole=0, host_passed_here=0)
    rows = []
    for name in names:
        h, t = host.get(name), taaj.get(name)
        if h:
            total["host_passed"] += h["passed"]
            total["host_ran"] += h["ran"]
        if not t:
            total["missing"] += 1
            rows.append((name, h, None, "not run"))
            continue
        total["taaj_passed"] += t["passed"]
        total["host_passed_here"] += h["passed"] if h else 0
        total["taaj_ran"] += t["ran"]
        total["taaj_failed"] += t["failures"] + t["errors"]
        total["taaj_skipped"] += t["skipped"]
        if t["ran"] == 0 and t["result"] in ("SUCCESS", "NO TESTS RAN") and (h is None or h["ran"] > 0):
            total["skipped_whole"] += 1
            what = "skipped whole"
        elif t["ran"] == 0 and (h is None or h["ran"] > 0):
            total["hung"] += 1
            what = "no counts: " + (t["exit"] if t["exit"] == "timed out" else "result " + t["result"])
        elif h is None or t["passed"] >= h["passed"]:
            total["same"] += 1
            what = "as the host"
        else:
            total["fewer"] += 1
            what = "fewer"
        rows.append((name, h, t, what))

    def cell(c):
        if not c:
            return "-"
        return f"{c['passed']}/{c['ran']} f{c['failures']} e{c['errors']} s{c['skipped']}"

    if markdown:
        print("| module | host: passed/ran | TheTaaJ: passed/ran | |")
        print("|---|---|---|---|")
        for name, h, t, what in rows:
            print(f"| {name} | {cell(h)} | {cell(t)} | {what} |")
    else:
        for name, h, t, what in rows:
            print(f"{name:55} host {cell(h):28} taaj {cell(t):28} {what}")
    print()
    print(f"modules: {len(names)}; as the host {total['same']}, fewer passed {total['fewer']}, "
          f"skipped whole {total['skipped_whole']}, no counts {total['hung']}, not run {total['missing']}")
    print(f"tests passed: TheTaaJ {total['taaj_passed']} of {total['taaj_ran']} run "
          f"({total['taaj_failed']} failed or erred, {total['taaj_skipped']} skipped); "
          f"host {total['host_passed']} of {total['host_ran']} run, "
          f"{total['host_passed_here']} passed in the modules TheTaaJ ran")


if __name__ == "__main__":
    main(sys.argv)
