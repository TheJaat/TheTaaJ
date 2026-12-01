# Two kernels, A and B, and the rest of the boot menu

*Journal entry #258 · a step, MaK-WSL/boot's K132 (two kernels, A and B) and the rest of K133 (the boot menu: a recovery start that is one, and command lines edited at the menu). The user's order of 2026-12-01: "build K132, then K133's rest and K2". Written on MaK-WSL/sched's session, branch `boot-ab`, not merged. It is built on two other unmerged branches, `boot-install` (K12, K134: the EFI system partition) and `boot-menu` (K133's menu), merged into it; it is to be merged after them.*

## Why

Era 21's milestone starts with "a deliberately broken kernel update boots the previous kernel by itself". Without that, one bad kernel on an installed disk is a machine that does not start until someone repairs its disk from another machine. K134 put the kernel on the EFI system partition. K132 keeps two kernels there, tries a new one once, and goes back by itself if it does not come up.

K133's menu (branch `boot-menu`) left two things:
- its "Recovery" entry gave the kernel the word `recovery`, and nothing read it;
- a command line could not be changed at the menu.

## What changed

**The A/B state** (the bootloader's `src/boot/uefi/ab.h`). The EFI system partition holds:

```text
  \kernel\kernel.elf     kernel A
  \kernel\kernel-b.elf   kernel B
  \kernel\boot.state     32 bytes of text: "good=a try=b left=1"
                           good  the kernel that last came up: a or b
                           try   one to be tried, or -
                           left  how many more times it may be (0-9)
```

The file is always written whole and at the same size, so the firmware's FAT driver and TheTaaJ's `fat` crate both rewrite it in place and allocate nothing.

**The UEFI loader.** When the default kernel boots (no menu, or a menu entry whose kernel is `default`), it reads `boot.state`:
- **A kernel to try, with tries left:** one try is taken off and written *before* the kernel runs, then that kernel boots. A kernel that hangs or resets the machine is not tried again and again. If the state cannot be written, the try is not made at all.
- **A kernel to try, with none left:** it was tried and never marked good. The loader says so ("kernel A was tried and not marked good: booting kernel B"), writes `try=-`, and boots the good one.
- **Nothing to try:** the good one boots.

The kernel's command line gets `slot=a` or `slot=b` after the entry's own words. With no `boot.state`, `\kernel\kernel.elf` boots as before; no other test's ESP has one.

**The command line reaches init.**
- The kernel already printed it (boot-menu). It now also sends it to init as a "cmdline" message, before the devices, so it always fits the channel's queue. It is cut to `abi::COMMAND_LINE_MAX` (127, what the menu allows).
- init's buffer for these messages grew from 64 bytes to fit it.

**Marking a kernel good: `kernels`** (`user/src/bin/kernels.rs`).
- Once init has started every service, with `slot=X` on the command line and not in a recovery start, it starts `kernels good X`. If X is the kernel being tried, it becomes the good one (`good=X try=-`); "[kernels] kernel B came up: it is the good one now".
- `kernels` is built into the kernel image (x86 only), so that it runs whatever the disk holds. The shell runs the copy in /bin.

**Updating the kernel from the running system** (K134's open half):
- `kernels` alone lists A and B: their files and sizes, which is good, which is being tried and how many starts it has left.
- `kernels try FILE` copies FILE into the slot that is not the good one, and sets that slot to be tried once.
  - The copy is checked to be an x86_64 ELF64 file first.
  - It is written as `\kernel\new.elf`, then renamed into the slot. A partition that fills up, or a disk that fails, leaves the old kernel, and the state still names the good one.

This makes J67's FAT service unnecessary for updating kernels.

**The disk, a second time.** `kernels` writes the system disk's EFI system partition through the same driver fs uses.
- init registers the disk's request channel once more, as `boot.disk`.
- Only `kernels` is given it: by the shell for /bin/kernels, and by init in a namespace of its own.
- It reaches the disk as `taaj::disk::Region` (boot-install), bounded to the partition, which `taajfs::partition::find_esp` finds: GPT type `ESP_GUID`, or MBR type 0xEF. fs only ever writes its TaajFS partition, so the two never write the same sectors.
- taajfs's partition finder is now one function for any type (`find_partition`). `find_volume` (TaajFS) is that function called with TaajFS's types.

**`install`** writes `boot.state` as "good=a try=- left=0". An installed system starts with kernel A, and A/B is on from the first boot. `install64-test` checks the file on the disk, `slot=a` on the command line, and `[kernels] kernel A: good`.

**K133's rest:**
- **A recovery start.** `recovery` among the command line's words:
  - init starts no network (no card driver, no `net`);
  - it does not mark the kernel good: a recovery start is not the system working;
  - it says so: "[init] a recovery start: no network, and the kernel is not marked good".
- **The menu's kernel `default`.** An entry naming it boots whichever kernel A/B picks: "entry Recovery | default | recovery".
- **Editing a command line.** `e` at the menu, then the entry's number. Typed keys are added to its command line, Backspace takes the last off, and Enter boots it. Nothing is saved.

**`tfstool gpt DISK IMAGE ESP`** makes, on the host, the disk `install` makes: an EFI system partition holding ESP (a FAT image) at 1 MiB, then TaajFS at the next whole MiB. `ab64-test` uses it, so the test does not have to install first.

## Bugs

1. **The AArch64 kernel did not build.**
   - *Evidence:* `aarch64-test` failed in the first run: `couldn't read .../aarch64-unknown-none-softfloat/release/kbd` (and `gs`, `port`), "could not compile `kernel64`".
   - *Cause:* in `programs.rs` the new `KERNELS` line, with its own `#[cfg(target_arch = "x86_64")]`, was put between `mod pc`'s cfg attribute and `mod pc` itself. The attribute applied to `KERNELS`, and `mod pc` (the PC-only programs) was compiled for AArch64 too.
   - *Fix:* `KERNELS` above that attribute.
   - *Proof:* `aarch64-test` passed in the rerun.
2. **The AArch64 UEFI loader did not build.**
   - *Evidence:* `aarch64-uefi-test`: `common.h:139:19: error: unused function 'WriteFileStart' [-Werror,-Wunused-function]`.
   - *Cause:* the new writer was put in `common.h` beside `ReadFile`. AArch64's loader (`aarch64.c`) includes that file, never writes a file, and builds with `-Werror`.
   - *Fix:* `WriteFileStart` is in `ab.h`, which only the x86 loader includes.
   - *Proof:* both loaders build; `aarch64-uefi-test` passed.
3. **`ab64-test` deleted its own disk.**
   - *Evidence:* "gpt: cannot read build/ab64.log.disk: No such file or directory", then "FAIL: tfstool could not make the disk".
   - *Cause:* the script began with `rm -f "$LOG".*` to clear an earlier run's files. The test disk is `$LOG.disk`, made by the Makefile just before.
   - *Fix:* the script removes only the files it makes.
   - *Proof:* `ab64-test` passed.
## How I checked it

On MaK-WSL, in a built tree (TheTaaJ-night), under the test lock, KVM:
- **Host:** `cargo test partition` (taajfs) passes 10 of 10, now also finding the EFI system partition in GPT and MBR tables. `tfstool gpt` with an ESP image made a disk that `sgdisk -v` finds whole (partition 1 `EF00` at 2048, TaajFS after it), that mtools reads at 1M, and whose TaajFS tfstool reads.
- **`ab64-test` passed** after bug 3. In its log:
  - "trying kernel B (it boots this once unless marked good)", "command line   slot=b", "[kernels] kernel B came up: it is the good one now";
  - `kernels` listed "kernel B: \kernel\kernel-b.elf (3353 KiB), good";
  - `kernels try` said "kernel A is now boot/kernel.elf (3353 KiB)", and then "being tried (1 start left)";
  - the broken A: "trying kernel A", "cannot load the kernel", the state "left=0";
  - the next start: "kernel A was tried and not marked good: booting kernel B";
  - recovery: "command line   recovery slot=b", "[init] a recovery start", and the started services without `nic` and `net`, which the first boot had.
- **`uefi-menu64-test` passed**, with its fourth boot: "Edit which? 1-3", then "command line   recovery debug".
- **`install64-test` passed**, with `boot.state` on the installed disk, `slot=a`, and "[kernels] kernel A: good".
- **The tests this touches:** `boot64-test`, `boot64-uefi-test` and `nvme64-test` passed (the first run), and `aarch64-test` and `aarch64-uefi-test` after bugs 1 and 2.
- **Not run:** the full `make test64`.

## What is still missing

- **BIOS:** an installed disk does not boot from BIOS at all (boot-install's entry), so A/B is UEFI's only.
- **A kernel that comes up but is broken in a way init does not see** (fs never mounts the disk, the shell never takes a key) is still marked good: "came up" is init having started every service. A stricter "good" - a check run at boot, or the user saying so - is a policy for later.
- **More than one try** (`left` up to 9) is in the format, but `kernels try` gives one. Firmware that resets once during a first boot would cost the try.
- **Menu editing:** no cursor movement - only adding at the end and Backspace.
- **Recovery** leaves out only the network. What else a recovery start should leave out (the window manager, the disk mounted read-only) is for the user to say.

## Testing note

`make ab64-test` (part of test64): a disk made on the host (`tfstool gpt` with a 16 MiB EFI system partition: the loader, kernel A, kernel B, `boot.state` "good=a try=b left=1"), booted alone on a q35 with OVMF, four times:
1. B is tried, comes up and is marked good. `kernels` lists A and B, and `kernels try boot/kernel.elf` puts a new A to be tried.
2. The host makes A junk. The loader takes the try first ("left=0") and cannot load it.
3. The next start gives up on A and boots B by itself.
4. A menu entry `default | recovery`: no network, nothing marked.

After each, the host reads `boot.state` with mtools. `uefi-menu64-test` gained a fourth boot that edits a command line at the menu.
