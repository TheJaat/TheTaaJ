# k172-loader-1 (M9, K172, K173): the kernel's ELF loader reads s390x's, MIPS64's and SPARC64's programs - big-endian files, MIPS's REL and local GOT, each machine described once

*Journal entry · TheJat-WSL, 2026-12-24. On k173-2 (045813fdd). TheKernel: `k172-loader-1` on m9-1's ce3442b.*

## Why

k172-1, k173-1 and k173-2 built the programs for s390x, MIPS64 (little-endian) and SPARC64, and their journals listed what the kernel's ELF loader (`kernel64/src/elf.rs`) lacked to load them:

- **Big-endian files:** s390x and SPARC V9 are big-endian. The loader refused every such file (`Not64BitLittleEndian`) and read every field with `from_le_bytes`.
- **The machine numbers:** 22 (`EM_S390`), 8 (`EM_MIPS`) and 43 (`EM_SPARCV9`) were unknown.
- **s390x's relocations:** its programs are static PIEs with `R_390_RELATIVE` (12) in RELA.
- **MIPS's relocations:** its programs are static PIEs with REL entries (the addend is in the word) of MIPS64's three-in-one type REL32/64/NONE. Their local GOT entries have no relocations and must be moved all the same.
- **SPARC64's:** fixed-address (`ET_EXEC`) at 4 MiB, a kind the loader already took.

No kernel runs on these CPUs yet, so this is the loader's logic, tested on the host with real programs. When a port comes, its kernel names its own machine and the loader needs nothing more.

## What changed

### TheKernel

- **`elf.rs`: each machine described once.** A private `Machine` holds its byte order and how its relocations are written: `Rela { relative }` (x86-64 8, AArch64 1027, RISC-V 3, LoongArch 3, s390x 12, SPARC 22) or `MipsRel`.
  - The machine asked for is still `parse_for`'s parameter; `parse` and `parse_late` ask for `NATIVE_MACHINE`, as before.
  - The per-target `R_RELATIVE` constants are gone: the RELATIVE type now comes from the machine asked for, not the CPU the kernel was built for (see Bugs).
  - New public numbers: `EM_S390`, `EM_MIPS`, `EM_SPARCV9`.
- **Byte order:** `ByteOrder` (`Little`, `Big`) reads every 16-, 32- and 64-bit field of the ELF header, the program headers, `.dynamic` and the relocations in the file's EI_DATA order. Its `bytes` gives the 8 bytes a relocation writes.
  - `Image` has a new field, `byte_order`. `place` moves the program headers' addresses in it, and the loader writes relocations in it.
  - The checks, in order: ELF64 and EI_DATA 1 or 2 (else `Not64Bit`); the type; the machine, read in the file's order, must be the one asked for (`WrongMachine`); the byte order must be that machine's (`WrongByteOrder`, new).
  - So an x86-64 kernel given an s390x program says `WrongMachine`, and a mips64el file marked big-endian says `WrongByteOrder`.
  - For little-endian files nothing changed: the same fields, the same reads, the same results.
- **MIPS:**
  - `e_flags` must say n64: no `EF_MIPS_ABI2` (n32) and no `EF_MIPS_ABI` value (o32, o64, the EABIs). Otherwise `WrongMachine`, as for RISC-V's float ABI.
  - **The REL table:** `DT_REL`/`DT_RELSZ`/`DT_RELENT`, entries of 16 bytes. Each must be symbol 0, `r_ssym` 0, and types REL32, 64, NONE (bytes 15, 14, 13 of the entry), or all NONE (skipped). The addend is the 64-bit word at the address, read from the file, so it must be in a segment's file bytes. It becomes an ordinary `Relocation { address, value }`, which `place` moves like any other.
  - **The local GOT:** entries 2 to `DT_MIPS_LOCAL_GOTNO` - 1 from `DT_PLTGOT`, each made a relocation of the word the file has there. Entries 0 and 1 (the lazy resolver's, the module pointer) are left alone. `DT_MIPS_BASE_ADDRESS` is not read: lld writes 0 there, and the bias is the program's span start, 4 MiB, as on the other CPUs.
  - **Refused (`BadRelocations`):** a global GOT entry (`DT_MIPS_SYMTABNO` > `DT_MIPS_GOTSYM`: a symbol to look up); a GOT with no address; GOT entries past the file or misaligned; more than `RELOCATIONS_MAX` in all; RELA, RELR or PLT relocations; and a word named twice (a REL entry on a local GOT entry, which would be moved by twice the bias).
- **The other machines' tables:** as before, RELA only, and REL, RELR or PLT relocations refused. MIPS's tags mean nothing to them.
- **`process.rs`:** a program's and a late image's relocations are written with `byte_order.bytes(value)` instead of `to_le_bytes`. Identical on every kernel that exists, all little-endian.
- **The address checks** for relocations (8 aligned bytes inside a segment, a writable one in a late image) moved into a helper shared by RELA, REL and the GOT. They are the same checks.
- **`testdata/hello-s390x`, `hello-mips64el`, `hello-sparc64` (new):** `hello` from `make user-s390x`, `user-mips64el` and `user-sparc64` on k173-2, stripped: 16 KiB, 20 KiB and 17 KiB.

### TheTaaJ

- **`fuzz/src/bin/elf.rs`:** the target parses each input for all seven machines, not two. On every image it gets, it checks what the loader trusts: each relocation is 8 aligned bytes inside a segment, and each segment's file bytes are inside the input. It also places a movable image.
- **`tools/fuzz.sh`:** the elf target's seeds include the three test programs, so a fresh corpus starts from a big-endian RELA PIE, a MIPS REL PIE with a local GOT, and a big-endian fixed program.

## Bugs

- **`parse_for` used the kernel's own RELATIVE type, whatever machine it was asked for.** `R_RELATIVE` was chosen by `#[cfg(target_arch)]`. So on an x86-64 host, `parse_for(aarch64 PIE, EM_AARCH64)` refused every R_AARCH64_RELATIVE (1027) as `BadRelocations`, and would have taken type 8 as RELATIVE.
  - The kernel itself was not affected: it only asks for its own machine.
  - It did break the host's `start_cost` report for another CPU's PIEs, and the fuzz target's AArch64 pass, which never got past a PIE's relocations.
  - Fixed by `Machine`: the type comes from the machine asked for.
- **Found while writing the tests:** a damaged file's image may span terabytes (sparse segments), so the tests' own `load` helper fills only images up to 16 MiB. The loader was not at fault: it maps page by page.

## Tests

- **Host tests (`elf::`):** 38 pass, 1 ignored (`start_cost`, by hand). Eleven are new; all but one use the three real programs:
  - **`the_new_cpus_programs_parse`:** each program's entry, byte order, movability and segments (ranges, permissions, the s390x data segment's file range) are as `llvm-readelf -l` gives them. s390x has 15 relocations; MIPS has 15 REL entries plus GOT entries 2 to 13; SPARC has none, and its .bss has no file bytes. A placed s390x image's program headers read, big-endian, as the new addresses.
  - **`an_s390x_program_is_moved_by_its_rela`:** the image is filled page by page as process.rs fills it (`load`). The first `R_390_RELATIVE`, at 0x420920 with addend 0x4003a2, is 0 in the file and 0x4003a2 where it was linked. Placed at 0x7_0000_0000, it is 0x4003a2 + the bias, and its bytes are big-endian. A second one and the entry move too.
  - **`a_mips_program_moves_its_rel_words_and_its_local_got`:** in the file, GOT entry 0 is 0, entry 1 is 1 << 63, entry 2 is 0x410000, entry 13 is 0x4030d8, and the first REL word is 0x4004b0.
    - Placed, entries 2 and 13 and the REL word have the bias added, little-endian.
    - Entries 0 and 1 are unchanged, and so is the first `.data` word, which has no REL.
  - **`a_sparc_program_runs_where_it_was_linked`:** not movable, with nothing written; its pages are the file's.
  - **`another_cpus_program_is_refused`:**
    - Each program, asked for as each of the seven machines and machine 3, is taken only as its own; for the others, `WrongMachine`.
    - This kernel's `parse` and `parse_late` refuse all three with `WrongMachine`.
    - With EI_DATA flipped and the type and machine byte-swapped to match, each says `WrongByteOrder`, as does an x86-64 file marked big-endian. With only EI_DATA flipped, s390x's type reads as nonsense: `NotExecutable`.
  - **`a_mips_program_must_be_n64`:** mips64r2 n64 flags are taken. n32's ABI2 bit and o32's, o64's and the EABIs' ABI values are `WrongMachine`.
  - **`a_mips_program_needs_only_what_the_kernel_does`** (24 malformed variants, each `BadRelocations`):
    - the GOT: a global GOT entry; a local GOT past the file, one that wraps, one over the limit; a GOT outside, misaligned or unnamed; a local entry in .bss, where the file has no word;
    - the table: RELA, RELR, RELA-sized entries, a partial entry, the table past the file;
    - entries of six other kinds (a symbol, REL32 alone, 64 alone, `r_ssym`, a type3, the types reversed);
    - REL words in .bss, across lines, outside, on a GOT entry, and half in the file's bytes (the data segment's file part cut 4 bytes short).
    - Accepted: the same word whole, a NONE entry (skipped), and LOCAL_GOTNO 2 and 3 (0 and 1 entries moved).
  - **`a_mips_got_needs_its_address`** (synthetic, linked at 0): local GOT entries with no `DT_PLTGOT` are refused, rather than read at address 0, which is code in such a program. With the address given, entries 2 and 3 become relocations of the file's words.
  - **`a_mips_got_counts_towards_the_relocation_limit`:** the data segment is grown to 9 MiB of file through a `Source` that pads with zeros, and the GOT is moved past the REL table. With the 15 REL entries, exactly `RELOCATIONS_MAX` relocations are taken, and one more is refused.
  - **`an_s390x_program_needs_only_what_the_kernel_does`:** `R_390_64`, x86-64's type 8, a misaligned one, REL and REL-sized entries are refused. A MIPS tag in s390x's `.dynamic` is ignored.
  - **`no_damaged_new_cpu_program_panics`:**
    - every truncation of the three programs;
    - each byte of the ELF header, eight program headers' worth, `.dynamic`, s390x's RELA table, MIPS's GOT and REL table, XORed with 0x01, 0x80 and 0xFF;
    - each result is an error, or an image whose segments are inside the file and whose relocations are inside segments. It is then placed and loaded if small.
- **The existing elf tests** pass unchanged, but for the renamed error (`Not64Bit`), plus a check of EI_DATA 3.
- **Hand mutants: 39 on the new code, each under `systemd-run ... MemoryMax=3G` and `timeout 300` with `cargo test --lib elf::`. All 39 caught.**
  - The first round had 37 mutants and caught 33. Each miss led to a test, and the limit check was simplified:
    - a missing GOT word read as 0: now the .bss entry test;
    - the GOT limit removed: now the 9 MiB test, which also catches the limit counting the reserved entries and `>=` for `>`;
    - a missing `DT_PLTGOT` read as 0: now `a_mips_got_needs_its_address`;
    - a word checked for 4 bytes, not 8: now the half-in-the-file test.
  - **Caught:**
    - each big-endian read or write done little-endian (u16, u32, u64, `bytes`, EI_DATA 2, the headers moved by `place`, the image's order);
    - the byte-order check removed;
    - each machine's order or RELATIVE type changed;
    - the machine check bypassed;
    - the MIPS ABI check removed or narrowed;
    - each field of the MIPS entry check loosened;
    - the REL value 0;
    - the GOT's reserved count 1 or 3, its last entry dropped, its stride 16, its write check removed;
    - the global GOT check `>=` or removed;
    - the duplicate check removed;
    - MIPS entries 24 bytes;
    - RELA not refused on MIPS;
    - `DT_RELENT` ignored.
  - process.rs's writes cannot be mutated on the host (the kernel binary). Its one change is the same `ByteOrder::bytes` the tests' `load` uses.
- **Fuzzing:** `FUZZ_JOBS=1 tools/fuzz.sh run 120 elf`, seeded with the three programs, all seven machines, twice, no crashes:
  - 34.8 million runs, coverage 541, corpus 278;
  - on the final code, continuing that corpus: 31.9 million runs, coverage 1256, corpus 289.
- **`make kernel64-test`** (under `MemoryMax=3G`, `timeout 1800`): passes, exit 0. The kernel's library has 763 tests then, 765 after the last two loader tests, and none fail. No crate has a failure, and the kernel has no warnings; the warnings shown are in other crates' tests (console, taajfs, ahci, nvme), as on k173-2.
- **The kernel's check builds:** `cargo check --release` of the kernel for x86_64-unknown-none and aarch64-unknown-none-softfloat, no warnings. The embedded programs were empty placeholders: a type check, not an image. The library was also checked for riscv64imac and loongarch64, with no warnings.
- **Not run:** no boot. AArch64 boot tests were running on this machine, and no kernel exists for the three CPUs.

## What is still missing

- **The kernels themselves** for s390x, MIPS64 and SPARC64 (K172, K173). Each names its machine in `NATIVE_MACHINE` and gets this loader as it is.
- **Big-endian MIPS64:** same machine number, so it is refused for its byte order. Taking it means a second MIPS description (big-endian), chosen by the kernel's build; the REL entry layout is byte-wise and would not change.
- **Late images on MIPS (shlib-8):** `R_TAAJ_IMAGE_BASE` is only read from RELA, and imaged writes RELA. A MIPS late image with base-of-image relocations is refused.
- **MIPS's architecture level** is not checked: a release 6 program on a release 2 kernel would be taken and fail at its first r6-only instruction.
- **SPARC's PIEs**, if lld ever writes `R_SPARC_RELATIVE`: the type is set (22) but untested, since there is no such program.
- **SPARC's 8 KiB pages:** the loader keeps the kernel's own page size (`PAGE`); a SPARC kernel's port decides that.

## The goals

Breadth with proof: three new CPUs' real programs parse and relocate on the host, each refused by the wrong kernel with an error that says why. The little-endian path is unchanged.

## Testing note

Nothing to boot: the change is the loader's logic, and the kernels for these CPUs do not exist. For MaK-WSL:

1. `make kernel64-test`: every test passes. `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu elf::` runs the 38 loader tests on their own, in under a second.
2. `make kernel64 kernel-aarch64` (or test64's builds): no warnings. The x86-64 and AArch64 kernels load their programs as before; any boot of either shows it (`make test64`).
3. `FUZZ_JOBS=1 tools/fuzz.sh run 120 elf`: no crashes. A fresh corpus is seeded with the three programs in `kernel/kernel64/src/testdata/`.
