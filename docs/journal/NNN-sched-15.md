# A cheaper save of the vector registers at a switch: xsavec64 (sched-15, K254's next step)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On main (c0a3b1f37). Independent of the other open branches.*

## What was asked

The coordinator, while the late-dlopen design (mailbox 130) waited for TheJat-WSL: my next item that does not touch the loader or imaged's protocol.

K254, a faster thread switch: 333-515 ns here against Linux's 84-106 (2026-12-09). Its plan says "save the floating-point and vector state only for threads that used it, ... by XSAVEOPT's own tracking".

Searched first (mailbox 133):
- K253 is done (sched-8).
- K252 is measured (sched-8), with the x2APIC in sched-14; its next measurements are night work.
- K254 was measured in sched-9, sched-11 and sched-12.
- No branch had touched XSAVEOPT, XSAVEC or XSAVES.

## What was done

- **`kernel64::xstate`** (new, pure, host-tested) decides how a switch saves:
  - `parts(cpuid)`: XCR0's parts, as before. These are x87 and SSE; AVX if the CPU has it; AVX-512's three parts together or none.
  - `how(cpuid)`: XSAVEC where CPUID 0xD,1:EAX bit 1 says so, else XSAVE, else FXSAVE.
  - `area(how, standard, compacted)`: the block's size, from CPUID 0xD,0 EBX for the standard form and from 0xD,1 EBX for the compacted one (IA32_XSS is 0 here). Never below the header's end, and a multiple of 64.
  - `initial_header(how, xcr0)`: a new thread's XSTATE_BV and XCOMP_BV.
- **The switch** (`arch/x86_64/context.rs`):
  - `XSAVE` is now a byte: 0 for fxsave64, 1 for xsave64, 2 for xsavec64. The switch takes the `xsavec64` branch when it is 2.
  - `xrstor64` loads either form, because XCOMP_BV's bit 63 says which form the block is in.
  - `initial_stack` writes XCOMP_BV for the compacted form, as `xsavec64` would have written it.
  - The boot log says `by XSAVEC (N bytes)`.
- **Why XSAVEC and not XSAVEOPT** (written in `xstate.rs` and chapter 3 §14):
  - XSAVEC uses only the **init optimization**. A part in its initial state is not written, only marked in XSTATE_BV. Such parts include the AVX upper halves after a `vzeroupper`, and AVX-512 in a thread that never used it, which is most threads.
  - XSAVEOPT's **modified optimization** skips a part unchanged since the last `xrstor` *from the same address*, trusting the bytes there.
  - Our block is on the kernel stack, which is reused between a switch in and the next switch out. A skipped part would be saved as whatever the stack last held: one thread's registers given another's stale bytes.
- **`vector-test.sh`** accepts `by XSAVEC` as well as `by XSAVE` on `-cpu max`. Its threads-and-signals checks are the real proof that YMM registers survive switches.
- **Docs:** chapter 3 §14 (the paragraph, the Why row, See it work) and the who-does-what row. K254's row in `docs/items/era-17.md` is not on main yet (it came with the item lists on my stacked branches), so its note waits for the merge.

## Bugs

1. **XSAVEC does not write the header's reserved bytes** (found by the new host test).
   - **Evidence:** the first `xsavec_round_trip_on_the_host` filled its block with 0xAA, as a stack holds old bytes, and died of SIGSEGV at the `xrstor64`. That is a #GP in user mode.
   - **Cause:** `xsavec64` writes XSTATE_BV and XCOMP_BV, but leaves bytes 16-63 of the header as they were. `xrstor64` faults on anything but 0 there.
   - **Fix:** none needed in the switch. It already zeroes the whole header before saving, because `xsave64` has the same gap (entry 344's bug 2), and the comment there now says it covers `xsavec64` too. The test zeroes the header as the switch does.
   - **Proof:** the test passes. Without the zeroing it crashes every time.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Measured on this host, which was busy with sweeps (the fastest of 10 trials of a million rounds each, three runs, AVX upper halves initial): `xsave64`+`xrstor64` 51-82 ns a round, `xsavec64`+`xrstor64` 43-75 ns, about 5-10 ns less every time. On an AVX-512 machine the saving is larger: about 2 KiB of initial parts not written |
| Safe | The same state after every switch: the round trip is host-tested with real YMM values, and `vector64-test` checks 8 threads over 300 switches and 20 signal handlers. XSAVEOPT's unsafe case is avoided by design |
| Microkernel | No change |
| Portable | x86_64 only. AArch64 is unchanged (checked) |

## Not done

- **Saving only for threads that used the registers since** (K254's other half): that is a lazy save, rejected for LazyFP (chapter 3, "Why"). A switch could skip the save for a thread that never ran in user mode since its last switch (a kernel thread). That is for later, measured.
- **The switch's other bookkeeping** (sched-11's split of the switch's time) is unchanged.

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple): 336 passed, 3 of them new, and 1 ignored (the timing):
  - `the_cpu_decides_the_instruction_and_the_parts`: no XSAVE, XSAVEC, XSAVEOPT alone (not used), AVX-512 all or none, no AVX.
  - `block_sizes_and_new_threads_headers`.
  - `xsavec_round_trip_on_the_host`: ymm1 = 1, 2, 3, 4 saved, cleared and restored whole. XCOMP_BV names the compacted form. After `vzeroupper` the AVX part is marked initial and not one of its 256 bytes is written. Here the host's compacted size was 848 bytes for XCR0 0x7.
  - `xsave_against_xsavec_on_the_host` (`--ignored --nocapture`): the timing above.
- `cargo check --release`, x86_64 and AArch64: clean. The kernel was built once (in a sweep slot), and `llvm-objdump` shows `xsavec64` in `switch_context`.

**Boot tests for the night:**
- `vector64-test`, both boots: `by FXSAVE` on QEMU's usual CPU, and `by XSAVEC` on `-cpu max` under KVM (the host has XSAVEC). Under TCG it is `by XSAVE` or `by XSAVEC`, depending on QEMU's model. The YMM checks must pass.
- `smp64-test` and `schedbench64-test`: compare the switch line with main's.
