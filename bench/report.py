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
import math
import statistics
import sys

# (key, what it is, unit, higher is better; None: a count, no factor)
ROWS = [
    ("Boot", None, None, None),
    ("boot:prompt", "QEMU start to the shell's prompt (serial)", "s", False),
    ("boot:com1_bytes", "bytes the boot wrote to COM1 (an 8250: a VM exit a byte)", "bytes", None),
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
    ("append_4k", "4 KiB appends to a new 4 MiB file: one write (fsync not in it)", "us", False),
    ("append_12k", "the same, 12 KiB appends, 3 MiB (TheTaaJ: in the message)", "us", False),
    ("append_20k", "the same, 20 KiB appends, 5 MiB (TheTaaJ: through a memory object)", "us", False),
    ("append_4k_fsync", "the fsync after the 4 KiB appends (4 MiB)", "us", False),
    ("append_12k_fsync", "the fsync after the 12 KiB appends (3 MiB)", "us", False),
    ("append_20k_fsync", "the fsync after the 20 KiB appends (5 MiB)", "us", False),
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
    ("mem_touch_read", "the same, read instead of written (a zero page)", "ns", False),
    ("mem_file_first_touch", "the same file's first mapping: each page brought in by the pager", "ns", False),
    ("mem_file_touch", "a cached 16 MiB file mapped private, first read of each 4 KiB page", "ns", False),
    ("mmap_munmap", "mmap + munmap of 1 MiB anonymous, untouched", "us", False),
    ("mmap_munmap_many", "the same among 2000 other mappings", "us", False),
    ("munmap_touched", "munmap of 1 MiB all touched, a second thread on the other CPU", "us", False),
    ("mprotect_touched", "mprotect of the same (each of to read-only and back)", "us", False),
    ("malloc_small", "malloc(64) + free, one thread", "ns", False),
    ("malloc_small_2t", "the same, two threads at once (each)", "ns", False),
    ("malloc_mixed", "2000 blocks of 16-1024 bytes made then freed, a block", "ns", False),
    ("memcpy_4k", "memcpy of 4 KiB, in the cache", "GB/s", True),
    ("memcpy_big", "memcpy of 16 MiB", "GB/s", True),
    ("memset_big", "memset of 16 MiB", "GB/s", True),
    ("strlen_4k", "strlen of 4095 bytes, in the cache", "ns", False),
    ("Task switching", None, None, None),
    ("pipe_proc", "pipe ping-pong between two processes, round trip", "us", False),
    ("pipe_thread", "pipe ping-pong between two threads, round trip", "us", False),
    ("pipe_twowrite", "pipe ping-pong between two threads, two writes before each read", "us", False),
    ("pipe_compute", "pipe whose two ends compute 50 us a 4 KiB chunk, per chunk", "us", False),
    ("pipe_latency", "pipe write to read, writer computing 200 us between writes", "us", False),
    ("pipe_latency_long", "the same, 4000 chunks: mean", "us", False),
    ("pipe_latency_median", "the same, 4000 chunks: median", "us", False),
    ("pipe_latency_p99", "the same, 4000 chunks: 99th percentile", "us", False),
    ("pipe_latency_slow", "pipe write to read, writer computing 5 ms between writes", "us", False),
    ("yield", "sched_yield, one thread alone", "ns", False),
    ("yield_2threads", "sched_yield, two threads yielding", "ns", False),
    ("Desktop drawing (TheTaaJ's display bench; no desktop on Linux)", None, None, None),
    ("compose", "one composition of the 1024x768 screen, median", "us", False),
    ("drag_fps", "a window dragged a pixel at a time", "frames/s", True),
    ("pointer_move", "the display's CPU for one pointer move", "ns", False),
    ("System call", None, None, None),
    ("getpid", "getpid round trip (the library's: TheTaaJ keeps it, musl asks)", "ns", False),
    ("getpid_syscall", "getpid as the system call itself", "ns", False),
    ("clock_gettime", "clock_gettime(CLOCK_MONOTONIC)", "ns", False),
]


def series(data, key):
    if key.startswith("boot:") or key.startswith("boot_full:"):
        mark = key.split(":")[1]
        return [boot[mark] for boot in data.get("boots", []) if mark in boot]
    return [run[key] for run in data.get("runs", []) if key in run]


def finite(values):
    """The values that are numbers: inf and nan left out (and so counted
    as missing in n)."""
    return [v for v in values if isinstance(v, (int, float)) and math.isfinite(v)]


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
    values = finite(values)
    if not values:
        return None
    return {"median": statistics.median(values), "min": min(values), "max": max(values), "n": len(values),
            "values": values}


def cell(s):
    if s is None:
        return "n/a"
    return "%s (%s-%s) n=%d" % (fmt(s["median"]), fmt(s["min"]), fmt(s["max"]), s["n"])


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
    expected = {"boot": max(len(taaj.get("boots", [])), len(linux.get("boots", [])), len(full.get("boots", []))),
                "run": max(len(taaj.get("runs", [])), len(linux.get("runs", [])))}
    short = []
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
        if higher is not None and t and l and t["median"] and l["median"]:
            factor = l["median"] / t["median"] if higher else t["median"] / l["median"]
        want = expected["boot" if key.startswith("boot") else "run"]
        for side, got in (("TheTaaJ", t), ("Linux", l)):
            if got and got["n"] < max(want, 5):
                short.append("%s, %s: n=%d" % (what, side, got["n"]))
        results["rows"][key] = {"what": what, "unit": unit, "higher_is_better": higher,
                                "taaj": t, "linux": l, "factor": factor}
        lines.append("| %s | %s | %s | %s | %s |" % (what, unit, cell(t), cell(l),
                                                     "%.2f" % factor if factor else "n/a"))
    table = "\n".join(lines)
    results["failures"] = {"taaj": taaj.get("failures", []), "linux": linux.get("failures", [])}
    results["short"] = short
    results["guest"] = {"taaj": taaj.get("guest"), "linux": linux.get("guest")}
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
        f.write("- Boots counted: TheTaaJ %d (quick image), %d (default image); Linux %d - each after one not counted\n" % (
            len(taaj.get("boots", [])), len(full.get("boots", [])), len(linux.get("boots", []))))
        f.write("- Runs counted, in one boot each after one not counted: TheTaaJ %d, Linux %d\n" % (
            len(taaj.get("runs", [])), len(linux.get("runs", []))))
        typed = finite([b.get("typed") for b in linux.get("boots", [])])
        if typed:
            f.write("- Linux's boot marks have the harness's typing at syslinux's prompt and the login taken out"
                    " (median %.0f ms)\n" % (statistics.median(typed) * 1000))
        f.write("- Factor: TheTaaJ's time / Linux's (or Linux's rate / TheTaaJ's): above 1, TheTaaJ is slower\n\n")
        f.write(table + "\n\n")
        for side, data in (("TheTaaJ", taaj), ("Linux", linux), ("TheTaaJ, default image", full)):
            if data.get("error"):
                f.write("**%s's run stopped: %s**\n\n" % (side, data["error"]))
        failures = [("TheTaaJ", line) for line in taaj.get("failures", [])] + \
                   [("Linux", line) for line in linux.get("failures", [])]
        if failures:
            f.write("Failures (each run's FAILED lines):\n\n")
            for side, line in failures:
                f.write("- %s: `%s`\n" % (side, line))
            f.write("\n")
        if short:
            f.write("**Warning: fewer values than runs or boots (or under 5):**\n\n")
            for line in short:
                f.write("- %s\n" % line)
            f.write("\n")
        f.write("Mitigations and the guests, as each kernel said:\n\n")
        for side, data in (("TheTaaJ", taaj), ("Linux", linux)):
            for line in data.get("guest") or []:
                f.write("- %s: `%s`\n" % (side, line))
        f.write("\n")
        f.write("Desktop drawing: n/a on Linux - Alpine's virt image has no desktop, and a framebuffer blit\n"
                "is not the same work as TheTaaJ's composition of windows.\n\n")
        f.write("QEMU command lines (WORK: the run's directory):\n\n```\n%s\n\n%s\n```\n" % (
            results["command_taaj"], results["command_linux"]))
    print(table)


if __name__ == "__main__":
    main()
