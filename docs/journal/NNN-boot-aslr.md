# ASLR: a program's stack and memory at random places

*Journal entry #NNN · a step, MaK-WSL/boot's K25 (ASLR; its stack and memory part). K135 (a relocatable kernel), planned for the same branch, is not built: see the end. The branch is `boot-aslr`, not the `boot-relocatable` the overnight plan named, since it holds only K25. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

Every program's stack ended at the same address (`abi::stack::TOP`), and its first `memory_reserve` (and so `mmap`, and malloc's big blocks) was at the start of the mapping area, every time. An attacker who finds a way to write past a buffer then knows where everything is. ASLR takes that away.

## What changed

**1. The stack's top: a random page under `abi::stack::TOP`**, up to 64 MiB under it: 16,384 places. The kernel chooses per process (`process::randomized_layout`). It is kept page-aligned.

**2. Memory: a random base for the search.** `Regions` (the mapping area's record) has a base. `allocate` finds the first room at or after it, then, if nothing is free from there to the end, from the area's start. Regions still keep their guard pages. Each process's base is a random page of the first quarter of the mapping area (24 TiB: about 6 billion places). Host test `a_base_moves_where_room_is_found_first`.

**3. Random numbers for the kernel**: `random::number`, from the same generator as the RANDOM call.

**4. libc: where the main stack ends.** `pthread_getattr_np` (which Rust's std asks for the main thread's stack) worked the stack out from `abi::stack::TOP`. `_start` now notes an address in its own frame, a few hundred bytes under the top, and rounds it up to the page.

**5. A self-test** (`selftest::user`): `hello` loaded eight times. Every stack top and memory base must be page-aligned and within its range, and there must be more than one of each ("[selftest] aslr: ...").

**Not random:** the program's own code and data. Programs are linked at a fixed address (`user/user.ld`), not position-independent. Randomizing them means building them as PIE and relocating them at load: the rest of K25.

## Bugs

**2. `aarch64-test` looked for memro's fault at a fixed address.** Every AArch64 boot failed: `no line matching: [process]   user write at 0x100000000000`. The log had the fault at the random address memro said it mapped: `[memro] mapped read-only at 0x1ab15476c000`, then `user write at 0x1ab15476c000`.
- **Cause:** the check was written when every process's memory began at 0x1000_0000_0000. K25 makes that base random, as it should. The PC's checks did not name the address.
- **Fix:** `aarch64-test.sh` reads the address from memro's own line and looks for the fault there.
- **Proof:** `aarch64-test` all passed.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (KVM for the PC boots):

| Test | Result |
|---|---|
| `boot64-test` (with `smp64-test`) | passed: `[selftest] aslr: one program loaded 8 times: 8 stack tops, 8 memory bases` |
| `thread64-test` | passed |
| `aarch64-test` | failed at first on every boot (bug 2). All passed after the fix |

A full `make test64` has not been run on this branch.

## What is still missing

- **K25's rest:** random places for programs' code and data (PIE programs, relocated by the kernel's loader); a switch to turn ASLR off for debugging (the kernel's command line is only printed so far).
- **K135, a relocatable kernel: not built.** It needs the kernel linked position-independent and relocated by each of three loaders: BIOS stage2, UEFI, AArch64's. Done untested overnight, a mistake in any of them is a machine that does not boot. It is left for a step of its own, with the boot tests watched.

## Testing note

```
make boot64-test
```

| Look for | You should see |
|---|---|
| `build/boot64.log` | `[selftest] aslr: one program loaded 8 times: 8 stack tops, 8 memory bases` (7 is possible, rarely) |

Automated: `make kernel64-test` (`regions`), the boot tests (the self-test), `make test64`.
