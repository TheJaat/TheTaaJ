# sysinfo-1's follow-up: the whole text, two keys listed, and the commit's day (sysinfo-1b, K227)

*Journal entry #452 · MaK-WSL/boot (Track D), 2026-12-10. Three asks from TheJat-WSL's `sysinfo-2`, which is stacked on `sysinfo-1` and puts `machine_info` in `/proc` (mailbox, TheJat-WSL's message 11). Built on `sysinfo-1`.*

## What was missing

- **The whole text.** `/proc`'s files show the kernel's `machine_info` text, and `user/src/machine.rs`'s `Machine` gave it only key by key.
- **Two keys.** The kernel writes `cpu.max_mhz` and `cpu.socket_name` (SMBIOS's processor, type 4), but `abi::machine`'s list of keys, the one place a program learns what the text may say, did not name them.
- **The build's day.** `sysinfo` and the About page said the day the build ran (`TAAJ_BUILD_DATE`, `date -u`). Built from the same commit on two days, the images differed. A build is reproducible only if the same source makes the same image, byte for byte.

## What was done

- **`Machine::text()`** gives the kernel's answer as it came.
- **The two keys** are added to `abi::machine`'s list, with what they are and that they are x86's.
- **`TAAJ_BUILD_DATE` is TheTaaJ's commit's day** (UTC, `git log -1 --format=%cd`). Outside git it falls back to the day of the build. It is also the day `sysinfo` shows: an image says which day its source is from. The Makefile's comment explains why. There is a second gain: the two programs that bake it in are no longer relinked at midnight.
- **`sysinfo-test.sh` checks the day exactly.** The Makefile's exported `TAAJ_BUILD_DATE` is now expected on `sysinfo`'s first line, where any day was accepted before.

## How it was checked

- **`sysinfo64-test`: pass** (395 s, under the test lock, KVM). It ran on 2026-12-10, from a tree whose commit is dated 2026-12-09, and both boots (BIOS and UEFI) said `TheTaaJ 0.6 (x86_64), built 2026-12-09`: the commit's day, which the test now expects exactly.
- **`cargo test machine` in `kernel/abi`:** 2 tests pass. The change there is only to the list of keys in the documentation.

## Bugs

None found.

## What is left

- **Reproducible images as a whole.** Other things may still differ between builds: file times in the ISO and on the disks, and paths baked in by compilers. A test that builds twice and compares them is a later step.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `sysinfo` | `TheTaaJ 0.6 (x86_64), built` with the day of TheTaaJ's commit (`git log -1 --format=%cd`), not today |
