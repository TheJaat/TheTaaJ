#!/usr/bin/env python3
"""soak.py - TheTaaJ under a steady load for a long time (K213).

  soak.py ISO DISK LOG [--minutes N] [--sample SECONDS] [--seed N] [--lock PATH]
          [--tfstool PATH] [--faults SECONDS]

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

With --faults SECONDS (soak-faults-1) the machine is also hurt, every
SECONDS on average, at a random moment while killcheck writes 40 files
and tcpecho listens:

  a running service killed, or restarted by `service restart`
  the disk's driver crashed in its Nth write from now, or stalled
  the file service stalled; the registry, the window manager or the
  terminal crashed
  init started again, or hung until keeper ends it
  memory starved (three `memuser grab`, which memd ends)
  the power cut: the disk checked here, and the machine booted again

After each, within 90 s: the shell answers and `ls` runs; every service
that ran before runs again; all 40 files were written and read back as
written; the listener is there still and takes a connection. A restart
is then no failure by itself - but one that nobody caused is, and so is
a service init gave up on. The report says what each fault took.

At the end the machine is switched off and the disk checked on the host
(`tfstool fsck`, and the killcheck files left on it). A report goes to
LOG.report (a table of the samples, then the verdict); exit 0 if it held.
"""
import argparse
import gzip
import os
import random
import shutil
import sys
import time

import taajmachine as tm

STALL_SECONDS = 90
# Services whose handles are watched for leaks: every running process
# that is not one of the soak's own short-lived programs.
TRANSIENT = {"hello", "ls", "primes", "write", "append", "cat", "wc", "rm", "killcheck", "tcpecho", "tcpsend",
             "bigmem", "memuser", "service", "kill", "disk"}
# Not killed: init's own ways to hang and end are faults of their own,
# keeper is the first process (its end is the machine's), and the shell
# is what this types at.
SPARED = {"keeper", "init", "shell", "kernel", "idle", "power"}
RECOVER_SECONDS = 90
# What the log says once a fault has happened, by its kind. A fault that
# did not is a problem of its own: the first two runs "killed" services
# with `kill PID`, which the shell refused, and starved nothing with
# `bigmem big` - and held.
EVIDENCE = {"kill": "[init] {} ended with code", "restart": "[init] started {}, when asked", "disk crash": "dying mid-write",
            "disk stall": "has not answered for", "fs stall": "[init] fs has not answered for", "registry": "[init] registry ended with code",
            "wm": "[init] wm ended with code", "terminal": "[init] term ended with code", "init restart": "[keeper] init ended",
            "init hang": "[keeper] init does not answer", "memory": "[memd] no memory left"}
# Each kind of fault, and how often it comes against the others.
FAULTS = {"kill": 8, "restart": 2, "disk crash": 4, "disk stall": 1, "fs stall": 1, "registry": 1, "wm": 1, "terminal": 1,
          "init restart": 1, "init hang": 1, "memory": 1, "power": 1}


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
        # With faults: each one done (what, seconds to recover, restarts),
        # the services that ran before the first, and where in the log
        # the machine was last well.
        self.faults = []
        self.every = None
        self.next_fault = None
        self.running = None
        self.calm = 0
        self.boot = 0
        self.kinds = dict(FAULTS)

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
            "boot": self.boot, "host": host_seconds, "guest": up, "used": mem[0], "free": mem[1], "heap": mem[2],
            "processes": processes, "threads": threads, "channels": channels, "handles": handles, "leftover": leftover,
        })

    # ---- the faults -------------------------------------------------------

    def services(self):
        """The services init says are running."""
        out = self.m.run("service list", STALL_SECONDS).decode(errors="replace")
        words = [line.split() for line in out.splitlines()]
        # "term running", and "fs running, restarted once, watched".
        return {w[0] for w in words if len(w) >= 2 and w[1].rstrip(",") == "running"}

    def unasked(self):
        """Restarts since the last fault was over: nobody asked for them."""
        for line in self.m.since(self.calm).splitlines():
            if b"- restarting it" in line or b"- starting it again" in line or b"giving up" in line:
                self.problems.append(f"a restart nobody caused: {line.decode(errors='replace')}")

    def schedule(self):
        self.next_fault = time.monotonic() + self.every * self.rng.uniform(0.5, 1.5)

    def hurt(self, kind):
        """Does one fault; returns what it was."""
        run = self.m.run
        if kind in ("kill", "restart"):
            # init's own list: what is a service, by its name. Only what
            # can be: the registry is not restarted when asked.
            names = sorted(self.services() - SPARED - ({"registry"} if kind == "restart" else set()))
            name = self.rng.choice(names)
            before = self.m.size()
            if kind == "kill":
                self.m.type_line(f"service kill {name}")
            else:
                self.m.type_line(f"service restart {name}")
            if name == "kbd" and not self.m.wait_for(tm.KEYBOARD_READY, RECOVER_SECONDS, since=before):
                self.problems.append(f"step {self.step}: no new keyboard driver")
            return f"{kind} {name}"
        if kind == "disk crash":
            n = self.rng.randrange(1, 40)
            start = self.m.size()
            self.m.type_line(f"disk crash {n}")
            # It dies in that write, whenever it comes: the writer may be
            # done first, and the fault then fell in a later step (the
            # first run). Writes, then, until it has.
            end = time.monotonic() + 60
            while b"dying mid-write" not in self.m.since(start):
                if time.monotonic() > end:
                    self.problems.append(f"step {self.step}: the disk's driver never died of disk crash {n}")
                    break
                try:
                    self.m.run("write soakd x", 20)
                except tm.Stall:
                    break  # `recover` sees to it
            return f"disk crash {n}"
        if kind == "power":
            self.m.cut_power()
            return "power cut"
        line = {"disk stall": "disk stall 6", "fs stall": "fs stall 6", "registry": "registry crash", "wm": "display crash wm",
                "terminal": "display crash terminal", "init restart": "service restart init", "init hang": "service stall init",
                "memory": "memuser grab"}[kind]
        if kind == "memory":
            # Three at once: memory is gone again as soon as one has ended.
            self.m.run("memuser grab &", STALL_SECONDS)
            self.m.run("memuser grab &", STALL_SECONDS)
        self.m.type_line(line)
        return line

    def recover(self):
        """Until the shell answers and a program runs; False if not in
        time. Keys typed while their driver or the terminal was away are
        lost: what is left of a line is thrown away with Ctrl+C."""
        deadline = time.monotonic() + RECOVER_SECONDS
        while time.monotonic() < deadline:
            try:
                word = f"alive-{self.step}-{len(self.faults)}"
                if word.encode() in self.m.run(f"echo {word}", 20) and b'"ls" exited with code 0' in self.m.run("ls", 60):
                    return True
            except tm.Stall:
                if self.m.dead():
                    raise
                self.m.press("ctrl-c")
            time.sleep(0.5)
        return False

    def fault(self):
        self.unasked()
        n = len(self.faults)
        kinds = [k for k in self.kinds for _ in range(self.kinds[k])]
        kind = self.rng.choice(kinds)
        kset, port = "x" + "abcdefghij"[n % 10], 8000 + n % 500
        start = self.m.size()
        self.m.run(f"tcpecho {port} 1 &", STALL_SECONDS)
        if not self.m.wait_for(f"tcpecho: listening on port {port}".encode(), 30, since=start):
            self.problems.append(f"step {self.step}: tcpecho never listened on {port}")
        self.kept = [k for k in self.kept if not k.startswith(kset)]
        self.m.run(f"with files killcheck write {kset} 40 &", STALL_SECONDS)
        after = self.rng.randrange(0, 30)
        waited = time.monotonic() + 60
        while len(tm.acked(self.m.since(start))) < after and time.monotonic() < waited and self.m.alive():
            time.sleep(0.01)
        time.sleep(self.rng.uniform(0, 0.05))
        hurt_at = self.m.size()
        what = self.hurt(kind)
        began = time.monotonic()
        if kind == "power":
            written = [name for name in tm.acked(self.m.since(start)) if name.startswith(kset)]
            self.kept = sorted(set(self.kept) | set(written))
            self.problems += [f"after a power cut: {p}" for p in tm.check_image(self.tfstool, self.m.disk, self.kept)]
            old, self.boot = self.m.log, self.boot + 1
            self.m.log = f"{self.log}.{self.boot}"
            self.m.start()
            began = self.m.started
            if not self.problems:
                # The log packed, not deleted: it is the proof of what its
                # faults did (a tenth of its size).
                if old != self.log:
                    with open(old, "rb") as whole, gzip.open(old + ".gz", "wb") as packed:
                        shutil.copyfileobj(whole, packed)
                for path in (old, old + ".qmp", old + ".monitor", old + ".stderr"):
                    if path != self.log and os.path.exists(path):
                        os.remove(path)
            start = 0
        where = f"step {self.step}, after {what}"
        if not self.recover():
            self.problems.append(f"{where}: the machine did not answer within {RECOVER_SECONDS} s")
            raise tm.Stall(f"{where}: no answer")
        took = time.monotonic() - began
        if kind != "power":
            if not self.m.wait_for(b'"killcheck" exited with code', RECOVER_SECONDS, since=start):
                self.problems.append(f"{where}: the writer never ended")
            written = {name for name in tm.acked(self.m.since(start)) if name.startswith(kset)}
            if len(written) != 40:
                self.problems.append(f"{where}: {len(written)} of 40 files written")
            self.kept = sorted(set(self.kept) | written)
            out = self.m.run(f"with files killcheck check {kset} 40", STALL_SECONDS)
            self.expect(f"{what}, then killcheck check", out, '"killcheck" exited with code 0')
            word = f"after-{n}"
            out = self.m.run(f"tcpsend 127.0.0.1 {port} {word}", STALL_SECONDS)
            self.expect(f"{what}, then tcpsend to the listener from before it", out, f"| {word}")
        # It did happen: else nothing was tested.
        if kind in EVIDENCE and not self.m.wait_for(EVIDENCE[kind].format(what.split()[-1]).encode(), RECOVER_SECONDS, since=hurt_at):
            self.problems.append(f"{where}: the fault never happened")
        # Everything that ran runs again: a service takes a moment.
        missing = self.running
        patience = time.monotonic() + 30
        while missing and time.monotonic() < patience:
            missing = self.running - self.services()
            if missing:
                time.sleep(1)
        if missing:
            self.problems.append(f"{where}: not running again: {', '.join(sorted(missing))}")
        said = self.m.since(start)
        restarts = sum(1 for l in said.splitlines() if b"- restarting it" in l or b"- starting it again" in l)
        for l in said.splitlines():
            if b"giving up" in l or b"could not restart" in l:
                self.problems.append(f"{where}: {l.decode(errors='replace')}")
        self.faults.append((what, took, restarts))
        print(f"soak: fault {n + 1}: {what}: answered after {took:.1f} s, {restarts} restarts, {len(self.problems)} problems so far", flush=True)
        self.calm = self.m.size()

    # ---- the run ----------------------------------------------------------

    def go(self, minutes, sample_seconds):
        begin = self.begin = time.monotonic()
        end = begin + minutes * 60
        next_sample = begin
        loads = [self.files, self.programs, self.network]
        if self.every:
            self.running = self.services()
            self.calm = self.m.size()
            self.schedule()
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
            if self.every and time.monotonic() >= self.next_fault:
                self.fault()
                self.schedule()
            self.rng.choice(loads)()
        if self.every:
            self.unasked()
        self.sample(time.monotonic() - begin)

    def judge(self):
        text = self.m.text()
        if b"the file system is full" in text:
            self.problems.append("the disk filled: writes failed from then on (`grep -a 'file system is full'` the log)")
        restarts = [l.decode(errors="replace") for l in text.splitlines() if b"- restarting it" in l or b"could not restart" in l]
        for line in restarts if not self.every else []:
            self.problems.append(f"a restart: {line}")
        if len(self.samples) < 3:
            self.problems.append("fewer than three samples: too short a run to judge leaks")
        # Each boot by itself: a power cut starts the machine's count again.
        for boot in range(self.boot + 1):
            samples = [s for s in self.samples if s["boot"] == boot]
            if len(samples) >= 3:
                self.judge_leaks(samples)
        if self.samples and self.samples[-1]["leftover"]:
            self.problems.append(f"programs left running: {self.samples[-1]['leftover']}")

    def judge_leaks(self, samples):
        settled = samples[max(1, len(samples) // 4)]
        last = samples[-1]
        limits = {"heap": 512, "used": 16, "channels": 8}
        for key, limit in limits.items():
            grew = last[key] - settled[key]
            steady = all(b[key] >= a[key] for a, b in zip(samples[len(samples) // 4:], samples[len(samples) // 4 + 1:]))
            if grew > limit and steady:
                self.problems.append(f"a leak? {key} grew from {settled[key]} to {last[key]} and never fell")
        for name, count in last["handles"].items():
            before = settled["handles"].get(name)
            if before is not None and count - before > 8:
                self.problems.append(f"a leak? {name}'s handles grew from {before} to {count}")
        if last["processes"] > settled["processes"]:
            self.problems.append(f"processes: {settled['processes']} after start-up, {last['processes']} at the end")

    def report(self, path, stalled, wrong_disk):
        lines = ["host s  guest s  drift ppm  used MiB  free MiB  heap KiB  procs  threads  channels"]
        first = None
        for s in self.samples:
            if first is None or s["boot"] != first["boot"]:
                first = s
            drift = 0.0
            if first and s["host"] > first["host"]:
                drift = ((s["guest"] - first["guest"]) / (s["host"] - first["host"]) - 1) * 1e6
            lines.append(f"{s['host']:6.0f}  {s['guest']:7.1f}  {drift:9.0f}  {s['used']:8}  {s['free']:8}  {s['heap']:8}  {s['processes']:5}  {s['threads']:7}  {s['channels']:8}")
        if self.samples:
            lines.append("handles at the end: " + ", ".join(f"{n} {h}" for n, h in sorted(self.samples[-1]["handles"].items())))
        lines.append(f"steps: {self.step} ({', '.join(f'{k} {v}' for k, v in self.counts.items())})")
        if self.faults:
            lines.append("fault                       times  longest s  restarts")
            kinds = {}
            for what, took, restarts in self.faults:
                key = " ".join(w for w in what.split() if not w.isdigit())
                kinds.setdefault(key, []).append((took, restarts))
            for key, done in sorted(kinds.items()):
                lines.append(f"{key:26}  {len(done):5}  {max(t for t, _ in done):9.1f}  {sum(r for _, r in done):8}")
            lines.append(f"faults: {len(self.faults)}, {self.boot} of them power cuts")
        problems = self.problems + ([f"stall: {stalled}"] if stalled else []) + wrong_disk
        lines += [f"PROBLEM: {p}" for p in problems] or ["soak: held - every fault recovered from, nothing lost, no leak" if self.faults else "soak: held - no stall, restart, wrong data or leak"]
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
    parser.add_argument("--faults", type=float, help="seconds between faults, on average (none without it)")
    parser.add_argument("--kinds", help="only these faults, separated by commas")
    parser.add_argument("--memory", default="512M")
    parser.add_argument("--log-limit", type=int, default=64, help="MiB of serial log at most")
    a = parser.parse_args()

    machine = tm.Machine(a.iso, a.disk, a.log, memory=a.memory, lock=a.lock)
    soak = Soak(machine, a.seed, a.tfstool)
    soak.log_limit = a.log_limit << 20
    soak.log, soak.every = a.log, a.faults
    if a.kinds:
        soak.kinds = {kind: soak.kinds[kind] for kind in a.kinds.split(",")}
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
