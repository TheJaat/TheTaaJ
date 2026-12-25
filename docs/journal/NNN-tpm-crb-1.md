# The TPM's CRB interface: Intel's PTT and QEMU's tpm-crb, beside the FIFO (tpm-crb-1)

*Journal entry · TheJat-WSL, 2026-12-25. K182's `tpmd` (tpmd-1, entry 886), stacked on `j102-reseal-1` (TheTaaJ 7316e314b, TheKernel 20cb76f), whose TPM tests it runs again with the CRB interface. TheTaaJ: tpm2 (`crb.rs`, `crb_tests.rs`, new; lib.rs, tis.rs's comment), user/src/bin/tpmd.rs, fuzz (`tpm_crb`, new), tools/fuzz.sh (its seed), Makefile (`tpmupdate64-test` twice, comments), docs/items/era-29.md (K182's row); TheKernel: kernel64/src/tpm2.rs, kernel64/src/tpm.rs, kernel64/src/device.rs (a comment), kernel64/scripts/tpm-test.sh, tpm-update-test.sh, keyring-tpm-test.sh. No .service or .manifest change.*

## Step 0: what was there

- **The rows.** No item is about the TPM's interfaces. K182 (the key service) is done; its TPM half was `k182-2` (the `tpm2` crate, entry 885), `tpmd-1` (entry 886) and `k182-3` (entry 887). J102's reseal (`j102-reseal-1`, unmerged, journal `NNN-j102-reseal-1`) is what this branch stacks on. K107 (measured boot, entry 349) is the loader's side.
- **Entry 886** built `tpmd` for the FIFO interface only: "No CRB (later, as 299 says). Only locality 0." MaK-WSL's 299 agreed to tpmd "and CRB later"; 302 set the rules: the kernel hands out the PC's TPM range and nothing else, a message of its own, the boot test gated on swtpm.
- **How the TPM is found today:** the kernel (`kernel64::tpm2::parse`, `tpm.rs`) reads ACPI's TPM2 table; start method 6 with the control area 0 or inside 0xFED40000-0xFED44FFF is handed to init as "tpm" with a `Bus::Fixed` device of locality 0's page (0x1000 bytes); 7 and 8 were refused as "the CRB interface (not driven yet)". init grants it to tpmd as `tpm.device`; tpmd maps BAR 0 and runs `tpm2::tis` over volatile reads (`Registers`), as a `tpm2::Transport`.
- **Branches:** `tpmd-1` and `tpm2-ports-1` are merged; no branch in either repository has CRB (`git branch -r | grep -i crb`: none). Nothing redone.
- **The TPM tests:** `tpm64-test` (tpm-test.sh: tpm-tis, tpmcheck, then a boot without a TPM), `keyringtpm64-test` (k182-3, four boots, tpm-tis), `tpmupdate64-test` (J102's reseal, three UEFI boots, tpm-tis).

## What CRB is, and what QEMU's looks like

The PTP's CRB interface (PC Client Platform TPM Profile, 6.5) puts the command in a buffer in memory instead of pushing it through a FIFO register: locality registers (LOC_STATE 0x00, LOC_CTRL 0x08, LOC_STS 0x0C, INTF_ID 0x30), then the control area at 0x40 (CTRL_REQ cmdReady/goIdle, CTRL_STS tpmSts/tpmIdle, CTRL_CANCEL, CTRL_START, and the command and response buffers' sizes and 64-bit physical addresses at 0x58-0x6F), then the data buffer at 0x80. Intel's PTT puts it in the same page as a discrete TPM's FIFO, 0xFED40000, with start method 7; AMD's fTPM uses start method 2 (or 7 on some), its control area and buffers in memory the firmware reserved, and an ACPI `_DSM` called to start each command.

**Dumped from QEMU 10.2 here** (SeaBIOS, `-device tpm-crb` on q35 and on pc, `pmemsave` from QEMU's monitor; the scripts are not kept):

- The TPM2 table, 76 bytes, revision 4: control area **0xFED40040**, start method **7**, the log area after the 12 bytes of start method parameters. With `-device tpm-tis`: control area 0, start method 6.
- The page: LOC_STATE 0x83, LOC_STS 0x01, INTF_ID **0x00025811** (type 1: CRB) with vendor 0x1014 in its high half; command buffer 0xF80 bytes at **0xFED40080**, response buffer the same. tpm-tis's INTF_ID is 0x00082100 (type 0: the FIFO).

Both are host-test vectors, byte for byte (`kernel64::tpm2`'s `QEMU_CRB`, `QEMU_TIS`; `crb_tests`' `QEMU_CRB_PAGE`). Intel PTT's and AMD fTPM's layouts are written down from the PTP and the TCG ACPI specification as test vectors beside them (no dumps from those machines here).

## What is new

**`tpm2::crb`** (`tpm2/src/crb.rs`): the CRB interface as a `Transport`, over the same `tis::Registers` (8/32-bit reads and writes, a clock, a pause), so tpmd's sessions, sealing, PCRs and J102's TpmNext go through it unchanged.

- `interface(INTF_ID)`: 0 and 0xF (TIS 1.3, all ones) are the FIFO, 1 is CRB, anything else neither.
- `buffers(base, size, ...)`: the control area's command and response buffers as offsets in the page, or refused - **the buffers are the TPM's, from its control area, not the firmware table's**. Each must start inside the page the driver was given and past the registers (offset 0x80 up); a size that runs past the page is cut at its end, and one above MESSAGE_MAX taken as MESSAGE_MAX; what is left must hold a header (10 bytes). The 64-bit addresses are compared as 64 bits: a high half set is outside.
- `Crb::new(registers, physical base)`: INTF_ID must say CRB (all ones: "no TPM"); the buffers are read **once**, checked, and kept - a TPM that moves them later is not listened to.
- `exchange`, PTP 6.5.3's sequence for start method 7:
  1. LOC_CTRL.requestAccess, until LOC_STATE is valid, assigned, active locality 0 (TIMEOUT_A); LOC_STS.Granted must be set.
  2. CTRL_REQ.cmdReady, until the TPM clears it (TIMEOUT_C); CTRL_STS.tpmSts (fatal) or tpmIdle still set is an error.
  3. The command written into the command buffer, refused first if it is longer than that buffer; CTRL_CANCEL cleared, CTRL_START set, until the TPM clears it (120 s). Too long: CTRL_CANCEL set until START clears (TIMEOUT_B), then cleared, and an error that says whether the TPM stopped.
  4. A fatal error after the command is an error. The response's header read, its size checked against **the response buffer's size** (10 to that), and only then the rest read.
  5. CTRL_REQ.goIdle, and LOC_CTRL.relinquish - after any error too; a locality half given (assigned, not granted) is given back.

**The kernel** (`kernel64::tpm2`, `tpm.rs`): start method 7 with the control area at **0xFED40040** - where the PTP puts it, 0x40 into locality 0's page - is `Tpm2::Crb`, handed out exactly as the FIFO's: locality 0's page, 0x1000 bytes, `Bus::Fixed`, the same "tpm" message. Any other control area with method 7 is refused (`CrbAddress`); 2 and 8 are refused as needing ACPI's `_DSM` (`AcpiStart`). The log names the interface: `[tpm] a TPM 2.0 with the CRB interface (control area 0xfed40040) at 0xfed40000 (locality 0, 0x1000 bytes): handed to init`. init is unchanged.

**`tpmd`**: reads INTF_ID (offset 0x30 in both interfaces' pages) and starts `Tis` or `Crb` (with BAR 0's physical base, against which the buffers are checked) behind one `Driver` enum that is the `Transport`; its line names the interface: `[tpmd] a TPM 2.0 (vendor 0x1014, device 0x0000), CRB interface: it answers (8 random bytes); serving "tpm" and "tpm.check"`.

**The tests' devices:** tpm-test.sh boots twice with a TPM - `tpm-tis`, then `tpm-crb`, each over a fresh swtpm - with every check of entry 886 on each, the kernel's and tpmd's lines naming the interface; then the boot without one. tpm-update-test.sh and keyring-tpm-test.sh take `TPM_DEVICE` (default tpm-tis); `make tpmupdate64-test` runs J102's three UEFI boots with tpm-tis and again with tpm-crb, each on its own disk.

**Fuzz:** `fuzz/src/bin/tpm_crb.rs` - the input is locality 0's page as a lying TPM shows it (registers, control area, the response it leaves wherever its control area says); `Crb::new` and two exchanges must never touch a byte outside the page, write over the registers, read past the response buffer named at the start, or return a response longer than it. The same bytes go to `kernel64::tpm2::parse`. Seeded with QEMU's page (tools/fuzz.sh).

## Decisions

| Question | Chosen | Not chosen, and why |
|---|---|---|
| Who reads the control area's buffers | tpmd, against the page it was given (`buffers`) | The kernel: it would have to map the TPM's page to read them, and it hands out the same page whatever they say - the check that matters is that the driver cannot be made to read outside its own mapping |
| Which control areas the kernel takes | 0xFED40040 only (the PTP's place on a PC) | Anywhere in the TPM range, or in reserved memory: a firmware table must not be able to give a driver another page (MaK-WSL's 302); AMD's fTPM needs more than this anyway (below) |
| Telling the interfaces apart | INTF_ID in the page (what is there) | The table's start method passed through init: a change to init (MaK-WSL's code) for what the device says itself; the kernel's line still names the table's method |
| The buffers | Read once at the start | Read at each command: a TPM could move them between the check and the use |
| A buffer size past the page | Cut at the page's end | Refused: firmware is known to give sizes past the buffer's region (other systems' drivers trim them to it), and the cut size is all that is ever used, so nothing outside the page can be reached either way |
| One trait | `tis::Registers` and `Transport` for both | A second register trait: the same reads and writes |
| Start methods 2 and 8 | Refused with a reason | Calling `_DSM` from tpmd: needs the kernel's AML evaluated on a driver's behalf, a new call |

## Bugs

None found in what was there. Found in this work, by the host tests before any boot:

1. **A locality assigned but not granted was kept** when the request failed: `exchange` returned before relinquishing. Evidence: `a_tpm_that_misbehaves_is_an_error_not_a_hang` failed on the `not_granted` fault with the model's locality still assigned. Fix: a failed request relinquishes too. Proof: the test passes.

## Tests

- **Host:** `cd tpm2 && cargo test` - **26 passed** (18 before, 8 new in `crb_tests`, against a model of the CRB device with QEMU's dumped page): QEMU's page read as CRB and its buffers taken from the control area; buffers over the registers, starting past the page, below it, with the high half set, with less than a header's room, AMD fTPM's reserved-memory ones refused, and sizes past the page cut at its end; a command through the buffers in PTP 6.5.3's order, twice, nothing read past the response; each fault an error with the locality given back and goIdle written (locality never assigned, assigned to locality 2, not granted, cmdReady never cleared, idle after it, fatal before and after the command, no response cancelled, no response and deaf to the cancel); a lying response size (one past the buffer, all ones, 9, 0, a smaller buffer) refused with nothing past the header read; a command longer than the TPM's buffer refused with the TPM untouched; the buffers taken once; **sealing and unsealing through CRB against swtpm**, refused after PCR 7 is extended. `kernel64`'s `tpm2`: **4 passed** (QEMU's two tables byte for byte; CRB at 0xFED40040 only, six other control areas refused; AMD fTPM's method 2 and method 8 refused).
- **Hand mutants**, each applied alone, then restored: locality not requested; the response size checked against MESSAGE_MAX instead of its buffer; cmdReady skipped; CTRL_CMD_SIZE at 0x5C; a buffer over the registers allowed; a size not cut at the page's end; a header's room not checked; the cancel not cleared before start; no cancel on a timeout; goIdle skipped; Granted not checked; the fatal error after the command not checked; the command's size not checked against its buffer; the response address's high half ignored; the active locality's number not checked; the kernel taking CRB at any control area; the kernel taking method 8 as CRB: **17 of 17 killed** (the fatal-after and active-locality ones survived the first run; the model gained those two faults and they were killed).
- **Fuzz:** `tpm_crb`, 300 s, 239 million runs, nothing found; again 180 s after the size cut.
- **Boots** (KVM, 2026-12-25):
  - **tpm64-test passed**, both ways: tpm-tis as before, and with tpm-crb `[tpm] a TPM 2.0 with the CRB interface (control area 0xfed40040) at 0xfed40000 (locality 0, 0x1000 bytes): handed to init`, `[tpmd] a TPM 2.0 (vendor 0x1014, device 0x0000), CRB interface: it answers (8 random bytes)`, `[tpmd] the first command served (12 bytes in, 28 out)`, tpmcheck's random bytes, PCRs, PCR 16 extended, and PCR 9, Clear and sealing refused; then the boot without a TPM.
  - **tpmupdate64-test passed**, both ways (six UEFI boots, OVMF measuring through the same interface): with tpm-crb the update's kernel measured as predicted (`PCR 9 is 137f632a...`) and `[keyd] unlocked by the TPM (the copy sealed for this start: PCRs 0, 7, 9 as predicted)`; the kernel nobody sealed for refused.
  - **keyringtpm64-test passed with `TPM_DEVICE=tpm-crb`** (by hand: its four boots, sealed, unlocked at the start, refused with another firmware and sealed again, none without a TPM).
  - **quickboot64-test passed.**
  - After the size cut (the last change to `crb.rs`), rebuilt: **tpm64-test**, **tpmupdate64-test** (both ways) and **quickboot64-test passed** again.

## Left

- **Start methods 2 and 8** (AMD's fTPM, some others): an ACPI `_DSM` (function 1, "start") per command, and for 2 no locality registers and no cmdReady/goIdle (the `_DSM` does it). It needs the kernel to evaluate the TPM device's `_DSM` for tpmd (a narrow call, or the kernel's AML behind a "tpm.start" right) - and the kernel to hand out the control area and buffers in firmware-reserved memory, checked against the memory map, which is wider than 302's rule: MaK-WSL's yes first.
- **CRB elsewhere than 0xFED40040** (method 7 with the control area outside locality 0's page): refused; no machine known here has it.
- **Pluton and ARM's SMC start method** (11): not needed (the task's scope).
- **Real hardware:** Intel PTT is the same layout QEMU emulates (the PTP's), but no PTT machine has been booted with this; the first log line on one is the check. A buffer that starts outside the page is refused with the reason in tpmd's line, not driven wrongly; a size past the page is cut.
- **Interrupts:** the waits poll, as the FIFO's do.

## The goals

The TPM most PCs have - a firmware TPM behind the CRB interface - seals and unseals the keyring, and J102's update reseal works on it, through the same tpmd and the same checks as a discrete TPM; a TPM that lies about its buffers cannot make tpmd touch memory outside the page it was given.

## Testing note

- `cd tpm2 && cargo test` (with swtpm: the sealing tests are skipped without it); `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu tpm2`.
- `make tpm64-test` (swtpm): a boot with tpm-tis, one with tpm-crb, each line naming its interface, then one with no TPM.
- `make tpmupdate64-test` (swtpm, OVMF_CODE_4M.fd): J102's three UEFI boots with tpm-tis, then with tpm-crb.
- `TPM_DEVICE=tpm-crb make keyringtpm64-test` (by hand; the Makefile's run is tpm-tis), `make quickboot64-test`.
- `tools/fuzz.sh run 300 tpm_crb`.
- By hand on a PC with Intel PTT: the kernel's `[tpm] ... CRB interface` line and tpmd's `CRB interface: it answers`; `keyring tpm seal`, reboot, unlocked with no passphrase.

## Bugs found in later work

None yet.
