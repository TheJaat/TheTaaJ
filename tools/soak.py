#!/usr/bin/env python3
"""soak.py - TheTaaJ under a steady load for a long time (K213).

  soak.py ISO DISK LOG [--minutes N] [--sample SECONDS] [--seed N] [--lock PATH]
          [--tfstool PATH]

One boot, kept busy for N minutes (default 10; the night runner's soak is
24-72 hours) by a mix of what a day does, in a random order from SEED:

  files     a file written, added to, read back and checked, counted,
            removed; and three of killcheck's 8 KiB files written and
            read back (their bytes known: a wrong one is told)
  programs  programs started and ended: hello, ls, primes (a file)
  network   tcpecho listening on the loopback, tcpsend through it and
            its line checked on the way back
  info      mem, ps and uptime

Every SAMPLE seconds (default 60) the machine is measured: memory in use,
the kernel's heap, processes, threads, channels, the handles each service
holds, and its clock against the host's. The run fails on:

  a stall   a line not run within 90 s (the CPUs' registers are logged)
  an end    a panic, a CPU exception, QEMU gone
  a restart a service ended and was started again by init - nothing here
            is meant to make one
  wrong data  a file or a network line that came back not as sent
  a leak    after the first quarter of the run (start-up's own growth), a
            measure that grew steadily: the heap by more than 512 KiB,
            memory in use by more than 16 MiB, channels by more than 8,
            any service's handles by more than 8; or processes left over

At the end the machine is switched off and the disk checked on the host
(`tfstool fsck`, and the killcheck files left on it). A report goes to
LOG.report (a table of the samples, then the verdict); exit 0 if it held.
"""
import argparse
import os
import random
import sys
import time

import taajmachine as tm

STALL_SECONDS = 90
# Services whose handles are watched for leaks: every running process
# that is not one of the soak's own short-lived programs.
TRANSIENT = {"hello", "ls", "primes", "write", "append", "cat", "wc", "rm", "killcheck", "tcpecho", "tcpsend"}


class Soak:
    def __init__(self, machine, seed, tfstool):
        self.m = machine
        self.rng = random.Random(seed)
        self.tfstool = tfstool
        self.step = 0
        self.problems = []
        self.samples = []
        self.counts = {"files": 0, "programs": 0, "network": 0, "info": 0}
        self.kept = []  # killcheck files left on the disk, for the host

    def expect(self, what, out, wanted):
        if wanted.encode() not in out:
            self.problems.append(f"step {self.step} ({what}): {wanted!r} not in what it said: {out[-300:]!r}")

    # ---- the load -------------------------------------------------------

    def files(self):
        n = self.step
        name = f"soak{n % 7}"
        self.m.run(f"write {name} first-{n}", STALL_SECONDS)
        self.m.run(f"append {name} second-{n}", STALL_SECONDS)
        out = self.m.run(f"cat {name}", STALL_SECONDS)
        self.expect("cat", out, f"first-{n}\nsecond-{n}")
        out = self.m.run(f"wc {name}", STALL_SECONDS)
        self.expect("wc", out, " 2 ")
        if self.rng.random() < 0.5:
            self.m.run(f"rm {name}", STALL_SECONDS)
        # killcheck's files: written, committed, read back.
        kset = "k" + "abcdefghij"[n % 10]
        out = self.m.run(f"with files killcheck write {kset} 3", STALL_SECONDS)
        self.expect("killcheck write", out, f"killcheck: acked {kset}2")
        written = set(tm.acked(out))
        out = self.m.run(f"with files killcheck check {kset} 3", STALL_SECONDS)
        self.expect("killcheck check", out, '"killcheck" exited with code 0')
        # Written again: the set's earlier files are this write's now (a
        # write that failed may have emptied them).
        self.kept = sorted({k for k in self.kept if not k.startswith(kset)} | written)
        self.counts["files"] += 1

    def programs(self):
        # (hello ends with 42 on purpose: its checks passed.)
        out = self.m.run("run hello", STALL_SECONDS)
        self.expect("hello", out, "the kernel refused all 5 bad pointers")
        self.m.run("ls", STALL_SECONDS)
        out = self.m.run("primes", STALL_SECONDS)
        self.expect("primes", out, "exited with code 0")
        self.counts["programs"] += 1

    def network(self):
        port = 7000 + self.step % 500
        word = f"soak-{self.step}"
        start = len(self.m.text())
        self.m.run(f"tcpecho {port} 1 &", STALL_SECONDS)
        if not self.m.wait_for(f"tcpecho: listening on port {port}".encode(), 30, since=start):
            self.problems.append(f"step {self.step}: tcpecho never listened on {port}")
            return
        out = self.m.run(f"tcpsend 127.0.0.1 {port} {word}", STALL_SECONDS)
        self.expect("tcpsend", out, f"| {word}")
        if not self.m.wait_for(b"bytes echoed", 30, since=start):
            self.problems.append(f"step {self.step}: tcpecho did not end its connection")
        self.counts["network"] += 1

    def sample(self, host_seconds):
        mem = tm.parse_mem(self.m.run("mem", STALL_SECONDS))
        ps = tm.parse_ps(self.m.run("ps", STALL_SECONDS))
        up = tm.parse_uptime(self.m.run("uptime", STALL_SECONDS))
        # The host's time as the line ran, not as the sample began.
        host_seconds = time.monotonic() - self.begin
        self.counts["info"] += 1
        if mem is None or ps is None or up is None:
            self.problems.append(f"step {self.step}: mem, ps or uptime said what was not understood")
            return
        running, processes, threads, channels = ps
        handles = {name: sum(h for _, h in entries) for name, entries in running.items() if name not in TRANSIENT}
        leftover = sorted(name for name in running if name in TRANSIENT)
        self.samples.append({
            "host": host_seconds, "guest": up, "used": mem[0], "free": mem[1], "heap": mem[2],
            "processes": processes, "threads": threads, "channels": channels, "handles": handles, "leftover": leftover,
        })

    # ---- the run ----------------------------------------------------------

    def go(self, minutes, sample_seconds):
        begin = self.begin = time.monotonic()
        end = begin + minutes * 60
        next_sample = begin
        loads = [self.files, self.programs, self.network]
        while time.monotonic() < end:
            # Space: the serial log grows about 12 KB a minute; past the
            # limit the run stops (a log that grows faster is a finding).
            size = os.path.getsize(self.m.log)
            if size > self.log_limit:
                self.problems.append(f"the serial log passed {self.log_limit >> 20} MiB ({size} bytes): stopped there")
                break
            if time.monotonic() >= next_sample:
                self.sample(time.monotonic() - begin)
                next_sample += sample_seconds
            self.step += 1
            self.rng.choice(loads)()
        self.sample(time.monotonic() - begin)

    def judge(self):
        text = self.m.text()
        if b"the file system is full" in text:
            self.problems.append("the disk filled: writes failed from then on (`grep -a 'file system is full'` the log)")
        restarts = [l.decode(errors="replace") for l in text.splitlines() if b"- restarting it" in l or b"could not restart" in l]
        for line in restarts:
            self.problems.append(f"a restart: {line}")
        if len(self.samples) < 3:
            self.problems.append("fewer than three samples: too short a run to judge leaks")
            return
        settled = self.samples[max(1, len(self.samples) // 4)]
        last = self.samples[-1]
        limits = {"heap": 512, "used": 16, "channels": 8}
        for key, limit in limits.items():
            grew = last[key] - settled[key]
            steady = all(b[key] >= a[key] for a, b in zip(self.samples[len(self.samples) // 4:], self.samples[len(self.samples) // 4 + 1:]))
            if grew > limit and steady:
                self.problems.append(f"a leak? {key} grew from {settled[key]} to {last[key]} and never fell")
        for name, count in last["handles"].items():
            before = settled["handles"].get(name)
            if before is not None and count - before > 8:
                self.problems.append(f"a leak? {name}'s handles grew from {before} to {count}")
        if last["leftover"]:
            self.problems.append(f"programs left running: {last['leftover']}")
        if last["processes"] > settled["processes"]:
            self.problems.append(f"processes: {settled['processes']} after start-up, {last['processes']} at the end")

    def report(self, path, stalled, wrong_disk):
        lines = ["host s  guest s  drift ppm  used MiB  free MiB  heap KiB  procs  threads  channels"]
        first = self.samples[0] if self.samples else None
        for s in self.samples:
            drift = 0.0
            if first and s["host"] > first["host"]:
                drift = ((s["guest"] - first["guest"]) / (s["host"] - first["host"]) - 1) * 1e6
            lines.append(f"{s['host']:6.0f}  {s['guest']:7.1f}  {drift:9.0f}  {s['used']:8}  {s['free']:8}  {s['heap']:8}  {s['processes']:5}  {s['threads']:7}  {s['channels']:8}")
        if self.samples:
            lines.append("handles at the end: " + ", ".join(f"{n} {h}" for n, h in sorted(self.samples[-1]["handles"].items())))
        lines.append(f"steps: {self.step} ({', '.join(f'{k} {v}' for k, v in self.counts.items())})")
        problems = self.problems + ([f"stall: {stalled}"] if stalled else []) + wrong_disk
        lines += [f"PROBLEM: {p}" for p in problems] or ["soak: held - no stall, restart, wrong data or leak"]
        with open(path, "w") as f:
            f.write("\n".join(lines) + "\n")
        print("\n".join(lines))
        return not problems


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("iso")
    parser.add_argument("disk")
    parser.add_argument("log")
    parser.add_argument("--minutes", type=float, default=10)
    parser.add_argument("--sample", type=float, default=60)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--lock")
    parser.add_argument("--tfstool", default="tools/tfstool-rs/target/release/tfstool")
    parser.add_argument("--memory", default="512M")
    parser.add_argument("--log-limit", type=int, default=64, help="MiB of serial log at most")
    a = parser.parse_args()

    machine = tm.Machine(a.iso, a.disk, a.log, memory=a.memory, lock=a.lock)
    soak = Soak(machine, a.seed, a.tfstool)
    soak.log_limit = a.log_limit << 20
    stalled = None
    try:
        machine.start()
        soak.go(a.minutes, a.sample)
        soak.judge()
        try:
            machine.run("poweroff", 60)
        except tm.Stall:
            pass  # a poweroff ends QEMU before its "ran" line
        deadline = time.monotonic() + 60
        while machine.alive() and time.monotonic() < deadline:
            time.sleep(0.2)
    except tm.Stall as stall:
        stalled = str(stall)
        with open(a.log + ".cpus", "w") as f:
            f.write(machine.registers())
    finally:
        machine.stop()
    wrong_disk = tm.check_image(a.tfstool, a.disk, soak.kept)
    held = soak.report(a.log + ".report", stalled, wrong_disk)
    if held:
        # Space: the disk image is kept only to look into a failure.
        os.remove(a.disk)
    return 0 if held else 1


if __name__ == "__main__":
    sys.exit(main())
