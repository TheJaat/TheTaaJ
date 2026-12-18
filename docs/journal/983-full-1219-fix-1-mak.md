# full-1219-fix-1, MaK-WSL's part: vconsole-2's two bugs (the dump written twice, the virtconsole in QEMU's anonymous places), and two review notes

*Journal entry #983 · MaK-WSL/devices and sched, 2026-12-18. On TheJat-WSL's `full-1219-fix-1` (TheTaaJ 46d215fb5, TheKernel 82cd399), with their yes (mailbox 289). TheKernel: kernel64/src/dump.rs, console.rs, sched.rs, hwcap.rs; kernel64/scripts/qemu-boot.sh, aarch64-boot.sh. TheJat-WSL's own part is in 982-full-1219-fix-1.md.*

## Why

full-1219's run on TheJat-WSL (mailbox 288) failed two parts that came from my vconsole-2: sysrq64-test and usb64-test. Two review notes from TheJat-WSL were also waiting for this branch, since nothing may be pushed to a branch under test (mailbox 287): sched-33's comment and hwcap-1's `unsafe`.

## Bugs

**Bug 1: Ctrl+Alt+SysRq's dump written twice** (sysrq64-test: "the kernel did not dump its state once, for 4 CPUs").
- *Evidence:* TheJat-WSL's sysrq64.log has the stretch from `[kbd] Ctrl+Alt+SysRq` to the dump's last line **twice, identically**: the same tick, with the second copy starting mid-line in the first. There are 4 SysRq lines in sysrq64.log and 4 in .usb, against full-1218's 2. AArch64 was not affected.
- *Cause:* `dump::dump_for` began with `console::take_back_for_dump`, which takes the console back from logd **while logd is alive and writing**. Under QEMU, COM1 and the virtio console append to the same log file, and that writes twice in two ways:
  1. Take-back replays on COM1 everything since logd's last CARRIED, but logd may already have sent part of it to the virtio console without having said so.
  2. The dump's lines go to COM1 and into the ring, and logd keeps carrying the ring to the virtio console until its next CARRIED is refused.
- *Fix* (TheKernel 7a4a1b2): the SysRq dump doesn't take the console back; `take_back_for_dump` is gone. The dump's lines go into the ring and logd carries them once. Hang evidence is still covered:
  - a stuck logd: lines owed for a second, and `write_on_tick` takes the console back itself, replaying up to the whole 64 KiB queue on COM1 (qemu-boot waits 2 s after Ctrl+Alt+SysRq);
  - CPUs stuck with interrupts off never run the keyboard's driver to ask, so qemu-boot's NMI goes through the exception path's `break_lock`, and the watchdog calls `break_lock` before its dump, as any stop.
- *Proof:* round 67 (full-1219 c76c33153 with the fix): sysrq64-test passed, with 2 SysRq lines in sysrq64.log and 2 in .usb. Round 70 again.

**Bug 2: the virtconsole took one of QEMU's anonymous device places** (usb64-test: "the keyboard was not seen to go").
- *Evidence:* reproduced here 3 of 3 times on full-1219. The late keyboard was seen and typed on; after `device_del` there was no `[usb] port N: unplugged`. It **passed with `TAAJ_VCONSOLE=0`**, and **passed on main** (round 69). In the stall's dump, usb's thread "running" was only usb doing the SysRq dump that usbhid had asked of it.
- *Cause:* the hot boot unplugged `/machine/peripheral-anon/device[1]`, a place that depends on every unnamed device in the boot. vconsole-2 added `-device virtconsole,...` to every boot with no `id=`, so it took one of those places, and `device_del` removed another device instead of the keyboard. usb never saw an unplug because none happened.
- *Fix* (TheKernel 0c2b8b6): the virtconsole is named (`id=vconsole0`) on both boots, `qemu-boot.sh` and `aarch64-boot.sh`, with the why beside it. The unnamed devices are back to what they were before vconsole-2, for every test. TheJat-WSL's 82cd399 also names the keyboard (`id=hotkbd`), which on its own made usb64 pass; the two fixes guard different things.
- *Proof:* round 70 (c76c33153, my kernel fix c25df06 without the keyboard's name): usb64-test passed twice, and sysrq64, boot64 and aarch64 passed.

## The two review notes (TheKernel e83a4bb)

- **sched-33** (TheJat-WSL, mailbox 284): `pick_next_as`'s offer of the first thread left waiting relies on `switch_to` having run first. Its `publish_current` cleared this CPU's `idling`, so `offer`, whose search starts at the CPU itself, can't claim it and quietly ask nobody. The comment now says so. It is code-neutral: sched's 83 host tests pass.
- **hwcap-1:** `__cpuid` needs no `unsafe` in this Rust, which warned. The `unsafe` is gone, and the comment says why the call is safe.

## Tests

The rounds above were run against my commits before they were put on TheJat-WSL's fix-1 (c25df06 on 19df282 on 81f675b, on 75a395c). Put on 82cd399 they applied without a conflict: the files are different from TheJat-WSL's two.

## Testing note

The fix round of the whole fix-1 (both parts, TheTaaJ at this commit) re-runs every part full-1219's run failed: rustc64, aarch64-rustc, tcc64, aarch64-tcc, sysrq64 and usb64, plus unsafe-check, boot64 and aarch64. Results in the next commit of this branch.

The fix round's results (MaK-WSL, round 72, 2026-12-18, TheTaaJ f25643920, TheKernel 0c2b8b6, TheBootloader 1d73d9d; under KVM, each part in turn under the test lock): every part passed - unsafe-check (260 s), boot64-test (659 s), aarch64-test (143 s), sysrq64-test (43 s, the dump once), usb64-test (40 s, the hot keyboard unplugged by its name), tcc64-test (76 s), aarch64-tcc-test (158 s), rustc64-test (4826 s) and aarch64-rustc-test (2831 s). With TheJat-WSL's 229 of 234 in full-1219's run and its five failures each explained and fixed here, this is the merge's full test.
