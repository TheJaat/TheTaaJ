#!/usr/bin/env python3
"""wakeparts.py - a Linux guest's wakes onto another CPU, taken apart
(K252, linux-wakeparts-1): the same steps, and the same whole, as
TheTaaJ's `trace -w` prints for wakeparts64-test, so the two can be read
side by side from the same QEMU machine.

    usage: wakeparts.py CONSOLE_TEXT

CONSOLE_TEXT is a traced guest's console (linux-guest.sh with TRACE=1):
the TSC's rate, then the kernel's trace between two marks. A wake is:

    the waker's futex call (FUTEX_WAKE) entered, on its CPU
    -> sched_waking of a thread whose target is another CPU
    -> the interrupt sent there (ipi_send_cpu; none when the target needs
       no interrupt, as a CPU polling in idle)
    -> the interrupt taken there (reschedule_entry, or a function call's
       entry when the wake was queued to the target)
    -> that CPU switching to the woken thread (sched_switch)
    -> the woken thread's futex call returning on it

Onto a busy CPU when the switch's previous thread was not the idle one.
Each step's median and 99th percentile, and the whole (the median of
each wake's own total, as trace -w takes it: not the sum of medians).
"""
import re
import sys

LINE = re.compile(r"^\s*(.+)-(\d+)\s+\[(\d+)\]\s+\S+\s+(\d+): (\w+): (.*)$")
FUTEX = "202"
FUTEX_WAKE = 1
FUTEX_CMD_MASK = 0x7F  # without FUTEX_PRIVATE_FLAG and FUTEX_CLOCK_REALTIME
TAKEN = ("reschedule_entry", "call_function_single_entry", "call_function_entry")
NAMES = [
    "waker: its futex call entered -> sched_waking",
    "-> the interrupt sent to the other CPU",
    "-> the interrupt taken there",
    "-> the woken thread switched to there",
    "-> back in its program (its futex call returns)",
]


def events(path):
    """The trace's events, in order, and the TSC's rate in MHz."""
    mhz, inside, out = None, False, []
    with open(path, errors="replace") as console:
        for text in console:
            if text.startswith("schedbench-linux: tsc "):
                mhz = float(text.split()[2])
            elif text.startswith("schedbench-linux: trace begins"):
                inside = True
            elif text.startswith("schedbench-linux: trace ends"):
                inside = False
            elif inside:
                m = LINE.match(text)
                if m:
                    out.append((int(m.group(4)), int(m.group(3)), int(m.group(2)), m.group(5), m.group(6)))
    out.sort(key=lambda e: e[0])
    return out, mhz


def field(details, name):
    m = re.search(r"\b" + name + r"=(\S+)", details)
    return m.group(1) if m else None


def is_wake_call(details):
    """A sys_enter's details: "NR 202 (uaddr, op, ...)", op FUTEX_WAKE."""
    m = re.match(r"NR (\d+) \(([0-9a-f]+), ([0-9a-f]+)", details)
    return bool(m) and m.group(1) == FUTEX and int(m.group(3), 16) & FUTEX_CMD_MASK == FUTEX_WAKE


def take_apart(trace):
    """Each wake onto another CPU found whole: (onto_busy, [step times])."""
    wakes = []
    for i, (time, cpu, pid, kind, details) in enumerate(trace):
        if kind != "sys_enter" or not is_wake_call(details):
            continue
        # On the waker's CPU, before its call returns: the wake, the
        # interrupt sent.
        waking = sent = None
        woken = target = None
        for later in trace[i + 1:]:
            t, c, p, k, d = later
            if c != cpu:
                continue
            if k == "sys_exit" and p == pid:
                break
            if k == "sched_waking" and waking is None:
                target = int(field(d, "target_cpu") or -1)
                if target == cpu:
                    break  # onto its own CPU: not this table's
                waking, woken = t, int(field(d, "pid"))
            elif k == "ipi_send_cpu" and waking is not None and sent is None and int(field(d, "cpu") or -1) == target:
                sent = t
        if waking is None or sent is None:
            continue
        # On the target: the interrupt taken, the switch, the return.
        taken = switched = back = None
        busy = None
        for later in trace[i + 1:]:
            t, c, p, k, d = later
            if c != target or t < sent:
                continue
            if taken is None:
                if k in TAKEN:
                    taken = t
                continue
            if switched is None:
                if k == "sched_switch" and int(field(d, "next_pid") or -1) == woken:
                    switched = t
                    busy = int(field(d, "prev_pid") or 0) != 0
                elif k == "sched_switch":
                    break  # something else chosen first: not a clean wake
                continue
            if k == "sys_exit" and p == woken:
                back = t
                break
            if k == "sched_switch":
                break  # switched away before returning
        if back is None:
            continue
        wakes.append((busy, [waking - time, sent - waking, taken - sent, switched - taken, back - switched]))
    return wakes


def main():
    trace, mhz = events(sys.argv[1])
    if not trace or not mhz:
        print("wakeparts: no trace, or no TSC rate, in " + sys.argv[1])
        return 1
    ns = lambda cycles: int(cycles * 1000 / mhz)
    wakes = take_apart(trace)
    print(f"wakeparts: {len(wakes)} wakes onto another CPU taken apart (TSC {mhz} MHz)")
    for busy, what in ((True, "a busy"), (False, "an idle")):
        these = [w for b, w in wakes if b == busy]
        print(f"wakeparts: onto {what} CPU: {len(these)}")
        if not these:
            continue

        def spread(values):
            values = sorted(values)
            return ns(values[len(values) // 2]), ns(values[len(values) * 99 // 100])

        for step, name in enumerate(NAMES):
            median, p99 = spread([w[step] for w in these])
            print(f"wakeparts:   {name:<52} median {median:>6} ns, 99% {p99:>7} ns")
        median, p99 = spread([sum(w) for w in these])
        print(f"wakeparts:   {'the whole wake, the waker call to the woken program':<52} median {median:>6} ns, 99% {p99:>7} ns")
    return 0


if __name__ == "__main__":
    sys.exit(main())
