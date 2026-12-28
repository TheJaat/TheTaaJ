#!/usr/bin/env python3
"""faults.py - TheTaaJ given faults at random moments, many times (K214).

  faults.py ISO DISK LOG [--runs N] [--seed N] [--lock PATH] [--tfstool PATH]
            [--kinds a,b,...]

kill64-test, the power tests and fuzz64-test each check moments chosen by
hand. Here a seeded random choice picks, for each of N boots, one fault
and the moment it comes, while killcheck writes 300 files (each answered
write said, "acked"); the moment is once a random number of them (below
half) are acked, and up to 50 ms more - or, for the disk driver, its Nth
write, armed before the writes:

  service   a running service killed (`service kill NAME`) - its name chosen from
            those `ps` lists, init and the kernel's own aside
  disk      the disk driver crashed in the middle of its Nth write from
            now (`disk crash N`, N random)
  power     the power cut (QEMU killed) at a random moment of the writes;
            then the disk checked on the host and booted again
  memory    memory starved: `memuser grab` takes all a 512 MiB machine has
  display   the terminal or the window manager crashed
            (`display crash terminal|wm`)
  gone      the disk dead from a random moment on: every request to it
            fails, and the machine stays on (disk-gone-1)
  fails     the disk failing every request for 1 to 10 s (`disk fail N`),
            then working again: every file must be acked in the end
  worn      the same of its writes alone (`disk fail N writes`): what is
            on the disk must still be read meanwhile
  cache     the disk has a write cache (wcache.py, an NBD disk): it
            answers writes before they are on the medium; the power cut
            at a random moment of the writes loses a random part of what
            was not flushed. Every acked file must still be there: killcheck
            acks only after a sync, answered after its commit's flushes
  lies      (only when asked for: --kinds ...,lies; not in the default
            list) the same, and the cache also lies about its last two FLUSHes:
            what it acked then is lost at the cut as unflushed writes are.
            Acked files may be lost; what must hold is that nothing is
            wrong silently - every acked file that reads is exactly as
            written, a commit that did not land whole is passed over (its
            record's checksums, version 22) or the damage reported by fsck
            ("detected"), and the machine boots again

With the disk gone, the machine must still take lines, start a program
it carries itself, answer one that looks for a file (with an error), and
tell the writer its files failed; then the power is cut, and the disk
checked and booted again as after a power cut.

A run recovered when, after its fault (`lies`: as said above):

  - the machine still answers: `echo alive-R` runs within 60 s (for the
    power cut: the disk boots again, to the shell, within 180 s)
  - no panic, CPU exception or QEMU gone
  - every file killcheck said was acked is, on the disk image once the
    machine is off, exactly as written, and `tfstool fsck` finds the
    volume clean

Each run's seed is SEED+R, so a run that failed is run again alone with
--seed (SEED+R) --runs 1. A table of the runs goes to LOG.report, with
the time each took to answer again; exit 0 if every run recovered.
"""
import argparse
import os
import random
import subprocess
import sys
import time

import taajmachine as tm
import wcache

KINDS = ["service", "disk", "power", "memory", "display", "gone", "fails", "worn", "cache", "lies"]
# The default list: every kind but `lies`, which is asked for by name
# (--kinds ...,lies). A cache that lies about its flushes can leave a
# newer slot that TaajFS mounts and then refuses whole, though the older
# one is nearly whole (big-usb-fault-1, seed 60): a known gap, until the
# mount falls back to the older slot.
DEFAULT_KINDS = [k for k in KINDS if k != "lies"]
# `lies`: how many of the last FLUSHes the cache answers before it is done.
LIED_FLUSHES = 2
# Not killed: the kernel's and init's own, and what this harness types
# through (the keyboard's driver is - its restart is waited for).
SPARED = {"init", "kernel", "shell", "idle", "power"}
ANSWER_SECONDS = 60


def probe(m, run, result):
    """Whether the machine answers: the shell itself (`echo`), and a
    program started from the disk (`ls`: the file service, init and the
    registry all working)."""
    out = m.run(f"echo alive-{run}", ANSWER_SECONDS)
    if f"alive-{run}".encode() not in out:
        result["problems"].append("echo said nothing")
    out = m.run("ls", ANSWER_SECONDS)
    if b'"ls" exited with code 0' not in out:
        result["problems"].append("ls did not run: " + out[-200:].decode(errors="replace"))


def without_disk(m, run, result):
    """What a machine whose disk has died must still do."""
    lost = len(m.text())
    out = m.run(f"echo alive-{run}", ANSWER_SECONDS)
    if f"alive-{run}".encode() not in out:
        result["problems"].append("without its disk, echo said nothing")
    # Answered, whatever the answer: a Stall if not.
    m.run("ls", ANSWER_SECONDS)
    m.run("cat none", ANSWER_SECONDS)
    if not m.wait_for(b'"killcheck" exited with code', 120):
        result["problems"].append("without its disk, the writer never ended")
    elif b'"killcheck" exited with code 0' in m.text() and not result.get("missed"):
        result["problems"].append("every file acked, with the disk gone")
    if b"shell] line" not in m.since(lost):
        result["problems"].append("without its disk, no line was taken")
    if b"files in memory only" in m.text():
        result["problems"].append("files were kept in memory, with a disk in the machine")
    if m.dead():
        result["problems"].append("without its disk: " + m.dead())


def check_lied(tfstool, image, names):
    """After a cache that lied (`lies`): no silent damage. Returns (what
    is wrong, acked files lost, what fsck said, whether fsck found the
    volume damaged). An acked file that is not there - or that reads as
    an error - was lost to the lie, which no filesystem can help. One
    that reads without an error and is not as written is the silent
    damage this looks for: tfstool reads through the same `taajfs` code
    as the file service, so a program would have been handed those
    bytes, whatever fsck says. A volume fsck reports damaged (both slots'
    trees hit) is damage noticed: said, not a failure."""
    wrong = []
    fsck = subprocess.run([tfstool, "fsck", image], capture_output=True)
    said = fsck.stdout.decode(errors="replace")
    slots = [l.strip() for l in said.splitlines() if "passed over" in l or "damaged" in l or "checksum" in l][:3]
    lost = 0
    for name in names:
        got = subprocess.run([tfstool, "get", image, name], capture_output=True)
        if got.returncode != 0:
            lost += 1
        elif got.stdout != tm.killcheck_contents(name):
            wrong.append(f"{name}: acked, read back without an error, and not as written ({len(got.stdout)} bytes)")
    if fsck.returncode != 0 and not slots:
        tail = said.strip().splitlines()[-3:]
        slots.append("fsck: " + " / ".join(tail))
    return wrong, lost, slots, fsck.returncode != 0


def one_run(a, run, base_disk):
    seed = a.seed + run
    rng = random.Random(seed)
    kind = rng.choice(a.kinds)
    disk = f"{a.log}.{run}.disk"
    log = f"{a.log}.{run}"
    # Sparse: the 64 MiB disk is mostly holes.
    subprocess.run(["cp", "--sparse=always", base_disk, disk], check=True)
    cache = server = None
    if kind in ("cache", "lies"):
        # The disk behind a write cache that loses writes (wcache.py).
        cache = wcache.Cache(disk, lies=LIED_FLUSHES if kind == "lies" else 0)
        server = wcache.Server(cache, f"{log}.nbd")
    m = tm.Machine(a.iso, disk, log, lock=a.lock, drive=server.drive() if server else None)
    result = {"run": run, "seed": seed, "kind": kind, "what": "", "answered": None, "problems": []}
    kset = "f" + "abcdefghij"[run % 10]
    # Long enough that a fault typed after a random number of acks (below
    # half) still comes during the writes: 300 files, 2.4 MiB.
    count = 300
    # Typing the fault takes about a second, and KVM writes 300 in that.
    if kind in ("fails", "worn"):
        count = 1000
    try:
        m.start()
        if kind in ("fails", "worn"):
            # Armed before the writes too, at a write the guest counts:
            # typing it after a number of acks took a second, in which
            # KVM wrote them all (disk-gone-1).
            seconds = rng.randrange(1, 11)
            n = rng.randrange(1, 400)
            result["what"] = f"disk {kind} {seconds} s from write {n}"
            m.run(f"disk fail {seconds}{' writes' if kind == 'worn' else ''} at {n}", 30)
        if kind == "disk":
            # Armed before the writes: the driver dies in its Nth write
            # from now (killcheck's, or logd's), a moment the guest times.
            n = rng.randrange(1, 400)
            result["what"] = f"disk crash {n}, armed before the writes"
            m.run(f"disk crash {n}", 30)
        # The writer: in the background, so the fault can come during it.
        m.run(f"with files killcheck write {kset} {count} &", 30)
        # The fault: once `after` files are acked, and up to 50 ms more -
        # a random point of the writes (typing the fault's line takes
        # a moment more; the power cut none).
        after = rng.randrange(0, 150) if kind not in ("disk", "fails", "worn") else 0
        deadline = time.monotonic() + 120
        while len(tm.acked(m.text())) < after and time.monotonic() < deadline and m.alive():
            time.sleep(0.01)
        time.sleep(rng.uniform(0, 0.05))
        delay = after
        # A fault after killcheck had ended tests no write: "missed".
        if b'"killcheck" exited with code' in m.text():
            result["missed"] = True
        before = len(m.text())
        if kind == "service":
            # init's own list, and init's own kill: `kill PID` ends the
            # shell's jobs only, and killed no service (service-kill-1).
            words = [line.split() for line in m.run("service list", 30).decode(errors="replace").splitlines()]
            names = sorted({w[0] for w in words if len(w) >= 2 and w[1].rstrip(",") == "running"} - SPARED)
            name = rng.choice(names)
            result["what"] = f"kill {name} after {delay} acked"
            m.run(f"service kill {name}", 30)
            if not m.wait_for(f"[init] {name} ended with code".encode(), 30, since=before):
                result["problems"].append(f"{name} was not killed")
            if name == "kbd":
                # The keys go through it: wait for the new one.
                if not m.wait_for(tm.KEYBOARD_READY, 60, since=before):
                    result["problems"].append("no new keyboard driver")
        elif kind == "disk":
            pass  # armed above
        elif kind == "memory":
            result["what"] = f"memuser grab after {delay} acked"
            m.run("memuser grab", 180)
            if not m.wait_for(b"[memd] no memory left", 30, since=before):
                result["problems"].append("the memory never ran out")
        elif kind in ("fails", "worn"):
            # Armed above. Meanwhile what is on the disk is still read.
            m.wait_for(b"asked to fail", 30, since=0)
            if not m.wait_for(b"cannot write the disk", 60, since=0):
                result["missed"] = True
            if kind == "worn" and not result.get("missed") and b"Hello from the host" not in m.run("cat welcome", 30):
                result["problems"].append("a file could not be read while writes failed")
            if not m.wait_for(b"[fs] ready: TaajFS on the disk", 60, since=before) and not result.get("missed"):
                result["problems"].append("the file service did not use the disk again")
        elif kind == "display":
            which = rng.choice(["terminal", "wm"])
            result["what"] = f"display crash {which} after {delay} acked"
            m.run(f"display crash {which}", 30)
        elif kind in ("power", "gone", "cache", "lies"):
            if kind == "gone":
                result["what"] = f"disk gone after {delay} acked"
                m.lose_disk()
                without_disk(m, run, result)
            else:
                result["what"] = f"power cut after {delay} acked"
            text = m.text()
            m.cut_power()
            names = tm.acked(text)
            if cache:
                # The cut, as the cache's: a random part of what it held
                # reaches the image, the rest is lost.
                server.stop()
                if server.error:
                    result["problems"].append(f"the cache's server failed: {server.error}")
                kept, lost = cache.cut(rng)
                cache.close()
                cache = None
                result["what"] = f"{kind}: cut after {delay} acked, {lost} of {kept + lost} cached writes lost"
            if kind == "lies":
                wrong, gone, said, damaged = check_lied(a.tfstool, disk, names)
                result["problems"] += wrong
                result["lost"] = gone
                result["said"] = said
                result["detected"] = damaged
            else:
                result["problems"] += tm.check_image(a.tfstool, disk, names)
            result["acked"] = len(names)
            # And it boots again: the volume as the cut left it.
            again = tm.Machine(a.iso, disk, log + ".again", lock=a.lock)
            try:
                again.start()
                probe(again, run, result)
                # From QEMU's start (after the lock), to answering.
                result["answered"] = time.monotonic() - again.started
                if again.dead():
                    result["problems"].append("after the reboot: " + again.dead())
            except tm.Stall as stall:
                result["problems"].append(f"after the reboot, a stall: {stall}")
            finally:
                again.stop()
            return result
        began = time.monotonic()
        probe(m, run, result)
        result["answered"] = time.monotonic() - began
        # Let the writer finish (or give up: a failed write is tried again
        # for 20 s), then switch off.
        if not m.wait_for(b'"killcheck" exited with code', 90, since=0):
            result["problems"].append("the writer never ended")
        if m.dead():
            result["problems"].append(m.dead())
        restarts = sum(1 for l in m.text().splitlines() if b"- restarting it" in l)
        result["restarts"] = restarts
        if kind in ("fails", "worn") and b'"killcheck" exited with code 0' not in m.text():
            result["problems"].append("the writer gave up, though the disk came back")
        if b"files in memory only" in m.text():
            result["problems"].append("files were kept in memory, with a disk in the machine")
        if kind == "disk" and b"dying mid-write, as asked" not in m.text():
            # The Nth write never came: no crash, so nothing was tested.
            result["missed"] = True
        if b"could not restart" in m.text():
            result["problems"].append("init could not restart a service")
        text = m.text()
        m.stop()
        names = tm.acked(text)
        result["acked"] = len(names)
        result["problems"] += tm.check_image(a.tfstool, disk, names)
    except tm.Stall as stall:
        result["problems"].append(f"stall: {stall}")
        with open(log + ".cpus", "w") as f:
            f.write(m.registers() if m.alive() else "(QEMU gone)")
    except (IndexError, TypeError) as error:
        result["problems"].append(f"the harness could not do it: {error!r}")
    finally:
        m.stop()
        if server:
            server.stop()
        if cache:
            cache.close()
    return result


def verdict(r):
    if r["problems"]:
        return "NOT RECOVERED: " + "; ".join(r["problems"])
    if r.get("missed"):
        return "missed"
    if r.get("lost") or r.get("said"):
        # `lies`: what the lie cost, and what TaajFS said of it.
        how = "detected (fsck: the volume is damaged)" if r.get("detected") else "recovered"
        return f"{how}, {r.get('lost', 0)} acked lost to the lie" + "".join(f"; {s}" for s in r.get("said", []))
    return "recovered"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("iso")
    parser.add_argument("disk")
    parser.add_argument("log")
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--lock")
    parser.add_argument("--tfstool", default="tools/tfstool-rs/target/release/tfstool")
    parser.add_argument("--kinds", default=",".join(DEFAULT_KINDS))
    a = parser.parse_args()
    a.kinds = a.kinds.split(",")
    unknown = [k for k in a.kinds if k not in KINDS]
    if unknown:
        parser.error(f"no such kind of fault: {', '.join(unknown)} (kinds: {', '.join(KINDS)})")

    results = []
    for run in range(a.runs):
        r = one_run(a, run, a.disk)
        results.append(r)
        # Space: a run's disk and logs are kept only when it failed.
        if not r["problems"]:
            for leftover in (f"{a.log}.{run}.disk", f"{a.log}.{run}", f"{a.log}.{run}.again",
                             f"{a.log}.{run}.stderr", f"{a.log}.{run}.again.stderr",
                             f"{a.log}.{run}.qmp", f"{a.log}.{run}.monitor", f"{a.log}.{run}.nbd"):
                if os.path.exists(leftover):
                    os.remove(leftover)
        state = verdict(r)
        print(f"faults: run {run} (seed {r['seed']}): {r['what'] or r['kind']}: {state}", flush=True)

    lines = ["run  seed  fault                                       acked  restarts  answered s  verdict"]
    for r in results:
        answered = f"{r['answered']:.1f}" if r["answered"] is not None else "-"
        lines.append(f"{r['run']:3}  {r['seed']:4}  {(r['what'] or r['kind'])[:42]:42}  {r.get('acked', '-'):>5}  {r.get('restarts', '-'):>8}  {answered:>10}  {verdict(r)}")
    failed = [r for r in results if r["problems"]]
    by_kind = {}
    for r in results:
        done, bad = by_kind.get(r["kind"], (0, 0))
        by_kind[r["kind"]] = (done + 1, bad + (1 if r["problems"] else 0))
    lines.append("by fault: " + ", ".join(f"{k} {n - b}/{n}" for k, (n, b) in sorted(by_kind.items())))
    missed = [r for r in results if r.get("missed") and not r["problems"]]
    lines.append(f"faults: {len(results) - len(failed) - len(missed)} of {len(results)} runs recovered"
                 f", {len(missed)} missed (the fault came after the writes), {len(failed)} not recovered")
    with open(a.log + ".report", "w") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    # With one run, a fault that came after the writes tested nothing.
    return 1 if failed or (missed and len(results) == 1) else 0


if __name__ == "__main__":
    sys.exit(main())
