# 19. Testing and workflow

This chapter is about how TheTaaJ is tested and how its work moves from an idea to `main`: the layers of tests (host unit tests, boot tests that type at the shell, the whole `make test64`), running QEMU at full speed with KVM, hunting and fixing flaky tests, Miri, the coverage floor, the two fuzzers, `unsafe-check`, Tier 1 on both CPUs, a clean build in a container, then the workflow: CI with its own runner, night tests, the merge script and the numbers given at merge, the journal and the work list, lanes and machines, and the checks a branch passes before its night. Read [01-overview](01-overview.md) first for the repositories and the project's shape, and [18-observability-and-debugging](18-observability-and-debugging.md) for the logs and reports the tests read. Chapter [17-aarch64-and-portability](17-aarch64-and-portability.md) explains why every test has two CPUs to run on, and [13-toolchains-and-self-hosting](13-toolchains-and-self-hosting.md) why some builds take hours.

## A map of the chapter

```
                           how long         where it runs              what it catches
 -------------------------------------------------------------------------------------------------
 host unit tests          seconds           the build machine          logic: parsers, formats, rings
   + Miri                 minutes-hour      the build machine          undefined behaviour in unsafe code
   + coverage floor       ~20 s             the build machine          tests that quietly stopped testing
   + libFuzzer            1 min per target  the build machine          parsers that panic on bad input
 unsafe-check             a minute          the build machine          an `unsafe` with no reason given
 one boot test            ~1 min            QEMU, x86_64 or AArch64    the real kernel, real programs
 make test64              ~25 min           QEMU, ~126 parts           everything, together
 night test               a night           a runner, branch by branch the whole test64 on exactly what merges
 CI (--all)               continuous        a runner, every branch     main and every unmerged branch
 clean build              ~35 min           a fresh container          a setup that only works on one machine
```

Two ideas run through all of it:

1. **Test what will be merged, all of it.** A branch merges only after the whole `make test64` passed on the branch with `main` merged in. Every shortcut (one part, `test64-again`) is for the work before that, never for the decision to merge.
2. **A test that fails without a bug is a bug.** A flaky test costs a full run every time it fails and teaches people to ignore failures. Each one found is fixed at its cause, in the test or the kernel, and written down.

---

## 1. Tests in layers: host unit tests

### The idea

A **unit test** checks one small piece of code in isolation: call a function with known input, compare the output with the expected one. Unit tests are fast (milliseconds) and say exactly what broke. Their limit is that they test pieces, not the system: a kernel's page tables, interrupts and threads cannot run as an ordinary program on the build machine.

The usual way around this in a kernel is to **separate logic from mechanism**. The code that decides (parse this ELF file, format this crash record, walk this ring) is written as pure functions over plain data - byte slices, numbers, closures. The code that touches hardware (write CR3, send an interrupt) stays thin. The pure part can then be compiled for the build machine (the **host**) and tested there.

Rust supports this directly. A function marked `#[test]` is compiled only when testing; a module marked `#[cfg(test)]` exists only in the test build; `cargo test` builds the crate for the host with the standard library, runs every `#[test]` function, and reports each.

### An analogy

Testing a car's parts on a bench before assembling the car: the engine on a dynamometer, the brakes on a rig. Bench tests are quick and precise, and when the brakes fail on the rig you know it was the brakes. What a bench cannot show is whether the parts work together on a real road - that is the boot test's job (section 2). The analogy is imperfect in one way: a car's parts are physically separate, but TheTaaJ's "bench" parts and "road" parts are the same source code, compiled twice.

### How TheTaaJ does it

The kernel is split into a binary (`main.rs`, the hardware side) and a library (`lib.rs`) holding everything that can be tested on the host: the symbol walk, the crash record, the crash report, the gdb protocol, the scheduler's choices, the ELF reader, and much more. Shared formats live in `kernel/abi`, a crate both the kernel and programs use. The `make kernel64-test` target runs them all, crate by crate:

`Makefile:1625-1640`
```make
kernel64-test:
	cd $(KERNEL64_DIR) && cargo test --lib --target $(HOST_TRIPLE)
	cd kernel/abi && cargo test
	cd input && cargo test
	cd lineedit && cargo test
	cd console && cargo test
	cd script && cargo test
	cd heap && cargo test
	cd fileserver && cargo test
	cd registry && cargo test
	cd taajfs && cargo test
	cd virtio && cargo test
	cd ahci && cargo test
	cd nvme && cargo test
	cd acpi && cargo test
	cd e1000 && cargo test
	# ...
```

The kernel's line needs `--lib` (only the library: the binary is the bare-metal part) and `--target $(HOST_TRIPLE)` (the kernel's own `.cargo/config.toml` names a bare-metal target by default; the tests need the host's).

A typical test, from the trace rings of chapter [18](18-observability-and-debugging.md). It recreates, on the host, the exact moment a bug happened in the kernel: an interrupt's event finished before the event it interrupted.

`kernel/abi/src/trace.rs:586-608`
```rust
    #[test]
    fn an_event_being_written_is_read_next_time_not_lost() {
        // Read in the middle: number 1 (the interrupt's) is finished, so
        // `written` says 2, but number 0 is not.
        let mut m = memory(1, 16);
        let kernel = unsafe { Trace::create(m.as_mut_ptr().cast(), m.len() * 8, 1) }.unwrap();
        kernel.put(0, 1, 20, kind::INTERRUPT, 0, 32);
        let mut from = [0];
        let mut got = Vec::new();
        assert_eq!(kernel.read(&mut from, |e| got.push(e.number)), 0);
        assert_eq!((got.len(), from), (0, [0]));
        // Finished: both come, in order, and nothing was lost.
        kernel.put(0, 0, 10, kind::SYSCALL, 3, 1);
        assert_eq!(kernel.read(&mut from, |e| got.push(e.number)), 0);
        assert_eq!((got, from), (std::vec![0, 1], [2]));
        // A slot the ring came round past while unread is still lost.
        for n in 2..40 {
            kernel.put(0, n, n, kind::SWITCH, 1, n);
        }
        let mut late = Vec::new();
        assert_eq!(kernel.read(&mut from, |e| late.push(e.number)), 22);
        assert_eq!(late, (24..40).collect::<Vec<_>>());
    }
```

`assert_eq!(a, b)` panics, failing the test, if `a != b`, printing both. The ring lives in an ordinary `Vec` here (`memory(1, 16)`); in the kernel it lives in pages shared with a program. The same code is tested either way. The project's rule ("Before merging" in `docs/who-does-what.md`) is that a bug fix comes with a test that fails without the fix, as this one does.

Pure code that normally talks to the kernel is made testable by being **generic over a trait**: `/proc`'s store takes any `Source` of numbers, and the tests pass one with made-up numbers. Closures do the same job in smaller places: the backtrace walk takes a `read` closure, which the host test backs with a map.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where kernel logic lives | A library tested on the host, the binary kept thin | Testing only by booting: a boot takes a minute and says "something failed" rather than which function (inferred from the project's layout) |
| Shared formats | `kernel/abi`, one crate for kernel and programs | A copy on each side: the two would drift (inferred; chapter [06](06-processes-and-system-calls.md)) |
| A bug fix | With a test that fails without it | A fix alone: the same bug can come back unnoticed (rule "Tests" in "Before merging") |

### See it work

On the host, from the root of TheTaaJ (seconds per crate):

```
cd kernel/abi && cargo test trace
```

runs the five trace tests and ends `test result: ok. 5 passed`. All of them: `make kernel64-test` (a few minutes, mostly compiling).

### Read more

- [137 Coverage of the host tests, and a floor that only rises](../docs/journal/137-coverage.md)
- [104 Tests at full speed](../docs/journal/104-tests-at-full-speed.md)

---

## 2. Boot tests that type at the shell

### The idea

An **integration test** (or **end-to-end test**) runs the real system and checks what it does as a whole. For an operating system that means booting it - here, in **QEMU**, an emulator that can pretend to be a PC or an AArch64 board - and watching its output.

Three problems come with booting in a test:

- **Input.** Many behaviours only happen when someone types. The test must type, as a person would.
- **When is it done?** A kernel never exits. The test must decide from the output when to stop.
- **Timing.** A boot on a busy machine is slow. A test that says "fail after 20 seconds" fails on a loaded machine for no fault of the kernel's. The better limit counts **silence**: fail only if nothing new has been said for that long.

Typing raises a fourth, subtler problem: typing faster than the system reads. If the test types the next line before the shell has finished the last, keys may go to the wrong program, or a check may look for output that has not come yet. The test must **wait for the right thing**: not "a line ran", but "*this* line ran".

### An analogy

A tester sitting at the machine with a script: "type `log -s hello`, press Enter, wait until it has answered, type the next". A careless tester types ahead, and if the computer is slow today, the keys end up somewhere else. A careful one watches for the answer to the exact command just typed - which is what TheTaaJ's typer learned to do. The analogy breaks where the tester is a script: it cannot "see" the answer, only search the serial log for a line the shell writes about each command it ran.

### How TheTaaJ does it

**`qemu-boot.sh`** boots a kernel headless, with its serial output in a log file, and types `KEYS` through QEMU's monitor. Its usage describes the language of `KEYS`:

`kernel/kernel64/scripts/qemu-boot.sh:26-43`
```sh
#   KEYS       QEMU key names to type once the keyboard driver is ready,
#              through QEMU's monitor (`sendkey`) - e.g. "shift-h i ret".
#              A "/" waits until a new keyboard driver is ready (after a
#              crash and restart) before typing on. A "~" waits until
#              the shell has run the line just entered - for ten
#              seconds at most; "~~" waits up to ninety, for a line that
#              is meant to take a while. The script then waits
#              for the shell to echo a line. A token starting with "!"
#              is a monitor command, its commas standing for spaces:
#              "!mouse_move,100,50" moves the PS/2 mouse, and
#              "!mouse_button,1" holds its left button down (0 lets go).
#              A "+" in one stands for a comma, for the options a
#              command takes after its first word:
#              "!device_add,usb-kbd+bus=xhci.0+port=1.3+id=k" (K2).
#              "see:TEXT" waits (ten seconds at most) until TEXT is in
#              the log, its commas standing for spaces - for something
#              a program says when it is ready for the next key.
#              "see~~:TEXT" waits up to ninety seconds.
```

A test script writes its keys with a helper, `keys`, that turns text into QEMU's key names (`key-names.py`: `ls` becomes `l s`, a space `spc`, `&` `shift-7`). The `top` test is typical:

`kernel/kernel64/scripts/top-test.sh:31-35`
```sh
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }

[ -f "$DISK" ] || fail "no test disk at $DISK"
echo "Booting $ARCH for top (log: $LOG)..."
STEPS="$(keys 'forever spin &') ret ~ $(keys 'top -n 2') ret ~~ $(keys 'top -x') ret ~"
```

So the boot types `forever spin &`, Enter, waits until that line ran; `top -n 2`, Enter, waits up to ninety seconds; `top -x`, Enter, waits. After the boot, the script greps the log for what must be there.

**Waiting for the right line** (entry 109). The shell writes `[shell] ran "TEXT"` for each line it runs. A first version of `~` counted those lines: one more than before Enter meant "it ran". Under emulation the shell falls behind the typing, and the "ran" of the line *before* arrived after the next Enter - so the typer went on too early. `typed_line.py` now works out, from the keys, the exact text the shell will log (taking the display's keyboard layout into account), and `has_run` waits for that line:

`kernel/kernel64/scripts/qemu-boot.sh:293-312`
```sh
        has_run() {
            ticks=$1
            # A line that ends the machine (poweroff, reboot) has run when
            # QEMU is gone: the shell's "ran" line never comes. Waited for
            # as the others were, it cost every such boot test 10 s and a
            # false "did not run" (and nc's complaints at a monitor that
            # was no longer there).
            if [ -n "$last" ]; then
                while [ "$(grep -acF -- "$last" "$LOG")" -le "$last_before" ] && [ $ticks -gt 0 ] && kill -0 $qemu 2>/dev/null; do
                    sleep 0.1
                    ticks=$((ticks - 1))
                done
            else
                while [ "$(grep -c '\[shell\] ran' "$LOG")" -le "$ran_before" ] && [ $ticks -gt 0 ] && kill -0 $qemu 2>/dev/null; do
                    sleep 0.1
                    ticks=$((ticks - 1))
                done
            fi
            [ $ticks -gt 0 ]
        }
```

`kill -0 $qemu` sends no signal; it only asks "is that process still there?". The `else` branch is the old count, used for keys that are not plain text (arrows, function keys).

**When the boot is done**, and the silence limit (entry 105):

`kernel/kernel64/scripts/qemu-boot.sh:231-253`
```sh
wait_for() {
    pattern=$1
    ticks=$2
    left=$ticks
    firmware=$(( ${FIRMWARE_SECONDS:-90} * 10 ))
    size=0
    while [ "$left" -gt 0 ] && [ "$firmware" -gt 0 ]; do
        grep -qE "$pattern" "$LOG" && return 0
        kill -0 $qemu 2>/dev/null || return 1   # QEMU quit (a triple fault resets; -no-reboot quits)
        now=$(wc -c < "$LOG" 2>/dev/null || echo 0)
        if [ "$now" -eq 0 ]; then
            firmware=$((firmware - 1))           # still in the firmware or the loader
        else
            if [ "$now" != "$size" ]; then
                size=$now
                left=$ticks
            fi
            left=$((left - 1))
        fi
        sleep 0.1
    done
    return 1
}
```

Every time the log grows, the countdown `left` starts again. So "20 seconds" means "20 seconds of silence", not "20 seconds since the start". Before the kernel's first byte, a separate budget (`FIRMWARE_SECONDS`, 90 by default) covers the firmware and the loader, which say nothing on the serial line. The pattern is what "done" looks like: the idle line, a panic, or a CPU exception.

**Boot slots.** When many boot tests run side by side (section 3), the host can run out of CPUs, and every timed check inside the guest gets slower. `boot-slots.sh` makes each boot hold one **slot** per emulated CPU while it runs:

`kernel/kernel64/scripts/boot-slots.sh:14-29`
```sh
# So a boot says how many host CPUs it can keep busy - UNITS: one for
# each emulated CPU - and waits here until that many slots are free.
#
# Environment:
#   TAAJ_BOOT_SLOTS  how many slots the machine has (default: its CPUs
#                    less one, at least one). A boot that asks for more
#                    than there are gets them all.
#   TAAJ_BOOT_LOCKS  where the lock files are (default /tmp/taaj-boot-slots
#                    - one place for every checkout, which is the point)
#
# How: a slot is a file, held with flock(1) for as long as this script
# has it open; the kernel lets go of it when the script ends, however
# it ends. Taking several slots one by one could deadlock - two boots
# of four each holding two - so slots are only ever *taken* by whoever
# holds one more lock, the gate. Giving them back needs no gate, so
# the holder of the gate is never waiting for someone who waits for it.
```

The **gate** is a classic way to avoid **deadlock** when taking several locks: if two processes each need four slots and each grabs two, both wait forever. Requiring a single extra lock (the gate) around the *taking* means only one process takes slots at a time; it either gets all it needs or waits holding nothing but the gate, and slots are given back without the gate, so the waiter is never waiting on itself. `flock` locks are released by the operating system when the process ends, however it ends - a crashed test cannot leave a slot taken.

**When a typed line never runs** (`cat-stall-1`, K?-cat-stall). A boot that stops answering - the shell never back after a line, the serial line silent - left only its log, which ends where everything stopped and says nothing about why. Twice in about twenty boots the PC's `boot64-test` stalled after `cat long` like that (journal entry 317), and nothing could be told from the log. Now, when `has_run` gives up on the last line typed, `qemu-boot.sh` keeps evidence before QEMU is killed:
- `$LOG.cpus`: where each CPU is (RIP, RSP, CS), twice, a second apart. A CPU at the same place both times is stuck there.
- `$LOG.stall`: every register of every CPU (RFLAGS says whether it takes interrupts, CR3 whose memory it is in), the PIC, the count of each interrupt, and each CPU's local APIC (`info lapic`) - an interrupt waiting, or masked. A few KiB of text; the night runner keeps it with the other `.log` files.
- Then it asks the kernel for its own state dump (K222): Ctrl+Alt+SysRq, which the keyboard's driver passes on, and, if no `[dump] done` comes within 2 s, an NMI, which reaches even a CPU spinning with interrupts off. The dump - every CPU's backtrace and every thread's state - goes to the serial log.

The test has failed by then, and none of this changes its verdict.

AArch64's typed boots (`cat-stall-2`) keep the same `$LOG.cpus` (PC, SP, PSTATE) and `$LOG.stall` (every register, the GIC, the interrupt counts), through a monitor socket `aarch64-boot.sh` now gives QEMU. `serial-type.py` says "the last line typed did not run" and exits with status 3, and only that exit makes `aarch64-boot.sh` capture. The exit changes no verdict: on every branch `aarch64-boot.sh` runs under `set -u` alone, and judges the boot by its log. There is no state dump on those boots: they have no keyboard to press SysRq on, and AArch64 has no NMI for QEMU's monitor to send.

**Checking a boot.** After `boot64-test`'s typed session, `check-boot.sh` reads the log: the self-tests passed, each program's expected lines appeared, `ps` before and after shows no leak (chapter [18](18-observability-and-debugging.md), section 11), the screenshot has no more ink than expected, and `cprimes` counted primes as the host did.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The time limit | Silence since the last output | Time since the start: a slow host failed tests for no fault of the kernel (entry 105) |
| Firmware time | A separate budget before the first byte | Counting it as silence: the firmware says nothing on the serial line (entry 105) |
| Waiting after Enter | For the shell's `[shell] ran "TEXT"` of that exact line | Counting "ran" lines: under emulation the previous line's "ran" came after the next Enter (entry 109) |
| A line that powers off | Done when QEMU is gone | Waiting for its "ran" line: it never comes, and cost 10 s and a false "did not run" (comment in `has_run`) |
| Many boots at once | Slots per emulated CPU, taken through a gate | No limit: emulators short of CPU fail timed checks (entry 117; `boot-slots.sh`) |
| Where a slot wait is counted | From QEMU's start, not before | Counting the wait for a slot as the boot's time: a boot under load timed out before it began (entry 267) |
| A boot that stops answering | Its CPUs' registers, interrupt controllers and the kernel's state dump kept before QEMU is killed (cat-stall-1) | The log alone: it ends where everything stopped, and two stalls left nothing to go by (entry 317) |

### See it work

On the host:

```
make top64-test
```

boots two CPUs, types the three lines above, and ends `top64-test passed` (about a minute). The log is `build/top64.log`. The typed session itself is the most complete:

```
make boot64-test
```

(several minutes: most of it typing and waiting) ends `boot64-test passed`.

### Read more

- [109 The typed boots wait for the right thing](../docs/journal/109-typed-boots.md)
- [105 The race hunt](../docs/journal/105-the-race-hunt.md)
- [267 ab64-test and uefi-menu64-test under load](../docs/journal/267-ab-test-slots.md)
- [309 The night test's lessons of 2026-12-03](../docs/journal/309-test-lessons.md) (a part's mark after the prompt)

---

## 3. `make test64` and its parts

### The idea

A project with many tests needs one command that runs them all and gives one answer. With 126 **parts** (each a make target ending in `-test`, or a check like `idl-check`), most of which boot QEMU for a minute or more, running them one after another would take hours. Running them in parallel raises scheduling questions familiar from operating systems themselves:

- **Order.** If the longest job starts last, everyone waits for it at the end. Starting the longest first (the **LPT** heuristic, "longest processing time first") makes the run finish sooner.
- **Shared work.** If several parts need the same build, it should be built once, before them.
- **Failure.** One failing part should not stop the others: a run should report *every* failure, so one fix round can address them all.
- **Re-running.** After fixing one part's test, re-running only what failed saves the full run.

### An analogy

A kitchen preparing a banquet: the dishes that take longest go in the oven first; the stock that several dishes need is made once at the start; a burnt dish does not stop the others from being served, but goes on the list to redo. The analogy breaks only in that a kitchen knows each dish's time from the recipe; `make test64` learns each part's time from its last run.

### How TheTaaJ does it

`make test64` runs `tools/test64.sh`, whose header lists its steps:

`tools/test64.sh:6-22`
```sh
#   make test64         1. the shared builds (test64-shared);
#                       2. smp64-test alone (its 20-CPU boot needs every
#                          boot slot, entry 117);
#                       3. every other part, in parallel - the longest
#                          first, by the last run's times (below);
#                       4. the parts in LAST, alone, after them all.
#                       A failing part does not stop the others - nor does
#                       smp64-test the parts after it: one run reports
#                       every failure. Only a failed build stops it: the
#                       parts need it.
#   make test64-again   only what failed in the last run, written to
#                       build/test64-failed: after a fix that only that
#                       part's test can see (its script, its expected
#                       text, its own program). A fix to the kernel, libc
#                       or kernel/abi changes what every part boots - then
#                       make test64 (rule 15's question: what did the
#                       change touch?).
```

Before step 1, the host's own LLVM is built if it is missing (`make host-llvm`): a fresh tree once built libc++ with an older clang without it.

**Shared builds, once** (entry 117). Most shared targets are `.PHONY` (always considered out of date), so make would run them again before each part that names them - relinking LLVM's tools each time. The parallel step is given `-o TARGET` for each shared target: make's "treat as old, do not remake" flag. Entry 117 measured 22% less CPU for the same tests. Entry 138 then made the builds themselves skip work that had not changed (a second `make test64-shared` went from 51.5 s to 16.8 s), for example by having libc replace its outputs only when they changed.

**Longest first, by measurement** (entry 149). Each part's time is measured (`tools/part-time.sh` wraps each part's shell) and kept in `build/test64-times`. The next run sorts by it:

`tools/test64.sh:108-118`
```sh
    if [ -s "$TIMES" ]; then
        parts=$(for part in $parts; do echo "$part"; done | awk -v times="$TIMES" '
            BEGIN { while ((getline line < times) > 0) { split(line, f, " "); took[f[1]] = f[2] } }
            { n++; if ($1 in took) print took[$1], n, $1; else print -1, n, $1 }' |
            sort -k1,1nr -k2,2n | awk '$1 < 0 { new = new " " $3; next } { old = old " " $3 } END { print new old }')
    fi
    raw=build/test64-times.raw
    : > "$raw"
    { TAAJ_PART_TIMES=$(pwd)/$raw $MAKE --no-print-directory -k -j"$TEST_JOBS" --output-sync=target $skip \
          --eval "$(echo $parts): SHELL = $(pwd)/tools/part-time.sh \$@" $parts 2>&1
      echo $? > "$LOG.status"; } | tee "$LOG"
```

A part with no time yet (a new one) goes first of all: its time is unknown, so it is treated as possibly the longest. The make flags: `-k` keeps going after a failure; `-j"$TEST_JOBS"` (12 by default) runs that many parts at once; `--output-sync=target` prints each part's output as one block when it ends, so lines from parallel parts do not interleave; `--eval` replaces the parts' `SHELL` with the timer.

**Long parts split** (entry 159). Some parts were long because they did many independent things in one: the twelve fault kernels and the e1000 tests became parts of their own (`fault64-page-test`, ...), which run side by side.

**Alone at the end.** `smp64-test` runs alone first (its 20-CPU boot needs every slot), and `audio64-test` alone last: QEMU records the guest's sound by host time, and on a busy host it came out "413 Hz for 440".

**What failed** goes to `build/test64-failed`, read from make's own error lines; `make test64-again` runs only those. The run ends with either:

```
test64: all passed
```

or

```
test64: FAILED: PARTS - after fixing, make test64-again runs only these (if the fix touched only them)
```

**Speed, over time.** Entry 108 started the 20-CPU boot first and brought the parts from 940 s to 573 s; entry 109's exact waiting took it from 626 s to 389 s on the fastest machine. With many more parts since, the night runs of 2026-12-01 took 25 minutes on average when nothing had to be rebuilt (entry 283); the AArch64 parts, emulated everywhere, are the longest.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Shared builds | Once, in a step of their own; then `make -o` for each | Built on demand by each part: `.PHONY` targets were rebuilt for every part (entry 117) |
| Order | Longest first, by the last run's measured times | The Makefile's order: a long part started late ended the run a minute after the others (entry 149) |
| A failing part | Others go on (`make -k`); one run reports every failure | Stop at the first: a fix round per failure (entry 137) |
| Re-running | `make test64-again`, only what failed | The whole run after each fix: it qualifies nothing more for a fix only that part can see (entry 137) |
| Long parts | Split into parts that run side by side | One part per feature: the fault and e1000 tests were the two longest (entry 159) |
| The sound test | Alone, last | In parallel: on a loaded host QEMU's recording was broken up and off pitch (`test64.sh`'s comment) |

`test64-again` never qualifies a merge: rule 2 of `docs/who-does-what.md` says the whole `make test64` must pass, in one run, on exactly what is merged.

### See it work

On the host (about 25 minutes when the ports are already built; the first run in a new tree builds LLVM and the other ports first, which takes much longer):

```
make test64
make test64-again
make test64-list
```

The first ends `test64: all passed`, and prints `test64: the longest parts (s): ...` with the five longest; the second says `test64-again: nothing failed in the last make test64 (build/test64-failed is empty)` after a clean run; the third lists the parts. `make test64 TEST_JOBS=1` runs one part at a time.

### Read more

- [108 The 20-CPU boot first](../docs/journal/108-smp-boot-first.md)
- [117 A faster make test64, part 3](../docs/journal/117-faster-test64.md)
- [138 make test64 no longer rebuilds what has not changed](../docs/journal/138-no-rebuild.md)
- [149 The night, faster and fairer](../docs/journal/149-night-speed.md)
- [159 The two longest parts split into twelve](../docs/journal/159-split-long-parts.md)

---

## 4. KVM: tests at full speed

### The idea

QEMU can run a guest in two ways. **TCG** (the Tiny Code Generator) translates each guest instruction into host instructions: it works for any CPU on any host, but is many times slower. **KVM** (Kernel-based Virtual Machine) lets the guest's instructions run directly on the host CPU, using the CPU's virtualization support (Intel VT-x, AMD-V); only privileged events go to the host. It needs a host of the same architecture and access to `/dev/kvm`. KVM is close to native speed.

For tests, speed changes more than the waiting time: anything the test **measures** changes too. A test that runs a fixed amount of work and checks it finished in time must scale its work with the speed.

### An analogy

Reading a book in your own language versus through an interpreter who translates every sentence: same book, same story, but ten times faster in your own language. If a test asks "read 100 pages in an hour", the right number of pages depends on whether there is an interpreter.

### How TheTaaJ does it

The Makefile works out once whether KVM can be used, and every QEMU (the tests', and `make run64`'s) uses it:

`Makefile:263-275`
```make
# The accelerator every x86_64 QEMU uses, the test scripts' (qemu-boot.sh
# reads it) and make run64's: KVM when /dev/kvm can be opened, else QEMU
# emulates. Worked out once; `make test64 TAAJ_ACCEL=tcg` emulates anyway.
ifndef TAAJ_ACCEL
TAAJ_ACCEL := $(shell [ -r /dev/kvm ] && [ -w /dev/kvm ] && echo kvm || echo tcg)
endif
export TAAJ_ACCEL
CPRIMES_LIMIT_TCG = 24000000
CPRIMES_LIMIT_KVM = 48000000
CPRIMES_LIMIT = $(CPRIMES_LIMIT_TCG)
CPRIMES_LIMIT_X86 = $(if $(filter kvm,$(TAAJ_ACCEL)),$(CPRIMES_LIMIT_KVM),$(CPRIMES_LIMIT_TCG))
# A number as keys to type: 24000000 -> 2 4 0 0 0 0 0 0.
spell-keys = $(shell echo $(1) | sed 's/./& /g')
```

`export` makes the variable visible to every script make runs. `cprimes` is a C program the boot test runs four copies of, counting primes up to a limit, to keep every CPU busy while other things are checked; with KVM the limit doubles so that the busy part still lasts long enough to overlap what it is meant to overlap. Entry 104 measured it (8.33 s and 27.78 s for the two limits it tried). AArch64 is emulated everywhere (no host here is ARM), so it keeps the TCG limit. `spell-keys` turns the number into keys for the typer.

Entry 104 also found that the boot test's typing had two races that only showed at full speed: KVM made the guest fast enough to expose orderings the slow emulator had hidden.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which accelerator | KVM when `/dev/kvm` can be opened, worked out once | Always TCG: several times slower for the x86_64 parts (entry 104) |
| Work sizes | Scaled by accelerator (`CPRIMES_LIMIT_KVM`) | One size: at full speed the busy part ended before what it was meant to overlap (entry 104) |
| AArch64 | Emulated, with the TCG sizes | No choice here: the hosts are x86_64 (`docs/machines.md`) |

### See it work

On the host: `ls -l /dev/kvm` says whether KVM is there. `make test64 TAAJ_ACCEL=tcg` runs everything emulated (much slower; useful to reproduce a machine without KVM). `docs/machines.md` has measured times: `smp64-test` 14 s with KVM and 43 s emulated on one machine.

### Read more

- [104 Tests at full speed: KVM for the test scripts, and the boot test's two typing races](../docs/journal/104-tests-at-full-speed.md)

---

## 5. Flaky tests: the race hunt and tests under load

### The idea

A **flaky test** passes sometimes and fails sometimes on the same code. There are two very different causes:

- **A real race in the system.** Two threads or CPUs interleave in a rare order and the system misbehaves. This is a bug in the code under test, and a precious one: races are hard to find any other way.
- **A test that depends on things it should not**: the host's speed, the order of unrelated output, a fixed timeout. This is a bug in the test.

Both look the same from outside. The way to tell them apart is to **make the failure happen again with evidence**: run the same test many times, keep every file of every failing run, and read them. A failure seen once and then lost to the next run cannot be diagnosed.

Some general rules for timing tests follow from experience, and TheTaaJ wrote them into its merge checklist: a **lower** time limit can be strict (nothing can be faster than physics allows), an **upper** limit must be generous or re-measured before failing, a limit counts **silence** rather than total time, background output is matched **anywhere in a line** (other output may share it), and a count that depends on timing has a **range**, not one value.

### An analogy

A car that makes a strange noise only sometimes. A mechanic who drives it once and hears nothing says "no problem". A better one drives it fifty times with a recorder running and keeps the recordings of the times it made the noise. Only then can they tell a loose part (a real race) from a sound that came from the road (the test's environment). The analogy stops there: a car's noise has one cause; a flaky test often has several, each found one at a time.

### How TheTaaJ does it

**The race hunt** (entry 105; `tools/race-hunt.sh`) runs every part of `make test64` again and again:

`tools/race-hunt.sh:1-14`
```sh
#!/bin/bash
# race-hunt.sh - runs test64's parts again and again, to find what fails
# only sometimes (journal entry 105, MaK's item K19; J95, entry 156).
#
#   usage: tools/race-hunt.sh [ROUNDS] [FIRST]
#          (defaults: 20 rounds, from the round after the last one in
#          build/race-hunt/summary.txt - so a hunt spread over several
#          nights goes on where it stopped)
#
#   ALL=1          every part of test64; by default only the x86_64 ones,
#                  the ones KVM runs at full speed (AArch64 is emulated
#                  everywhere, and is the slowest part of test64)
#   ONLY="A B"     only these parts - one flaky part, 50 times, say
#   TAAJ_ACCEL=    kvm or tcg, as for make; the Makefile's choice if unset
```

Each round's make output is `build/race-hunt/round-N.log`, `summary.txt` gets a line per round naming the parts that failed, and when a round fails every file in `build/` written during it (serial logs, QEMU's logs, screenshots, packet captures) is copied to `build/race-hunt/round-N/` before the next round overwrites it: "a failure seen once must be readable afterwards".

The first hunt (entry 105) ran twenty rounds; sixteen were clean. One of the failures was a real kernel race: a parent woken by `SIGCHLD` could look before the child's exit code was in place. The fix is the general rule now in the merge checklist: **a waker changes what the waiter's condition reads last**, after everything the waiter must find is in place. Other failures were tests that timed the host - and led to the silence limit (section 2).

**`make repeat`** (entry 329; `tools/repeat.py`) runs chosen parts many times, for one suspected part:

```
make repeat PARTS="crash64-test aarch64-thread-test" TIMES=20
```

Each round prints `repeat: round N/T: all K passed (S s)` or names the failures and how many logs it kept; `build/repeat/report.md` has each part's failure rate and its first failure.

**Under load.** Many flaky tests only failed when the machine was busy - during `make test64` itself, with a dozen QEMUs at once, or with another session building LLVM. Entries 117, 156, 250, 267, 309 and 332 each fixed some. A few examples of what they found, each a pattern worth knowing:

- **The test's own typing was too fast for a busy guest** (entry 250): keys sent through QEMU's monitor one by one could be lost or reordered; they are now sent in batches through QMP (QEMU's JSON machine protocol, `input-send-event`).
- **A kill was given up on too soon** (entry 250): the test tried ten times now, and the kernel gives a killed program a higher priority so that it gets a CPU to die on.
- **A test read an old log** (entry 250): `gdb64-test` found last run's log before QEMU had even started, and gdb connected to nothing. Old logs are now deleted before each boot.
- **A boot's waiting for a slot was counted as its boot time** (entry 267): under load it timed out before it began.
- **A mark matched before the prompt** (entry 309): fourteen scripts looked for a line that could appear before the shell was ready; they now look after the prompt.
- **The q35 machine's power test** (entry 156) and **the TCP test's packets** (entry 156): the TCP test now keeps a packet capture (`.pcap`) of every run, so a failure can be read afterwards.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Finding flaky parts | Run every part many times, keep every file of a failing round | Re-running a failed part by hand: a failure seen once was gone (entry 105) |
| A hunt that takes days | Goes on where it stopped (`summary.txt`) | Each night from round 1: the tally across nights says which parts ever fail (entry 156) |
| A wake-up race | The waker changes what the waiter reads last | A timing margin: that hides the race (entry 105) |
| A failure under load | Its cause fixed in the test or the kernel | A longer timeout: it fails again on a busier day (entry 250; rule 17) |
| Hunting during the day | `make repeat` for chosen parts | Waiting for a night: rule 17 asks each test day to be learned from (entry 329) |

### See it work

On the host, after `make test64-shared` once:

```
ONLY="top64-test" tools/race-hunt.sh 10
```

runs `top64-test` ten times; `build/race-hunt/summary.txt` has a line per round. `make repeat PARTS="top64-test" TIMES=5` does the same with a report. Both take minutes per round.

### Read more

- [105 The race hunt: twenty rounds under KVM, a SIGCHLD that came late, and tests that timed the host](../docs/journal/105-the-race-hunt.md)
- [156 No flaky tests, part one](../docs/journal/156-no-flaky.md)
- [250 Tests that pass under load](../docs/journal/250-sched-under-load.md)
- [329 Flaky parts found before the night does, and a night that slept](../docs/journal/329-ci-2.md)
- [332 What the night's test64 runs found (2026-12-03)](../docs/journal/332-test-day-fixes.md)

---

## 6. Miri: undefined behaviour in `unsafe` code

### The idea

Rust's safe code cannot cause **undefined behaviour** (UB): reading freed memory, misaligned pointers, data races, breaking the aliasing rules. But `unsafe` code can, and a kernel has plenty of it (page tables, device registers, shared memory). UB is nasty because the program often *seems* to work: the compiler is allowed to assume UB never happens, and an optimization can turn it into a wrong result much later, far from the cause.

**Miri** is an interpreter for Rust's mid-level intermediate representation (MIR). It runs the program one step at a time and checks every memory access against Rust's rules: is this pointer in bounds, aligned, still alive, allowed to be used here under the **Stacked Borrows** model (Rust's precise rules about when a reference may be used while another exists)? It is slow (tens to hundreds of times slower), and it cannot run code that talks to hardware, but it is exact about what it can run. It needs a nightly Rust.

### An analogy

A driving examiner sitting beside you, checking every rule at every second: signals, speed, lane, mirrors. A normal drive (the regular tests) only notices a crash; the examiner notices the missed mirror check that has not caused a crash *yet*. The analogy breaks in that the examiner can only ride along on roads Miri can simulate: code that touches real hardware cannot be examined.

### How TheTaaJ does it

`make miri` runs `tools/miri-check.sh`: every crate with `unsafe` in it, its host tests under Miri, on a pinned nightly:

`tools/miri-check.sh:26-31`
```sh
NIGHTLY=nightly-2026-11-25
LIMIT=${MIRI_LIMIT:-1800}

rustup run "$NIGHTLY" cargo miri --version > /dev/null 2>&1 \
    || rustup toolchain install "$NIGHTLY" --profile minimal --component miri,rust-src > /dev/null \
    || { echo "miri-check: cannot install $NIGHTLY with Miri" >&2; exit 1; }
```

Then, for each crate in its list (the kernel, `kernel/abi`, `heap`, `virtio`, `taajfs`, `fileserver`, `net`, the drivers, `crypto` and more), it skips a crate with no `unsafe` in its sources (`skipped: no unsafe`) and runs `cargo miri test --lib` with a time limit of half an hour, printing a row of `crate seconds result`.

A fixed nightly date means Miri's own changes do not make a run fail one day and pass the next. A test that cannot run under Miri (it uses inline assembly, or would take hours) says why with `#[cfg_attr(miri, ignore = "why")]`.

The first run (entry 134) found UB in three device simulators the host tests use - the USB, NVMe and AHCI drivers' fake hardware: misaligned reads of structures from byte buffers, and references kept alive while a raw pointer wrote under them (Stacked Borrows violations), plus memory leaks in tests.

The **`bigendian-*`** parts of `make test64` also use Miri, on a big-endian target: no Tier 1 CPU is big-endian, but it checks that formats meant to be little-endian really are written that way.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When Miri runs | Nightly, `make miri`, not in `make test64` | In every run: minutes to an hour (comment in `miri-check.sh`) |
| Which Rust | A nightly of a fixed date | The newest nightly: Miri's own changes would decide pass or fail (inferred from the pin) |
| Which crates | Every crate with `unsafe` | All crates: safe code cannot have the UB Miri checks for (`skipped: no unsafe`) |
| A test Miri cannot run | Ignored under Miri, with a reason | Left to fail: one test would hide the others' results (entry 134) |

### See it work

On the host (minutes to an hour; it installs the nightly the first time):

```
make miri
sh tools/miri-check.sh kernel/abi
```

prints a table of `crate seconds result`, one row per crate.

### Read more

- [134 Miri over the host tests: undefined behaviour in three simulators](../docs/journal/134-miri.md)

---

## 7. The coverage floor

### The idea

**Code coverage** measures which lines (or functions, or branches) of a program the tests actually ran. 100% does not mean correct - a line can run and still be wrong - but low coverage means whole areas are untested. Coverage is measured by compiling with instrumentation (LLVM's `-C instrument-coverage`) that counts each region's executions.

A **ratchet** (or **floor**) turns coverage into a rule without demanding a target number: record each crate's current coverage as its floor; a later run fails if a crate falls below its floor; when coverage rises, the floor is raised to match. Coverage can then only go up, or stay.

### An analogy

A ratchet wrench: it turns one way and holds. A climbing team's fixed rope: each time they reach a higher ledge, they fix the rope there, and a slip cannot take them below it. The analogy breaks in that a climber never wants to go down; sometimes code is removed for good reasons and coverage drops. TheTaaJ allows lowering a floor by hand, saying why.

### How TheTaaJ does it

`tools/coverage-floor` is a plain list, one crate a line:

`tools/coverage-floor:1-10`
```text
# Each crate's host tests cover at least this many percent of its lines
# (tools/coverage.py; J96, journal entry 137). Raised by
# `make coverage-raise`; lowered only by hand, saying why.
kernel/kernel64 91
kernel/abi 87
input 92
console 78
heap 99
fileserver 88
registry 100
```

The list has 29 crates today. `make coverage` (`tools/coverage.py`) builds every crate's host tests with coverage in `build/coverage`, prints a table (`crate lines funcs of lines floor seconds`), and ends with `coverage: every crate at or above its floor`, or `coverage: FAILED - a crate's tests failed, or it fell below its floor`. It is part of `make test64` (about 20 s). `make coverage-raise` writes the new, higher numbers.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The rule | A floor per crate that only rises | One target for everything: some crates are mostly hardware glue and some are pure logic (entry 137) |
| Lowering | Only by hand, saying why | Automatic: coverage would drift down unnoticed (comment in `coverage-floor`) |
| Measured | Lines, from the host tests | The boot tests: no coverage tooling inside TheTaaJ (inferred) |

### See it work

On the host (about 20 s after the first build):

```
make coverage
```

### Read more

- [137 Coverage of the host tests, and a floor that only rises; make test64 reports every failure](../docs/journal/137-coverage.md)

---

## 8. Fuzzing: random system calls, and libFuzzer on the parsers

### The idea

**Fuzzing** is testing with large amounts of generated input, looking for crashes. It finds the cases nobody thought to write a test for. Two kinds matter here:

- **Random (or "dumb") fuzzing** generates input from a pseudo-random generator, biased towards known-troublesome values (0, -1, the largest size, addresses just past the end of a buffer). Using a **seeded** generator (same seed, same sequence) makes every failure **reproducible**.
- **Coverage-guided fuzzing** (libFuzzer, AFL) watches which branches of the code each input reached. An input that reached a new branch is kept and mutated further. Over time it digs deep into a parser without anyone describing the format. It needs the code compiled with **sanitizer coverage** hooks (`sancov`).

For a kernel, the most important boundary is the **system call interface**: the kernel must survive anything a program asks. A **syscall fuzzer** runs programs that make random calls with random arguments; the kernel passes if it neither panics nor hangs.

### An analogy

A new lock tested by a thousand people trying random keys, random pushes and kicks, with a log of what each did. The first kind of fuzzer is that crowd. The second is a locksmith who notices that one key turned a little further than others and tries variations of *that* key: guided by feedback, they get much deeper. The analogy breaks in the goal: here success is that the lock does not *break*; saying "no" is fine.

### How TheTaaJ does it

**The syscall fuzzer** (`user/src/bin/fuzz.rs`, entry 123) is a TheTaaJ program:

`user/src/bin/fuzz.rs:1-13`
```rust
//! fuzz: makes system calls at random, to find what the kernel does not
//! check (K104).
//!
//!   with programs fuzz [CHILDREN [CALLS [SEED|random [trace]]]]
//!
//! The kernel must survive anything a program asks of it: whatever the
//! call, whatever the arguments, the worst a program may do is end
//! itself. This starts CHILDREN copies of itself (100), each with **no
//! handles at all** - no screen, no files, no services: the least a
//! program can have - and each makes CALLS system calls (3000) with
//! numbers and arguments from a generator seeded with SEED plus its
//! number (1, or one from the kernel with `random`). The same seed
//! makes the same calls, so a crash found is a crash repeated.
```

The arguments lean towards what finds bugs: 0, -1, the largest sizes, addresses in the kernel's half, unmapped ones, ones just past the end of the program's own memory, small handle numbers. Each child gets two seconds. A kernel bug shows as a panic or a hang, and `fuzz-test.sh` checks for both.

"No handles at all" is the capability system's strength used for testing: a child holding nothing can harm nothing outside itself, so even a successful random call cannot damage the test system. The generator is **xorshift64\***, a few shifts and a multiply:

`user/src/bin/fuzz.rs:113-145`
```rust
/// xorshift64*: small, fast, and the same numbers from the same seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// One argument, of a kind chosen at random.
    fn argument(&mut self, scratch: u64, may_point_here: bool) -> u64 {
        match self.below(12) {
            0 => 0,
            1 => 1,
            2 => self.below(64),         // a small number: a handle, a count
            3 => u64::MAX,               // -1
            4 => 1 << (self.below(63)),  // a power of two: a size
            5 => self.next(),            // anything
            6 => 0xFFFF_FFFF_8010_0000 + self.below(1 << 20), // the kernel's code
            7 => 0xFFFF_8000_0000_0000 + self.below(1 << 30), // the kernel's half
            8 => 0x1000 * self.below(16),                     // low, unmapped
            9 if may_point_here => scratch + self.below(SCRATCH),
            10 if may_point_here => scratch + SCRATCH - self.below(16), // across its end
            _ => self.below(1 << 16),
        }
    }
}
```

`9 if may_point_here =>` is a **match guard**: that arm is taken only if the number is 9 *and* the condition holds; otherwise matching falls through to `_`. Calls that block for ever or end the child are drawn only 1 time in 4096, so most of each child's 3000 calls are made. The first run (entry 123) made 261,000 calls from the children that finished, and the kernel survived; the bugs it found on the way were fixed with host tests of their own. `fuzz64-test` and `aarch64-fuzz-test` run it in every `make test64`.

**libFuzzer on the parsers** (entry 162, `fuzz/`): every parser that reads untrusted input - ELF files, ACPI tables and AML, the device tree, the file server's protocol, TaajFS, network wire formats, HTTP, USB descriptors, PNG and JPEG - has a **fuzz target**, 11 in all. The shared macro is a few lines:

`fuzz/src/lib.rs:15-27`
```rust
/// `fuzz_target!(|data: &[u8]| { ... })`: the target's body, called
/// with each input.
#[macro_export]
macro_rules! fuzz_target {
    (|$data:ident: &[u8]| $body:block) => {
        #[no_mangle]
        pub extern "C" fn LLVMFuzzerTestOneInput(bytes: *const u8, size: usize) -> i32 {
            let $data: &[u8] = if size == 0 { &[] } else { unsafe { core::slice::from_raw_parts(bytes, size) } };
            $body
            0
        }
    };
}
```

`macro_rules!` defines a **declarative macro**: a pattern (`|$data:ident: &[u8]| $body:block`) and the code it expands to. It produces the C-callable function libFuzzer calls with each input (`#[no_mangle]` keeps its name as written, so the linker finds it). A target is then tiny:

`fuzz/src/bin/elf.rs:1-13`
```rust
//! The kernel's ELF reader (kernel/kernel64/src/elf.rs): every program
//! a process starts is a file anyone could have written.
#![no_main]
fuzz::fuzz_target!(|data: &[u8]| {
    // The user half's end, as the kernel has it; both architectures.
    for machine in [62u16, 183] {
        if let Ok(image) = kernel64::elf::parse_for(data, 0x0000_8000_0000_0000, machine) {
            for segment in &image.segments {
                let _ = segment;
            }
        }
    }
});
```

(62 and 183 are the ELF machine numbers for x86-64 and AArch64.) `tools/fuzz.sh` builds the targets with LLVM's coverage hooks - the same flags `cargo fuzz` would give, but without any crate from outside the project:

`tools/fuzz.sh:43-50`
```sh
    # sancov: a counter on every branch, the table of where they are, and
    # the comparisons' operands - what libFuzzer steers by (the flags
    # `cargo fuzz` gives). With --target, they reach the targets and the
    # parsers' crates, not build scripts.
    RUSTFLAGS="-C passes=sancov-module -C llvm-args=-sanitizer-coverage-level=4 \
-C llvm-args=-sanitizer-coverage-inline-8bit-counters -C llvm-args=-sanitizer-coverage-pc-table \
-C llvm-args=-sanitizer-coverage-trace-compares -C link-arg=$lib -C link-arg=-lstdc++ --cfg fuzzing" \
        cargo build --release --quiet --target $TRIPLE --bins
```

`trace-compares` records the operands of comparisons, so libFuzzer can learn magic numbers (an ELF header's `\x7fELF`) instead of guessing them byte by byte. Each target starts from real inputs (real programs, QEMU's own device tree, the TCP test's frames), and what it finds interesting is kept in `build/fuzz/corpus/TARGET` between runs. A crash is saved under `build/fuzz/crashes/TARGET/`, fixed in the parser, and the input becomes a host test. The first minute of the first run found two bugs (entry 162).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the random calls | Children with no handles, two seconds each | One program with its normal handles: a random call could damage the test system (entry 123) |
| Randomness | A seeded xorshift, the same calls for the same seed | Truly random: a crash found could not be repeated (entry 123) |
| Calls that block or end the child | Drawn 1 in 4096 | Uniform: most children would end in their first calls (inferred from `fuzz.rs`) |
| Parsers | libFuzzer with sancov, built by a script | `cargo fuzz` and the `libfuzzer-sys` crate: no crate from outside (entry 162) |
| In `make test64`? | The syscall fuzzer yes; libFuzzer no (`make fuzz`) | libFuzzer every run: it finds new inputs, and a crash it finds becomes a host test (Makefile comment) |

### See it work

At TheTaaJ's shell (from entry 123):

```
with programs fuzz
```

ends with a line like `fuzz: done - 100 programs with no handles, 261000 calls from those that finished, the kernel still here`. On the host: `make fuzz64-test`; and for the parsers (needs `libclang_rt.fuzzer`, for example from Ubuntu's `libclang-rt-dev`):

```
make fuzz FUZZ_SECONDS=30
tools/fuzz.sh list
```

### Read more

- [123 A system-call fuzzer: random calls from programs with nothing](../docs/journal/123-fuzz.md)
- [162 Fuzzing the parsers on the host: nine targets, LLVM's libFuzzer, and two bugs in the first minute](../docs/journal/162-fuzzing.md)

---

## 9. `unsafe-check`: every `unsafe` says why

### The idea

In Rust, `unsafe` marks code whose correctness the compiler cannot check: the programmer promises it. A promise nobody wrote down cannot be reviewed. The convention in the Rust world is a `// SAFETY:` comment above each `unsafe` block explaining why it is sound, and a `# Safety` section in the documentation of each `unsafe fn` saying what callers must guarantee. **Clippy**, Rust's linter, has two lints that enforce this: `undocumented_unsafe_blocks` and `missing_safety_doc`.

### An analogy

A hospital's rule that every prescription of a controlled drug carries the doctor's written reason. The drug may be fine; the rule is that anyone reviewing later can see *why* it was given. The analogy holds well; where it breaks is that a written reason can still be wrong, and no lint checks that the reasoning is correct.

### How TheTaaJ does it

`make unsafe-check` runs `tools/unsafe-check.sh`, which lints every crate, for both CPUs where it matters, with only those two lints, as errors:

`tools/unsafe-check.sh:26-38`
```sh
RUST=$(sed -n 's/^channel = "\(.*\)"/\1/p' kernel/kernel64/rust-toolchain.toml)
LINTS="-A clippy::all -D clippy::undocumented_unsafe_blocks -D clippy::missing_safety_doc"
failed=0

lint() { # lint DIR [cargo arguments]: one crate, one target
    dir=$1
    shift
    out=$(cd "$dir" && cargo "+$RUST" clippy --release --quiet "$@" -- $LINTS 2>&1)
    if [ $? -ne 0 ]; then
        echo "$out" | grep -A4 "^error" | grep -E "^error|-->" | sed "s|-->  *|  $dir/|"
        failed=1
    fi
}
```

`-A clippy::all` turns every other lint off (allow), and `-D` makes the two denied. The Rust version is read from the kernel's `rust-toolchain.toml`, so every machine lints with the same Clippy. The kernel, libc and `user/` are linted for x86_64 and AArch64; the other crates' libraries once. Entry 121 added a reason to 68 places that had none. It ends:

```
unsafe-check: every unsafe block, impl and public unsafe fn says why
```

Chapter [18](18-observability-and-debugging.md) shows such comments throughout, for example above the panic handler's `break_lock`.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Enforcement | Clippy's two lints, as errors, in `make test64` | A convention only: 68 places had no reason (entry 121) |
| Which Rust | The kernel's pinned toolchain | The machine's default: it differs between machines and may have no Clippy (`unsafe-check.sh`) |
| Which lints | Only these two | All of Clippy: a different discussion; this check has one purpose (inferred from `-A clippy::all`) |

### See it work

On the host (a minute or two; it builds the user programs first):

```
make unsafe-check
```

### Read more

- [121 Every unsafe with a reason, checked](../docs/journal/121-unsafe-reasons.md)

---

## 10. Tier 1 on both CPUs

### The idea

Projects that support several platforms often sort them into **tiers**: Tier 1 is "guaranteed to work, tested on every change"; lower tiers are "builds" or "best effort". Rust itself uses this scheme. A tier is only as good as its test list: the honest form is a table of every test, saying where it runs and, if not everywhere, why not.

### An analogy

An airline flying a route with two aircraft types: every safety check in the manual must be done on both, and where a check does not apply to one type (it has no such part), the manual says so, rather than quietly skipping it.

### How TheTaaJ does it

`docs/tier1-tests.md` (K168, entry 325) lists every part of `make test64` and where it stands on AArch64:

- **Run on both CPUs**, either one part that boots both inside (`ipcbench64-test`, `netbench64-test`, `unsafe-check`, ...), or a part per CPU (`NAME64-test` and `aarch64-NAME-test`: `power`, `thread`, `bigmem`, `handles`, `clang`, `llvm`, `fuzz`, `tcp`, `gui`, and many more). Entry 325 added `aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`, `aarch64-lossy-test`, `aarch64-mnt-test`, `aarch64-log-test`: the same scripts, given the CPU.
- **Not a CPU's test**: run on the build machine whatever TheTaaJ runs on (`kernel64-test`, `coverage`, `idl-check`, the `bigendian-*` Miri parts).
- **Not yet on AArch64**, with what each needs and whose lane it is: tests started through the PC's loader (`crash64-test`, `gdb64-test`, `ab64-test`, ...), the fault kernels, the SATA/NVMe/USB/audio controllers, `debug64-test`, `smp64-test` (twenty CPUs need GIC v3), and two benchmarks.

Porting the tests found real bugs: AArch64's longer crash reports were split in two by the log service (chapter [18](18-observability-and-debugging.md), section 5); `top`'s check for a form feed missed AArch64's escape-sequence clear; a second virtio-mmio disk was taken for the system's.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What Tier 1 means | All of `make test64` on both CPUs | "Boots on both": most bugs found on AArch64 were in what only a test would run (entry 325) |
| The gaps | Written in a table, with what each needs and whose it is | Left implicit: nobody would know what is missing (entry 325) |
| Porting a test | The same script, given the CPU | A copy per CPU: two scripts to keep in step (entry 325) |

### See it work

On the host: `make aarch64-top-test`, `make aarch64-trace-test`, `make aarch64-log-test` (each a few minutes, emulated). Read `docs/tier1-tests.md` for the full table.

### Read more

- [325 Tier 1 on both CPUs: the table, and six tests more on AArch64](../docs/journal/325-arch-3.md)
- [Tier 1 tests on both CPUs](../docs/tier1-tests.md)

---

## 11. A clean build in a container

### The idea

"It works on my machine" is the classic failure of build instructions: the developer's machine has a tool, a library, a file or a setting that the instructions forgot. The cure is to build regularly in a **fresh** environment that has nothing but what the instructions install. **Containers** make that cheap: Linux **namespaces** give a process its own view of mounts, process IDs and user IDs, so a fresh root filesystem can be unpacked and entered without a virtual machine. A **user namespace** lets an ordinary user be "root" inside it, without `sudo` on the host.

### An analogy

Testing a recipe by giving it to a friend with an empty kitchen and only the shopping list. If you, the author, cook it, you will use the spice you always have and forget to list it.

### How TheTaaJ does it

`tools/clean-build.sh` (entry 133) does what a new machine would:

Its header lists four steps, done in a container made for the run and thrown away after it:

1. Ubuntu's own minimal 24.04 image (`ubuntu-base`), its checksums' signature checked;
2. unpacked fresh and entered as root with `unshare`: a user namespace (no `sudo`: root inside is the user outside), a mount namespace and a PID namespace, with the machine's `/dev` so `/dev/kvm` works;
3. inside, the project's own `tools/setup-wsl.sh`, fetched from GitHub: it installs the packages and Rust, clones TheTaaJ with its submodules, builds the i686 cross compiler and the ISO;
4. the chosen commit (`main` unless told) checked out, and `make test64`, holding the machine's test64 lock (rule 13).

The container is made with `unshare --map-auto --map-root-user --mount --pid --fork`, with the host's `/dev` bound in (for `/dev/kvm`), a `/proc` of its own PID namespace, and the machine's test64 lock file bound in too, so the clean build still takes its turn. No Docker, no daemon. Entry 133's run took 2128 s (about 35 minutes) and found what the setup script had been missing.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The environment | Ubuntu's minimal image, checked, unpacked fresh each run | The developer's machine: it has what the instructions forgot (entry 133) |
| How to enter it | `unshare` with a user namespace | Docker or `sudo`: a daemon or root on the host, neither needed (entry 133) |
| What runs inside | The project's own `setup-wsl.sh`, then `make test64` | A separate script for the container: it would test itself, not the instructions (entry 133) |

### See it work

On the host (about 35 minutes; needs `uidmap` and a `/etc/subuid` range):

```
sh tools/clean-build.sh
```

Its log goes to `logs/clean-build-DATE.log` under its directory.

### Read more

- [133 A clean build from a fresh clone, in a container, with one command](../docs/journal/133-clean-build.md)

---

## 12. CI and night tests

### The idea

**Continuous integration** (CI) means every change is built and tested automatically, and the result is shown where people look. Hosted CI services run tests on rented machines, but they rarely offer KVM, many CPUs, or hours of runtime; TheTaaJ's full test needs all three. So it runs its own **runner**: a script on one of its machines.

A second idea is to **separate fast feedback from full checking**. During the day, a developer runs quick checks (the item's own tests, host tests, `unsafe-check`) and keeps working. At night, when nobody is waiting, the full test runs on each branch in turn. In the morning there is a report: what passed, what failed, why.

When branches build on each other, they form a **stack**: B needs A's code, A is not merged yet. The runner must test B on top of A's *tested* result, and if A fails, B's test is pointless.

### An analogy

A restaurant's night cleaning crew. During service the cooks wipe as they go (quick checks). After closing, the crew cleans every station thoroughly, one after another, and leaves a note for the morning: "station 3 needs a new filter". If a station is so dirty the next one cannot be cleaned (a shared drain is blocked), the note says so. The analogy breaks at `--merge`: the crew does not just report; for a branch that passed, it also does the merging, as the user has allowed in advance.

### How TheTaaJ does it

**The queue.** `tools/night-test.py` reads a queue: one branch a line, in order; `after BRANCH` stacks it on another. For each branch, in its own tree:

```
 queue:                       the runner, one branch at a time
   a-branch                   a-branch + main merged in       -> make test64 -> passed
   b-branch after a-branch    b-branch + a-branch's result    -> make test64 -> FAILED
   c-branch                   (waits for b-branch's fix, --wait; else "not run")
```

Its header says what happens in each step:

`tools/night-test.py:17-27`
```python
For each branch, in its own tree (../TheTaaJ-night, made the first time):
  1. the branch, with TheTaaJ's main merged in - or, `after` another, that
     one's tested result; TheKernel's branch of the same name, if there is
     one, the same way, and `kernel` pointed at it;
  2. `make test64`, holding the machine's test64 lock (rule 13), with this
     machine's LLVM 18.1.3 settings if it has them (~/opt/llvm-18.1.3);
  3. passed: the merges pushed to the item's branches (TheKernel's first),
     so that in the morning merge-item.py can merge it as it is;
  4. a line of the report: passed or failed, the time, the parts that
     failed, the log. A branch that does not merge, or whose base failed,
     says so.
```

**CI for every branch** (`--all`, entry 136). With no queue, the runner finds every branch on the server that `main` does not already contain, and `main` itself, and tests each whose newest commit has not been tested. Nothing is pushed: the result is posted as a **commit status** on GitHub (`gh`; context `MACHINE test64`), where the branch's session sees it. Only the project's own branches are tested - never a pull request or a fork, whose code would run on the project's machines (rule 14).

**Waiting for a fix** (`--wait MINUTES`, entry 136). A failed branch stops the queue. With `--wait`, the runner watches the branch; its session fixes the failure, runs `make test64-again`, and pushes; within a minute the runner tests the branch again and continues only once it passes.

**A retry before "failed"** (entry 149). A failing part is run once more (`make test64-again`) before the branch is called failed: a real failure fails twice, a boot that missed a timing window passes the second time - and the report names it as flaky, for the hunt. Before the retry, the failed parts' logs are copied aside (entry 289), so a failure that passed on retry can still be read.

**Merging what passed** (`--merge`, entry 139). The user gave a standing yes on 2026-11-27: an item whose whole `make test64` passed in the night run, on exactly what is merged, may be merged without asking again. If `main` moved during the test and the new commits touch this item's files or `kernel/abi`, the item is tested again first (rule 15). The first night (entry 140) tested and merged nine items, numbered 131 to 139, in 101 minutes from the first test to the last merge.

**A machine that slept** (entries 326, 329). A laptop or a Windows host may sleep during a run, and every boot in it then times out as if flaky. The runner compares the wall clock with the monotonic clock: the wall clock jumps over a sleep, the monotonic one does not.

`tools/night-test.py:480-486`
```python
# A run whose wall clock moved this many seconds more than its monotonic
# one slept: the clocks part by milliseconds when nothing does.
SLEPT_MIN = 60
# How often a run that slept is run again before its result is taken.
SLEPT_AGAIN = 3
# The seconds the last run (test()) slept.
LAST_SLEPT = [0.0]
```

`time.monotonic()` is Python's monotonic clock: it never goes backwards and, on Linux, does not count suspended time, while `time.time()` follows the wall clock. A run that slept is not a result: it is run again whole, up to three times.

**Not rebuilding what did not change** (entry 283). Checking a branch out and merging `main` rewrites files twice, the second time with the same content but a new modification time. `make` and the LLVM build saw the new time and rebuilt everything that depended on it: on 2026-12-01 about 4 of the day's 14.6 hours went to compiling LLVM again. Now a file whose content is what it was keeps its old time:

`tools/night-test.py:339-355`
```python
def keep_times(before, cwd):
    """Each file whose content is what it was in `before` gets its time
    back. Checking a branch out and then merging main in rewrites every
    file the two differ in twice - the second time with main's content
    again, but a new time - and make, and tools/build-llvm.py, rebuild
    what depends on it. On 2026-12-01 a branch from before entry 253 had
    an older libc/include/signal.h: both LLVMs were compiled again from
    nothing, four times in the day - about 4 of the day's 14.6 hours
    (entry 283). A file git did not really change keeps the time of the
    build before. Returns how many files got their time back."""
    kept = 0
    for path, (blob, when) in file_times(cwd).items():
        old = before.get(path)
        if old and old[0] == blob and old[1] != when:
            full = os.path.join(cwd, path)
            os.utime(full, ns=(os.lstat(full).st_atime_ns, old[1]))
            kept += 1
```

The comparison uses git's **blob** hash (the content's SHA): same hash, same content, so the old time is put back with `os.utime`. Other lessons of that day became checks in the runner: `ready-check.py --full` before the test (section 16), the tracked files the build changed, `git clean` of what the branch before left untracked, and the queue read again before each branch.

**The race hunt after the queue** (`--hunt ROUNDS`, entry 156): with the queue done, the runner hunts on `main` (section 5), continuing from the night before.

Every line of a night log is stamped `[mm:ss]` since the start, and the end has `night-test: CPU N s user, N s system` - the raw material for rule 17: each test day's slow or failed things are measured, fixed at their cause, and written down.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where CI runs | Own machines, a Python script | A hosted service: no KVM, too few CPUs, hours of runtime (entry 136, inferred) |
| Day and night | Quick checks by day, the full test at night | The full test before every push: a full run per push, CPUs taken from the sessions (entry 135) |
| Stacks | Tested on the previous one's tested result | Each on `main`: the item needs code not on `main` yet (entry 139) |
| A failure | Stops the stack; waits for the fix with `--wait` | Test the next anyway: it is stacked on a failed result, so the work would be done twice (entry 136) |
| A part fails once | Retried, reported as flaky | Failed at once: a timing miss cost a whole night (entry 149) |
| Merging | Done by the runner, under the user's standing yes | Ask every morning: the test on exactly what is merged is the condition already (entry 139) |
| A run that slept | Run again whole, up to 3 times | Its failures taken as real: ten hours asleep failed three parts (entry 326) |
| File times | Kept for unchanged content | Left as git wrote them: LLVM rebuilt four times in a day (entry 283) |
| Results for other sessions' branches | A commit status on GitHub | Pushed merges: those branches are other sessions' (entry 136) |
| Pull requests | Never tested | Tested like branches: their code would run on our machines (rule 14) |

### See it work

On the host (the runner is meant for a night, but its stand-in runs in minutes):

```
NIGHT_TEST="make unsafe-check" python3 tools/night-test.py
```

runs the queue with `make unsafe-check` instead of `make test64`; with a stand-in nothing is pushed or posted. A real night is `python3 tools/night-test.py --wait 60 --merge`, typically several hours. The report lists each branch as passed or failed, with its time and the parts that failed.

### Read more

- [135 Night tests: develop by day, run the full test at night](../docs/journal/135-night-test.md)
- [136 Our own CI: every branch of ours tested, the result beside it on GitHub](../docs/journal/136-ci.md)
- [139 Stacks kept stacked, merges rehearsed by day, and the night runner merges what passed](../docs/journal/139-merge-tools.md)
- [140 The first night: nine items tested and merged, and what it found](../docs/journal/140-night-2026-11-27.md)
- [149 The night, faster and fairer](../docs/journal/149-night-speed.md)
- [283 What 2026-12-01's night tests taught: half the time was waste](../docs/journal/283-test-lessons.md)
- [289 A failed try's logs kept before the retry](../docs/journal/289-night-keep-logs.md)
- [326 What the night of 2026-12-04 taught](../docs/journal/326-test-lessons-2.md)

---

## 13. The merge script and numbers given at merge

### The idea

When several people (or sessions) work in parallel, anything **numbered from a shared sequence** is a collision waiting to happen: two branches both take "entry 140", and whichever merges second must renumber. The standard way out is to **assign numbers at merge time**: a branch uses a placeholder, and the merge step, which is serialized (only one merge happens at a time, enforced by git refusing a push that is not a fast-forward), replaces it with the next free number.

A merge with many manual steps also goes wrong in the middle: the second step fails, the third runs anyway on a half-done state. Scripts fix this by doing the steps in order and **stopping** at the first failure, undoing what they can.

### An analogy

A deli counter's ticket machine: customers do not pick their own numbers; they take one at the counter, where only one ticket comes out at a time. Writing your own number on your hand before arriving is how two people end up with "42". Where the analogy stops: a deli ticket is just a number, but here the number must be written into many places at once - a file name, a title, notes, a table row - and nowhere else.

### How TheTaaJ does it

A branch's journal entry is written with a placeholder in the file name and title; new work items carry a question mark and a word instead of a number. `tools/merge-item.py` (entry 125, written after a merge that went half wrong) does the merge:

1. merges the branch (TheKernel's and TheBootloader's first, TheTaaJ last);
2. takes the next free journal number and the next free item numbers, and replaces the placeholders - **only in lines the branch added**, so text that merely mentions a placeholder elsewhere is never touched;
3. adds the entry's row to `docs/journal/README.md` and rebuilds `docs/testing-notes.md`;
4. commits it all as **one** commit, the merge itself (entry 131: before, the README row was a commit of its own, and 46 of 196 commits on `main` were such rows);
5. pushes; if the push is refused because someone merged first, it undoes the local merge and says so, so the next try starts clean.

**Code from elsewhere is never numbered** (entry 348). LLVM's source happens to use the placeholder's three letters as a field name. When a port's patch file was "numbered" at merge, the patch no longer applied and a test failed on `main`. The script now skips such files:

`tools/merge-item.py:111-119`
```python
# Code from elsewhere is never numbered: LLVM names a field with the
# placeholder's three letters (utils/TableGen/X86ModRMFilters.h), and
# numbering it broke ports/rustc/llvm-taaj.patch at rustc-1's merge - the
# patch no longer applied and rustc64-test failed on main (boot-4's night
# test, 2026-12-06); llvm-23b's merge had changed ports/llvm's copy the
# same way. A port's own files (ports/*/UPSTREAM, its journal) are
# written in TheTaaJ, but say nothing that is numbered at a merge.
def upstream(name):
    return name.startswith("ports/") or name.endswith((".patch", ".diff"))
```

`str.endswith` accepts a tuple, matching any of its strings. The project's rule 16 extends the idea to numbers *in code*: a new system call or message kind in `kernel/abi` is written as the next free number of `main` at the time, and if `main` takes it first, the branch takes the next one when it merges `main` in. Only `abi` holds the number; everything else uses its name.

**Helpers around it** (entry 139): `tools/merge-main.py` merges `main` into a branch, settling the conflicts that are always the same kind; `tools/merge-rows.py` merges two branches' changes to different rows of one table without a conflict (entry 132); `tools/restack.py` keeps a stack stacked after the one below it changes; `tools/merge-rehearsal.sh` rehearses tonight's merges by day, to find conflicts while their sessions are awake.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When numbers are given | At merge, by the script | When the branch starts: two branches took the same number (rule 5) |
| What is renumbered | Only the branch's added lines | Every match in the files: text that mentions a placeholder would change (entry 125) |
| Code from elsewhere | Never renumbered (`ports/`, `.patch`, `.diff`) | Treated like project text: an LLVM patch broke (entry 348) |
| Commits per merge | One, the merge itself | The merge, then a README commit: a quarter of `main`'s commits were rows (entry 131) |
| A refused push | Undo the local merge and stop | Leave the state: the next attempt merged on a half-done one (entry 125) |
| Pull requests | Not used; branches merged by the one who did the work | Pull requests with a reviewer (tried in entry 106): back to branches in entry 107, conflicts avoided at merge |

### See it work

On the host: `sh tools/merge-item-test.sh` runs the merge script against throwaway repositories (the script's own test). `python3 tools/testing-notes.py` rebuilds `docs/testing-notes.md` (a second; it fails with a clear message if an entry has no `## Testing note`).

### Read more

- [125 A merge script, after a merge that went half wrong](../docs/journal/125-merge-script.md)
- [131 One commit per merge](../docs/journal/131-one-merge-commit.md)
- [348 Upstream's code numbered at a merge, and a test that depended on rust-src](../docs/journal/348-fix-rustc-patch.md)
- [106 How we work: pull requests, one reviewer, and the one who merges](../docs/journal/106-how-we-work.md)
- [107 Back to branches: no pull requests, conflicts avoided at merge, three machines named](../docs/journal/107-back-to-branches.md)

---

## 14. The journal, testing notes and the work list

### The idea

A project's history in commit messages answers "what changed"; it rarely answers "why this way and not another", "what was tried and failed", or "how do I check it works". A **design journal** (also called an engineering log, or a collection of decision records) keeps those, one entry per piece of work. A **work list** (backlog) keeps what is still to do, who does it, and what waits for what.

### An analogy

A ship's logbook and its maintenance schedule. The logbook says what happened each day and why the captain decided what they did; the schedule says what is due, in what order, and who is responsible. A new captain reads both before sailing. The analogy breaks only in that a ship has one captain writing at a time; here many sessions write at once, which is why the lists are split so that two writers rarely touch the same lines.

### How TheTaaJ does it

**The journal** is `docs/journal/`, one file per piece of work, numbered at merge, 350-odd entries today. Rule 10 asks every feature, bug fix, test or tooling change for an entry with the same sections: why, how it fits together, design decisions, bugs, how it was checked, what is still missing, what was learned, and a **testing note**. Every chapter of this book draws on them. `docs/journal/README.md` is the index, a row per entry.

**Testing notes, collected.** The last section of each entry, `## Testing note`, says how to see the work working. `tools/testing-notes.py` copies every note, from entry 044 on, into `docs/testing-notes.md`, so a run of steps can be tested in one sitting. That file is generated: never edited, never merged by hand; on a conflict in it, take either side and run the script again.

`tools/testing-notes.py:7-19`
```python
for path in sorted(glob.glob("docs/journal/[0-9][0-9][0-9]-*.md")):
    number = int(os.path.basename(path)[:3])
    if number < 44:
        continue
    text = open(path).read()
    title = text.split("\n", 1)[0].lstrip("# ").strip()
    if "\n## Testing note\n" not in text:
        # Said plainly: on 2026-12-01 a bare IndexError, deep in
        # merge-item.py's output, was all that said why desktop-rest was not
        # merged (entry 283). tools/ready-check.py finds it before the test.
        sys.exit(f"testing-notes: {path} has no '## Testing note' section - every entry from 044 on needs one")
    note = text.split("\n## Testing note\n", 1)[1].strip()
    out.append(f"\n---\n\n## {number:03d} · {title}\n\n[The entry](journal/{os.path.basename(path)})\n\n{note}\n")
```

**The work list** is `docs/who-does-what.md` (the rules, who is doing what now, what waits for what) and `docs/items/`, a file per **era** (a group of related items: era 13, era 14, ... era 29, plus `later.md` and each machine's own). Entry 132 split one 954-line file into these, so two branches that change different rows of different files no longer conflict; `tools/merge-rows.py` settles changes to different rows of one table. `tools/work-list-move.py` moves an item between files. Each item has an owner, an order and notes; when it is done, its notes say **Done (entry N)**.

The rules in `docs/who-does-what.md`, in brief: one branch per piece of work (1); nothing merged without the whole `make test64` on exactly what is merged and the user's yes, or the standing yes for the night queue (2); one commit author on every machine (3); work follows dependencies (4); numbers and shared lists are done at merge (5); keep the work list current in the same branch (6); only one machine changes the bootloader (7); keep changes to shared files small (8); machine-local settings stay out of commits (9); everything gets a journal entry (10); submodules merged first (12); one `make test64` at a time per machine, sessions in their own trees and lanes (13); the repositories are public: no secrets, no pull requests from outside run (14); when `main` moved, test again if it touched what you touched (15); numbers in code given at merge (16); every test day learned from (17). A "Before merging" checklist follows: concurrency (a waker changes what the waiter reads last), untrusted input checked, the ABI in step, both architectures, tests for timing written by the rules of section 5, and `ready-check.py` passing.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the "why" lives | A journal entry per piece of work, with fixed sections | Commit messages: no room for alternatives, bugs and lessons (rule 10) |
| Testing notes | Collected into one generated file | Read entry by entry: a run of steps could not be tested in one sitting (`testing-notes.py`) |
| The work list | Rules in one file, items a file per era | One big file: every branch changed it, and every merge conflicted (entry 132) |
| Rows in one table | Merged row by row (`merge-rows.py`) | git's line merge: two rows changed side by side conflict (entry 132) |

### See it work

On the host: `python3 tools/testing-notes.py` rebuilds the collected notes; `python3 tools/lanes-check.py` checks every open item is in one lane and ends `lanes-check: every open item is in one lane`.

### Read more

- [132 The work list split: the rules in one file, the items a file per era, rows merged one at a time](../docs/journal/132-work-list-split.md)
- [Who does what](../docs/who-does-what.md)
- [Testing notes, collected](../docs/testing-notes.md)

---

## 15. Lanes, machines and sessions

### The idea

Parallel work goes faster only if the parallel workers rarely touch the same thing. The standard way to arrange that is **partitioning by ownership**: divide the code into areas, give each area to one worker, and write down which files are whose. Conflicts then happen only at the edges, and the edges are known in advance.

Parallel *testing* has the opposite need: tests that measure time must not compete for CPUs. So the machine's heaviest job - the full test - must be **mutually exclusive**: one at a time, enforced by a lock rather than by good manners.

### An analogy

A swimming pool divided into lanes: swimmers in different lanes never collide, and each lane has its own pace. The lifeguard's rule that only one swimmer at a time may use the diving board is the test lock. The analogy breaks at the lane ropes: a pool's lanes are physically separate, but code lanes share files at their edges, which is why the lane file lists which files are each lane's own.

### How TheTaaJ does it

**Lanes** (entry 113, `docs/lanes.md`): fourteen lanes, each a set of items that change the same files, each worked by one session on one machine: for example `ipc`, `memory`, `ci`, `network`, `services`, `sched`, `boot`, `devices`, `desktop`, `files`, `taajfs`, `libc`, `crypto`, `arch`. Each lane's table gives its order of items, which files are its own, and what it waits for from other lanes. `tools/lanes-check.py` checks that every open item is in exactly one lane.

**Machines** (`docs/machines.md`): three, with names that appear in session names. Two run KVM under WSL2; one is a virtual machine without KVM, whose every boot is emulated, and which holds the reference host versions (LLVM 18.1.3, glibc 2.39) for the byte-for-byte compiler tests. The table records each machine's hardware and measured times; for example `make test64`, all 48 parts at the time, took about 14 minutes on both of the first two machines measured, because the AArch64 parts (emulated everywhere) were the longest.

**Sessions.** A session is one worker on one lane on one machine, named `MACHINE/LANE`. It starts with one line ("You are MACHINE/LANE. Read docs/start-here.md."), and makes its own working tree:

`tools/new-session.sh:4-19`
```sh
#   sh tools/new-session.sh LANE
#
# LANE is one of the lanes of docs/lanes.md (ipc, memory, sched, ...).
# Run it from this machine's first TheTaaJ checkout, the one that has
# built the i686 cross compiler (toolchain/i686). It makes TheTaaJ-LANE
# next to that checkout:
#
#   - a git worktree of TheTaaJ at origin/main, detached: the session
#     makes each item's branch with `git switch -c NAME`;
#   - its submodules (kernel, bootloader) at the commits main points to;
#   - toolchain/i686 linked to this checkout's: it is only read.
#
# If TheTaaJ-LANE is already there, it is left as it is: a session keeps
# one tree for all the items of its lane. Its build/ starts empty, so the
# first `make test64` there builds the ports (LLVM, Clang, lld, libc++)
# once: about 40 minutes, so start it early and work while it runs.
```

A **git worktree** is a second working directory of the same repository: its own checkout and its own `build/`, sharing the object store. Two sessions never share a checkout.

**One `make test64` at a time** (rule 13): every full test holds a machine-wide lock file, `/tmp/taaj-test64.lock`, through `flock`:

```
flock /tmp/taaj-test64.lock make test64
```

The night runner, the race hunt (per round, so a session's own test can come between two rounds), `queue-check.sh` and the clean-build container all take the same lock.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Dividing the work | Fourteen lanes by the files they change | Items taken in era order by whoever is free: sessions collided in the same files (entry 113) |
| Trees | A worktree per session | Sessions sharing a checkout: one's build or checkout breaks the other's (rule 13) |
| Full tests | One at a time per machine, by a lock | Trusting sessions to take turns: two at once fail timing tests (rule 13) |
| Lane status | In the work list, not in the lane file | Two places for status: they drift (`docs/lanes.md`) |

### See it work

On the host: `python3 tools/lanes-check.py` (a second). Read `docs/lanes.md` for the lanes and their files, `docs/machines.md` for the machines and measured times.

### Read more

- [113 Fourteen lanes: the eras worked in parallel, and a brief for every new session](../docs/journal/113-lanes.md)
- [119 Rules 1 and 3 of threads.rs, tested](../docs/journal/119-thread-rules.md) (rules checked by breaking them on purpose)
- [Lanes](../docs/lanes.md)
- [The machines](../docs/machines.md)

---

## 16. Ready-check and night-checks

### The idea

The night test is the expensive check: a full run per branch. Every failure it finds that a cheaper check could have found is a waste of a night's time. **Shift-left** is the name for moving checks earlier in the pipeline: find cheaply, early, whatever can be found cheaply. Two kinds are worth doing before a branch is queued:

- **Static readiness**: is the branch's paperwork complete (its journal entry has every section, its lock files match its manifests, its unsafe code is documented)? These take seconds.
- **Targeted testing**: which parts of the full test does this change affect? Run those now. New tests in particular have never been run by any night, and fail most often.

### An analogy

Checking that you have your passport, tickets and visa before going to the airport, rather than at the gate. And if you packed something new, checking that it fits the cabin rules at home, not at security. Neither replaces the airport's own checks; they just make failing there rare.

### How TheTaaJ does it

**`tools/ready-check.py`** (entry 283) checks: the journal entry's sections (including `## Testing note`), `lanes-check`, that every part named in the Makefile's lists exists in order, and that every `Cargo.lock` is in step with its `Cargo.toml`. `--full` adds `make unsafe-check`. It ends:

`tools/ready-check.py:150-154`
```python
for problem in problems:
    print(f"ready-check: {problem}")
if problems:
    sys.exit(1)
print(f"ready-check: ready{' (with unsafe-check)' if FULL else ' (without unsafe-check: --full)'}")
```

The night runner runs it first, but each problem found there has already cost a wait for a fix: on 2026-12-01, four full runs, about 95 minutes (entry 283).

**`tools/queue-check.sh`** (entry 353, "night-checks") is a branch's own check before it is queued:

`tools/queue-check.sh:1-17`
```sh
#!/bin/sh
# queue-check.sh [BASE] - a branch's own check before it is put in the
# night queue: what the night test would find first, found in minutes.
#
#   flock /tmp/taaj-test64.lock tools/queue-check.sh        (BASE: origin/main)
#
# Run in the branch's tree, with the branch checked out (detached is
# fine) and pushed:
#   1. main must be merged in: the night tests the branch on main, and a
#      branch that does not merge, or whose stack moved, is passed over;
#   2. tools/ready-check.py --full, as the night runs it first;
#   3. the parts the branch touches (tools/touched-parts.py: its new
#      parts, the parts whose rule or script changed, and boot64-test
#      and aarch64-test always), with make -k.
# It does not replace the night's whole test64. Proposed by MaK-WSL and
# agreed by the user on 2026-12-07, after a night where most failures
# were a branch's own new tests failing on their first run.
```

**`tools/touched-parts.py`** chooses the parts from the diff: a part that is new in `TEST64_PARTS`, a part whose Makefile rule changed, a part whose rule names a changed file (directly or through a variable), and always `boot64-test` and `aarch64-test`, "a kernel, a library or a program change shows there first, on both machines". It prints the parts, one a line, and why each was chosen on stderr.

**`tools/disk-room.sh`** guards against a quieter waste. Tests write to their disk images while they run (files, logs, crash reports, swap); a disk made too full failed in the middle of a test, *as something else*. Checked where the disk is made, the cause is found in the first second:

`tools/disk-room.sh:18-29`
```sh
free=$("$TFSTOOL" ls "$DISK" 2>/dev/null | grep -Eo '[0-9]+ blocks free' | grep -Eo '^[0-9]+')
if [ -z "$free" ]; then
    echo "FAIL: disk-room: could not read how much of $DISK is free"
    exit 1
fi
if [ "$free" -lt "$MIN" ]; then
    size=$(( $(stat -c %s "$DISK") / 4096 ))
    echo "FAIL: disk-room: $DISK has $free blocks free of $size ($((free * 4)) KiB) after its files;"
    echo "      its tests need $MIN at least (TEST_DISK_MIN_FREE). Make the disk bigger:"
    echo "      TEST_DISK_BLOCKS, BOOT_TEST_DISK_BLOCKS or BOOT_PUT_DISK_BLOCKS, or the size the rule gives."
    exit 1
fi
```

`TEST_DISK_MIN_FREE` is 192 blocks (768 KiB) in the Makefile. This is a general testing lesson: a precondition that is checked fails with its real cause; one that is not fails later as a confusing symptom.

```
 by day (minutes)                                   at night (hours)
 ----------------                                   ----------------
 own tests, host tests, unsafe-check
      |
 ready-check.py [--full]  ---- paperwork ok?
      |
 queue-check.sh           ---- main merged in? touched parts pass?
      |                                             night-test.py:
 push; add to the queue  ------------------------>    ready-check again
                                                      make test64 (whole)
                                                      retry once, then report
                                                      --merge: merge-item.py
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Paperwork checks | Before queuing, in seconds (`ready-check.py`) | Found by the night: each cost a wait for a fix, 95 minutes in one day (entry 283) |
| A branch's own tests | Run before queuing (`queue-check.sh`) | Left to the night: most of a night's failures were new tests on their first run (entry 353) |
| Which parts | Chosen from the diff, plus the two boot tests always | All of `make test64`: that is the night's job; this is minutes (entry 353) |
| A full test disk | Checked where the disk is made | Found as some other failure, mid-test (entry 353) |

### See it work

On the host, in a branch's tree with the branch checked out:

```
python3 tools/ready-check.py
python3 tools/touched-parts.py
flock /tmp/taaj-test64.lock tools/queue-check.sh
```

The first ends `ready-check: ready (without unsafe-check: --full)`; the second lists parts; the third ends `queue-check: passed - ready for the night queue` (minutes, depending on the parts).

### Read more

- [353 Checks before the night: room on the test disks, and a branch's own parts](../docs/journal/353-night-checks.md)
- [283 What 2026-12-01's night tests taught: half the time was waste](../docs/journal/283-test-lessons.md)

---

## Summary

- Kernel logic lives in a library tested on the host with `cargo test`; shared formats are in `kernel/abi`; `make kernel64-test` runs every crate's host tests, and a bug fix comes with a test that fails without it.
- Boot tests run the real system in QEMU, type at its shell through `KEYS`, wait for the shell's `[shell] ran "TEXT"` of the exact line typed, and count silence rather than total time.
- Boot slots, taken through a gate, keep parallel boots from starving each other of CPUs.
- `make test64` builds the shared parts once, runs `smp64-test` alone, then about 126 parts in parallel, longest first by measured times, keeps going after failures, and records what failed for `make test64-again`; only the whole run qualifies a merge.
- KVM runs the x86_64 boots at full speed, and timed work is sized per accelerator; AArch64 is emulated everywhere.
- Flaky tests are hunted by repetition with every file of a failing round kept (`race-hunt.sh`, `make repeat`) and fixed at their cause, in the test or the kernel.
- Miri checks the host tests of every crate with `unsafe` for undefined behaviour; the coverage floor only rises; `unsafe-check` makes every `unsafe` give its reason.
- A syscall fuzzer runs children with no handles making seeded random calls; libFuzzer with sancov fuzzes 11 parsers on the host.
- Tier 1 means all of `make test64` on both CPUs; `docs/tier1-tests.md` lists every part and every gap.
- A clean build in a fresh container (`unshare`, no Docker) checks the setup instructions.
- The night runner tests queued branches one by one on `main` (or on the branch below in a stack), retries a failing part once, detects a machine that slept, keeps file times for unchanged content, posts CI results to GitHub, and merges what passed under the user's standing yes.
- Numbers (journal entries, items) are given at merge by `merge-item.py`, only in added lines and never in upstream code, in one commit per merge.
- The journal records why; testing notes are collected into one generated file; the work list is split by era so branches rarely conflict.
- Fourteen lanes divide the work by files; each session has its own worktree; one `make test64` per machine at a time, by a lock.
- `ready-check.py`, `queue-check.sh`, `touched-parts.py` and `disk-room.sh` find in minutes what a night would otherwise find in hours.

## Glossary

- **Unit test**: a test of one small piece of code in isolation.
- **Integration (end-to-end) test**: a test of the whole system running, here a boot in QEMU.
- **QEMU**: an emulator and virtualizer that runs TheTaaJ as a guest.
- **Silence limit**: a timeout that restarts whenever new output arrives.
- **Boot slot**: a lock file standing for one host CPU, held by a boot per emulated CPU.
- **Gate**: one extra lock held while taking several, to avoid deadlock.
- **Part**: one target of `make test64`.
- **LPT (longest processing time first)**: starting the longest jobs first to finish sooner.
- **`.PHONY`**: a make target that is not a file and is always considered out of date.
- **TCG**: QEMU's instruction-translating emulator.
- **KVM**: Linux's hardware virtualization, running guest instructions directly on the CPU.
- **Flaky test**: a test that passes and fails on the same code.
- **Race hunt**: running tests many times to make rare failures appear, keeping their evidence.
- **Undefined behaviour (UB)**: an operation Rust's rules forbid, whose result the compiler need not define.
- **Miri**: an interpreter for Rust's MIR that detects undefined behaviour.
- **Stacked Borrows**: a model of Rust's aliasing rules that Miri checks.
- **Code coverage**: which lines or branches the tests ran.
- **Ratchet / floor**: a limit that can only move one way.
- **Fuzzing**: testing with large amounts of generated input.
- **Coverage-guided fuzzing**: fuzzing steered by which branches each input reached.
- **sancov**: LLVM's sanitizer-coverage instrumentation that libFuzzer reads.
- **Seed**: the starting value of a pseudo-random generator; the same seed gives the same sequence.
- **Clippy**: Rust's linter.
- **Tier 1**: a platform guaranteed to pass the full test suite.
- **Namespace (Linux)**: a per-process view of mounts, PIDs or user IDs, the basis of containers.
- **Continuous integration (CI)**: building and testing every change automatically.
- **Commit status**: a pass/fail mark on a commit, shown on GitHub.
- **Runner**: the machine or script that runs CI jobs.
- **Stack (of branches)**: branches each built on the one below, not yet merged.
- **Monotonic clock**: a clock that never goes backwards and does not count suspended time.
- **Placeholder**: text in a branch standing for a number given at merge.
- **Fast-forward**: a push that only adds commits on top; git refuses others, serializing merges.
- **Design journal**: a record of each piece of work: why, how, alternatives, lessons.
- **Testing note**: an entry's last section, saying how to see the work working.
- **Era**: a group of related work items.
- **Lane**: a set of items that change the same files, worked by one session.
- **Session**: one worker on one lane on one machine, with its own worktree.
- **Git worktree**: an extra working directory sharing one repository's objects.
- **Shift-left**: moving checks earlier, where they are cheaper.
