# Merge plan: the `devices` lane's Track C branches

*MaK-WSL/devices (Track C), 2026-12-11. In the same shape as `sched.md` (Track A) and `drivers.md` (Track E): what each branch needs from other lanes first, the order, the conflicts found by trial merges and how to resolve each, then each branch's night boot tests.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10) and the branches as they were on origin on 2026-12-11. If any of them moves, run the trial again (see "How it was tried").

Track C's branches are 68, in a few stacks:
- **the power stack:** power, ACPI, suspend, hibernate, idle and P-states, the lid and settings;
- **the ahci stack**, built on the power stack;
- **the K14 stack** (`_PRT` routing, then the pins), built on `ec-1`;
- **the sound stack;**
- **a handful of single branches.**

The stacks were built one on another, and some of their lower branches moved after a later one was built on them. So the order below merges each branch's own tip. Where a tip conflicts with an earlier line, the branch that already resolved it comes first; `suspend-1` is the example.

## What other lanes' branches meet these

| Branch | Needs first, or meets | Whose | What happens |
|---|---|---|---|
| `thermal-1` (inside line 5) | carries `acpi-aml-1` (Track E's line 4), an older commit of it | Track E | Whichever comes first, the other brings only `acpi-aml-1`'s last commit. No conflict (tried) |
| `dmi-quirks-1` (line 27), so the ahci stack above it | carries `sysinfo-1` (3d8ccd117) and `boot-5` | Track A | They come in with line 27. Their `MACHINE_INFO` (74) sits beside the power stack's calls: A |
| `sysinfo-power` (line 37) | on `boot-5` | Track A | Its `sysinfo-1` is newer than line 27's. Same code, moved: H |
| `idle-stats-1` (line 36) | on `idle-loop-1` (Track A's K157 half), which brings `sched-13`'s topology (`arch::smp::numa`) | Track A | Merge after Track A's `idle-loop-1`, or let this bring it. Resolution G |
| `sched-14` | needs this whole power stack (lines 1 to 18) and `idle-loop-1` | Track A | `sched.md` line 13: it comes after this plan's line 18 |
| `sched-24` to `-26` | need `k79-a64-its-1` (line 45) | Track A | `sched.md` lines 14 to 16: after this plan's line 45 |
| `sched-26` | meets `idle-states-1` (line 15) | Track A | Two checks, `require_system_power` (ours) and `require_system_with_power` (theirs), do the same thing. Fold them into one (`sched.md`, "Optional") |
| the ahci stack's top, `ahci-4kn-1` (line 29) | meets Track E's `blk-discard-1` (line 5) and `iommu-2` to `-4` (lines 11, 12), so `rv-iommu-2` too | Track E | Not mechanical: `drivers.md` S. Track E ports it as `ahci-4kn-iommu`, on `ahci-4kn-1`. **That branch carries this plan's lines 1 to 29**: it is the power stack too, so it merges at line 29's place, and at no other |
| `usb-pin-1` | needs `k14-prt-3` (line 32) | Track E | `drivers.md`'s row: after this plan's line 32. Device op numbers: N |
| `usb-suspend-1`, `hub-suspend-1` | on Track E's `usbserial-1` | Track C's, in Track E's line 13 | They come in with `bt-adv-1`. The night tests are `drivers.md`'s |
| `power-usb-1` (line 21) | needs line 18 (`pss-2`); its other half is `usb-suspend-1` | Track C | `drivers.md` R. `usb.service`'s `grant usb.power.rx receive` line waits for TheJat-WSL's yes (mailbox 123) |
| `usb-iso-1` (line 39), `debug-1` (line 40) | add USB class messages in `usb/src/class.rs`, a Track E file | Track E | Both took 10, which Track E's line 13 gives `SERIAL_OUT` (it uses 10 to 16). They become 17 and 18, and `usb-iso-1`'s kind `SPEAKER` (4, line 13's `SERIAL_FTDI`) 9: J. Track E's yes given (drivers.md U); done in `usb-numbers-1`, `usb-numbers-2` |
| the K14 stack and `devpower-1` | device ops 8 and 9 | Track F | `desktop-6` (Track F) claimed op 8 (`DMA_PIECES`) first, in the mailbox. Ours move up: N |
| `k14-prt-*`, `blk-pin-1`, `gpu-pin-*` | Track D's `rv-iommu-2` (TheKernel dcd2910): `pci::Gate` holds bus mastering back until the IOMMU is decided | Track D | No text conflict expected: our drivers turn bus mastering on in `claim_pci`, as before. Check `prt64-test` after both are in |
| `k79-nic-msix-1` (line 46) | changes `user/src/bin/nic.rs` and `user/src/nic_service.rs` (`serve_lines`), the network lane's | TheJat-WSL | **Accepted as they are** (mailbox 30: `serve_lines` read, the one-vector fallback right) |
| `keyd-hibernate-1`, `hibernate-key-1` (lines 19, 20) | add `keyring::Request::Hibernate`; `protocols/src/tests_keyring.rs` (TheJat-WSL's) lacks its arm | TheJat-WSL | **Done:** with their yes (mailbox 30), the arm and a round-trip case are on `keyd-hibernate-1` (df543f166), merged into `hibernate-key-1` (ded2971ab). protocols' tests: 41 pass |
| the power stack's `idl/power.idl`, `idl/abi.lock`, `protocols/src/power.rs` | the protocol files | TheJat-WSL | Their yes for the power protocol is recorded (`power-events-1`, mailboxes 16 and 80). K14's `Route` renumbered (B) changes one line in `power.idl` and one in `abi.lock`: ask again |

## The order

Each line is one merge in the night runner's order. A branch whose base is in the list (the "On" column) merges after it. "Rows" means `docs/who-does-what.md` and `docs/items/*.md`: keep both (`tools/merge-rows.py`), as for every branch.

| # | Branch | On | Item | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|---|
| 1 | `power-2` (dc4fa7095) | `power-1` | K246: power profiles (with `power-1`: K244, the screen off when idle) | rows |
| 2 | `power-3` (50b78bc74) | `power-1` | K245: hibernation's image | rows |
| 3 | `power-4` (ff063b511) | `power-1` | K245: resume from the image | rows |
| 4 | `power-5` (5803e49b3) | `power-1` | K245: drivers restarted after a resume | rows |
| 5 | `suspend-1` (d8087862e) | `lid-1`, `gpe-1`, `ec-1`, `battery-1`, `thermal-1`, `power-5` | K18: suspend to RAM; with it thermal (K243), batteries (K17), the EC, GPEs, the lid | rows. **Not `thermal-1` to `lid-1` one by one:** after lines 1 to 4, each conflicts in `devices/src/lib.rs`, and `suspend-1` resolved that already |
| 6 | `suspend-2` (2dad86724) | `suspend-1` | K18: with every CPU | rows |
| 7 | `devpower-1` (a52f4ff75) | `suspend-2` | K83: device power states (device op POWER) | rows (op number: N) |
| 8 | `devpower-2` (f6cd4302d) | `devpower-1` | K83: devices' ACPI power and wake | rows |
| 9 | `battery-2` (c34059ff5) | `devpower-2` | K17: the shell's `battery` | rows |
| 10 | `power-events-1` (a71078dac) | `battery-2` | K159: power events for any program | rows |
| 11 | `suspend-3` (cf9319843) | `power-events-1` | K158: programs that hold a suspend | rows |
| 12 | `lid-setting-1` (1fa4aa5c1) | `suspend-3` | K159: the lid's action as a setting | rows |
| 13 | `power-setting-2` (473f2d106) | `lid-setting-1` | the power button's action as a setting; settingsd watched again | rows |
| 14 | `cst-1` (95222c95f) | `lid-setting-1` | K157: `_CST` read | rows |
| 15 | `idle-states-1` (025d83b58) | `cst-1` | K157: IDLE_STATES (80) | rows |
| 16 | `pss-1` (fa501aac7) | `idle-states-1` | K157: `_PSS` read | rows |
| 17 | `cpu-notify-1` (12582f043) | `pss-1` | K157: the firmware's Notify on the CPUs | rows |
| 18 | `pss-2` (e4dc38654) | `cpu-notify-1` | K157: PERF_STATES (81) | rows |
| 18a | `devices-ops-renumber-power` (663ebbcd5) | `pss-2` | device op `POWER` 9 (N) | rows |
| 19 | `keyd-hibernate-1` (df543f166) | `pss-2` | the keyring's hibernate key; `tests_keyring.rs`'s `Hibernate` arm (TheJat-WSL's yes, mailbox 30) | rows |
| 20 | `hibernate-key-1` (ded2971ab) | `keyd-hibernate-1` | the lid's hibernate sealed with that key | rows |
| 21 | `power-usb-1` (473645846) | `pss-2` | power's USB policy to the bus | TheTaaJ: `user/src/bin/power.rs` (P) |
| 22 | `ahci-ports-1` (e8de5d92b) | `lid-setting-1` (an older `cst-1`) | K9: a disk per port, step 1 | rows |
| 23 | `ahci-ports-2` (9c4463f73) | `ahci-ports-1` | K9: step 2 | rows |
| 24 | `ahci-ports-3` (7b150ff66) | `ahci-ports-2` | K9: step 3, the installer's names | rows |
| 25 | `nvme-apst-1` (e9bf4cc1b) | `ahci-ports-3` | K83: NVMe's APST | rows |
| 26 | `ahci-alpm-1` (5e6c466cf) | `nvme-apst-1` | K83: SATA's link power | rows |
| 27 | `dmi-quirks-1` (2d15f52d7) | `ahci-alpm-1`, `sysinfo-1`, `boot-5` | K83: SMBIOS quirks for nvme and ahci | kernel: `abi/src/lib.rs` (A); rows |
| 28 | `ahci-ncq-log-1` (1bdf5b8b5) | `dmi-quirks-1` | K9: NCQ's error log | rows |
| 29 | `ahci-4kn-1` (21c3663ba), **or Track E's `ahci-4kn-iommu` in its place** | `ahci-ncq-log-1` | K9: 4Kn disks | rows here; against Track E's lines, `drivers.md` S |
| 29a | `ahci-4kn-iommu-resend` (951d2bb38), with `ahci-4kn-iommu` | `ahci-4kn-iommu` | a host test: a queued `begin_at` resent at the client's memory | rows |
| 30 | `k14-prt-1` (2f61bddbb) | `ec-1` | K14: `_PRT` read, the kernel's ROUTE | kernel: `abi/src/lib.rs`, `kernel64/src/device.rs`, `kernel64/src/arch/mod.rs` (B); TheTaaJ: `idl/power.idl`, `idl/abi.lock`, `protocols/...power`, `user/src/bin/power.rs` (C) |
| 31 | `k14-prt-2` (7a2c0e4bf) | `k14-prt-1` | K14: init asks power | TheTaaJ: `user/src/bin/init.rs`, `user/src/device.rs` (D) |
| 32 | `k14-prt-3` (cae87e074) | `k14-prt-2` | K14: through bridges (PIN_AT_ROOT) | kernel: `abi/src/lib.rs`, `device.rs` (N); TheTaaJ: `init.rs` (E) |
| 33 | `blk-pin-1` (86888d169) | `k14-prt-3` | K14: a modern virtio-blk on its pin | rows |
| 34 | `gpu-pin-1` (a8a7478f4) | `blk-pin-1` | K14: the GPU ready for its pin | rows |
| 35 | `gpu-pin-2` (d65b28963) | `gpu-pin-1` | K14: the GPU's pin routed after it starts | TheTaaJ: `devices/src/lib.rs`, `init.rs` (F) |
| 35a | `devices-ops-renumber` (93c31196c) | `gpu-pin-2` | device ops `ROUTE` 10, `PIN_AT_ROOT` 11 (N) | rows |
| 35b | `k14-route-first` (d29d19e39) | `devices-ops-renumber` | init takes route answers first (D) | rows |
| 35c | `k14-power-route-12` (d4e356fb2) | `k14-route-first` | power's `Route` 12 (B, C; TheJat-WSL's yes, mailbox 30) | rows |
| 36 | `idle-stats-1` (62de265a5) | `idle-loop-1` (Track A) | K157: idle states counted, in `top` | kernel: `kernel64/src/main.rs` (G); TheTaaJ: `devices/src/lib.rs` (keep both modules) |
| 37 | `sysinfo-power` (3d9c3205a) | `boot-5` (Track A) | the machine's power in `sysinfo` | kernel: `abi/src/lib.rs`, `ipc.rs` (H) |
| 38 | `vsound-2` (0f0c9144c) | `vsound-1`, `sound-8` to `sound-2`, `virtio-used-1` | the sound stack (K237 to K242), virtio-sound | kernel: `scripts/audio-test.sh` (I); TheTaaJ: `Makefile`, `user/src/bin/audio.rs`, `init.rs` (I) |
| 39 | `usb-iso-1` (6db0e2d1a) | `sound-3` | USB audio's isochronous transfers | none (its USB message number: J) |
| 39a | `usb-numbers-1` (963e8009d) | `usb-iso-1` | USB `ISO` 17, `SPEAKER` 9 (J) | rows |
| 40 | `watchdog-1` (88ef56e8e) | `debug-1` | K222, K223: the kernel's dump and watchdog | kernel: `abi/src/lib.rs`, `syscall.rs`, `lib.rs`, `arch/mod.rs`, `arch/x86_64/mod.rs` (keep both lists); TheTaaJ: `usb/src/class.rs`, `user/src/bin/usbhid.rs`, `user/src/lib.rs` (J) |
| 40a | `usb-numbers-2` (c6059457b) | `watchdog-1` | USB `DUMP` 18 (J) | rows |
| 41 | `i219-1` (f8147b03b) | main | K5: Intel's I219 | rows (with line 46: N's `msix_mask`) |
| 42 | `rtl8168-1` (de430ee2d) | main | K6: Realtek's RTL8111/8168 | kernel: `programs.rs` (keep both); TheTaaJ: `devices/src/lib.rs` (keep both), `init.rs` (K) |
| 43 | `security-1` (8c04bd404) | main | a journal only | none |
| 44 | `k79-a64-spread-1` (9618305e9) | main | K79: AArch64's interrupts spread | rows |
| 45 | `k79-a64-its-1` (97247f859) | `k79-a64-spread-1` | K79: the GIC's ITS, a collection per CPU | rows |
| 46 | `k79-nic-msix-1` (d958bcbbe) | main | K79: the cards' rings on MSI-X entries | TheTaaJ: `user/src/bin/e1000.rs` (L). Its `nic.rs` and `nic_service.rs` changes accepted by TheJat-WSL (mailbox 30) |
| 46a | `nic-pin-1` (689ab33bc) | `k14-power-route-12` and `k79-nic-msix-1` (merged in it, as L) | K14 step 7: the modern virtio nic on its pin (TheJat-WSL's request, mailbox 30) | rows |
| 47 | `k82-hunt-1` (800980b04) | `k82-kill-2`, `k22-a64-tx-1` | K22: AArch64's PL011 by interrupt; K82: kill tests | kernel: `arch/mod.rs` (M) |

**Why `vsound-2` and `k82-hunt-1`, and not their stacks one by one.** In the first trial each lower branch stopped on the same conflict. The sound chain stopped in `audio-test.sh` against `devpower-1`, and `k22-a64-tx-1` stopped in `arch/mod.rs` against the K14 stack. The top brings the lower branches in. Resolving the conflict once there is the same work, and the lower branches add nothing more.

**Not to merge.**
- `lid-setting-2`: superseded by `power-setting-2` (its journal says so). Its host-tested retry was ported there (473f2d106).
- `devices-install`: a journal of K12's design, with no code. Merge it whenever; it conflicts with nothing.

## The conflicts, and how to resolve them

Everything not named here merged by itself, or was rows only.

- **A. `abi/src/lib.rs`, `dmi-quirks-1` after `pss-2`.** In `pub mod call`, `sysinfo-1`'s `MACHINE_INFO` (74) and our `IDLE_STATES` (80) and `PERF_STATES` (81) were written at the same place. Keep all three, with `MACHINE_INFO` after `PERF_STATES` and before the `}` that closes `call`. No number is used twice: 72 and 75 to 78 are the power stack's, 73 is `debug-1`'s, 74 Track A's, 80 and 81 ours.
- **B. `k14-prt-1` after the power stack: numbers.**
  - **Device ops (with N):** `devpower-1`'s `POWER` and `k14-prt-1`'s `ROUTE` were both 8. In `kernel64/src/device.rs`, keep both of `Device`'s fields (`driver` from Track A, `route`), both initialisers, and both dispatch arms.
  - **Power protocol messages:** `abi::power::ROUTE` (init to power) was 4, which `HIBERNATE` (power to init) already uses. It becomes **12**, after `HOLD` 10 and `READY` 11.
  - **`kernel64/src/arch/mod.rs`:** the x86 `pub use` line keeps `hibernate, suspend` and adds `wire_pci`.
- **C. `k14-prt-1`'s TheTaaJ side.**
  - **Done before the night:** `k14-power-route-12` (line 35c; TheJat-WSL's yes, mailbox 30) sets power's `Route` 12 in both files and `abi::power::ROUTE`, with a build-time check that they agree. At line 30 resolve as below, so 12 holds from there on.
  - **The protocol:** in `idl/power.idl`, `request Route 4` becomes `request Route 12`. In `idl/abi.lock`, the line becomes `power 2 Route 12 bus:u8 device:u8 pin:u8`. Then `make idl` writes `protocols/src/power.rs` and `protocols/include/taaj/power.h` again: take neither side of those two by hand.
  - **`user/src/bin/power.rs`, three hunks:**
    - `Firmware`'s fields: keep both (the power stack's, then `routing`).
    - Its constructor: the power stack's version, with K14's `_PRT` loop placed before `Some(Firmware {` and `routing,` added to the literal. Then close `on_sci` with `}` before K14's `fn route`, because the closing brace after the hunk belongs to `route`.
    - The request loop: the power stack's `WATCH` and `ASK_SUSPEND` arms, each ending with `continue; }`, then K14's `ROUTE` arm.
- **D. `k14-prt-2` after the ahci stack.**
  - **`user/src/device.rs`:** `power()` and `route()`/`wired_only_pin()` side by side. The `}` closing `power()` is shared and must be written again between them.
  - **`init.rs` (1), `start_target`:** it gained `line, machine` (`nvme-apst-1`), so K14's held target calls it with them: `start_target(..., requests, line, machine)`, both where it is held and in `release`.
  - **`init.rs` (2), power's answers:** the power stack reads them into `got` (lid, suspend and battery answers, WOKE, HIBERNATE). K14 reads `n` (the button, routes).
    - Keep the power stack's checks, then `let n = match got { Ok((n, _)) => n, Err(_) => continue };` and `if n == 1 && said[0] == BUTTON {`.
    - **A bug the merge would make:** a route's answer is a `u64` whose low byte is the GSI's, so a route to GSI 7 reads as `BATTERIES` (7) and goes to the shell. Take routes first, right after `receive`, while any are owed: `if let Ok((n @ (0 | 8), _)) = got { if routes.owed() { ...answered/release...; continue; } }`, with `Routes::owed()` (`!held.is_empty() || late > 0`). `BATTERIES` is 13 bytes, so it is never 8.
      - **Done before the night:** `k14-route-first` (on `devices-ops-renumber`), with `devices::route_answer::is_route`, host-tested. Its journal lists every message power sends init and its size: none but a route is 0 or 8 bytes. In the merge, power's kind checks go after it, as they are.
- **E. `init.rs`, `k14-prt-3`:** the held target's line. Use `k14-prt-3`'s `Held { ..., root: None }` with D's `start_target(..., line, machine)`.
- **F. `gpu-pin-2`:**
  - **`devices/src/lib.rs`:** keep all three modules (`suspend_hold`, `usb_power`, `pin_retry`).
  - **`init.rs`'s `release`:** D's `Target` arm (with `line, machine`), then `RouteOnly(_) => {}`.
- **G. `kernel64/src/main.rs`, `idle-stats-1`:** `arch::smp::numa(info.acpi_rsdp);` (from `idle-loop-1`, Track A's `sched-13` code), then `boot-5`'s `if selftest::full() {` around the four self-tests.
- **H. `sysinfo-power`:** its newer `sysinfo-1` puts `MACHINE_INFO` and `machine_info` where line 27 already has them. Keep ours (HEAD) in all three hunks, so each is there once.
- **I. The sound stack after `devpower-1`.**
  - **`audio-test.sh`:**
    - Keep both header paragraphs.
    - The typed keys: `vsound-2`'s list, starting with `devpower-1`'s `see~~:[audio],idle `.
    - The checks: `vsound-2`'s `playing: 48000 Hz ... 16-bit` line, then `devpower-1`'s D3hot block, without its old `44100 Hz` line.
    - The boot's limit (60 s) now covers 5 s of idle more: raise it if the night shows a timeout.
  - **`Makefile`:** both `DISK_PROGRAMS` lines.
  - **`audio.rs`:**
    - Keep `devpower-1`'s `asleep`, `can_sleep` and `last_used`, and `vsound-2`'s `interrupts()` and `wait_card`.
    - The wait: `devpower-1`'s `busy` and its idle deadline, over `vsound-2`'s `[requests, line]`. Leave the line out while `asleep` (a card in D3hot raises nothing).
    - After waking from D3hot, call `player.controller.interrupts()` again: D0 reset the controller.
  - **`init.rs`:** the power stack's system-handle split, then `named` with its count written again (118 with every line of this plan in; count them).
- **J. `watchdog-1` (with `debug-1`).**
  - **Kernel:** keep both in every list (`KERNEL_DUMP` 73; modules; dispatch; the x86 and AArch64 `pub use` lines with `watchdog` added).
    - In `abi/src/lib.rs`, a plain keep-both puts `KERNEL_DUMP` inside `pub mod thermal`. Move it into `call`, after `ENERGY_INFO`.
    - **`arch/x86_64/port.rs`:** `suspend-1` and `watchdog-1` each added `outw` and `inw`, without a textual conflict. Delete the second pair.
  - **TheTaaJ:**
    - **`usb/src/class.rs` (Track E's file):** `ISO` (`usb-iso-1`) and `DUMP` were both 10, and `usb-iso-1`'s kind `SPEAKER` was 4. Track E's line 13 uses messages 10 to 16 and kinds 4 to 8. They become **`ISO` 17**, **`DUMP` 18** and **`SPEAKER` 9**. Track E said yes (drivers.md U, 2026-12-11).
      - **Done before the night:** `usb-numbers-1` (on `usb-iso-1`: ISO, SPEAKER) and `usb-numbers-2` (on `watchdog-1`: DUMP).
      - The sound stack (`sound-4` to `sound-8`, `vsound-1`, `vsound-2`) is built on an earlier commit of `usb-iso-1` (4e77871c5) and still says 10 and 4. It never changes those lines after that commit, so merged after `usb-numbers-1`, 17 and 9 stay.
      - Without the change, nothing conflicts as text: two `const`s of one value, both matched in `decode`, and `cargo check` gives only an unreachable-pattern warning. At run time a speaker is read as an FTDI adapter, `ISO` as `SERIAL_OUT`, and a USB keyboard's SysRq as serial output.
      - **Every number in the merged file, and whose it is** (surveyed on every branch on origin, 2026-12-11):

        | Messages | Name | Whose |
        |---|---|---|
        | 1-9 | `HELLO`, `WELCOME`, `ATTACHED`, `DETACHED`, `REPORT`, `BULK`, `CLEAR_STALL`, `RESET`, `DONE` | `main` |
        | 10-13 | `SERIAL_OUT`, `NET_IN`, `NET_OUT`, `NET_DROPPED` | Track E, line 13 (`usb-serial-*`, `net-usb-*`) |
        | 14-16 | `COMMAND`, `ACL_IN`, `ACL_OUT` | Track E, line 13 (`bt-*`) |
        | **17** | `ISO` | Track C, `usb-iso-1` (was 10) |
        | **18** | `DUMP` | Track C, `watchdog-1` (was 10) |

        | Kinds | Name | Whose |
        |---|---|---|
        | 1-3 | `KEYBOARD`, `MOUSE`, `STICK` | `main` |
        | 4-7 | `SERIAL_FTDI`, `SERIAL_CDC_ACM`, `REPORT_DEVICE`, `NETWORK` | Track E, line 13 |
        | 8 | `RADIO` | Track E, line 13 (`bt-3` on) |
        | **9** | `SPEAKER` | Track C, `usb-iso-1` (was 4) |

      - **`RADIO`:** it is Track E's own: Bluetooth, line 13. `bt-2` gave it 4, and `bt-3` moved it to 8, inside line 13's own range, when the serial kinds took 4 to 7. Every later `bt-*` branch says 8. Only `bt-2`, under `bt-3` in the same line, still says 4, and the line's top is what is merged. So `RADIO` 8 is not a clash and needs no change. No branch on origin uses 9 or 17 to 18.
    - **`usbhid.rs`:** the arm ignoring both: `... | Message::Iso { .. } | Message::Done { .. } | Message::Dump => {}`.
    - **`user/src/lib.rs`:** keep both. `hibernate_restore`'s closing `}` is shared: write it again before `kernel_dump`.
- **K. `init.rs`, `rtl8168-1` after `i219-1`:** `driver_of` with all three arms (e1000, i219, rtl8168), and one comment naming the three.
- **L. `e1000.rs`, `k79-nic-msix-1` after K14:** the 82574L asks for `[MSIX, MSI, WIRED]` and the others for `[MSI, WIRED]`. K14's paragraph on a shared pin stays.
- **M. `arch/mod.rs`, `k82-hunt-1` (`k22-a64-tx-1`):** the AArch64 `pub use` line gains `console_room` beside K14's `wire_pci`.
- **N. Numbers and fields across lines.**
  - **Device ops (`abi::device`):**

    | Op | Number | Whose | Why this number |
    |---|---|---|---|
    | `DMA_PIECES` | 8 | `desktop-6`, Track F | claimed first |
    | `POWER` | **9** | `devpower-1` | was 8 |
    | `ROUTE` | **10** | `k14-prt-1` | was 8 |
    | `PIN_AT_ROOT` | **11** | `k14-prt-3` | was 9 |

    Every user of them goes through `abi::device::*` or `op::*`, so only the constants change. No other branch on origin uses 9 to 11 there.
    - **Done before the night:** `devices-ops-renumber` (on `gpu-pin-2`: ROUTE, PIN_AT_ROOT) and `devices-ops-renumber-power` (on `pss-2`: POWER). The merges need only keep both sides.
  - **`e1000/src/pch.rs` (`i219-1` with `k79-nic-msix-1`):** `Card` gained `msix_mask`. The I219's constructor adds `msix_mask: 0`. No textual conflict: the trial's `cargo check` caught it.
- **P. `power.rs`, `power-usb-1` after `power-setting-2`'s tip:** `let deadline = settings.retry.wake(deadline);` (the `Retry` of 473f2d106), then `power-usb-1`'s `next_usb_policy` line.

## What the merged whole was checked with

The trial ended with all 47 lines merged and the resolutions above: 291 TheTaaJ commits over main, and the kernel at the merge of every branch's kernel (119 commits). It was then checked with:
- **The kernel:** `cargo check --release` for x86-64 and AArch64 (`aarch64-unknown-none`). Clean, apart from one warning, `threads::set_energy_saving` never used. That is `sched-10`'s hook, which `idle-stats-1`'s kernel carries (through `idle-loop-1`), and it is expected: `sched.md` says the same.
- **The kernel library and `abi`, for the host:** `cargo check --lib --tests`. Clean.
- **`user`:** `cargo check --release` for x86-64 and AArch64. Clean once B to N were done. The kernel's `include_bytes!` of the programs used copies of the last built ELF files, and empty files for the new ones.
- **The crates' host tests:** `cargo check --tests` for `devices`, `virtio`, `ahci`, `nvme`, `usb`, `aml`, `e1000`, `rtl8168` and `hda` compile.
  - **Test-only warnings:** `ahci`, `nvme`, `usb` and `aml` warn (an unneeded `mut`, a field never read, an unused import). Not compared with main's.
  - **`protocols`' tests:** they did not compile, because `tests_keyring.rs` lacked the `Hibernate` arm. Fixed on `keyd-hibernate-1` with TheJat-WSL's yes (mailbox 30): 41 pass.
- **`tools/lanes-check.py`** on the merged TheTaaJ: passes.

There was no build, image or boot: those are for the night.

## Each branch's boot tests for the night

From the journals, shortened; each journal has the exact lines to look for. Several items cannot be booted, because QEMU has no such device: they say so, and their host tests are the check.

| Branch | Boot tests |
|---|---|
| `power-1`, `power-2` | `screen64-test` (the screen off, `display blank`); `top64-test` (the profile) |
| `power-3` to `power-5` | `hibernate64-test` (image, resume, drivers restarted) |
| `suspend-1` (with `thermal-1` to `lid-1`) | `thermal64-test` (zones, batteries, the EC, GPEs, the lid: its boots); `suspend64-test`, `power64-test`, `boot64-test`, `aarch64-power-test`, `aarch64-top-test` |
| `suspend-2`, `devpower-1`, `devpower-2` | `suspend64-test`, `power64-test`, `hibernate64-test`, `smp64-test`, `thread64-test`; `audio64-test` (the card in D3hot and back) |
| `battery-2`, `power-events-1`, `suspend-3`, `lid-setting-1`, `power-setting-2` | `thermal64-test` (`battery`, `powerwatch`, the holds, `power.lid`, `power.button`, settingsd restarted in boot 5); `suspend64-test`; `boot64-test`, `aarch64-test` |
| `cst-1`, `idle-states-1`, `pss-1`, `cpu-notify-1`, `pss-2` | `thermal64-test` (`_CST`, `_PSS`, the tables taken or refused); under KVM and TCG |
| `keyd-hibernate-1`, `hibernate-key-1` | `hibernate64-test` (`hibernate image --keyring`); `make idl-check` |
| `power-usb-1` | `usb64-test` (`selective suspend` once a power start), after TheJat-WSL's yes on `usb.service` |
| `ahci-ports-1` to `-3`, `ahci-alpm-1`, `dmi-quirks-1` | `ahci64-test` (a disk per port; the installer's names; link power); `nvme64-test`, `suspend64-test`, `sysinfo64-test` |
| `nvme-apst-1` | `nvme64-test` (APST on, `nvme.apst=off`) |
| `ahci-ncq-log-1`, `ahci-4kn-1` | none in QEMU (it gives neither a queued-command refusal nor a 4Kn disk): host tests; `ahci64-test` unchanged |
| `k14-prt-1`, `k14-prt-2` | `thermal64-test`, `power64-test` (`_PRT` read); `boot64-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `kernel64-test`, `aarch64-test` unchanged |
| `k14-prt-3`, `blk-pin-1`, `gpu-pin-2` | `prt64-test`: two boots, q35 and OVMF with a pcie-pci-bridge. The first has an e1000 and a legacy disk (INTB#, INTC#). The second has a modern-only disk (INTD#) and a virtio GPU started polled, routed later, then on its pin (INTA#) |
| `nic-pin-1` | `prt64-test`'s second boot also has a modern-only virtio-net in slot 5 (INTB#): routed, nic on its pin, DHCP over it |
| `gpu-pin-1` | `screen64-test` (the GPU boot, on MSI-X, unchanged) |
| `idle-stats-1` | `top64-test` (the idle states' counters) |
| `sysinfo-power` | `sysinfo64-test`, `aarch64-sysinfo-test` |
| `vsound-2` (the sound stack) | `audio64-test` (FLAC, volume, 24-bit, the formats; with I's idle step), `usbaudio64-test`, `aarch64-sound-test`, `aarch64-test`; `kernel64-test` (`sound-8`'s fuzzing) |
| `usb-iso-1` | `usbaudio64-test`, `audio64-test` |
| `watchdog-1` | `sysrq64-test` (the dump), `hang64-test`, `crash64-test` |
| `i219-1`, `rtl8168-1` | none in QEMU: host tests; `devices`' table |
| `security-1` | none (a journal) |
| `k79-a64-spread-1`, `k79-a64-its-1` | `aarch64-pci-test` (v2m and ITS lines), `aarch64-its-test` |
| `k79-nic-msix-1` | `route64-test` (the 82574L on its entries) |
| `k82-hunt-1` | `aarch64-test` and the serial-heavy AArch64 boots (`aarch64-edit-test`, `-keys-`, `-log-`, `-menu-`, `-stall-`, `-trace-`, `-uefi-test`); `kill64-test` (set d and the "both" machine) |

## Not in this plan

- **`usb-suspend-1`, `hub-suspend-1`:** they come in with Track E's line 13 (`drivers.md`).
- **The modern virtio nic on its pin** (TheJat-WSL asked for it, mailbox 30): `nic-pin-1`, line 46a. It already holds both lines it needs, 35c and 46, merged as L says, so it merges after 46 with rows only.
- **`lid-setting-2`:** superseded.

## How it was tried

1. In `~/scratch-taaj/trackC/trial` (deleted after), make a detached worktree of TheTaaJ at `origin/main`, and one of TheKernel at main's kernel.
2. For each line, merge that branch's kernel commit (its `kernel` pointer) into the kernel worktree, then the branch into the TheTaaJ worktree, and point `kernel` at the kernel merge.
   - Rows, `idl/abi.lock` and `README.md` conflicts were merged keeping both sides (`git merge-file --union`).
   - Any other conflict stopped that line and was listed.
3. The lines that stopped were resolved by hand as above, and the trial went on.
   - Two orders were tried. The first, with every branch one by one, showed which lower branches only conflict because a higher one already resolved it: `thermal-1` to `lid-1` (in `suspend-1`), the sound chain (in `vsound-2`) and `k22-a64-tx-1`/`k82-kill-2` (in `k82-hunt-1`). The order above is the second.
4. `cargo check` as above. For it, the kernel worktree was moved inside the TheTaaJ worktree, so that its `../../` paths and the user programs' ELF files resolve.

No pushes, and no builds beyond `cargo check`. No disk images, nothing in the first checkout, and no boot.
