#!/usr/bin/env python3
"""report.py - bench/run.py's JSON files as one table (bench-1).

    usage: bench/report.py OUT.md OUT.json TAAJ.json LINUX.json [TAAJ_FULL_BOOT.json]

TAAJ.json and LINUX.json are run.py's results for each system;
TAAJ_FULL_BOOT.json, optional, TheTaaJ's boots with the default image
(every self-test at boot). Each value is the median of the runs, with
its spread (lowest to highest); "factor" is how many times slower
TheTaaJ is (TheTaaJ's time / Linux's, or Linux's rate / TheTaaJ's):
above 1, TheTaaJ is slower; below 1, faster.
"""

import json
import statistics
import sys

# (key, what it is, unit, higher is better)
ROWS = [
    ("Boot", None, None, None),
    ("boot:prompt", "QEMU start to the shell's prompt (serial)", "s", False),
    ("boot:desktop", "QEMU start to the desktop's first frame", "s", False),
    ("boot_full:prompt", "the same, the default image (all self-tests at boot)", "s", False),
    ("File operations", None, None, None),
    ("small_create", "4 KiB file: create, write, fsync, close", "us", False),
    ("small_create_nosync", "4 KiB file: create, write, close (no fsync)", "us", False),
    ("small_stat", "stat of a file (500, mixed order)", "us", False),
    ("small_read", "4 KiB file: open, read, close", "us", False),
    ("small_unlink", "unlink of a file", "us", False),
    ("big_write", "64 MiB file, 64 KiB writes, then fsync", "MB/s", True),
    ("big_write_1m", "64 MiB file, 1 MiB writes, then fsync", "MB/s", True),
    ("big_read", "64 MiB file read back, as the system caches it", "MB/s", True),
    ("big_read_cold", "the same after dropping the page cache", "MB/s", True),
    ("Program start", None, None, None),
    ("spawn", "posix_spawnp + waitpid of a static program that exits", "us", False),
    ("Network (user-mode net, host at 10.0.2.2)", None, None, None),
    ("tcp_out", "TCP guest to host, 64 MiB", "MB/s", True),
    ("tcp_in", "TCP host to guest, 64 MiB", "MB/s", True),
    ("tcp_rtt", "64-byte TCP round trip, median", "us", False),
    ("tcp_rtt_p99", "64-byte TCP round trip, 99th centile", "us", False),
    ("tcp_connect", "TCP connect + 1-byte answer + close", "us", False),
    ("Memory", None, None, None),
    ("mem_touch", "anonymous memory, first touch of a 4 KiB page (1 MiB mappings, 4 KiB pages)", "ns", False),
    ("mem_touch_rate", "the same as faults a second", "faults/s", True),
    ("mem_touch_big", "the same per 4 KiB, one 256 MiB mapping, big pages allowed", "ns", False),
    ("Task switching", None, None, None),
    ("pipe_proc", "pipe ping-pong between two processes, round trip", "us", False),
    ("pipe_thread", "pipe ping-pong between two threads, round trip", "us", False),
    ("yield", "sched_yield, one thread alone", "ns", False),
    ("yield_2threads", "sched_yield, two threads yielding", "ns", False),
    ("Desktop drawing (TheTaaJ's display bench; no desktop on Linux)", None, None, None),
    ("compose", "one composition of the 1024x768 screen, median", "us", False),
    ("drag_fps", "a window dragged a pixel at a time", "frames/s", True),
    ("pointer_move", "the display's CPU for one pointer move", "ns", False),
    ("System call", None, None, None),
    ("getpid", "getpid round trip", "ns", False),
]


def series(data, key):
    if key.startswith("boot:") or key.startswith("boot_full:"):
        mark = key.split(":")[1]
        return [boot[mark] for boot in data.get("boots", []) if mark in boot]
    return [run[key] for run in data.get("runs", []) if key in run]


def fmt(value):
    if value is None:
        return "n/a"
    if value >= 10000:
        return "%.0f" % value
    if value >= 100:
        return "%.0f" % value
    if value >= 10:
        return "%.1f" % value
    return "%.2f" % value


def summary(values):
    if not values:
        return None
    return {"median": statistics.median(values), "min": min(values), "max": max(values), "n": len(values),
            "values": values}


def cell(s):
    if s is None:
        return "n/a"
    return "%s (%s-%s)" % (fmt(s["median"]), fmt(s["min"]), fmt(s["max"]))


def main():
    out_md, out_json, taaj_file, linux_file = sys.argv[1:5]
    taaj = json.load(open(taaj_file))
    linux = json.load(open(linux_file))
    full = json.load(open(sys.argv[5])) if len(sys.argv) > 5 else {}
    table = []
    results = {"machine": {k: taaj.get(k) for k in ("accel", "cpu", "smp", "memory", "qemu")},
               "taaj_iso": taaj.get("iso"), "linux_iso": linux.get("iso"),
               "command_taaj": taaj.get("command"), "command_linux": linux.get("command"),
               "noisy": bool(taaj.get("noisy") or linux.get("noisy")), "rows": {}}
    lines = []
    lines.append("| Measurement | Unit | TheTaaJ median (min-max) | Linux median (min-max) | Factor |")
    lines.append("|---|---|---|---|---|")
    for key, what, unit, higher in ROWS:
        if what is None:
            lines.append("| **%s** | | | | |" % key)
            continue
        if key.startswith("boot_full:"):
            t, l = summary(series(full, key.replace("boot_full", "boot"))), None
        else:
            t, l = summary(series(taaj, key)), summary(series(linux, key))
        factor = None
        if t and l and t["median"] and l["median"]:
            factor = l["median"] / t["median"] if higher else t["median"] / l["median"]
        results["rows"][key] = {"what": what, "unit": unit, "higher_is_better": higher,
                                "taaj": t, "linux": l, "factor": factor}
        lines.append("| %s | %s | %s | %s | %s |" % (what, unit, cell(t), cell(l),
                                                     "%.2f" % factor if factor else "n/a"))
    table = "\n".join(lines)
    with open(out_json, "w") as f:
        json.dump(results, f, indent=1)
    machine = results["machine"]
    with open(out_md, "w") as f:
        f.write("# TheTaaJ against Linux, %s\n\n" % out_md.rsplit("/", 1)[-1].replace(".md", ""))
        f.write("bench/run.sh's results (bench/README.md says how and what each row means).\n\n")
        ignored = max(taaj.get("ignored_qemus", 0), linux.get("ignored_qemus", 0))
        if ignored:
            f.write("Note: %d QEMU left by other work on the host ran throughout (--ignore-pid: idle,\n"
                    "never ending); every other QEMU was waited for.\n\n" % ignored)
        if results["noisy"]:
            f.write("**Noisy: measured while other VMs ran on the host (--no-wait).**\n\n")
        f.write("- Machine: %s, -accel %s, -cpu %s, %s CPUs, %s of memory\n" % (
            machine["qemu"], machine["accel"], machine["cpu"], machine["smp"], machine["memory"]))
        f.write("- TheTaaJ: %s; Linux: %s\n" % (results["taaj_iso"], results["linux_iso"]))
        if linux.get("guest"):
            f.write("- Linux guest: %s\n" % linux["guest"])
        f.write("- Boots: %d each, after one not counted; runs: %d each, after one not counted, in one boot\n" % (
            len(taaj.get("boots", [])), len(taaj.get("runs", []))))
        f.write("- Factor: TheTaaJ's time / Linux's (or Linux's rate / TheTaaJ's): above 1, TheTaaJ is slower\n\n")
        f.write(table + "\n\n")
        f.write("Desktop drawing: n/a on Linux - Alpine's virt image has no desktop, and a framebuffer blit\n"
                "is not the same work as TheTaaJ's composition of windows.\n\n")
        f.write("QEMU command lines (WORK: the run's directory):\n\n```\n%s\n\n%s\n```\n" % (
            results["command_taaj"], results["command_linux"]))
    print(table)


if __name__ == "__main__":
    main()
