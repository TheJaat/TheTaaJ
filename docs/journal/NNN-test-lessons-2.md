# What the night of 2026-12-04 taught: a full disk, a sleeping machine, and six parts that failed once

*Journal entry #NNN · a tooling step, TheJat-WSL/ci, 2026-12-04. The night test of TheJat-WSL's seven stacked branches (`net-7` ... `arch-3`, merged as entries 319-325), measured from the logs in `~/.cache/taaj-night/logs/20261204-*`. Rule 17: whatever cost time is found, fixed where it is ours, and written down for whoever it belongs to.*

## Where the time went

Two runs of `tools/night-test.py --merge --wait 60`: the first from 00:20 UTC, which stopped at the first branch; the second from 02:10 UTC, which merged all seven by 15:30.

| What | Wall time | Cause | Now |
|---|---|---|---|
| First run: `net-7` failed `aarch64-basics-test` twice, then waited 60 min for a fix | 35 min 32 s of tests + 61 min waiting + 78 s retry | **A real bug**, in TaajFS: a full volume could not commit (below) | Fixed on `net-7` before the second run (4095ac6f, entry 319) |
| The machine slept, 04:10 to 14:00 UTC, in the middle of `crypto-1`'s run | about 10 hours; that run was lost | The host (Windows) suspended the machine with WSL in it | Not the code's. The night test needs a host that does not sleep |
| `crypto-1`'s rerun: `aarch64-thread-test` | 5 min 05 s | K98's check under load (MaK-WSL's, below) | Written down in `crypto-1`'s entry (324) and here |
| Five parts that failed once and passed when run again | 53.6 + 59.6 + 166.1 + 297.8 s = 9 min 37 s | Below, one by one | Two fixed here; three for MaK-WSL |

`crypto-1`'s first run also failed `boot64-test` and `boot64-uefi-test`: they were running when the machine went to sleep, and passed on the rerun. They are not counted as flaky.

## Bugs

- **A full TaajFS volume could not commit, and the file service went round in a loop until init gave up** (`aarch64-basics-test`, the first run). Already fixed on `net-7`, entry 319: TaajFS keeps room for a commit's free map, and a spare for removals. It is written down here because of what hid it. `basics speed` wrote 4 MiB to a volume of 4 MiB and **never checked a write**. On x86_64 the writes were refused one by one as full, and the test still said "4 MiB written". On AArch64 the timing put the refusal at the commit instead, and the file service ended. **Now `basics.c` checks every write and the close**, and says which write failed and why. Its disk has been 8 MiB since main's kernel at entry 318, so the speed test now really writes its 4 MiB.
- **`mnt64-test` (`parted`, on `arch-3`): `ls /mnt` found nothing.** init's watchdog asks a service whether it is there **as soon as it is started**, with the usual patience of 2 s. `mnt` mounts its FAT volume before it serves anything, and on an NVMe disk, with a dozen other machines running beside it, that took more than 2 s. init stopped it as silent just after it said `ready`, and the shell's `ls` lost its answer. A service *restarted* already had a second before its first ping; a service *started* had none. **Now, until a process has answered once, init allows it 5 s** (`START_PATIENCE`, or the service's own patience if longer); after that, its usual patience. 5 s and no more, so that a service stuck at its start is still stopped, started again and stopped five times inside a service file's usual 30 s, and init still gives up on it. The `[init] X has not answered for N s` line gives the limit that applied.
- **`crash64-test` could type `log -s crash` before logd had written the last boot's words** (seen on the night of 2026-12-03, in `ci2`; not in this night's logs). The kernel gives logd the crash record whole, at its start, and it ends where the kernel stopped, often in the middle of a line. logd held that open line for 2 s (`OPEN_FOR`) waiting for its end, and wrote the file only once the log had been quiet for 0.3 s. Under load the shell's prompt came first. **Now logd closes the crash record's last line as soon as anything else follows it** (`syslog::Lines::close`, host-tested). After the write that holds those words, it says `[logd] the last boot's last words are in the system log`, and `crash-test.sh` waits for that line before typing.

## For MaK-WSL: three parts that failed once, in code that is MaK-WSL's

Each passed when run again. The arch and sched code they test is MaK-WSL's (the agreement of 2026-12-03), so they are written down here and in `docs/who-does-what.md`, not changed.

- **`aarch64-libmake-test`** (on `net-8`, 166 s to run again). The kernel panicked in its own self-test: `no timer interrupt came within a million spins of unmasking` (`src/arch/aarch64/mod.rs:460`, `selftest_interrupts`). Emulated by TCG beside other machines, a million spins can take less time than one 10 ms tick. Waiting on the clock (the counter, CNTPCT) rather than counting spins would not depend on the host's speed.
- **`aarch64-test`** (on `taajfs-9`, 60 s), boot `disk-noncoherent`: `the disk interrupted 0 and 44 times: the driver is not waiting for it` (`src/selftest/user.rs:339`). The same check as on the night of 2026-12-02 (`interrupted N and 4 times`): its bound counts interrupts, which depends on how fast the emulated disk answers under load.
- **`kill64-test`** (on `files-1`, 54 s), step `nvme`: after `disk crash at 8`, the last typed line, `with files killcheck write c 1`, never ran. The typed `disk crash` came in the middle of logd's `crash report` line on the screen. As noted before, under load the shell can lose a typed line. Waiting (`see:`) for logd's line before typing the next would take the race away.
- And **K98's `client_pays`** (`aarch64-thread-test`, on `crypto-1`): written down in entry 324. Under load, a client on 5 ms in 50 made three calls of 10 ms in 49 and 99 ms, against about 300. Alone it took 249-300 ms, on main and on `crypto-1` alike.
- `boot64-uefi-test`'s `the screen is not what the display painted` (on `arch-3`, in the same rerun as `mnt64-test`) is the loader's and the display's: it passed on the rerun, and is listed with the others.

## How I checked it

- Host: `cargo test` in `syslog/`: 13 tests, with the new `the_last_boots_words_end_where_the_kernel_stopped`.
- `mnt64-test`, `crash64-test`, `basics64-test` and `aarch64-basics-test`, and the parts that look for a service stopped by init's watchdog: `ahci64-test` and `nvme64-test` (a driver that stops answering is still stopped after 2 s, once it has answered), `power64-test` (`ahci` still given up on, 5 times in 30 s), `kill64-test`, `usb64-test`.
- Then the whole `make test64`.

## What is still missing

- **A night test that survives the host's sleep.** A run cut by a suspend is lost, and its parts fail as if they were flaky. The runner could compare its wall clock with the monotonic one, and run a branch again, without counting it, when they part by more than a few seconds.
- **The three parts above that are MaK-WSL's**, and K98's check under load.
- **J95**: every part run many times in a row, to find the next flaky one before a night does.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with files basics speed` | `basics: 4 MiB in 64 writes took N ms: N KiB/s` |
| `ls /mnt` (with a FAT disk as the second disk) | its files, on the first try after boot |

Automated: `cargo test` in `syslog/`; `make crash64-test mnt64-test basics64-test aarch64-basics-test`.
