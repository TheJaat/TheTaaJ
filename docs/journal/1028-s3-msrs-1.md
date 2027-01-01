# s3-msrs-1: every CPU's MSRs as they were after an S3 wake - SPEC_CTRL (the speculation guard) and the HWP request put back, the rest read back and compared (K18, K158)

## Why

Step 3 of K18's plan (s3-steps-1's journal): "per-CPU MSRs for parked CPUs - SPEC_CTRL and any other MSR the kernel sets per CPU, saved and written back on the restarted CPUs as PAT is". S3 resets every CPU: whatever the kernel wrote into a CPU's MSRs at its start is gone after the wake unless the wake's path writes it again. That path is spread over four places - hibernation's context (`hibernate.rs`: FS/GS/KERNEL_GS_BASE, LSTAR, STAR, FMASK), the trampoline (`smp.rs`: the whole EFER, NXE and SCE included), the suspend code (`suspend.rs`: PAT, CR0/CR4/XCR0, the TSC) and the APIC's rearming (`apic.rs` `enable_local`: x2APIC mode, then KVM's paravirtual end of interrupt) - and nothing checked that together they cover every MSR the kernel sets.

I went through every `write_msr` in `arch/x86_64` and asked, for each, which of those four puts it back:

| MSR | set at a CPU's start by | after an S3 wake |
|---|---|---|
| EFER (NXE, SCE, LME) | mmu.rs, syscall.rs | the trampoline writes the saved EFER |
| STAR, LSTAR, FMASK, GS_BASE, KERNEL_GS_BASE, FS_BASE | syscall.rs, percpu.rs, context.rs | hibernation's context |
| PAT | mmu.rs | suspend.rs (the boot CPU by hand, the others in `save_into`'s extra) |
| APIC_BASE (x2APIC mode) | apic.rs | `enable_local` → `switch_this_cpu` |
| KVM PV EOI | apic.rs | `enable_local` → `pv_eoi_on_here` |
| KVM system time | apic.rs | written once at boot and switched off again: nothing to put back |
| **SPEC_CTRL (IBRS)** | spec.rs `init_cpu` | **nothing** |
| **IA32_PM_ENABLE, IA32_HWP_REQUEST** | energies.rs at a tick, once per profile change | **nothing** |
| IA32_PERF_CTL (a P-state) | power's choice (K157) | nothing - see "still missing" |

## What changed (TheKernel)

- **`kernel64::acpi::S3_MSRS`** (host-tested, in the library): the MSRs compared across a sleep - EFER, STAR, LSTAR, FMASK, GS_BASE, PAT, APIC_BASE and SPEC_CTRL (last, `S3_SPEC_CTRL`: read only where the CPU has it). FS_BASE and KERNEL_GS_BASE are a thread's and left out. `s3_msrs_changed(before, after)` gives the mask of those that differ, `s3_msr_names(mask)` their names.
- **`spec::has_spec_ctrl()`**: whether the CPU has SPEC_CTRL at all - CPUID 7 EDX's IBRS (26) or SSBD (31) on Intel, 0x8000_0008 EBX's IBRS (14) or SSBD (24) on AMD, the bits Linux's X86_FEATURE_MSR_SPEC_CTRL comes from. Reading it without them faults.
- **`energies::apply_again(cpu)`**: marks the CPU's HWP request as not applied, so its next tick writes IA32_PM_ENABLE and IA32_HWP_REQUEST again.
- **`suspend.rs`:**
  - before the sleep, each CPU notes its `S3_MSRS` (the boot CPU in `sleep`, each other CPU in `park_here` before `save_into`);
  - after the wake, each CPU - interrupts still off, before it returns to any thread - runs `mend_msrs`: SPEC_CTRL written back as it was if it differs (counted), `apply_again`, then the list read again and compared; the boot CPU after `rearm_after_sleep`, the others after `rearm_this_cpu` and before they count themselves back;
  - once every CPU is back, the boot CPU says what was found: `[acpi] suspend: SPEC_CTRL put back on N CPUs (the wake had reset it: ...)` when it was, and `[acpi] suspend: every CPU's MSRs as before the sleep (EFER, STAR, LSTAR, FMASK, GS_BASE, PAT, APIC_BASE[, SPEC_CTRL])` - or, per CPU, each MSR not as before with its value before, and any CPU not back to compare.
- **`suspend-test.sh`** (mine, suspend-1..3): the 1-CPU boot and the 4-CPU boot each require the "every CPU's MSRs as before the sleep" line.

No ABI change; nothing in TheTaaJ but this journal and the row.

## Bugs

1. **SPEC_CTRL lost at every S3 wake: the kernel ran without its speculation guard after a wake** (security).
   - *Evidence:* by reading. `spec::init_cpu` sets SPEC_CTRL.IBRS on a CPU with enhanced IBRS, at boot (`boot = true`) and at each CPU's start; `grep -rn init_cpu` finds no other caller. S3 resets the MSR to 0 (Intel SDM: SPEC_CTRL's reset value). The boot CPU's wake (`s3_wake` → `hibernate_resume`) puts back CR0/CR4/XCR0, the tables and hibernation's six MSRs; the other CPUs' (`s3_ap_wake` → `context_resume`) the same plus PAT. Neither writes SPEC_CTRL. hibernate.rs's own note says why it was left out - "EFER, PAT, SPEC_CTRL and the APIC's are the same in every boot ... and set by the boot that restores" - true for a hibernation, where a whole boot runs first, and not for S3, where none does.
   - *Effect:* after the first suspend, every CPU's kernel code followed branch predictions a program could train (Spectre v2, branch target injection) - while the boot's line still said "kept from programs' guesses (enhanced IBRS)". On QEMU's default CPU (no enhanced IBRS) the bit was never set, which is why no test saw it; a real PC of the last five years (this one's i7-13620H included) has it.
   - *Cause:* suspend-2 copied hibernation's list of MSRs to keep, and that list assumes a booting kernel has set the rest.
   - *Fix:* each CPU notes SPEC_CTRL before the sleep and writes it back after the wake (the whole value, not only IBRS: whatever else the firmware or the kernel had set stays), before it runs any thread.
   - *Proof:* the new host test `the_msrs_a_wake_did_not_put_back_are_named` finds a SPEC_CTRL of 0 against 1 and names it; suspend64-test now requires the comparison's line on 1 and 4 CPUs (with SPEC_CTRL in the list where QEMU's CPU has it), and the "put back on N CPUs" line says on which machines the wake had actually reset it.
2. **The HWP request lost at every S3 wake: the CPUs ran on the firmware's speed control whatever the profile.**
   - *Evidence:* by reading. `energies::on_tick` writes IA32_PM_ENABLE and IA32_HWP_REQUEST on a CPU only when its `APPLIED` count is behind `SET`; the wake resets both MSRs and leaves `APPLIED` as it was, so no tick writes them again until the profile next changes.
   - *Effect:* after a wake, the saver profile (on battery under `auto`) no longer asked the CPU for low energy, and a `_PPC` limit handed over by power (pss-2) was no longer applied - more power drawn and heat made exactly when on battery.
   - *Cause:* the per-CPU "applied" count was written for profile changes, not for MSRs reset under it.
   - *Fix:* `energies::apply_again`, called on each CPU after its wake: its next tick writes them again.
   - *Proof:* by reading only here - QEMU has no HWP (`energy::hwp` is false under a hypervisor). On the real PC, `rdmsr 0x774` on each CPU after a wake would show it.

My second reading of the diff checked: the comparison runs after the mending, so it proves the mending, not the loss; each CPU reads and writes only its own MSRs, with interrupts off; the boot CPU reads the other CPUs' results only after they count themselves back (`BACK`, Release/Acquire); a CPU that did not come back is said, not taken as fine; SPEC_CTRL is never read on a CPU without it; and APIC_BASE comes back equal (`switch_this_cpu` writes the base it reads plus ENABLED and X2APIC_MODE - the same as before the sleep).

## Tests

- `cargo test --lib` (TheKernel's kernel64, host): 662 passed, including `the_msrs_a_wake_did_not_put_back_are_named` - all put back gives 0; SPEC_CTRL 0 and PAT changed give exactly those two, named in order; each of the eight alone gives its own bit.
- `cargo check` for x86_64-unknown-none (a deliberate type error in `note_msrs` failed it, so suspend.rs is compiled), aarch64-unknown-none and loongarch64-unknown-none-softfloat: clean; clippy on x86_64: nothing in the changed files.
- `sh -n suspend-test.sh`: clean.

## What is still missing

- **IA32_PERF_CTL** (a P-state power chose, K157's table): also reset by S3 and not put back. Only where perf::TABLE has a table (Intel, EIST, no HWP, no hypervisor): the next step is power choosing again on WOKE, or the kernel keeping its last choice per CPU - power's side, after this.
- **MISC_ENABLE, TSC_DEADLINE, XSS**: the kernel does not write MISC_ENABLE or XSS (it uses the standard XSAVE form), and TSC_DEADLINE is armed again by `start_timer_here`; nothing to put back today. If one is ever written per CPU, it goes in `S3_MSRS`.
- The other steps of K18's plan (s3-steps-1): the wake's cause, the display after S3, the hold's time as a setting, wake devices on the real PC.

## The goals

Security first: a wake must never leave the kernel less guarded than its boot said. The comparison makes the next forgotten register a red line in suspend64-test instead of a silent gap on a user's laptop; measure, then trust.

## Testing note

Boots: **suspend64-test** (its 1-CPU and 4-CPU boots now require "[acpi] suspend: every CPU's MSRs as before the sleep (EFER, STAR, LSTAR, FMASK, GS_BASE, PAT, APIC_BASE..."), **smp64-test** and **boot64-test** (nothing changes outside a suspend). Under KVM with `-cpu host` on a CPU with enhanced IBRS, the suspend log should also say "SPEC_CTRL put back on N CPUs". The HWP half needs the real PC (QEMU has no HWP).
