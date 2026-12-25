# gdb on AArch64, virtio-mmio cards, the RTL8168 and the I219 over the network (k225-rest-1: K225)

*Journal entry #NNN · TheJat-WSL, 2026-12-25. On `k225-netdebug-1` (MaK-WSL's a9a6915b5, TheKernel f79ac79), with `main` (831046758) merged in: nothing to merge, the branch was already on it. K225's rest handed over by MaK-WSL (mail 583), claimed as `k225-rest-1`. K225's row had "Left: AArch64's gdb stub (it has none, over any wire), a virtio card on virtio-mmio, Realtek's gigabit cards and the I219, a real PC".*

## Searched first

- **Branches:** `git branch -r | grep -i 'k225\|netdebug'` in both repositories gives `netdebug-1`, `netdebug-2`, `netdebug-aarch64-1` and `k225-netdebug-1`. The first two are merged (entries 837, 838). `netdebug-aarch64-1` was taken into `k225-netdebug-1`. `k225-netdebug-1` is 4 commits past `main` in each repository, unmerged, and this branch starts from it.
- **K225's row** (`docs/items/era-22.md`) and the journals: 837, 838, NNN-netdebug-aarch64-1, NNN-k225-netdebug-1. The last one's "What is still missing" is this entry's list: AArch64's gdb stub, a virtio card on virtio-mmio, Realtek's gigabit cards and the I219, a real PC.
- **What exists to build on:**
  - The gdb protocol is `kernel64::gdbstub`, host-tested, but its registers were x86-64's only.
  - The `rtl8168` crate (K6) drives the RTL8111/8168 and is host-tested against a simulated card. Its user-space driver is `user/src/bin/rtl8168.rs`.
  - `e1000::pch` (K5, i219-1 and after) is the I219's start, written from Linux's e1000e and host-tested against a simulated PCH. `pch::rings` sets up its rings, and the i219 driver uses both.
  - So the "build it from the datasheet or Linux's driver" step was already done for both chips. This branch only makes the kernel keep them.
  - `virtio::modern::Mmio` drives a version 2 virtio-mmio place. Init's `nic` driver has the version 1 sequence.
- **No gdb-multiarch on this machine.** `gdb` is Ubuntu's 17.1 with only `i386` and `i386:x86-64` architectures (`set architecture` lists them). The AArch64 stub is therefore tested by a scripted client that speaks gdb's protocol (`scripts/gdb-client.py`). The test runs gdb-multiarch too, when a machine has it.

## What changed (TheKernel)

### AArch64's gdb stub

- **`kernel64::gdbstub` for two CPUs.** A `Machine` trait says what differs:
  - the registers' bytes in gdb's order (`to_bytes`, `from_bytes`) and where register n is (`place`);
  - the breakpoint instruction (`int3`, one byte; `brk #0`, four);
  - a target description, if gdb needs one.
  
  x86-64's `Registers` is unchanged. `Aarch64Registers` is gdb's `org.gnu.gdb.aarch64.core`: x0-x30, sp, pc and cpsr, 268 bytes. Its target description names those 34 registers and no others, because the exception frame keeps no V or FP registers. Without it, gdb would expect its default AArch64 layout with them.

  New in the protocol, for both CPUs:
  - `P n=v`, one register written;
  - `qXfer:features:read:target.xml`, read in pieces (`m`/`l`), offered in `qSupported` only where there is a description.

  Breakpoints keep as many original bytes as the instruction has. A read under one shows them all, also when the read starts in the middle of it.
- **`arch/aarch64/gdb.rs`** (new): the stub's side on AArch64, over the network card only. These machines have no second serial port, so a `gdb-stub` kernel without a card says so and does not wait.
  - **Where it waits:** at boot, right after `netcons::start` and the interrupt self-test, on a `brk #0`.
  - **A `brk` that is not one of the stub's** is reported past it. The CPU saves the `brk`'s own address, so going on from there would take it again for ever. A stop at one of the stub's breakpoints stays on it, where gdb wants it.
  - **A step** sets MDSCR_EL1's SS and KDE, and PSTATE.SS in the saved state. For that one instruction PSTATE.D is cleared, because no step exception is taken while debug exceptions are masked. PSTATE.I is set, so a pending interrupt is not stepped into instead (Linux's kgdb does the same). The step's exception is class 0x33, a software step at the same level (`Syndrome::SOFTWARE_STEP_CURRENT`, new). At that stop D and I are put back and SS and KDE cleared.
  - **Memory** is found by the MMU's own translation (`at s1e1r`, then PAR_EL1), so an address with nothing there is an `E14`, never a fault inside the stub. A write goes through the direct map, so a breakpoint goes into read-only code. Each byte's line is then cleaned (`dc cvau`) and the instruction caches invalidated (`ic ialluis`).
  - **gdb may change** x0-x30, pc and the condition flags. sp is not written back: the frame lives on the stack it names.
  - The `+` for a `c` or an `s` is sent at once, not with the next stop's packet.
- **`vectors.rs`:** a `brk` or a step done at EL1 (slot 4) goes to the stub while gdb is attached, before the existing breakpoint path. **A panic** stops for gdb as on x86.

### Virtio-mmio cards, and netcons on RISC-V

- **`vnet::Card::start_mmio`**: a virtio network card in a virtio-mmio place, through either interface:
  - version 2: `virtio::modern::start` over `modern::Mmio`;
  - version 1, QEMU's default: the queues given by page number, as init's driver does it.
  
  Notifies go to the place's QUEUE_NOTIFY. No interrupt is asked for, the same as for the PCI card.
- **`netcons::places`**, called right after `mmio_devices::find`, keeps the network cards found in the tree's places. `start_card` tries them when the PCI bus has no card it can drive, so a PCI card is still preferred. On AArch64 a place must see the caches (its `dma-coherent`), as a PCI bus must. Its DMA pages are not attached to an IOMMU, because `virt`'s IOMMU translates PCI functions only.
- **`start_init` (AArch64 and RISC-V) leaves out the kept place** and says so: `[virtio] 0xa003a00: kept by the kernel for debugging over the network, not handed to init`. The count line after it counts only what was handed out.
- **netcons is compiled for RISC-V** with its call sites: `console.rs`'s six, the tick's `poll`, `devices::keep`. `boot_riscv64.rs` starts it where AArch64 does: after the clock, before the devices go to init, and `start(None)` without interrupts. RISC-V has no coherence check. Its devices see the caches unless the machine says otherwise, the kernel's own DMA assumes it (`arch::dma_sync` is a fence), and QEMU writes no `dma-coherent` on its places. Its PCI cards are kept too, untested (riscv64-pci-test has no netdebug boot).
- **`Cargo.toml`:** `e1000` and the new `rtl8168` dependency for x86_64, AArch64 and RISC-V in one section.

### The RTL8168 and the I219

- **Two more kinds, tried in this order:** Intel's 8254x and 82574L, **the I219**, **the RTL8111/8168**, the RTL8139, virtio on PCI, then virtio-mmio. Real cards come first.
- **The I219** (`e1000::pch::i219` numbers): `pch::start` with BAR 0, which must reach past the flash's registers, then `pch::rings`, the same two calls as the i219 driver. The rings' hang state is read from configuration word 0xE4, as the driver reads it. Linux's warnings (ULP not left, the ME slow, a PHY reset blocked) are said on one `[netdebug]` line, and a refusal says the crate's reason.
- **The RTL8111/8168:** its registers in BAR 2, or the first memory BAR if a card puts them elsewhere, with the `rtl8168::Bus` widths (8, 16, 32). The crate refuses the revisions it does not drive and names the firmware they need. That reason is the `not used` line. The model said is the crate's revision name.
- **`netdebug-i219-rings`** (a feature, for a test kernel only): an 82574L kept for debugging is set up as an I219 is at the end of its PCH steps (reset, interrupts masked, address from RAL0/RAH0, link, no multicast) and then given the I219's rings. That is the part of an I219's start QEMU can run, because QEMU has no I219 and no way to give its e1000e another device number (`-device e1000e,help`).
- **`vnet::boxed`**: every virtio queue is made in its own frame (bug 1).

### Scripts

- **`gdb-client.py`** (new): gdb's protocol, scripted. Through `tools/netdebug.py --gdb` it checks:
  - the target description: 34 core registers, read in pieces;
  - the first stop: S05, 268 bytes of registers, pc just past the boot's `brk #0` (read back as `000020d4`), the stack's memory;
  - a breakpoint at `smp::start` (moved by `qOffsets`), which a read does not show;
  - `c`, and the stop at it;
  - the breakpoint removed and the code back; x9 written with `P` and read back with `p`;
  - one step: pc four bytes on;
  - detach.
- **`aarch64-netdebug-test.sh`:** three boots more:
  - 4 and 5: no PCI card and two `virtio-net-device`s, one each with the places' version 1 and version 2. The kernel keeps the first, init gets the other.
  - 6: the `gdb-stub` kernel, its e1000's UDP port 6667 forwarded, with gdb-client.py. With gdb-multiarch, gdb itself runs the same session after it.
- **`riscv64-netdebug-test.sh`** (new): two boots of RISC-V's `virt`, a virtio-mmio card kept with each interface.
- **`netdebug-test.sh cards`:** a fifth card boot, the 82574L on the I219's rings, from a kernel built with `netdebug-i219-rings` (its target directory removed after).

## What changed (TheTaaJ)

- **`rtl8168/src/tests.rs`:** the simulated card can be busy (`tx_budget`). A new test drives it the way netcons does:
  - a burst of 67 datagrams through a ring of 16, waiting for room as `give` does, while the card hands descriptors back three at a time;
  - an ARP question in the middle, received;
  - every datagram on the wire in order, none lost, and never an interrupt unmasked.
- **`e1000/src/pch/tests.rs`:** the kernel's sequence on the simulated PCH:
  - `start`, then `rings`;
  - the ME's flag given back, no interrupt unmasked and IMC all ones;
  - a frame sent by the tail alone.
- **Makefile:**
  - `aarch64-netdebug-test` builds the `gdb-stub` AArch64 kernel (target/gdb-stub) and gives it to the script.
  - `riscv64-netdebug-test` is new, in the phony list and in test64's parts after `riscv64-net-test`.
  - `netdebug-cards64-test`'s comment.
- **Chapter 18:**
  - the virtio-mmio card and RISC-V;
  - gdb on AArch64;
  - the other cards as a list with the I219 and RTL8168;
  - the tests.
- **`docs/milestones/real-pc-list.md`:** a row for debugging over the network on a real PC's I219 or RTL8168.
- `docs/tier1-tests.md`, K225's row, who-does-what, this entry.

## Bugs

### 1. A virtio-mmio card ran the boot stack out

- **Evidence:** the first `aarch64-netdebug-test` passed its first three boots. The fourth, a legacy virtio-mmio card, stopped right after the interrupt self-tests:
  ```
  *** KERNEL STACK OVERFLOW: the boot stack ran out
      kernel read at 0xffffffff80be0ee0: the page kept unmapped below the stack
  ```
  x26 held 0xa003a00, the place being started.
- **Cause:**
  - A `virtio::Queue` is about 16 KiB: its shadow of 1024 descriptors (`next`, `physical`, `length`, `count`).
  - `Box::new(Queue::new(...))` makes it on the stack first, and the version 1 path's closure held two of them.
  - netcons's functions are inlined into `netcons::start`, whose frame was already 18 KiB with the PCI card's two modern queues. Those fit on their own, so boot 3 passed, but there was little room left.
- **Fix:**
  - `vnet::boxed`, `#[inline(never)]`, makes one queue at a time into `Box::new_uninit` in a frame of its own, which is gone before the next.
  - Every start uses it, the PCI card's legacy and modern starts too.
  - `netcons::start`'s frame is now 0x530 bytes (`sub sp, sp, #0x530` in its prologue). `boxed`'s is one queue.
- **Proof:** the next `aarch64-netdebug-test` passed all six boots, both virtio-mmio interfaces among them.

Also: my first version of the RTL8168 burst test let the simulated card send everything at once and then marked the descriptors the card's again. The card then sent them all again at the next poll, so 688 frames were on the wire for 67. That was a fault of the test, not the crate, found by the test's own count. The simulated card now has a send budget instead.

## Tests

**Host:**
- `cargo test --lib` in kernel64: 782 passed, 3 ignored, 4 of them new in `gdbstub::tests`:
  - AArch64's registers out and back in gdb's layout;
  - one register written alone, on both CPUs;
  - a four-byte breakpoint hiding under its bytes, from a read's middle too;
  - the target description read in pieces.
- `rtl8168`: 10 passed, 1 new. `e1000`: 49 passed, 1 new.
- **Hand mutations of `gdbstub.rs`**, each applied alone, then the file restored and compared:

  | Mutation | Caught by |
  |---|---|
  | M1 AArch64's `place` off by one (pc where sp is) | `one_register_is_written_alone`, `aarch64_registers_go_out_...` |
  | M2 sp read from pc's bytes | `one_register_is_written_alone` |
  | M3 the `brk` encoding wrong | `an_aarch64_breakpoint_is_four_bytes_...` |
  | M4 only the first hidden byte shown under a breakpoint | the same |
  | M5 every description piece `l` | `gdb_is_given_aarch64s_registers_described` |
  | M6 no `qXfer` offered | the same |
  | M7 `P` taking a value shorter than the register | `one_register_is_written_alone` |
  | M8 `is_breakpoint` matching the next byte too | `an_aarch64_breakpoint_is_four_bytes_...` |
  | M9 a breakpoint writing one byte of four | the same |
  | M10 a removed breakpoint putting back one byte | the same |
  | M11 x86's eflags read as 8 bytes | `registers_go_out_and_come_back_in_gdbs_layout` |
  | M12 the description's offset ignored | the piece-reading test never ends; killed by the run's timeout, never passed |

  The kernel's own new code (`arch/aarch64/gdb.rs`, `vnet::start_mmio`, the I219 and RTL8168 kinds) is in the kernel binary, which has no host test harness. The boots below test it.
- **Builds:** the kernel for x86_64 (with and without `gdb-stub`, and with `netdebug-i219-rings`), AArch64 (with and without `gdb-stub`) and RISC-V. No warnings.

**Boots** (this machine; one at a time in this worktree, under the boot slots):

| Test | Result |
|---|---|
| `make aarch64-netdebug-test` | Passed, six boots (bug 1 found on the first run). gdb-client.py: the description 1221 bytes, 34 registers; stopped past the boot's `brk` (pc 0xffffffff800b7fd4, cpsr 0x80000345); a breakpoint at `smp::start` 0xffffffff800d745c, the code under it read as `ff8305d1` (`sub sp, sp, #0x160`); stopped on it; x9 written and read back; one step to 0xffffffff800d7460; detached, the boot finished. No gdb-multiarch, so gdb itself did not run |
| `make riscv64-netdebug-test` (new) | Passed: legacy and modern, 57 late lines and 48 kernel lines of the start compared each |
| `make netdebug-cards64-test` | Passed, five boots: the 82574L, RTL8139, modern and legacy virtio, and the 82574L on the I219's rings (`[netdebug] 00:02.0 82574L (the I219's rings) kept by the kernel`) |
| `make netdebug64-test` | Passed (79 s) |
| `make boot64-test` | Passed (720 s) |
| `make aarch64-test` | All passed (151 s) |
| `make riscv64-test` | All passed (176 s): netcons is compiled in on RISC-V now, and a boot without `netdebug=` is unchanged |
| `make quickboot64-test` | Passed |

After the fix to bug 1 the kernel's host tests ran again: 782 passed, 3 ignored.

## Not done

- **A real PC.** Neither the I219 nor the RTL8168 has run on hardware: QEMU has neither. Both are tested on the host against the crates' simulated cards, and the I219's rings on QEMU's 82574L. The real-PC list has the step.
- **The RTL8168 revisions that need a PHY firmware** are refused, as the `rtl8168` crate refuses them for its driver.
- **gdb-multiarch** is not on this machine, so no real gdb has talked to the AArch64 stub yet. `aarch64-netdebug-test` runs it automatically where it is installed (`sudo apt install gdb-multiarch`).
- **RISC-V has no gdb stub.** Its PCI cards can be kept, but no test boots one.
- **Losses on a busy virtio card.** In the legacy virtio-mmio boot, 63 bytes (one line of the console self-test's burst of dots) found the card's 32 transmit buffers full for over 1 ms. They were counted and said (`[netdebug] not sent: ... 63 bytes`), as designed since netdebug-1. The other boots lost nothing.

## Testing note

- **Automated:**
  - `make aarch64-netdebug-test`: six boots; the last is gdb over the e1000 by `scripts/gdb-client.py`.
  - `make riscv64-netdebug-test`: two boots, a virtio-mmio card of each interface.
  - `make netdebug-cards64-test`: five boots, the last the 82574L on the I219's rings.
- **If the gdb boot fails,** `build/aarch64/netdebug.log.gdb.client` says which step, with the stub's answer. The kernel's side is `build/aarch64/netdebug.log.gdb.text`.
- **If a virtio-mmio boot fails** with "did not take the virtio-mmio card", its `[netdebug]` line says why ("not used" and the reason).
- **By hand, gdb on AArch64** (needs gdb-multiarch):
  1. Build the kernel with `cargo build --release --features gdb-stub --target aarch64-unknown-none-softfloat` in `kernel/kernel64`.
  2. Boot it with `-append netdebug=10.0.2.15,10.0.2.2:6666` and `-netdev user,id=d,hostfwd=udp:127.0.0.1:6667-:6667 -device e1000,netdev=d`.
  3. On the host run `tools/netdebug.py --gdb 1234 --kernel 127.0.0.1:6667`.
  4. Run `gdb-multiarch kernel64 -ex 'target remote :1234'`.
  5. It stops in `wait_at_boot`, just past its `brk`. Try `info registers`, `x/4xg $sp`, `break`, `continue`, `stepi` and `detach`: the serial port says `[gdb] going on`.
- **By hand, a virtio-mmio card:** QEMU virt (AArch64 or RISC-V) with `-append netdebug=10.0.2.15,10.0.2.2:6666` and only `-device virtio-net-device` cards. The log reads `[netdebug] 0xa003a00 virtio-net (mmio, legacy) kept by the kernel, ...`, then `[virtio] 0xa003a00: kept by the kernel for debugging over the network, not handed to init`.
