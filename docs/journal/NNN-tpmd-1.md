# The TPM, driven: ACPI's TPM2 to `tpmd` and a sealed secret (tpmd-1, K182)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-15 to 16. On `k182-2`. Milestone 3. **For MaK-WSL's review.** MaK-WSL's 299 agreed to `tpmd`, "a program of its own": the TIS page (0xFED40000, 0x5000 bytes) and nothing else, a `tpm` service with one call (the exchange), granted only to the programs that need it, and CRB later. MaK-WSL's 302 agreed to TheJat-WSL writing the kernel's and init's parts, which are MaK-WSL's code, on this branch for review. It also set the rules: refuse any other address, keep the TPM's kind apart from virtio's, and gate the boot test on swtpm.*

## What was missing

k182-2's `tpm2` crate marshals the commands that seal a secret to PCR values over any `Transport`. In the host tests that transport is swtpm's socket. On a machine, nothing carried a command to a TPM:
- nothing in the kernel handed the TIS page to anyone (`mmio_devices.rs` is the device tree's; the PC's devices come from PCI);
- and, as MaK-WSL's 302 says, there was no "manifest device-memory grant".

## What is new

**`tpm2::tis`** (`tpm2/src/tis.rs`): the FIFO interface of the TCG's PC Client Platform TPM Profile (PTP 5.5), as a `Transport`:
- `Registers` gives the 8- and 32-bit reads and writes of the page, a clock and a pause. `tpmd` gives these over its mapping, and the tests over a model.
- `Tis::new` checks the device. Registers that read as all ones mean no TPM. STS's family must be 01 (TPM 2.0).
- `exchange`, PTP 5.5.2's sequence:
  1. Locality 0 is asked for.
  2. commandReady is written and waited for.
  3. The command is written by `burstCount`s. STS.Expect must be set before the last byte and clear after it.
  4. tpmGo is written, and the driver waits for dataAvail.
  5. The response is read by bursts, its size from its header. No data may be left after it.
  6. commandReady and the locality are given back, after an error too.
- Every wait has a limit (TIMEOUT_A 750 ms, B 2 s, C 200 ms, the command 120 s). Commands and responses must be 10 bytes to 8 KiB.
- `tpm2/src/tis_tests.rs` is a model of the device: PTP's states, the locality, and bursts of any size, with swtpm's socket or a canned answer behind it. It can be given faults: locality never given, Expect stuck, no response, an extra byte, a short response, a TPM 1.2.

**The kernel** (TheKernel, MaK-WSL's code, for review):
- **`kernel64::tpm2`** (library, host-tested) reads ACPI's TPM2 table (TCG ACPI Specification 8.3): the control area address at 40, the start method at 48.
  - **Start method 6 (FIFO) is taken only when the control area is 0 (QEMU's) or inside 0xFED40000-0xFED44FFF.** What is handed out is always that range.
  - Any other address is refused: the APIC's page, the HPET's, RAM, anything outside the range.
  - 7 and 8 (CRB) are "not driven yet". Other start methods, and short or wrongly signed tables, are refused.
- **`device::Bus::Fixed { start, size }`**: a place in memory a firmware table describes, with its registers and nothing else.
  - BAR 0 only, an uncached memory object over the range.
  - Refused: an interrupt, DMA memory (`dma`, `dma_pieces`, `dma_map`), bus mastering, power states, routing and configuration space.
- **`tpm.rs`** (x86, after `power::offer` in `start_init`): finds TPM2 and sends init **`tpm`** + an `MmioDeviceInfo` + the device handle. This is a message of its own, not `mmio`, so no virtio driver is ever offered it. The log says `[tpm] a TPM 2.0 with the FIFO interface at 0xfed40000 (0x5000 bytes): handed to init`, `[tpm] no TPM2 table: no TPM`, or why the table was refused.
- `programs.rs`: `tpmd` is built in, beside `bochs`.
- `libc/Cargo.lock` knows `tpm2` and `crypto` for user.

**init** (MaK-WSL's code, for review):
- It takes the `tpm` message (once, with exactly one handle) as `tpm.device`.
- A new fact, **`tpm`** (also in `servicefile::FACTS`).
- A new pair, **`tpm.requests`**.
- `init.conf` starts `tpmd` after keyd, before the shell.

**`tpmd`** (`user/src/bin/tpmd.rs`, `user/services/tpmd.service`):
- `when tpm`; `grant tpm.device none`; `grant tpm.requests.in receive`; `serves tpm tpm.requests.out send`.
- It maps BAR 0 (it must be the 0x5000 bytes) and runs `tpm2::tis` over volatile reads and writes.
- At start it sends TPM2_Startup (RC_INITIALIZE, already started by the firmware, is fine) and asks for 8 random bytes, so the log shows the TPM answers before anyone depends on it.
- It serves **one call**: a command, with a channel for the answer. The answer is the TPM's response, or `error: ` and why it could not be carried.
- It has no manifest, since it uses no service.

**`tpmcheck`** (`uses tpm`, on DISK_PROGRAMS) uses tpm2's commands over the service, as K182's sealing will:
- 16 random bytes;
- a secret sealed to **PCR 16** (the debug PCR, so no measurement of the boot is touched), then unsealed;
- PCR 16 extended, and the unseal must then be refused.

With no TPM, the name `tpm` still exists (init makes the pair either way) but nothing reads it, so silence to the first, 5-second command is "no TPM here".

**The shell's `uses`** gains `tpm`, so the programs it starts can be given it. The names test's `EXPECT_NAMES` changes to match.

**`tpm-test.sh`** and `make tpm64-test`:
- A boot with QEMU's `tpm-tis` over swtpm (`-tpmdev emulator`). QEMU writes the TPM2 table itself. Each layer's line is checked, and `tpmcheck` is run.
- Then a boot without a TPM: the kernel says there is no TPM2 table, `tpmd` is not started, and `tpmcheck` says there is no TPM.
- Without swtpm it says so and passes.

## Results

- `cd tpm2 && cargo test`: **11 passed** (7 before, 4 new):
  - a command through bursts of 1, 3, 7, 64 and 4096 bytes;
  - each fault an error, with the locality given back and the next command through;
  - sizes out of bounds refused;
  - **seal and unseal through the FIFO against swtpm**, refused after PCR 7 is extended.
  - **Mutation:** with the data-past-the-response check removed, the fault test failed.
- `kernel64-test`'s `tpm2`: **2 passed** (the range only; CRB, other methods and short tables refused).
- servicefile's tests: 25 passed. These caught that `tpmd` needs no manifest and must be in `init.conf`.
- `cargo +nightly check` of `tpm2` for `x86_64-unknown-none`: clean.
- **tpm64-test, first run.** The TPM boot passed every check:
  - `[tpm] a TPM 2.0 with the FIFO interface at 0xfed40000 (0x5000 bytes): handed to init`
  - `[init] a TPM at 0xfed40000: for tpmd`
  - `[tpmd] a TPM 2.0 (vendor 0x1014, device 0x0001), FIFO interface: it answers (8 random bytes); serving "tpm"`
  - `[registry] shell gave tpmcheck: tpm`
  - `[tpmd] the first command served (12 bytes in, 28 out)`
  - `tpmcheck: 16 random bytes`, `sealed to PCR 16 (235 bytes kept)`, `unsealed, the same secret`, `PCR 16 extended`, `refused after PCR 16 changed (the TPM refused: the PCRs are not what they were when it was sealed)`.

  The boot without a TPM said `[tpm] no TPM2 table: no TPM` and started no `tpmd`, but `tpmcheck` waited 30 s and said "no answer from tpmd". That led to the "silence is no TPM" change above.
- **tpm64-test, second run: passed** ("tpm-test: the TPM found, driven, and used to seal; none without one"). The TPM boot went as before. Without a TPM: `[tpm] no TPM2 table: no TPM`, no `[tpmd]` line, and `tpmcheck: no TPM here ("tpm" does not answer: no tpmd)`.
- **boot64-test passed.** It checks `EXPECT_NAMES`, with `tpm` now among the shell's names.

## Limits

- **Polling, no interrupts.** The TIS interrupt is not routed (`Bus::Fixed` refuses one).
- **No CRB** (later, as 299 says). Only locality 0.
- **x86 only.** An AArch64 machine's TPM would be described by its device tree or ACPI there, and is not looked for.
- **No parameter encryption or salted sessions** (k182-2's Limits). The secret crosses the bus in the clear when it is unsealed.
- K182's use of it, sealing the disk's key at install and unsealing it at boot, is the next step. `tpmcheck` shows the path works end to end.
- `tpm64-test` is not in TEST64_PARTS. That is for MaK-WSL to decide, with the review.

## Testing note

- `make tpm64-test` (needs swtpm): tpmd starts and answers; `tpmcheck` gets random bytes and the PCRs.
- Superseded by k182-3's allow-list: test it through k182-3.
- Automated: Then the full test of 2026-12-16 on `full-1216` (TheJat-WSL), with the parts that failed run again.
