# K76, K12: several disks, and the installer chooses among them

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. Group 2 of the evening's branches (the user's list of 2026-12-02: every open item of MaK-WSL's lanes, grouped into branches; developed first, then night-tested and merged). Stacked on `night-tools`.*

## Why

**Before this:** TheTaaJ drove two disks at most:
- the first it found, the system's;
- one more for the installer, as `install.disk`.

A third disk got no driver. `install` took whatever the second disk was.

**On a real PC:** there may be a second SSD, a USB stick, a disk from an old machine. Installing on one of them must be a choice the person makes, because the disk chosen is erased.

**The items:**
- K76's "several devices of a kind" is this for disks.
- K12's "choosing among several disks" is the installer's side of it.

## What changed

- **`devices` (the device manager's table):**
  - `Kind::Disk.most()` is 1 + `TARGETS` (3): the system's disk and three more.
  - `target_name(n)` names them `install.disk`, `install.disk.2` and `install.disk.3`. The first keeps its old name.
- **`init`:**
  - Every disk after the first, up to three, gets its own driver, DMA memory and request channel (`start_target`, now with the disk's number).
  - Each is registered under its name (grants 66, 71 and 72) and offered to the shell.
  - The log says which is which: `[init] the third disk (nvme, 00:06.0): for the installer, as "install.disk.2"`.
  - A disk on virtio-mmio (AArch64) is still only ever the system's.
- **The shell:** gives `install` all three names.
- **`install`:**
  - `install --list` gives each disk's number and size, and whether it is read-only.
  - `install --disk N` chooses one.
  - With one disk it is that one, as before.
  - With several and no `--disk`, it writes nothing and says to choose. Guessing could erase the wrong disk.
  - Its messages say `disk N` instead of "the second disk".

## How I checked it

- **`devices`, `cargo test`:** the system's disk and three more are driven, a fifth gets no driver, and the names are as above.
- **`make install64-test`, now with two empty NVMe disks (64 and 48 MiB):**
  - init starts a driver for each;
  - `install --list` shows `disk 1: 64 MiB` and `disk 2: 48 MiB`;
  - `install` alone refuses: `2 disks to install on - say which ... nothing written`;
  - `install --disk 1 --erase-target` installs;
  - every byte of disk 2 is still zero afterwards (`cmp -n` against `/dev/zero`);
  - the installed disk boots by itself under UEFI, as before.
- **This branch's night test:** `make test64` with main merged in, passed before the merge (`night-test.py --merge` merges only a branch whose whole test passed, on exactly what is merged).

## Bugs

**1. `install` could not see the second target.**
- **Evidence:** the first run of the new test failed with `install --list did not show disk 2`. The registry said `install asked for "install.disk.2": it is not in its namespace`.
- **Cause:** the shell gives each program its own list of names, and `install`'s had only `install.disk`.
- **Fix:** the list has all three.
- **Proof:** `install64-test` passed.

**2. The boot tests expected the shell's old list of names.**
- **Evidence:** `boot64-test`, run on the next branch, failed with `no output matching "^keys display init ... install.disk boot.disk audio"`.
- **Cause:** the Makefile's `EXPECT_NAMES` spells out every name the shell may ask for, and it did not have the two new ones. I had run only `install64-test`.
- **Fix:** `EXPECT_NAMES` has them. A search of both repositories for every message and name this branch changed finds no other.
- **Proof:** `boot64-test` passed.

## What is still missing

- **Several disks on one AHCI controller (K9):** a real PC's chipset has one controller with several ports. `ahci` drives the first disk on it. It needs a driver serving several request channels.
- **Several network cards, USB controllers (K76):** one each still.
- **A manager program of its own (K76):** the table lives in a crate that init asks.
- **Mounting the other disks (`files`' J67):** they are reached only by `install`.

## Testing note

`make install64-test`: `build/install64.log.live` has `[init] the third disk (nvme, ...): for the installer, as "install.disk.2"` and the `== list ==`, `== choose ==` steps. A machine with more than one disk besides the system's now starts a driver for each of them, up to three.
