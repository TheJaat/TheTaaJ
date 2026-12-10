# Suspend to RAM: ACPI S3 (suspend-1: K18)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `lid-1`, with `power-5` merged in (its hibernate code is reused). Developed and host-tested by day; its boot tests are tonight's. One question for the user is at the end.*

## Why

A laptop's lid closes many times a day. lid-1 made "suspend" the default action on close, but the machine could not suspend, so it did nothing. K18 asks for suspend to RAM. On a PC that is ACPI S3: memory keeps its contents and everything else is switched off, and the firmware jumps back into the kernel when the machine wakes.

## The design

S3 resets everything except memory: the CPU, the interrupt controllers, the timers, the serial port, and every device's PCI configuration. (QEMU's wake is a reset; a real board cuts the devices' power.) When the machine wakes, the firmware jumps in real mode to the **waking vector** in the FACS. So the work divides into three parts.

**The kernel (`arch/x86_64/suspend.rs`, `power.rs`, the SUSPEND call, 78):**

- **Before the sleep**, the kernel:
  - reads everything the sleep will lose: every IOAPIC entry (`platform::save_for_sleep`), every PCI function's 64-byte header, PAT, CR0, CR4 and XCR0;
  - points the FACS's waking vector at the **AP trampoline** (`smp::wake_trampoline`). It is the same real-mode → long-mode code the other CPUs start in, copied into the same low page, with `s3_wake` as its entry;
  - saves the CPU with hibernation's `save` (power-4). The "copy" it is given here writes back the caches (`wbinvd`) and then writes SLP_TYP|SLP_EN into PM1b's and PM1a's control registers. The machine stops during that write.
- **At the wake:**
  - the firmware runs the trampoline, which climbs to long mode on tables that map the low page and the kernel's half;
  - `s3_wake` loads CR0, CR4 and XCR0, then jumps to `hibernate_resume`. That routine puts back CR3, the GDT, IDT and TSS, the MSRs and the stack, and `save` returns RESUMED inside `sleep`.
- **After the wake:**
  - COM1 is set up first, so the rest can be logged;
  - the TSC is written to its value before the sleep plus the seconds slept (from the CMOS clock). The clock and every deadline measured in TSC steps go on from where they were, so the clock never goes backwards;
  - PAT is put back;
  - the 8259s are switched off again, the local APIC is enabled (in x2APIC mode if it was), the IOAPIC entries are restored and the timer restarted;
  - the PCI headers are written back, the command register last;
  - the waking vector is cleared.
- **The handle:** SUSPEND works on a power handle. On x86 the kernel used to give none: the description's 8 handles are already used up on a laptop (gpe-1). The kernel now sends it to init in a message of its own, "sleep", and only when the FADT names a FACS. init passes a copy to `power` after its description.

**power (`user/src/bin/power.rs`):**

- At start it reads `\_S3`'s sleep types from the DSDT and waits a bounded 0.1 s for the "sleep" handle. It reports which of the two it found.
- `suspend` runs `\_PTS(3)`, then SUSPEND. After the wake it:
  - switches ACPI mode back on and re-arms the power button;
  - runs `\_WAK(3)`;
  - re-arms the GPEs with `Gpes::rearm`, which clears the stale state and re-enables every GPE that has a handler. A GPE disabled for a storm stays off;
  - resets the EC's handshake state;
  - reads the lids;
  - tells init `abi::power::WOKE`.
- What triggers it:
  - the shell's new **`suspend`** command, passed on by init as `lid` is;
  - a **lid close** when the setting is `suspend`;
  - where the machine has no S3, `lid` says "cannot suspend ... nothing is done", as the coordinator decided.

**init:**

- On WOKE it restarts drivers with power-5's `restart_after_resume`, widened for S3. Every driver with a device, a DMA buffer or an interrupt line of its own is restarted (the PS/2 keyboard's too), along with what uses them. `power` itself is not restarted: it did the suspend and puts back its own registers.
- On the lid's new HIBERNATE request it only reports it (see the question below).

**AArch64:** the PSCI offer now asks `PSCI_FEATURES(SYSTEM_SUSPEND)` and logs either `[psci] SYSTEM_SUSPEND: offered (not used yet)` or `not offered`. On AArch64, SUSPEND returns UnknownCall. As far as I know, QEMU's built-in PSCI for `virt` implements no SYSTEM_SUSPEND. Tonight's aarch64 boot log will show the answer for certain.

**Not s2idle:** the machines tested (QEMU's PC and q35) have S3 when asked. The s2idle fallback depends on the same decision about the other CPUs (below), so it is left until that is decided.

## What changed

- **TheKernel:**
  - `abi`: `call::SUSPEND` = 78, plus `power::HIBERNATE` (4), `power::WOKE` (5) and `power::ASK_SUSPEND`;
  - `acpi.rs`: `Fadt::facs` (X_FIRMWARE_CTRL at 132, else FIRMWARE_CTRL at 36), `set_waking_vector`, `sleep_control`;
  - `arch/x86_64/suspend.rs` (new);
  - `smp.rs`: `wake_trampoline`;
  - `apic.rs`: `IoApic::entries/restore`;
  - `platform.rs`: `save_for_sleep/rearm_after_sleep`;
  - `port.rs`: `inw/outw`;
  - `power.rs`: the "sleep" message and `suspend`;
  - `psci.rs`: FEATURES and SYSTEM_SUSPEND;
  - `aarch64/smp.rs`: `psci_has`;
  - `qemu-boot.sh`: an `asleep` step (bounded at 30 s);
  - `suspend-test.sh` (new);
  - `thermal-test.sh`: boot 6's text.
- **TheTaaJ:**
  - `devices/src/acpi_gpe.rs`: `Gpes::rearm`;
  - `user/src/lib.rs`: `taaj::suspend`;
  - `power.rs`, `init.rs`, `shell.rs` (`suspend`, and its line in the help);
  - the Makefile: `suspend64-test`.

## How I checked it

- Host tests:
  - kernel64: 350 pass, among them `the_facs_is_found_and_its_waking_vector_set` and `the_sleep_control_value`;
  - abi: 62 pass;
  - devices: 39 pass, among them `after_a_sleep_the_handled_ones_are_enabled_again_and_a_storm_stays_off`.
- Builds: `make iso64` builds, and so does the AArch64 kernel.
- No boot by day (the user's rule).

## Bugs

1. **CR0 would not have been restored at the wake** (found while writing it, before any boot). *Evidence:* the AP trampoline sets only PE and PG in CR0, and `hibernate_resume` never loads CR0: in hibernation the restoring kernel had already set it. *Cause:* S3 wakes from a reset CPU, which hibernation's resume path never does. Write protection (which copy-on-write relies on) and the FPU's bits would have been lost. *Fix:* `s3_wake` loads the saved CR0 first, then CR4 and XCR0. *Proof:* by reading the code; tonight's boot will confirm it.
2. **thermal-test's boot 6 checked lid-1's old text** ("cannot suspend yet (K18)"). It now checks the new one ("no \_S3, or no FACS"). QEMU's PC has no `\_S3` unless asked, so the boot's meaning is unchanged.
3. **power-2's `ProcessEntry.wakeups` broke the file service's test** (Track E). The fix is on power-2 itself and was merged forward (mailbox 63). It is recorded in power-2's journal.

## Testing note

**Boot tests: for the night:**

1. `make suspend64-test` (new), with 2 boots, both SMP=1, `-global PIIX4_PM.disable_s3=0`:
   - **boot 1:** the shell's `suspend`; woken by `system_wakeup`. After the wake it checks that the shell answers, that `uptime` has gone on by at least the time asleep, that a file written before can be read, that a new file can be written and read, and that `ping 10.0.2.2` answers;
   - **boot 2:** a lid that closes after 10 readings, with the default setting (suspend). The close suspends the machine, the wake brings it back, and the shell answers.
2. `make thermal64-test`: boot 6's new text.
3. `make power64-test`, `make boot64-test`.
4. `make aarch64-power-test`: read `[psci] SYSTEM_SUSPEND: ...` in its log for the AArch64 answer.

**Risks to look at first tonight:**

- whether `-no-reboot` lets QEMU's wake through. QEMU's wake resets the machine without a reset request, so I expect it does;
- whether the restarted display driver draws, since S3 resets the VGA's mode registers. If it does not, the bochs VBE registers will need putting back (next step).

## What is still missing / the user's decisions

- **The other CPUs.** SUSPEND refuses with more than one CPU (AccessDenied), as hibernation does. To suspend a 4-CPU machine, the other CPUs must be parked before the sleep and restarted by INIT-SIPI after it (Linux's `freeze_secondary_cpus`). That changes Track A's scheduler: threads have to move off the parked CPUs, and the per-CPU state has to be rebuilt. s2idle has the same issue, since every CPU idles while user threads are frozen. **Options for the user:**
  - **(A)** single-CPU S3 only for now (what is built);
  - **(B)** Track A parks and restarts the CPUs, and suspend then works everywhere (recommended next);
  - **(C)** s2idle first.
- **Hibernating from the lid needs a passphrase.** `hibernate image PASSPHRASE` seals the image with a key derived from the passphrase, and nobody is there to type one when the lid closes. The wiring is done: power sends HIBERNATE and init receives it. Until the user decides where the passphrase comes from, init reports it and does nothing. **Options:**
  - (1) a key kept by keyd (the keyring), unlocked at login (recommended);
  - (2) a passphrase typed at `lid hibernate`, held in init's memory;
  - (3) no lid hibernate.
- **Not done yet:**
  - wake devices (`_PRW`/`_PSW`) on real hardware;
  - the display's mode after S3;
  - the external-display check (lid-1's follow-up).
