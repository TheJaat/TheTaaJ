# What boot-4's test64 found: a self-test that judged a busy machine, and sound behind the disk (test-day-fixes-2)

*Journal entry #351 · MaK-WSL/sched, 2026-12-04. Two causes behind failures in `boot-4`'s test64 of 2026-12-04 (15:05-15:41), fixed on their own branch, stacked on `arch-k205`. Written and built in the day; measured in the night test, as the user asked ("do the development only, we will do the testing later on at the night").*

## The test64 of boot-4

Six parts failed. None goes through what `boot-4` changed (the UEFI loader's signature check): `virtio-modern64-test`, `aarch64-clang-test`, `fsbench64-test`, `libmake64-test`, `deskbench64-test`, `audio64-test`. Run again alone (`make test64-again`, 15:43-15:47), four passed; `audio64-test` and `fsbench64-test` failed again.

The four that passed share one picture: between 15:19 and 15:25 about a dozen machines (under KVM and emulated alike) each said `CPU 0 had no tick for` 1-4 s, and init's watchdog stopped services that had done nothing wrong. Machines do not share a kernel; they share the host. The host's kernel log has WSL's own `mini_init: drop_caches: 1` at 15:21:02 and 15:21:35 (241 of them since 2026-11-27): WSL's automatic memory reclaim empties the page cache when the CPUs look idle, and every QEMU's disk image and firmware is then read again at once. The times match only in part (one stall came before the first drop), so this is the suspect, not the proven cause; whether to turn it off (`autoMemoryReclaim` in `.wslconfig`, which needs `wsl --shutdown`) is for the user. Not fixed here.

The other two are this entry's.

## Bugs

1. **The wake-up self-test panicked a busy boot.**
   - **Evidence:** `fsbench64-test`'s x86_64 2-CPU boot (`fsbench64.log.x86_64.2.mount`) stopped with `KERNEL PANIC: ... only 18 CPUs were interrupted in 40 wake-ups`, on a quiet host, at 15:46. The same assertion stopped an AArch64 boot in the night of 2026-12-01 (`only 0`, entry 295).
   - **Cause:** `selftest::system::wakeups` required an interrupt between CPUs for half of its 40 rounds. But the scheduler interrupts only an idling CPU (`offer_from` claims a CPU whose `idling` is set). A CPU busy with another thread - a worker of the boot, a service starting - takes the woken thread at its next switch, with no interrupt. So the count depended on how busy the other CPUs happened to be, and a boot on a loaded host could fail with a correct kernel.
   - **Fix:** before each wake-up the test waits up to 2 ms for another CPU to idle (`threads::cpu_idling`, from the scheduler's published `idling`), and counts the rounds that had one (`judged`). It requires an interrupt for half of those, and judges nothing (saying so) when fewer than a quarter of the rounds had an idling CPU. A kernel that never interrupts still fails on any quiet boot; a busy machine no longer does. The line now says how many rounds were judged.
   - **Proof:** tonight's test64 (every boot runs it).

2. **Sound behind the disk.**
   - **Evidence:** `audio64-test` failed in both test64 runs of the day: the recording's fourth tone, two beeps mixed for 3 s, came out in pieces - `1776 ms, 439 Hz`, then 30, 79, 206, 451, 320 ms with silence between. It passed in 7 smaller runs (alone, and next to 2 other tests).
   - **Cause (the likely one):** the mixer sends the sum 10 ticks (100 ms) ahead, and the card plays silence when that runs out. init started `mixer` and `audio` at the default priority, below the watched services (`fs`, the disk drivers, -3) that load a program. The gaps begin where the second `beep` is started, which is a program being loaded. With other boots running, that took longer than 100 ms.
   - **Fix:** init gives both the interactive priority (-5), the priority of the path from a key to the screen. Both take little CPU.
   - **Not shown yet:** the failure was not reproduced in the day. In the second failed run the host's disk was busy (I/O "full" pressure up to 10%), and a stalled QEMU would gap the sound whatever the guest's priorities. If the night still hears gaps, the next step is a longer lead.

3. **The night runner ended the night on a dropped connection.**
   - **Evidence:** the night test of 2026-12-04, at 11:46 the next morning, while it waited for a fix to `shell-2`: `RuntimeError: git ls-remote origin refs/heads/shell-2: Connection closed by 20.207.73.82 port 22`, and the runner exited. The minute before, it had said `the network failed (ssh: Could not resolve hostname github.com ...) - again in 60 s`: the network was going and coming back.
   - **Cause:** `tools/night-test.py` tries git's calls to GitHub again only when git's message is one of `NETWORK_FAILED`'s. That list had `Connection closed by remote host`, but ssh names whoever closed the connection, here GitHub's address and port.
   - **Fix:** `Connection closed by`, whoever it was, and `kex_exchange_identification` (ssh's key exchange cut short). Not "Could not read from remote repository": git says it for a locked key too, and waiting does not mend that.
   - **Proof:** the pattern matches `Connection closed by 20.207.73.82 port 22`, `ssh: Could not resolve hostname github.com` and `kex_exchange_identification: read: Connection reset by peer`. It does not match `Permission denied (publickey).` or `ERROR: Permission to x denied`.

- **The AArch64 boots still wanted the wake-up line's old ending** (the night test of 2026-12-07, first try: every AArch64 boot with more than one CPU, `smp4` and the four page-size boots among them, "no line matching: ... interrupts between CPUs\)"). The cause: the line now ends `N rounds with a CPU idling` (above), and `check-boot.sh` (the PC's) matched only its start, but `aarch64-test.sh` matched the whole line. The fix: `aarch64-test.sh` wants the new ending. Proof: its pattern matched the lines of that night's `smp4` and `pages-64k` boots (`grep -Ec`: 1 each); then the night test.

## What changed

- `kernel64/src/sched.rs`: `Scheduler::idling(cpu)`.
- `kernel64/src/threads.rs`: `cpu_idling(cpu)`.
- `kernel64/src/selftest/system.rs`: the wake-up test as above.
- `user/src/bin/init.rs`: `mixer` and `audio` prioritized.

## Testing note

- For the night: the whole test64. The wake-up line now ends `N rounds with a CPU idling`. `audio64-test` must hear the four tones.
- Lesson of the day: a failed run's logs are copied before any rerun. The first failed `audio64.log` was overwritten by a passing rerun, and with it the guest's side of the failure.
