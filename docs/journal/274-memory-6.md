# Speculation mitigations, and separate tables for programs

*Journal entry #274 · K110 and K94, in one branch (`memory-6`), stacked on `memory-5`. Written on TheJat-WSL/ci. K94 is Era 16's, K110 Era 18's. It is the `memory` lane's last branch.*

## Why

A CPU guesses ahead and undoes the guesses that were wrong. The undoing leaves traces in the caches, and a program can time them. Since 2018 three ways in have been known:

- **Meltdown.** Some CPUs read a kernel page for a program before they check that the program may not, so the read leaves a trace. Any kernel page the program's tables map can be read that way. TheTaaJ, like every kernel before 2018, maps the whole kernel into every program's tables.
- **Spectre v2.** A program trains the CPU's guesses for indirect branches, and the kernel, or the next program, then follows them.
- **MDS.** Data left in the CPU's internal buffers is sampled by whatever runs next.

Each has a cure on the CPUs that have the hole. TheTaaJ had none of them.

## What it is

### K110: speculation mitigations

On the PC, from CPUID leaf 7 and IA32_ARCH_CAPABILITIES:

- **Enhanced IBRS**, where the CPU has it: one bit (SPEC_CTRL.IBRS), set once on each CPU, keeps programs' branch guesses out of the kernel.
- **IBPB** at each switch to a different program, where the CPU has it: the guesses one program trained are dropped before the next runs.
- **`verw`** on every return to a program, on a CPU that has MD_CLEAR and does not say MDS_NO: it empties the CPU's buffers.
- A CPU without enhanced IBRS needs retpolines for the kernel's own indirect branches. That is a compiler's rewrite, which the pinned Rust does not offer, so the boot says that this CPU is not covered.

On AArch64, from ID_AA64PFR0_EL1:

- With CSV2 = 0 (Spectre v2 possible), and the firmware saying (SMCCC 1.1 and ARCH_FEATURES) it has **ARCH_WORKAROUND_1**, that call is made at each switch to a different program.
- Meltdown is reported from CSV3 and the CPU's part number. The Cortex-A75 is the only Arm design known to leak.

The boot says what was found and done:

```
[cpu] speculation: the kernel's branches kept from programs' guesses (enhanced IBRS); guesses dropped between programs: yes (IBPB); buffers emptied on return to a program: not needed (MDS_NO, or no MD_CLEAR)
```

### K94: separate tables for programs (PC)

On a CPU that leaks (an Intel CPU without RDCL_NO), a program runs with tables that map almost none of the kernel. Of the kernel they map only what the CPU needs to come back in, and what the way in and out touches:

- the entry code (a section of its own, `.text.user_entry`);
- the IDT, and each CPU's GDT and TSS;
- each CPU's block, now a page of its own, which holds the stack an interrupt from a program arrives on;
- each CPU's double-fault and NMI stack.

Each process has a second top-level table: its own lower half, the same entries as its real table and kept so, with this small part of the kernel above it. The ways in load the kernel's tables before they touch anything else of the kernel. The ways out load the program's last. The kernel's pages are no longer global: a global page would stay in the TLB across the switch.

QEMU's own PC model reports itself an Intel CPU with no IA32_ARCH_CAPABILITIES, so on it this is **on**, as Linux would have it. Every default PC test now runs with separate tables. `-cpu max` on this machine's CPU says RDCL_NO, and it is off there. The `separate-tables` feature turns it on anyway; the Makefile's new `KERNEL64_FEATURES` passes it to every target (`make KERNEL64_FEATURES=separate-tables boot64-test`).

## How it works

### The way in

A system call:

```
syscall_entry:
    swapgs
    mov gs:[user_rsp], rsp
    cmp qword ptr gs:[split], 0
    je 1f
    mov rsp, gs:[kernel_cr3]      ; RSP is the only free register, and it is free
    mov cr3, rsp
1:  mov rsp, gs:[kernel_rsp]
```

An interrupt or exception from a program arrives on this CPU's entry stack: with separate tables, the TSS points there for good. `isr_common` loads the kernel's tables, then moves the seven words (the stub's two and the CPU's five) to the top of the thread's own kernel stack, where they would have been without separate tables. From there all is as before.

### The way out

Every return to a program by `iretq` now goes through one routine, `return_to_user`: the system calls that end that way, interrupts from user mode, and a program's first entry. It moves the five words `iretq` takes to the entry stack, loads the program's table, swaps GS and returns. `sysretq` does the same inline. The program's RSP is parked in the CPU's block, since the kernel stack is gone once the program's table is loaded. `verw` (K110) runs just before, while the kernel's data is still mapped.

### With PCIDs (K71)

A process has two tags: its own for the kernel's side, and the same with bit 11 set for the user side. Both CR3 values keep what is remembered (bit 63). But a page forgotten in the kernel (`invlpg` under the kernel's tag, or a whole reload) is still remembered under the user tag. So every flush marks the CPU's `user_flush`, and the way out then loads the user side without bit 63, forgetting the user tag's entries once. A switch that had to forget a tag sets it too.

### What else changed

- `PageTables` has an optional second root (`add_shadow`). A new top-level entry in the lower half is copied there when it is made, and the root is freed with the tables. Host test: the second root sees mappings made before and after it, and maps the kernel's entry page but not the rest.
- The IDT, the per-CPU tables, the double-fault stack and the per-CPU block are aligned to pages, so that mapping them maps nothing beside them.
- `tlb.rs`'s "forget everything" flipped CR4.PGE off and on. With global pages already off, that did nothing; it now flips the bit and back, whichever way it was.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K110, Spectre v2 in the kernel | Enhanced IBRS where the CPU has it; reported where not | Retpolines: the pinned Rust has no flag for them. IBRS written on every entry and exit: a slow MSR write twice per system call, for CPUs from before 2019 |
| K110, IBPB | At a switch to a different program; not back to the same one from the kernel's own threads | At every switch: idle and back would pay for nothing |
| K94, which CPUs | Intel without RDCL_NO, like Linux; forced by a feature for tests | Always: twice the CR3 loads on every system call, on CPUs that do not leak |
| K94, the frame from user mode | The CPU pushes onto a per-CPU entry stack the program's tables map; the way in moves it to the thread's stack | Mapping every thread's kernel stack in every program's tables: they hold the kernel's data |
| K94, the way out | One routine for every `iretq` to a program | The three copies there were: three places to get the switch right |
| K94, AArch64 | Reported (CSV3, the Cortex-A75), not done | The trampoline vectors and a second TTBR1: for one Arm design, which QEMU does not have to test on |

## Bugs met

- **The test script kept the old ISO.** My first benchmark script for K94 passed `-o iso64` (treat it as built) to the same `make` that was to rebuild it with the feature. It would have measured the same kernel twice. I caught it before it ran, and rebuilt the ISO in a step of its own.

## How I checked it

- **Host:** the kernel library's tests, one new (the second root): 275 pass.
- **K110**, both PC models and AArch64:
  - QEMU's own PC CPU: nothing to set, and the boot says so (`not kept from programs' guesses (no enhanced IBRS, and no retpolines)`, `no IBPB`). AArch64 (Cortex-A72): `no firmware call for it`; Meltdown `not known to`.
  - `-cpu max`: enhanced IBRS on; IBPB 18 to 30 times in the selftest's two rounds of programs.
  - `boot64-test`, `smp64-test`, `pages64-test`, `kill64-test`, `fuzz64-test`, `debug64-test`, `pipe64-test`, `handles64-test` on both PC models, and `aarch64-test`, `aarch64-pages-test`, `aarch64-fuzz-test`: all passed.
- **K94**, three ways:
  - **on by itself** (QEMU's own CPU, no PCIDs): `boot64-test`, `aarch64-test`, `smp64-test`, `pages64-test`, `aarch64-pages-test`, `kill64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `debug64-test`, `pipe64-test`, `handles64-test`, `bigmem64-test`, `aarch64-bigmem-test`: all passed.
  - **forced** (`separate-tables`), no PCIDs: `boot64-test`, `smp64-test` (20 CPUs, each its block and tables in the kernel part), `pages64-test`, `kill64-test`, `fuzz64-test` (the fuzzer's calls and faults, every way in and out), `debug64-test`, `pipe64-test`, `handles64-test`: all passed.
  - **forced, with PCIDs** (`TAAJ_CPU=max`): the same eight, all passed.
- **The cost**, `ipcbench` with `-cpu max` (PCIDs, enhanced IBRS, IBPB), with and without the feature, alone on the machine, twice each. Medians of a round trip of 16 bytes:

  | | 1 CPU, two programs | 1 CPU, two threads | 2 CPUs, two programs |
  |---|---|---|---|
  | `memory-5` (entry before) | 2692, 2689 ns | 2466, 2495 ns | 21908, 21637 ns |
  | K110 (IBPB), tables shared | 3226, 3921 ns | 2397, 2420 ns | 24601, 23943 ns |
  | K110 and K94 forced | 4541, 4075 ns | 3301, 3283 ns | 29304, 29248 ns |

  - **IBPB** costs a round trip between two programs 0.5 to 1.2 us: two switches, two IBPBs. Between two threads of one program there is no IBPB, and no difference.
  - **Separate tables** cost about 0.9 us more per round trip: four ways in and out, each loading CR3, even with PCIDs.

  These are the prices Linux's users pay on such CPUs too. On a CPU that does not leak, K94 is off. On one without IBPB (QEMU's own model), nothing is done.
- The full `make test64` is for the night.

## Not done

- **Separate tables on AArch64** (the Cortex-A75): reported, not done.
- **Retpolines**, for PC CPUs without enhanced IBRS: they wait for a Rust with the flag.
- **An NMI in the few instructions** of a way in or out with the program's tables loaded: its handler runs in the kernel's code, which is not mapped there. Nothing in TheTaaJ sends NMIs today.
- **SSBD** (speculative store bypass) and **STIBP** (between a CPU's two threads): both per program, on request, as Linux does them; no program asks.

## What I learned

Everything a program's tables still map is a list, and every item on it is a way the kernel could be read. Writing it down showed what had been sharing pages with what: the boot CPU's block, the IDT and the double-fault stack were in the kernel's data beside everything else. Each is now a page of its own.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[cpu] speculation: ...`, and on QEMU's own PC CPU `[memory] separate tables for programs (K94): this CPU leaks kernel memory (Meltdown)` |
| (the boot, `make run64 TAAJ_CPU=max`) | `[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)`, and `[selftest] speculation: branch guesses dropped N times between programs (K110)` |

Automated: `make test64`; `make KERNEL64_FEATURES=separate-tables TAAJ_CPU=max boot64-test`.
