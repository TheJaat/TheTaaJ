# full-1220-fix-2: an aml test that read files under Miri, the leak check's late watch of power's settings, devices' coverage floor, and cargo's stale crates after a new std

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1220-fix-1 (TheTaaJ 39e22cee7, TheKernel cb4eb68). TheKernel: kernel64/scripts/check-boot.sh. TheTaaJ: aml/src/tests.rs, aml/testdata/README.md, the k14-bridge-prt-1 entry, devices/src/acpi_backlight.rs (a test), tools/build-cargo.sh. The files but build-cargo.sh are MaK-WSL's: the first two changes have their yes (mailbox 408), and the test was told to them (301).*

## Why

The second night run of full-1220 (on fix-1) failed eight test64 parts, and then cargo64-test and aarch64-cargo-test.

- **Real defects, four:**
  - bigendian-aml: a test reads files under Miri.
  - boot64-uefi: the leak check took a late answer for a leak.
  - coverage: devices fell below its floor (99.1% of its lines, its floor 100%).
  - cargo64-test and aarch64-cargo-test: cargo for TheTaaJ didn't build - its crates were built against a std rebuilt since.
- **Not the code, five:** at 21:34 the host ran out of memory.
  - bigendian-fileserver's Miri process had grown to 12.5 GB.
  - With the 4 GB aarch64 big-memory guest beside it, 1 GB was left and 7 of 8 GB swap was used.
  - Guests stalled while the host swapped. pipe64's kernel waited 15.7 s for QEMU to take a serial byte, then the watchdog reset it. aarch64-bigmem was reset by its watchdog too. attrs64 on aarch64 had init stop fs, which hadn't answered for 4 s. aarch64-conformance's guest was reset by its watchdog at 21:34:11, mid-ctrun.
  - I stopped that Miri process, so bigendian-fileserver failed too.
  - The run's retry step reruns all five alone.

## Bugs

1. **bigendian-aml: `q35_with_the_bridge_ssdt_routes_by_the_bridge` opened files under Miri's isolation.**
   - It reads q35's DSDT and k14-bridge-prt-1's SSDT from aml/testdata. Every test that reads a table from the disk is named `qemus_`, and the big-endian part skips them (`--skip qemus_`, Makefile).
   - This one wasn't named that way, so Miri refused the open.
   - Renamed `qemus_q35_with_the_bridge_ssdt_routes_by_the_bridge`, and the two places that name it. The little-endian host tests still run it.
2. **boot64-uefi: power's late watch of its settings was counted as a leak.**
   - **What power does at the start:** when settingsd doesn't answer power's watch of `power.*` in time, power keeps its defaults and asks again 2 s later (`looking again in 2 s`). That happened during the keyboard's crash test. The first `ps` came in between, and power's "settingsd is back: power.* watched again" came after it.
   - **What check-boot.sh saw:** one channel more at the last `ps` (154, then 155), power and settingsd one handle more each, and a leak.
   - **The fix:** check-boot.sh lets that through, and only as exactly that:
     - the same processes and threads;
     - one channel more;
     - power and settingsd one handle more each, and nobody else's handles changed but the shell's (its kept program images, images-1);
     - power's "watched again" line between the two `ps`.
   - Power's wait stays as it is (MaK-WSL, 408): at the start it never waits on settingsd, by design.
3. **coverage: devices below its floor.** backlight-1's `Press::word` (power's log words for a brightness key) was named by no test, and `from_notify` only through `take`. devices had every line covered (floor 100%). A test now reads each key's Notify value as its press, checks its word, and checks that other values are no press.
4. **cargo64-test and aarch64-cargo-test: cargo didn't build, with E0460** ("found possibly newer version of crate `std` which `constant_time_eq` depends on").
   - tools/build-rustc.sh rebuilds each target's std whenever x.py's steps have rebuilt the stage 1 compiler. rustc64-test did that at 22:05, mid-test64, and the rustc parts did for AArch64.
   - cargo doesn't track the std it's given with `--sysroot`, only the compiler and the flags. So build/cargo kept its crates for TheTaaJ, built on Dec 13 against the old std, and rustc refused them.
   - The fix: tools/build-cargo.sh writes down the target std's files (names, sizes, times). When they change, or when none were written down yet, it removes what was built for the target and builds again. The host's build scripts are kept.

## Tests

- check-boot.sh, run as boot64-uefi-test runs it (the run's EXPECT and its KVM limits), on a copy of that run's serial64-uefi.log:
  - before: `FAIL: running programs left processes, threads or channels behind`;
  - after: it passes and says `one channel more - power's watch of its settings ... not a leak`.
- Mutations, the new check on the same log:
  - logd one handle more at the last `ps`: refused;
  - power's "watched again" line taken out: refused.
- RESULTS

## Testing note

- RETRIES
