# The layers on one page, and the stale lines the book found

*Journal entry #355 · docs-fixes, written on TheJat-WSL, 2026-12-08, at the user's request ("could you build the diagram of layers of our OS?", then "yes, add it to the docs branch"). Documentation and comments only.*

## Why

Two things. The user asked for a diagram of TheTaaJ's layers. Chapter 01 had only entry 001's five-box sketch, drawn before most of today's services and drivers existed. And writing the book (entry 354) found five comments and docs that describe the system as it was, not as it is. Entry 354 named them in the chapters but left them alone, so that the book only added files.

## What changed

- **`documentation/01-overview.md`**: after entry 001's sketch, the whole stack today in one text diagram. Each band lists its real components, named as in `user/src/bin`, the top-level crates and `kernel/kernel64/src`: applications, libraries, services, user-space drivers, the user/kernel line, the microkernel's subsystems, `arch`, boot and the machines it runs on. Below it, one `read()` by `cat` traced down to the disk and back. It also says how bulk data avoids the messages (`READ_INTO`, `WRITE_FROM`, a window's shared frame).
- **`docs/c-programs.md`**: the header table and the "does not have" list caught up with the library.
  - Threads are real, and `scanf`/`fscanf` read from a stream.
  - `termios` gives single keys, and all of `math.h` is there (J34).
  - The wide characters and classes are in (J11). Only locales other than "C" are still missing.
  - In C++, `std::thread` works; `std::wstring` is still left out, since libc++ is built without wide characters.
  - The long way's compiler flags are now the Makefile's `TAAJ_CFLAGS`. The text had `-mgeneral-regs-only`, which said the kernel does not save the FPU (it has since entry 069), and `-fno-stack-protector`. It now has the stack protector and stack-clash protection. The troubleshooting row about the missing `-mgeneral-regs-only` went with them.
- **`docs/port-contract.md`**: the page-table row names the shapes K162 and K205 added. A PC can run five levels (LA57), and AArch64 can use 16 and 64 KiB pages.
- **Comments**:
  - `pkg/src/signature.rs` pointed at `docs/formats/signatures.md`, which is `docs/signatures.md`.
  - `user/src/bin/fs.rs` said writes are not held back. They have been since the write-back cache (J78), and a commit is still on the disk before the reply.
  - `libc/include/wchar.h` said the library has none of the `wchar_t` functions.
  - In TheKernel, the top of `kernel64/src/devices.rs` said that confining DMA needs an IOMMU still to come. It is `iommu.rs` (K27): one domain per device handed out. Without a unit, or with more than one, devices reach all memory, and the boot log says so.
- **The book's notes about those lines**:
  - chapters 10, 12 and 17 no longer warn about them;
  - three quotes in chapters 09 and 10 moved by one line where the comments grew.

## Bugs

None found in code. While checking each line against the code, I found two more stale places beyond the five that entry 354 listed: the top of `wchar.h`, and the compiler flags in `docs/c-programs.md`, whose `-mgeneral-regs-only` row was wrong in a way that would mislead.

## How I checked it

Each changed sentence was read against the code it describes: `libc/include/*.h`, `libc/src/threads.rs`, `libc/programs/cxxlib.cpp`, the Makefile's `TAAJ_CFLAGS`, `kernel64::paging::Format`, `kernel64/src/iommu.rs` and its call in `devices.rs`, and `taajfs/src/cache.rs`. The book's quote checker (every quoted `file:lines` compared with the file) reports the same 15 known false alarms as before this change, and nothing new. Those 15 are output samples printed through format strings, references that name several places, and make targets of TheTaaJ's own Makefile.

## Testing note

No code changed: comments in three source files and one header, the rest is Markdown. The night test's builds compile the touched files.
