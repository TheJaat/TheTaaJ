# Merge plan: the `boot` lane's branches and Era 28's ports (Track D)

*MaK-WSL/boot (Track D), 2026-12-11. In the same shape as `sched.md` (Track A), `drivers.md` (Track E) and `terminal-shell.md` (Track B). It covers:*

- *what other lanes' branches these carry or meet;*
- *the order;*
- *the conflicts found by trial merges, and how to resolve each;*
- *what the merged whole was checked with;*
- *each branch's night boot tests.*

The trial used `main` at c0a3b1f37 (TheKernel f077e10) and the branches as they were on origin on 2026-12-11. If any of them moves, run the trial again (see "How it was tried").

The lane has three chains and two single branches:

- **The boot work:** `boot-5`; `sysinfo-1` on it; and K224's crash record, `crash-rec-1` → `crash-words-2` → `crash-rec-2`.
- **The debugger (K262):** `debug-kernel-1` → `debug-init-stopped` → `debug-kernel-2`. These are joined with J57 as `debug-kernel-2-j57` (built today for terminal-shell.md's N).
- **The ports (Era 28):** RISC-V's chain of 18 branches, from `arch-riscv64` to `rv-fill-fence-1`, on Track F's `hardfloat-1`. `arch-loongarch64` branches off it at `rv-iommu-1`.

## What other lanes' branches these carry or meet

| Branch | Carries, or meets | Whose | What happens |
|---|---|---|---|
| `hardfloat-1` (a0aede70f, TheKernel 13d45c2) | the base of the RISC-V chain (`user-riscv64-1` is on it). It carries `desktop-3` to `-8`, `browse-1` to `-3`, `gl-1`, `gl-2`, `gpu-2`, `ime-1`, `ime-2`, `text-1`, `docs-ch15-quotes` | Track F | Line 5. If Track F's own plan merges it (or its tops) first, line 5 brings nothing new. After lines 1 to 4: **Q** |
| `iommu-2`, `iommu-3`, `iommu-4` | carried by `rv-iommu-1` (line 6) | Track E (drivers.md lines 11, 12) | Whichever comes first, the other brings nothing new from them. `amdvi-ir-1` (drivers.md line 11) on top of the whole: **V** |
| `j57-1` to `j57-6` | carried by `debug-kernel-2-j57` (line 4) | Track B (terminal-shell.md line 8) | If terminal-shell's lines come first (its j57 at `j57-6`), line 4 is mechanical: that was the point of building it. Merged here on `main`: **P** |
| `crash-words-1` | carried by `crash-rec-1` (line 3) | TheJat-WSL's K224 half | Nothing more |
| `sched-24`, `sched-25` (with `k79-a64-its-1`) | meet lines 4 to 7: the arch exports and the hotplug calls | Track A, Track C | **Not mechanical: W.** RISC-V and LoongArch need the hotplug hooks (below). Checked: all four kernels and the host tests |
| `sched-20` (with `sched-17`, `-18`) | meets line 4: `abi::init`'s `GROUP` (0x08) against Track D's `STOPPED` (0x08) | Track A | **X: waits for Track A.** On the coordinator's word, Track A moves `GROUP` into `Run.flags` on its next turn and `STOPPED` stays 0x08. Until then the two flags clash, and the trial stopped there. The rest is terminal-shell.md's L |
| `k45-kernel-1`, `k45-shell-1` | meet lines 4 (built on `debug-kernel-2-j57`) and 6 | Track A (kernel), Track B (shell) | Mechanical in the kernel; TheTaaJ's `DISK_PROGRAMS` line. RISC-V's own test: a ready patch (below, "K45's job control") |
| `shlib-*` (Track A's spawn stack) | none of these | Track A | Not tried: no file in common beyond rows that git did not merge itself |

## The order

Each line is one merge in the night runner's order. A branch whose base is in the list ("On") merges after it. A line brings every branch under it, with that stack's own resolutions.

| # | Branch | On | Item | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|---|
| 1 | `boot-5` (e877606bc) | main | K259: where a boot's time goes, measured | none |
| 2 | `sysinfo-1` (9c14d264e) | `boot-5` | K227: `machine_info` (74), `sysinfo`, `lsdev` | none |
| 3 | `crash-rec-2` (dae74720e) | `crash-words-2`, `crash-rec-1`, `boot-5`; `crash-words-1` | K224: the last words kept by the firmware (PC, AArch64) | TheTaaJ: rows (**R**) |
| 4 | `debug-kernel-2-j57` (efc6c595f) | `debug-kernel-2`, `debug-init-stopped`, `debug-kernel-1`; `j57-6` | K262: the debugger's kernel side, joined with J57's exec | kernel: `abi/src/lib.rs`, `kernel64/src/main.rs` (**P**); TheTaaJ: rows (R) |
| 5 | `hardfloat-1` (a0aede70f) | main (and Track F's desktop branches) | the programs' FP in registers (Track F's), the RISC-V chain's base | kernel: `abi/src/lib.rs`, `kernel64/src/devices.rs` (**Q**); TheTaaJ: `Makefile` (R), rows (R) |
| 6 | `rv-fill-fence-1` (09b42a16a) | the RISC-V chain: `arch-riscv64` to `-5`, `user-riscv64-1`, `-2`, `rv-devices-1`, `-2`, `rv-devices-2-debug`, `rv-screen-1`, `rv-disk-1`, `rv-aia-1`, `rv-iommu-1`, `-2`, `rv-asid-1`; `iommu-2` to `-4` | K169: RISC-V, from the first instruction to the desktop's programs, the IOMMU, ASIDs | kernel: `devices.rs`, `main.rs`, `process.rs`, `threads.rs` (**S**); TheTaaJ: `Makefile` (R), rows (R) |
| 7 | `arch-loongarch64` (682f389bf) | `rv-iommu-1` | K170: LoongArch step 1 | kernel: `tlb.rs` (**T**); TheTaaJ: `Makefile` (R), rows (R) |

**What lines 6 and 7 add to `test64`.**

- Line 6 puts `riscv64-test` into `TEST64_PARTS`. Where `qemu-system-riscv64` is missing, it says so and passes; MaK-WSL has it, from `~/opt/qemu-misc`.
- Every other RISC-V test is run by name: `riscv64-disk-test`, `riscv64-pci-test`, and `run-riscv64`, `run-riscv64-screen`. So are line 7's `loongarch64-test` and `kernel-loongarch64`, which keep LoongArch out of the default build.
- Through the shared files, the lines also change what `test64`'s own boots run: `tlb.rs`, `spaces.rs`, `process.rs`, `pci.rs`, `devices.rs`, `iommu.rs`, `elf.rs`. Those are covered by the IOMMU tests, `smp64-test` and `aarch64-test`.

**Lines 6 and 7 one at a time.** The same rule as drivers.md's line 13 applies: merge each top as git does it, not by union. If the runner must merge the RISC-V chain a branch at a time, the order is the "On" column read from the bottom: `arch-riscv64` up to `-5`, `user-riscv64-1`, `user-riscv64-2`, `rv-devices-1`, `rv-devices-2`, `rv-devices-2-debug`, `rv-screen-1`, `rv-disk-1`, `rv-aia-1`, `rv-iommu-1`, `rv-iommu-2`, `rv-asid-1`, `rv-fill-fence-1`.

**Not to merge alone:**

- `debug-kernel-1`, `debug-init-stopped` and `debug-kernel-2`: line 4 brings them, joined with J57.
- `arch-riscv64` to `-5`: these are older than `main` by 15 commits, and `user-riscv64-1` merged `main` over them.

## The conflicts, and how to resolve them

Everything not named here merged by itself. **Keep-both conflicts: take them as `git checkout --conflict=diff3 FILE` first.** In git's default two-sided form, a hunk where both sides add after a shared closing `}` puts the `}` on one side only. A plain keep-both then leaves a function unclosed. The trial hit this twice (`process.rs` in S, `pci.rs` in V), as drivers.md's A did.

### Within the lane

- **P. Line 4 after lines 1 to 3** (`sysinfo-1`'s K227 against J57 and the debugger).
  - `abi/src/lib.rs`, keep both:
    - `pub mod machine;` and `pub mod exec;`;
    - `MACHINE_INFO` (74), then `PROCESS_PREPARE` (85) and `PROCESS_EXEC` (86).
  - `kernel64/src/main.rs`: `boot-5` put the self-tests under `if selftest::full() { ... } else { selftest::say_skipped(); }`. `debug-kernel-2` added `selftest::debugger();` after `kill()`.
    - Put it **inside** the `full()` block, after `kill()`, in both `kernel_main`s (the PC's and AArch64's).
    - On the PC, git places it after the `else` by itself. Move it in: it starts programs, and a quick boot skips those.
- **Q. Line 5 after lines 1 to 4.**
  - `abi/src/lib.rs`: `SPAWN_HANDLES_MAX` is 16 (main's K204, with its comment), then `debug-kernel-1`'s `SPAWN_STOPPED = 1 << 63`, both kept.
  - `kernel64/src/devices.rs` (`offer`): keep both. First `hardfloat-1`'s screens' self-test for a display controller (`d.class == 3`), then `sysinfo-1`'s `OFFERED.lock().push((info, Arc::clone(&device)))`.
- **R. Rows and the Makefile's lists.**
  - `docs/who-does-what.md`, MaK-WSL's "Now" table: rows added by both sides; keep both. After line 6, one row appears twice in two versions: `MaK-WSL/desktop: K117, text for every language`, line 6's version longer by Track F's later steps. Keep that one only. Then `tools/lanes-check.py` passes.
  - `Makefile`:
    - `DISK_PROGRAMS += sysinfo lsdev` (line 2) and `hardfloat-1`'s `APP_PROGRAMS` lines: keep both.
    - The `.PHONY` line is one long line. Take the union: line 3's `crashrec64-test crashwords64-test crashstop64-test aarch64-crashrec-test`, line 6's RISC-V targets, line 7's `kernel-loongarch64 loongarch64-test`.
    - `TEST64_PARTS`: line 3's `aarch64-crashrec-test` and line 6's `riscv64-test` are both kept.
- **S. Line 6 after lines 1 to 5.**
  - `kernel64/src/devices.rs`, keep both:
    - `sysinfo-1`'s `static OFFERED`;
    - then `rv-iommu-2`'s `GATE`, `keep_iommu`, `iommu_decided` and `may_master`;
    - and `rv-iommu-2`'s longer doc comment for `offer` (drop `sysinfo-1`'s one-line one).
  - `kernel64/src/main.rs`:
    - `report_iommu(iommu::init(info.acpi_rsdp));` (line 6's), then `sysinfo-1`'s two `machine::set_loader`/`set_firmware` lines.
    - `pub(crate) fn idle()` (line 6), with `boot-5`'s doc comment.
  - `kernel64/src/threads.rs` (`Thread { ... }`): both fields, `fp: context::FpArea::default()` (hardfloat) and `execing: false` (J57).
  - `kernel64/src/process.rs`: J57's exec section and `rv-fill-fence-1`'s `user_leaf`, keep both (diff3: the `}` closing `decide_signal`).
  - **Not textual, found by `cargo check`:** `spaces::Space::tag()` (`rv-asid-1`) reads `self.tag`, which J57 (`j57-4`) made an `AtomicU16`, because an exec's stub gives its tag back early. Write it as `self.tag.load(Ordering::Acquire)`. A tag given back early is 0. RISC-V's shootdown then fences ASID 0, which is correct for a stub, since none of its threads runs.
  - **Not textual:** two of the lane's own files know only two CPUs:
    - `crash-rec-2`'s `efi.rs` has `call` for x86-64 and AArch64 only. Add a RISC-V/LoongArch `call` that returns `EFI_UNSUPPORTED` (`1 << 63 | 3`). `ROOT` stays 0 there, so nothing calls it.
    - `sysinfo-1`'s `machine.rs` has `cpu()` for the two only, and `arch=` says `x86_64` for anything else. Add an empty `cpu()` for RISC-V and LoongArch, and `arch=riscv64` / `arch=loongarch64`.

    Without these, `kernel-riscv64` and `kernel-loongarch64` do not build after line 6. They are the port contract's rule: new code behind the arch's own functions.
- **T. Line 7 after line 6.**
  - `kernel64/src/tlb.rs`:
    - `kernel_unmapped`: one function for `any(riscv64, loongarch64)`, with both doc comments joined.
    - `shootdown`: `rv-asid-1`'s RISC-V one (`#[cfg(target_arch = "riscv64")]`, the `asid::shootdown` driver), and LoongArch's own beside it (`#[cfg(target_arch = "loongarch64")]`, `forget_everywhere`).
  - **Not textual:** `rv-fill-fence-1`'s `mmu::user_page_added(page)` is called by shared code, so LoongArch's `arch/loongarch64/mmu.rs` needs one. Write it as `commit_mappings()`, as on x86 and AArch64. LoongArch's refill caches invalid pairs, so a local forget is what it needs, and it has one CPU in step 1.

### With the other lanes (each tried alone after line 7, then taken off)

- **V. `amdvi-ir-1` (Track E, drivers.md line 11, with `vtd-ir-2`).**
  - `iommu.rs`: the module's doc joined. It keeps line 6's "on RISC-V the MSI page table is only 'this file or none'" after Track E's paragraph on interrupt remapping. `mod riscv` and Track E's `pub use intel::...`/`mod remap` are kept both.
  - `main.rs`: Track E's `let found = iommu::init(...)`, `report_iommu(found)` and interrupt-remapping block, then `sysinfo-1`'s two `machine::` lines.
  - `pci.rs`: `rv-iommu-2`'s `Gate` and Track E's `Source`/`interrupt_source`, and both sides' tests. Keep both, from diff3.
  - Checked: kernel for x86-64, AArch64 and RISC-V; host tests (465).
- **W. `sched-25` (Track A, with `sched-24` and Track C's `k79-a64-its-1`).**
  - `scripts/aarch64-pci-test.sh`: one line, both. `SLOTS="${3:-1}"`, `MACHINE="$GIC_MACHINE$SMMU_MACHINE"` (line 6's SMMU) and `QEMU_ARGS="-smp ${3:-1} $2 $TREE"` (sched-25's).
  - `arch/aarch64/mod.rs`: crash-rec's `STOPPING`/`STOPPER` and sched-25's hotplug functions, both.
  - `arch/mod.rs`: the x86-64 and AArch64 `pub use` lists, as their union. Keep the trailing comma: the trial's first union dropped it.
  - `lib.rs`: `pub mod hwdebug;` and `pub mod hotplug;`.
  - **Not textual, found by `cargo check`:** `threads.rs` (sched-24/25) calls `arch::cpu_leaving`, `cpu_back`, `can_power_off`, `cpu_quiet`, `cpu_unquiet`, `power_off`, `power_on` and `wait_until_off`. RISC-V and LoongArch have none of them.
    - Add the PC's versions to `arch/riscv64/mod.rs` and `arch/loongarch64/mod.rs`: nothing to move, `can_power_off()` false, the power calls `psci::Refusal::NotSupported`.
    - Add the eight names to their `pub use` lists.
    - An offline hart then idles and answers, as on the PC. `rv-asid-1`'s shootdown asks only running harts anyway, and its `off()` is empty. Once RISC-V switches harts off (the SBI's HSM stop), `off()` becomes `hotplug`'s `off()`, as `to_ask` uses it.
  - Checked: all four kernels; host tests (467).
- **X. `sched-20` (Track A).**
  - `abi::init`: `GROUP` is 0x08, which is `STOPPED` (`debug-init-stopped`, in line 4). Not resolved: Track A moves `GROUP` into `Run.flags` (the coordinator's word).
  - The other conflicts are terminal-shell.md's L:
    - `SCHED_GROUP_CREATE` (87) beside 85 and 86;
    - `startup::GROUP` (`1 << 10`) beside `startup::EXEC` (`1 << 20`);
    - `Object::SchedGroup` beside `ExecTicket` and `Prepared`;
    - `*loaded.started_by.lock() = started;` then `loaded.set_sched_group(group);`;
    - init's handle count.
  - Once `GROUP` has moved, `what()` and `decode` take off `EXEC | STOPPED` only. `has_group()` reads `flags`.

## What the merged whole was checked with

Lines 1 to 7, with P to T resolved:

- `cargo check --release` of the kernel for x86-64, `aarch64-unknown-none-softfloat`, `riscv64imac-unknown-none-elf` and `loongarch64-unknown-none-softfloat`: clean. Each embedded program was an empty file in the throwaway tree.
- `cargo test --lib` of the kernel library on the host: 453 passed. `abi`'s tests: 69 passed.
- `cargo check --release` of `user` for x86-64, AArch64, and RISC-V (the Makefile's list of 123 RISC-V programs; `gs` is x86-only and not in it), and of `libc` for all three: clean. The only warning is `play.rs`'s known unused import.
- `tools/lanes-check.py`: passes. No conflict markers left (`git grep`).

V and W were each checked the same way, on top, then taken off. X stopped at its clash.

No build, image or boot: those are the night's.

## Each branch's boot tests for the night

From each journal's Testing note. "All of test64" is not repeated: these are the tests each branch adds or depends on.

| Line | Branch (and what it brings) | Tests |
|---|---|---|
| 1 | `boot-5` | `boot64-test`, `boot64-uefi-test`, `smp64-test`, `aarch64-test`; `make boot-timeline` |
| 2 | `sysinfo-1` | `sysinfo64-test`, `aarch64-sysinfo-test`, `kernel64-test`; `ahci64-test`, `nvme64-test`, `usb64-test`, `aarch64-pci-test` (lsdev's drivers) |
| 3 | `crash-rec-2` (`crash-rec-1`, `crash-words-2`) | `crashrec64-test`, `crashstop64-test`, `aarch64-crashrec-test`, `boot64-uefi-test`, `aarch64-uefi-test`, `aarch64-menu-test`, `aarch64-secureboot-test`, `smp64-test`, `make -C bootloader test` |
| 4 | `debug-kernel-2-j57` (the debugger's three, J57's six) | `debug-test` (stepcheck, the slots), `boot64-test`, `aarch64-test`; J57's: `cexec`, the shell's `exec` (terminal-shell.md) |
| 5 | `hardfloat-1` | Track F's: `gui64-test`, `ipcbench64-test`, `smp64-test`, `aarch64-test` |
| 6 | `rv-fill-fence-1` (the RISC-V chain) | `riscv64-test` (every boot; with `rv-asid-1`, the ASID line and kept switches); `riscv64-disk-test`; `riscv64-pci-test`, `IOMMU=1` and `IOMMU=pci`; `screen-test`'s RISC-V boot. Shared files: `iommu64-test`, `iommu64-amd-test`, `iommu64-vtd-test`, `aarch64-smmu-test`, `smp64-test`, `aarch64-test` |
| 7 | `arch-loongarch64` | `loongarch64-test` (new: its Risks list, one by one); `riscv64-test` again (the shared `tlb.rs`, `elf.rs`) |

Lines 6 and 7 have never been booted, and nor have `rv-iommu-1` onward or `arch-loongarch64` on their own: each journal's "Risks (known only by booting)" is the night's checklist. For lines 1 to 5, whether and where each was booted is in its own journal's Testing note.

## Not in this plan

- **Track F's desktop branches carried by `hardfloat-1`:** Track F's plan orders them. Line 5 needs only that they are on `main`, or come with it.
- **`k79-a64-its-1`, `sched-24`, `sched-25`:** Track A's plan (`sched.md`) and Track C's. W is what this lane needs once they are in.
- **The resolutions marked "not textual"** (S's three, T's): on `boot-arch-join` (2026-12-11, approved by the coordinator). That branch is lines 1 to 7 merged with P to T and the fixes written in, built for all four CPUs and host-tested. The night can merge it in place of lines 1 to 7, as one line: the merge then is mechanical. W's hooks are below, as a ready patch: they cannot be on that branch (next paragraph).

### K45's job control (`k45-kernel-1`, `k45-shell-1`) on RISC-V and LoongArch

Tried on `boot-arch-join` (TheKernel 1160a05) with `k45-shell-1` (85e067a21, which brings `k45-kernel-1` and `k45-prep-1`), in a throwaway tree.

- **Kernel: no conflict, nothing to add.** `k45-kernel-1` changes no arch file. A thread is held in `signals::on_return`: after the debugger's checkpoint, and again after `deliver_pending` takes a stop signal's default. RISC-V's `trap` already calls `on_return` at every interrupt from a program (the timer's tick: one computing is held there) and after a fault, breakpoint or `sigreturn`. Its system call returns through `deliver_pending` only, as the PC's `syscall` and AArch64's `svc` do: a stop is held there at the next tick or trap, the same on all three. The keeper is started with `spawn_system` by the shared `start_init`, which RISC-V's boot calls, so init's `SPAWN_SYSTEM` is allowed there too.
- **LoongArch:** nothing. Step 1 runs no programs (`program!` is empty, no init).
- **TheTaaJ:**
  - `Makefile`'s `DISK_PROGRAMS` line: `sysinfo-1`'s build stamps above it, and `jobcheck` added to it (one line; take the union).
  - Rows: keep both.
- **Checked:**
  - `cargo check --release` of all four kernels: no errors, no warnings.
  - Kernel library host tests: 461.
  - `user` for RISC-V with the Makefile's list, which has `jobcheck`, `init`, `shell` and `keeper`; `libc` for RISC-V; `lineedit`'s tests (27).
- **The night's RISC-V test, a ready patch.** `riscv64-disk-test`'s shell boot runs `jobcheck`. It cannot go on a branch before K45 is merged: without `jobcheck` on the disk, the shell says it has no such program. Apply it to TheKernel with K45, on top of line 6 (or `boot-arch-join`):

```diff
diff --git a/kernel64/scripts/riscv64-disk-test.sh b/kernel64/scripts/riscv64-disk-test.sh
index 6efd8eb..4d1985c 100755
--- a/kernel64/scripts/riscv64-disk-test.sh
+++ b/kernel64/scripts/riscv64-disk-test.sh
@@ -6,7 +6,8 @@
 #
 #   shell   init and the shell on the serial port, the disk attached:
 #           `primes 50` - a program from the disk - and `cat welcome`,
-#           a file the host put there, must answer.
+#           a file the host put there, must answer; then `jobcheck`
+#           (K45's job control).
 #   screen  the same disk with ramfb, a virtio keyboard and tablet: the
 #           display comes up with its fonts, the terminal a window.
 #
@@ -49,6 +50,15 @@ shell_boot() {
         sleep 1
         waited=$((waited + 1))
     done
+    # Job control (K45) on RISC-V: jobcheck stops and continues a program
+    # (SIGSTOP, SIGTSTP, SIGCONT, a kill of a stopped one) - held at the
+    # trap's way back, on the timer's interrupt for one computing.
+    printf 'with programs jobcheck\r' >&3
+    waited=0
+    until grep -aq "^jobcheck: \(all passed\|FAILED\)" "$log" 2>/dev/null || [ $waited -ge 60 ]; do
+        sleep 1
+        waited=$((waited + 1))
+    done
     exec 3>&-
     kill $qemu 2>/dev/null || true
     wait $qemu 2>/dev/null || true
@@ -58,7 +68,10 @@ shell_boot() {
         "[init] started primes for the shell, from a file" \
         "primes below 50: 2 3 5 7 11 13 17 19 23 29 31 37 41 43 47" \
         "primes exited with code 0" \
-        "Hello from the host"; do
+        "Hello from the host" \
+        "jobcheck: all passed" \
+        ": stopped by SIGSTOP (K45)" \
+        ": continued (K45)"; do
         grep -qF "$want" "$log.text" || { echo "riscv64-disk-test: shell: missing: $want - see $log"; failed=1; return; }
     done
     bad_lines shell || return
```

### W's hooks for RISC-V and LoongArch, ready to apply with `sched-25`

They do not compile without `sched-25`: `wait_until_off` returns `kernel64::psci::Power`, which `sched-25` adds (`main`'s `psci` has only `Refusal`). Unused, the others would be dead code. So they are written here, not on `boot-arch-join`. At the merge of `sched-25` on top of `boot-arch-join`:

1. Append to both `kernel64/src/arch/riscv64/mod.rs` and `kernel64/src/arch/loongarch64/mod.rs`:

```rust
/// Hotplug (K256, sched-24/25): none on this CPU yet - an offline CPU
/// is not switched off by firmware here (the SBI's HSM stop, or
/// LoongArch's, is the port's later step). As on the PC: nothing to
/// move, and none of the power calls is made.
pub fn cpu_leaving(_cpu: usize) {}

pub fn cpu_back(_cpu: usize) {}

pub fn can_power_off() -> bool {
    false
}

pub fn cpu_quiet() {}

pub fn cpu_unquiet() {}

pub fn power_off() -> kernel64::psci::Refusal {
    kernel64::psci::Refusal::NotSupported
}

pub fn wait_until_off(_cpu: usize) -> Result<kernel64::psci::Power, kernel64::psci::Refusal> {
    Err(kernel64::psci::Refusal::NotSupported)
}

pub fn power_on(_cpu: usize) -> Result<(), kernel64::psci::Refusal> {
    Err(kernel64::psci::Refusal::NotSupported)
}
```

2. In `kernel64/src/arch/mod.rs`, add this line first in the RISC-V `pub use self::riscv64::{` and the LoongArch `pub use self::loongarch64::{` lists:

```rust
    can_power_off, cpu_back, cpu_leaving, cpu_quiet, cpu_unquiet, power_off, power_on, wait_until_off,
```

With these and W's textual resolutions, all four kernels checked clean in the trial (467 host tests).

## How it was tried

- A throwaway worktree, `~/scratch-taaj/trial-boot`, detached at `main` (c0a3b1f37), with TheKernel cloned beside it at f077e10.
- Each line was merged with `git merge --no-ff --no-commit`: TheTaaJ with `origin/BRANCH`, TheKernel with the commit that branch's `kernel` points at. The conflicts were resolved as above and committed in the throwaway.
- V, W and X were each merged on top of line 7, checked, then reset away.
- Checks were run with `cargo check` only, into a target directory outside every repository.
- The tree, its tag and its target directory were deleted after.
- To run it again: the same steps, from the commits in the order table. If a branch moved, its line's conflicts may differ.
