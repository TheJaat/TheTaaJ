# A boot as a chart: init's start times, and boot-timeline.py's chart, saved boots and self-test (boot-8, K259 step 1)

*Journal entry #NNN · MaK-WSL/boot (Track D of the MaK-WSL/sched session), 2026-12-10. On `boot-5`. Boot tests: for the night (the day rule: develop only).*

## What was asked

K259 (`docs/lanes.md`, `boot`; the user, 2026-12-09): boot in about a second. Its step 1 is to measure again: to the shell and to the desktop, by BIOS and by UEFI, with each service's start on the timeline, as a boot chart like `systemd-analyze plot`.

`boot-5` (K259 steps 1-2) already has much of that in `tools/boot-timeline.py`:
- UEFI and AArch64 boots;
- the milestones: loader, kernel, self-tests, "boot done", desktop (`[display] painted`), services, shell;
- medians over `--runs`;
- `make boot-timeline`;
- "when each program first spoke".

What it lacks is **each service's start on the timeline**: a program's first line is not when init started it, and many say nothing at once. It also lacks **the chart**.

This branch adds those two. It is stacked on `boot-5` because the tool and K259's row are there, not on `main`.

The coordinator's conditions:
- init.rs is changed by several unmerged branches (`boot-6`, `stop-1`, `k14-prt-2`, TheJat-WSL's `names255-2`): keep the hunk small and in one place, and check it with `git merge-tree`;
- the recording must cost nothing measurable: one clock read per launch.

## What was done

**init (`user/src/bin/init.rs`, 13 lines, one place):**
- Just before the `launch` closure: a buffer (`RefCell<Buffer<768>>`) and `stamp(name)`, which appends ` name@ms` from `taaj::monotonic_ns()`, in tenths of a millisecond.
- The first line of `launch` is `stamp(service.name)`: one clock read (one system call) per launch.
- After the `[init] started: ...; supervising` line: `stamp("end")`, then one more line:

  `[init] start times, ms since boot: registry@412.3 fs@415.0 ... end@501.2`

- A launch's length is the gap to the next stamp: init's part of the start, meaning the process made and the service's first answer where init waits for one.
- Restarts and starts on request (also through `launch`) add stamps after the line was printed. They are never shown, and cost one read each.
- The stamp is in `launch`, not in the start loop, because `k14-prt-2` rewrites that loop. In `launch`, its held drivers are stamped too.

**`tools/boot-timeline.py`**, added to `boot-5`'s version:
- **`--chart`**: the first boot as a chart, one row each:
  - "firmware and loader": QEMU's start to the kernel's first line;
  - "kernel": to "boot done";
  - each service init launched, placed by init's own clock: it starts with the kernel, so it is put on QEMU's time at "Hello from TheTaaJ!";
  - then the desktop, the services' line and the shell as moments, from `boot-5`'s milestones.
- **`--svg FILE`**: the same chart as a picture.
- **`--save FILE` / `--log FILE`**: keep a boot's stamped lines, and chart them again (with the milestones) without booting.
- **`--self-test`**: no QEMU; a made-up boot. It covers:
  - the saved lines read back;
  - init's line parsed, including a line cut short, which loses only its last mark;
  - the rows and their times;
  - a boot that never reached the kernel;
  - the text and SVG charts.

**`tools/ready-check.py`** runs the tools' self-tests (`SELF_TESTED`, so far `boot-timeline.py`; well under a second). So a change to init's line, or to the tool, shows up on the day, not in a night's chart.

## Merges

`git merge-tree` of this branch with each branch that changes init.rs:

| Branch | init.rs | tools/ |
|---|---|---|
| `boot-6` | clean | clean |
| `stop-1` | clean | clean |
| `k14-prt-2` | clean | clean |
| `names255-2` (TheJat-WSL) | clean | clean |
| `boot-7` | clean | clean |

The other conflicts `merge-tree` shows are not this branch's: the kernel pointer, `docs/who-does-what.md` and `docs/items/era-21.md`, which `boot-5` itself brings against branches made from a later `main`. They are resolved when `boot-5` merges.

## Bugs

1. **The first placement conflicted with `k14-prt-2`.** The stamp was first in init's start loop, right before `match launch(service)`. `k14-prt-2` replaces that match with its own `start(service)` closure, and `git merge-tree` showed a conflict in init.rs. Fix: the stamp moved to the first line of `launch`, which every start goes through, `k14-prt-2`'s held drivers too. Proof: the table above.
2. **First written on `main`, duplicating `boot-5`.** This branch began on `main` and rewrote `boot-timeline.py` with UEFI, `--until` for the desktop and its own phases. `boot-5`, not yet merged, already has those, and K259's row is only there. That came out when this branch's note for `lanes.md` found no K259 on `main`. Fix: the branch was made again on `boot-5`, and only what `boot-5` lacks was added to its version of the tool. Lesson: before starting an item, `git log --all -S<item>` for a branch that already began it.

## Not done

- **The measurements themselves**: they need boots, so they are for the night (below). Then come K259's steps 2-6.
- **The services' own readiness**: a launch ends when init has started it, not when the service says it is serving. A "ready" line from each service would be the services lane's (TheJat-WSL's), to agree first.

## How it was checked

With no boots (the day rule):
- init built for x86_64 and AArch64, with no warnings;
- `python3 -I tools/boot-timeline.py --self-test`: passed;
- `--log` on the self-test's sample with `--chart --svg`: the rows, times and milestones as expected;
- `git merge-tree` against the five branches, as above;
- `python3 tools/ready-check.py --full`.

Boot tests for the night, under the lock:
- `make boot64-test`, `make boot64-uefi-test`, `make power64-test` (it reads init's `started:` line), `make aarch64-test`;
- the measurements, written into this entry. Each run is three boots (`--runs 3`); the chart is of the first:
  - `python3 -I tools/boot-timeline.py build/image64.iso --accel kvm --runs 3 --quiet --chart --save build/k259-bios-kvm.txt --svg build/k259-bios-kvm.svg`
  - the same with `--uefi`, then with `--accel tcg`, then AArch64 (`--arch aarch64` with the kernel Image).

## Testing note

- `python3 -I tools/boot-timeline.py --self-test`: "boot-timeline: self-test passed" (also run by `tools/ready-check.py`).
- A boot's log has, after `[init] started: ...; supervising`, a line `[init] start times, ms since boot: NAME@MS ... end@MS`, one stamp per service started.
- `tools/boot-timeline.py IMAGE --chart` prints "the boot as a chart" with rows "firmware and loader", "kernel", "init starts NAME" and "shell".
