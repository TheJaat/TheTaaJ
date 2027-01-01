# 13. Toolchains and self-hosting

This chapter is about compilers that run on TheTaaJ, and about the long road to TheTaaJ building itself. It starts with the smallest real C compiler, TCC, which compiles programs on TheTaaJ, builds the C library there, and compiles itself. Then it follows the climb to the big tools: `make`, the C++ runtime, LLVM, clang and lld, a few ports (zlib, NASM, patch), Rust's standard library, and finally the real `rustc`. Every step is held to the same strict test: what the tool writes on TheTaaJ must be the same file, byte for byte, as what the same tool writes on the host.

Read first: [12-the-c-library.md](12-the-c-library.md), because every compiler here stands on the C library, and [06-processes-and-system-calls.md](06-processes-and-system-calls.md), for how a program is started and given its files. The shell commands (`with files`, `source`, `sh`) are in [11-shell-terminal-and-tools.md](11-shell-terminal-and-tools.md). Threads, which LLVM and rustc need, are in [05-threads-and-scheduling.md](05-threads-and-scheduling.md). How the night test and the byte-for-byte checks are run is in [19-testing-and-workflow.md](19-testing-and-workflow.md).

---

## 1. Why self-hosting matters

### The idea

A **toolchain** is the set of programs that turn source code into a program you can run. For C it is usually four parts:

- the **compiler proper**, which reads C and writes assembly (or machine code directly);
- the **assembler**, which turns assembly text into an **object file**: machine code with holes in it, plus a table of names (**symbols**) it defines and needs;
- the **linker**, which joins object files and **archives** (`.a` files: bundles of object files) into one program, filling every hole with the address of the symbol it names;
- the **C library** and its headers, which every program is linked with.

A **cross compiler** runs on one system (the **host**, here Linux) and writes programs for another (the **target**, here TheTaaJ). Every new operating system starts this way: nothing runs on it yet, so everything is compiled somewhere else and copied over.

A system is **self-hosting** when it can build its own software with tools that run on it. That is a strong test. A compiler is a large, demanding program: it reads many files, allocates millions of small objects, does floating-point arithmetic, recurses deeply, and writes megabytes. If the kernel, the file system and the C library are good enough to run a compiler correctly, they are good enough for nearly anything.

**Bootstrapping** is how a compiler gets onto a new system. A compiler written in its own language cannot compile itself until a first copy exists, so the first copy is made by another compiler. Then the compiler compiles its own source: the result is "itself, compiled by itself". If the compiler is correct, compiling its source again with that result gives the same file. Comparing those generations is the classic check, used by GCC's three-stage build.

A **reproducible** (or **deterministic**) build gives the same bytes from the same inputs. It is the basis of every check in this chapter. If the compiler on TheTaaJ and the same compiler on the host write the same file from the same source, then everything underneath (file reading, memory, arithmetic, the C library's formatting) worked, at least for everything that compile used.

### An analogy

A self-hosting system is like a workshop that can make its own tools. At first the hammers and saws are bought from another workshop (the host). Then the workshop makes a saw with the bought tools, and the new saw makes another saw. If the second saw cuts exactly like the first, the workshop's tools are good. The analogy stops being accurate on one point: two hand-made saws are never identical, but two compiler outputs can and should be identical to the last byte, and that is what makes the check so sharp.

### How TheTaaJ does it

TheTaaJ climbs toward self-hosting in two eras. Era 6 is the C half; Era 9 ([docs/era-9-rustc.md](../docs/era-9-rustc.md)) is the Rust half.

```
  Era 6: C on TheTaaJ                      Era 9: Rust on TheTaaJ
  ---------------------                    ----------------------
  A   tcc compiles, links, runs  (069)     R0  measure rustc on the host (096)
  B   tcc builds libc + programs (070)     R1  a bigger machine: memory, big programs
  C   tcc builds itself          (071)     R2  threads in a program
  D   C++ runtimes               (072)     R3  Rust's std (336), unwinding (337)
  E1  llvm-tblgen                (073)     R4  rustc on TheTaaJ (347)
  E2  llc, llvm-mc               (074)         its LLVM 23 first (340)
  E3  clang                      (075)     R5  a Makefile that drives rustc (J22)
  E4  lld                        (076)         nasm (334)
  E6  make (pdpmake)             (078)     R6  the milestone: TheTaaJ builds
  E10 libc built by make         (083)         TheTaaJ (J25)
```

The rule for every step is the same, in two halves:

1. The tool runs on TheTaaJ, inside QEMU, typed at by a boot script.
2. On the host, the same tool, built from the same sources for the host, is run on the same inputs, and the outputs are compared with `cmp`.

The plan's own "done when" for the whole of Era 9 says it plainly:

> On TheTaaJ, from the sources on its own disk, one `make` builds the kernel, every Rust program, both halves of the C library and both bootloaders, for x86_64 and AArch64; writes a bootable image; and that image boots and passes `make test64`. Wherever TheTaaJ and the host use the same compiler with the same flags, the output is byte for byte the host's.

(Quoted, lightly trimmed, from `docs/era-9-rustc.md`.)

Today TheTaaJ compiles and builds all of its C there, with TCC and make, and installs what it built. LLVM, clang and lld run there. Rust's `std` runs there, and the real `rustc` 1.100.0 compiles TheTaaJ's own `taajfs` crate there, byte for byte as rustup's rustc on the host. What is missing is the milestone itself: one `make` on TheTaaJ that builds everything.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which Rust compiler | The real rustc | mrustc (Rust to C): it supports only older Rust versions and does not check borrows. It would build *a* TheTaaJ, not show that ours builds as the host builds it (`docs/era-9-rustc.md`) |
| How rustc gets there first | Cross-built on the host by Rust's bootstrap | Built on TheTaaJ from the start: compiling rustc takes hours and many GB even on the host (`docs/era-9-rustc.md`) |
| The check for every tool | Byte for byte against the same tool on the host | Only running the programs: a wrong byte in a part no test runs would go unnoticed (entry 069) |
| The first C compiler | TCC: compiler, assembler and linker in one C program | Clang or GCC: millions of lines of C++ and a C++ library first (entry 069) |

### See it work

On the host, `make test64` runs every one of the compiler boots described below. The ones of this chapter, each runnable alone:

```
make tcc64-test aarch64-tcc-test         TCC, the C library, TCC building itself
make make64-test libmake64-test           make and the C library by make
make cxx64-test aarch64-cxx-test          C++ programs
make llvm64-test clang64-test             LLVM's tools, clang and lld (x86_64)
make nasm64-test aarch64-nasm-test        NASM assembling the BIOS loader
make std64-test aarch64-std-test          Rust's std
make rustc64-test                         rustc (x86_64; the first build ~30 min, 15 GB)
```

### Read more

- [docs/era-9-rustc.md](../docs/era-9-rustc.md), the plan of Era 9.
- [069 tcc](../docs/journal/069-tcc.md), which explains why Era 6 starts with TCC.

---

## 2. TCC on TheTaaJ: compiles, links, runs

### The idea

**TCC**, the Tiny C Compiler, is about 100,000 lines of C. It is a compiler, an assembler and a linker in one program, and it needs nothing but a C library. It compiles fast and optimises little. For a new system that is ideal: a single C program to port, with no C++ and no separate binutils.

Porting a compiler to a new system means teaching it three things about the target:

- **where things are**: the C library's headers, the library archive, the compiler's own helper library;
- **what the system is**: which macros it predefines (`__linux__`, `__unix__`, ...), which start-up files it links (`crt1.o` and friends on Linux), whether programs are static or dynamic, and which **ELF interpreter** (the dynamic loader) a dynamic program names;
- **what it can do**: for example, whether a program may write machine code into memory and run it.

A compiler also needs the right things from the system below it. Floating point is the first: a compiler does floating-point arithmetic, so each thread's floating-point registers must be saved and restored by the kernel on every thread switch.

### An analogy

Porting TCC is like moving a cook into a new kitchen. The recipes (the compiler) are the same. The cook has to learn where the pantry is (`/include`, `/lib`), what the house rules are (no open flames: no `-run`), and what the kitchen calls things (`__TAAJ__`, not `__linux__`). The analogy breaks where a cook would improvise: a compiler that guesses a path or a macro wrong does not adapt, it silently writes a different program.

### How TheTaaJ does it

`ports/tcc` is upstream TCC (version 0.9.28rc, commit `84fdcd9`), copied in unchanged in one commit, with TheTaaJ's changes in a second commit on top. So `git diff` between the two commits shows exactly what TheTaaJ changed. The changes add a new target OS, `TARGETOS_TheTaaJ`.

**Where things are.** There are no `crt1.o`, `crti.o` or `crtn.o`, because TheTaaJ's `libc.a` has its own `_start`. There are no shared libraries, so the ELF interpreter is "none" (`"-"`).

`ports/tcc/tcc.h:271-286`
```c
/* TheTaaJ: tcc's own headers and libtcc1.a in /lib/tcc, the C library's
   headers in /include and libc.a in /lib. There are no crt1.o, crti.o
   and crtn.o (libc.a has _start), no shared libraries, and so no ELF
   interpreter: every program is linked whole. A cross compiler, which
   runs on another system and finds these elsewhere, sets them in its
   config.h. */
#ifdef TARGETOS_TheTaaJ
# ifndef CONFIG_TCC_SYSINCLUDEPATHS
#  define CONFIG_TCC_SYSINCLUDEPATHS "{B}/include" PATHSEP "/include"
# endif
# ifndef CONFIG_TCC_LIBPATHS
#  define CONFIG_TCC_LIBPATHS "{B}" PATHSEP "/lib"
# endif
# define CONFIG_TCC_CRTPREFIX "{B}"
# define CONFIG_TCC_ELFINTERP "-"
#endif
```

`{B}` is TCC's own directory, `/lib/tcc`. Static linking is always on:

`ports/tcc/libtcc.c:908-911`
```c
#if TARGETOS_TheTaaJ
    /* TheTaaJ has no shared libraries, so -static is always on. */
    s->static_link = 1;
#endif
```

**What the system is.** A program that writes `#ifdef __linux__` must not believe it can make Linux system calls. So TCC predefines `__TAAJ__`, and not `__linux__` or `__unix__`:

`ports/tcc/tccpp.c:3562-3574`
```c
# elif TARGETOS_TheTaaJ
    "__TAAJ__\0"
# else
    "__linux__\0"
    "__linux\0"
#  if TARGETOS_ANDROID
    "__ANDROID__\0"
#  endif
# endif
# if !TARGETOS_TheTaaJ
    "__unix__\0"
    "__unix\0"
# endif
```

**What it can do.** `tcc -run file.c` compiles into memory and jumps there. That needs memory that is first written and then executed. TheTaaJ's kernel enforces **W^X** ("write xor execute": a page may be writable or executable, never both; see [16-security.md](16-security.md)), so TheTaaJ's TCC has no `-run`:

`ports/tcc/tcc.h:188-195`
```c
/* only native compiler supports -run */
/* TheTaaJ: not even natively. -run puts the compiled code in memory and
   jumps to it, which needs memory that is first written and then
   executed; TheTaaJ hands a program no such memory (W^X), so a tcc for
   TheTaaJ only writes executables. */
#if defined _WIN32 == defined TCC_TARGET_PE \
    && defined __APPLE__ == defined TCC_TARGET_MACHO \
    && !defined TARGETOS_TheTaaJ
```

**An upstream bug, fixed.** TCC borrowed bit 31 of a section's flags as its private mark `SHF_PRIVATE`. ELF already uses that bit for `SHF_EXCLUDE`, which Rust's objects carry on their `.llvmbc` section (embedded LLVM bitcode). Loaded, such a section became one of TCC's private sections, and every symbol in it looked undefined: on AArch64, 38 errors of `unresolved reference to '$d'`. TCC now skips those sections, as ELF says a linker should:

`ports/tcc/tccelf.c:3373-3381`
```c
        /* TheTaaJ: and sections marked SHF_EXCLUDE, which are not to be
           linked at all (Rust's objects carry their LLVM bitcode in one,
           .llvmbc). Loaded, such a section would also take the flag's
           bit - the same one as SHF_PRIVATE above - and be made one of
           tcc's private sections, which have no number: every symbol in
           it would then look undefined (on AArch64, the $d mapping
           symbols: "unresolved reference to '$d'"). */
        if (sh->sh_flags & SHF_EXCLUDE)
            continue;
```

**Two compilers from one source.** `tools/build-tcc.sh` builds, for each CPU:

- a **cross compiler**, `taaj-tcc`, which runs on the host and writes TheTaaJ programs;
- **tcc itself**, compiled by clang and linked with TheTaaJ's `libc.a`, which runs on TheTaaJ.

The cross compiler also builds `libtcc1.a`, TCC's small helper library that the code it generates calls (for example `__va_arg` on x86-64). `tools/put-tcc.sh` puts everything on a disk where tcc looks for it.

```
  on the host                                   on TheTaaJ
  ───────────                                   ──────────
  ports/tcc  ──cc──▶  cross/taaj-tcc  ──┐       /tcc            the compiler
       │                                ├──▶    /lib/tcc/        tcc's headers, libtcc1.a
       └──clang + libc.a──▶  tcc ───────┘       /include/        the C library's headers
                                                /lib/libc.a      the C library
  libc/ (Rust + C) ──▶ libc.a ─────────────▶
```

(From entry 069.)

**What the layers underneath had to give.** Entry 069 lists them; the details belong to other chapters:

- The kernel now saves each thread's floating-point registers on every switch: `fxsave64`/`fxrstor64` (512 bytes) on the PC, v0 to v31 plus FPCR and FPSR on AArch64 (see [05-threads-and-scheduling.md](05-threads-and-scheduling.md)).
- **Since hardfloat-1, the Rust programs are hard float too.** Until then `user/` and libc's Rust half were built for the soft-float bare-metal targets, and every Rust float was a library call; gl-2's 3-D scene drew 20 times slower than on the host.
  - **x86_64:** Rust has no hard-float bare-metal target, so `targets/x86_64-unknown-none-hardfloat.json` is `x86_64-unknown-none`'s own spec with `+sse,+sse2` and the normal float ABI. core and alloc are built for it from the pinned rustc's source (`-Zbuild-std`, with `RUSTC_BOOTSTRAP=1`: the same 1.100.0, not a nightly).
  - **AArch64:** the programs use `aarch64-unknown-none`.
  - **The kernel:** it stays soft float.
  - **The details:** hardfloat-1's journal entry.
- The C library grew `setjmp`/`longjmp`, `strtod`, the calendar, `getcwd`, `realpath`, and `%f %e %g` in printf (see [12-the-c-library.md](12-the-c-library.md)).
- `libc.a` shrank from 12.9 MB to about 208 KB, because a TaajFS file could then hold only about 4 MB and TCC reads the whole archive at every link. Link-time optimisation, `--strip-debug`, removing the `.llvmbc` bitcode sections, and `tools/thin-archive.py` (keep only reachable members of Rust's `compiler_builtins`) did it.
- The shell gives `tcc` the files service by name, as it does `cp` and `mv`, because a compiler reads sources and writes programs.

The boot test's first program, written into the test disk by `kernel/kernel64/scripts/tcc-test.sh`, uses printf, a double, a struct and a loop:

`kernel/kernel64/scripts/tcc-test.sh:110-126`
```sh
cat > "$WORK/hello.c" <<'EOF'
#include <stdio.h>

struct pair {
    int a, b;
};

int main(void)
{
    struct pair p = {6, 7};
    double eighth = 1.0;
    for (int i = 0; i < 3; i++)
        eighth /= 2;
    printf("hello from tcc: %d * %d = %d, 1/8 = %.3f\n", p.a, p.b, p.a * p.b, eighth);
    return 0;
}
EOF
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The compiler | TCC: compiler, assembler and linker in one C program | Clang or GCC: millions of lines of C++ and a C++ library first. chibicc or cproc: smaller, but they need a separate assembler and linker |
| Where TCC lives | `ports/tcc`: upstream at a pinned commit, TheTaaJ's changes as commits on top | A git submodule: one more repository, the changes in another place. Patches applied at build time: the changes out of sight |
| What TCC calls the system | A new target OS, `__TAAJ__` | Pretending to be Linux: programs would `#ifdef` their way into Linux system calls |
| Saving FP registers | Every switch, eagerly | Lazily, trapping on first use: less work, harder with several CPUs |
| The archive's size | LTO, strip, no bitcode, keep only what is reachable | The whole archive: 12.9 MB, three times what one file could then hold |
| Checking tcc's output | Byte for byte against the cross compiler's, from the same sources | Only running the programs: a wrong byte in a part no test runs would go unnoticed |
| `-run` | Not on TheTaaJ | Memory both writable and executable for one program: a hole in W^X |

(All from entry 069.)

### See it work

At TheTaaJ's shell, after `make run64` on the host (the run disk has tcc, its headers and `libc.a`). From entry 069's testing note:

| Type | You should see |
|---|---|
| `tcc hello.c -o hello` (with a hello.c on the disk) | nothing printed; in the log `"tcc" exited with code 0` |
| `hello` | `hello from tcc: 6 * 7 = 42, 1/8 = 0.125` |
| `tcc bad.c` | `bad.c:3: error: 'nothing' undeclared`, then `tcc exited with code 1` |

Or write a program in the editor (from `docs/using-taaj.md`):

```
edit hello.c                 (write the program; Ctrl+S, Ctrl+Q)
tcc hello.c -o hello
hello
```

On the host, the automated test is `make tcc64-test` (and `make aarch64-tcc-test`). It types `tcc hello.c -o hello`, `hello`, `tcc chello.c -o chello2`, `chello2 one two`, `tcc -c clib.c`, `tcc clib.o -o clib2`, `with files clib2` and `tcc bad.c` (the keys are in `tcc-test.sh`), then compares every file tcc wrote with what the cross compiler writes. It ends:

```
tcc on TheTaaJ wrote all N files byte for byte as tcc on the host does: hello, chello2, zhello (...), clib.o, clib2, hi, and the C library (...) and 11 programs ...
tcc64-test passed
```

### Read more

- [069 tcc](../docs/journal/069-tcc.md)

---

## 3. TCC builds the C library on TheTaaJ

### The idea

A **build** is a list of commands that turn sources into products, in an order where everything is made before it is used. The simplest build is a **script**: a file of commands run one after another. The most important property of a build script is that it **stops at the first failure**. A build that goes on after a compiler error only buries that error under the errors that follow from it.

A **C library** is usually built by the same compiler that will use it. If part of it cannot be compiled on the target (for example, because that part is written in a language whose compiler is not there yet), that part can be shipped **prebuilt** as an object file and joined with the freshly compiled part.

Two compilers rarely accept exactly the same C. Each has **extensions** (`__builtin_mul_overflow`, `__atomic_*`, `unsigned __int128`, `_Complex`) and each assembler has a **syntax** (Intel's `mov [rdi + 8], rbp` against AT&T's `movq %rbp, 8(%rdi)`). Code that must build with a small compiler has to stay in the common subset.

### An analogy

The build script is a recipe card. Each line is a step; if a step fails ("the cake did not rise"), you stop and look, rather than icing a flat cake. The prebuilt Rust half is the bought puff pastry: you cannot make it in this kitchen yet, so it comes ready-made and goes in at the right step. The analogy is weak on one point: a bought ingredient is a different product from home-made, but here the prebuilt half is exactly the object the host build makes.

### How TheTaaJ does it

TheTaaJ's C library has two halves (see [12-the-c-library.md](12-the-c-library.md)): a Rust half (system calls, files, malloc, strings) and a C half (`libc/c`: printf, stdio, strtod's C side, setjmp, the calendar, and musl's math functions in `libc/c/libm`). Only the C half can be compiled on TheTaaJ by TCC. The Rust half comes ready-made as one object, `/lib/libc-rust.o`.

`tools/build-tcc.sh` makes that object on the host. It takes every member of `libc.a` that is not one of the C objects that `build.taaj` compiles, and merges them with `ld.lld -r` (relocatable output: one object, not a program):

`tools/build-tcc.sh:114-128`
```sh
# The Rust half: every member of LIBC_A that is not one of libc/c's
# objects, in the archive's order, merged into one object by the
# linker (-r: a relocatable object out, not a program).
echo "  LD      libc-rust.o ($ARCH)"
rm -rf "$OUT/rust"
mkdir -p "$OUT/rust"
(cd "$OUT/rust" && ar x "$LIBC_DIR/$(basename "$LIBC_A")")
# The C objects tcc makes are those libc/build.taaj compiles: every other
# member - musl's, and C files tcc is not given (threads.c, the newer
# libm files, ...) - goes into libc-rust.o as clang built it, so that the
# library tcc builds has everything a program asks of it.
C_PARTS=$(grep '^tcc -c ' "$ROOT/libc/build.taaj" | tr ' ' '\n' | grep '\.c$' | sed 's/\.c$/.o/')
RUST_PARTS=$(ar t "$LIBC_A" | grep -vxF "$C_PARTS")
# shellcheck disable=SC2086 # one word per member
(cd "$OUT/rust" && ld.lld -r $RUST_PARTS -o "$OUT/libc-rust.o")
```

The build script on TheTaaJ is `/src/build`, which is `libc/build.taaj` copied onto the disk by `tools/put-sources.sh`. The shell runs it with `source FILE`: each line is printed with a `+` in front, run as if typed, and the script stops at the first line that fails (`source: broken: stopped at line 3`). Lines run in the shell itself, so a `cd` stays in effect. The C half, then the library, then the programs:

`libc/build.taaj:29-45`
```sh
cd /src/libc/c
tcc -c format.c stdio.c fcntl.c ctype.c stdlib.c inet.c float.c setjmp.c time.c abort.c fp128.c math.c scan.c locale.c fenv.c atexit.c signal.c mmap.c users.c unix.c
tcc -ar rcs ../libc.a /lib/libc-rust.o format.o stdio.o fcntl.o ctype.o stdlib.o inet.o float.o setjmp.o time.o abort.o fp128.o math.o scan.o locale.o fenv.o atexit.o signal.o mmap.o users.o unix.o libm.o

cd /src/libc/programs
tcc -L.. chello.c -o chello
tcc -L.. cmem.c -o cmem
tcc -L.. cprint.c -o cprint
tcc -L.. cfile.c -o cfile
tcc -L.. cstdio.c -o cstdio
tcc -L.. cwords.c -o cwords
tcc -L.. cask.c -o cask
tcc -L.. cprimes.c -o cprimes
tcc -L.. cnet.c -o cnet
tcc -L.. cfloat.c -o cfloat
tcc -L.. clib.c -o clib
echo built: the C library and 11 programs
```

`-L..` puts the new `libc.a` (in `/src/libc`) before `/lib/libc.a`. Lines 21-27 of the same file (not shown) first compile musl's math files in `libm` and join them into `libm.o` with `tcc -r`. Entry 070 started with 11 C files; the list has grown since as the C half grew.

```
  /src/build (libc/build.taaj)          the shell: source /src/build
        │
        ├─ tcc -c format.c stdio.c ...   ─▶ objects            /src/libc/c
        ├─ tcc -ar rcs ../libc.a  /lib/libc-rust.o + objects    /src/libc/libc.a
        └─ tcc -L.. chello.c -o chello   ─▶ 11 programs         /src/libc/programs
               (-L.. : the new libc.a, before /lib/libc.a)
```

(Adapted from entry 070's picture.)

**What TCC could not compile, and what changed.** Entry 070 found three things in the C half that only clang accepted:

- `setjmp.c` on the PC was in Intel syntax; TCC's assembler reads only AT&T. It is AT&T now, which both read.
- `setjmp.c` on AArch64 used `cmp` and `csinc`, which TCC's AArch64 assembler lacks. A `cbnz` around a `mov` does the same.
- `stdio.c` used `__builtin_mul_overflow`; it is now a small C test, `size > SIZE_MAX / count`.

And one thing compiled but did not link: TCC's `va_arg` on x86-64 calls `__va_arg` in its own library, and `libtcc1.a` lacked `va_list.c`. Step A never noticed, because printf's file had been compiled by clang.

Later, the C library grew features TCC does not have, and the TCC test broke. Entry 222 listed what a check with the cross tcc found:

| File | Error | Since |
|---|---|---|
| `time.c:309` | `__atomic_exchange_n`, `__ATOMIC_ACQUIRE`: none | the time zones entry |
| `clib.c`, through `complex.h` | `_Complex is not yet supported` | the complex.h entry |
| `format.c:201`, `float.c:32` | `unsigned __int128`: none | the hex-float entry |

(From entry 222.) Entry 222 fixed the first two: the zone lock became `pthread_mutex_lock`, and clib checks complex numbers only where the compiler has them (C11 makes them optional through `__STDC_NO_COMPLEX__`). Entry 223 fixed the rest. The main fix is `libc/c/u128.h`: a 128-bit unsigned number that is `unsigned __int128` where the compiler has it, and two 64-bit halves where it does not.

`libc/c/u128.h:18-53`
```c
#if defined(__SIZEOF_INT128__) && !defined(TAAJ_NO_INT128)

typedef unsigned __int128 u128;

static inline u128 u128_make(uint64_t hi, uint64_t lo) { return (u128)hi << 64 | lo; }
static inline u128 u128_of(uint64_t value) { return value; }
// ...
static inline u128 u128_add1(u128 a) { return a + 1; }
// ...

#else

typedef struct {
    uint64_t hi, lo;
} u128;
```

Each operation is written twice, and the host test `make libc-test` builds format.c and float.c both ways (`-DTAAJ_NO_INT128` for the halves) and checks both against glibc. Entry 223 also:

- made `libc-rust.o` carry every member that `build.taaj` does not compile (the snippet above), so the library tcc builds has everything a program asks for;
- added `__mulsc3` and `__muldc3` (complex multiplication) to the C library, so a compiler-builtins member that needed AArch64-only helpers left `libc.a`;
- removed thread-locals from the C library's C files, because TCC's AArch64 linker cannot handle the thread-local relocations (`Unknown relocation type for got`);
- wrote clib's long double constants in hexadecimal. TCC reads a decimal `long double` constant with the long double of the machine it runs on: 80 bits on the PC host, 128 bits on AArch64. So the cross compiler and TCC on AArch64 wrote different bytes. Hexadecimal constants are exact in both.

**Checking the result.** The test runs the same script on the host with the cross compiler, and compares every file: the library, its objects and every program. The archive keeps only file names, not paths, so the two `libc.a` files compare directly. Then clib, linked with the `libc.a` built on TheTaaJ, runs its checks: comparison says the compilation is right, running says the library works.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Running a list of commands | `source FILE` in the shell | A `make` port: a program and a language of its own, for fifteen lines (later done anyway, section 5) |
| On a failing line | Stop, and say which line | Go on, as `sh` does: a build's later errors hide the first |
| The Rust half on TheTaaJ | Built on the host, shipped as one object | Rust on TheTaaJ: far beyond Era 6. Shipping its many archive members: more files to name, with no wildcards |
| x86 setjmp | AT&T syntax | Teaching TCC Intel syntax: a second assembler parser |
| Where the build writes | Beside the sources, `/src/libc/libc.a` | Over `/lib/libc.a`: a broken build would break the compiler's own library |
| 128-bit arithmetic | `u128.h`: the compiler's type, or two halves, both tested | A smaller C library for tcc: the test would prove less (entry 222 left this choice to the user; entry 223 took the halves) |

(From entries 070, 222 and 223.)

### See it work

At TheTaaJ's shell, after `make run64` (entry 070's testing note; times are under QEMU with 2 CPUs):

| Type | You should see |
|---|---|
| `time source /src/build` | each command after a `+`, then `built: the C library and 11 programs`, then `took` about 20 to 40 s |
| `./cprimes 100` (in `/src/libc/programs`) | `cprimes: 25 primes below 100` |
| `cd /`, then `with files src/libc/programs/clib` | `library: N checks, all passed` |

On the host, `make tcc64-test` types `source broken` (a script whose second command fails) and expects `source: broken: stopped at line 3`, then `time source /src/build`. Entry 070 timed the build at 23.8 s on the PC and 46.0 s on AArch64.

### Read more

- [070 building on taaj](../docs/journal/070-building-on-taaj.md)
- [222 tcc compat](../docs/journal/222-tcc-compat.md)
- [223 tcc builds libc](../docs/journal/223-tcc-builds-libc.md)

---

## 4. TCC builds itself

### The idea

**Self-compilation** is the classic test of a compiler and of the system it runs on. With three generations:

1. **Generation 1** is the compiler built by some other compiler.
2. **Generation 2** is the compiler's source compiled by generation 1.
3. **Generation 3** is the same source compiled by generation 2.

Generations 1 and 2 are different files: different compilers wrote them. But if both are correct, they *behave* identically, so given the same source they must write the same output. Therefore generation 2 and generation 3 must be the same file. If they differ, the compiler miscompiled itself somewhere, or its output depends on something it should not (who compiled it, the time, a path).

One subtle trap: a compiler writes the **name of the source file** it was given into the object, as a "file symbol". Compiling `/home/me/lib/x.c` and compiling `x.c` give different bytes. "The same build" means the same names as well as the same sources.

### An analogy

A translator translates a dictionary into a new language. The translated dictionary is then used to translate the original dictionary again. If the translation is faithful, the second translation is word for word the first. The analogy breaks because human translations are never exact; compiler outputs must be.

### How TheTaaJ does it

TCC is one file when compiled: `tcc.c` includes `libtcc.c`, which includes the rest (`ONE_SOURCE`). `tools/put-sources.sh` puts the 24 files `tcc.c` reads for the CPU into `/src/tcc` (1.28 MB on the PC), the helper library's sources into `/src/tcc/lib`, and a `config.h` that is exactly the one `/tcc` was compiled with, plus the CPU's `TCC_TARGET_...` define. The script:

`ports/tcc-x86_64.taaj:20-26`
```sh
cd /src/tcc
tcc tcc.c -o tcc2
with files ./tcc2 tcc.c -o tcc3
cd lib
with files ../tcc3 -c libtcc1.c va_list.c alloca.S builtin.c stdatomic.c atomic.S
with files ../tcc3 -ar rcs libtcc1.a alloca.o atomic.o builtin.o libtcc1.o stdatomic.o va_list.o
echo built: tcc by tcc, tcc by itself, and its library
```

```
  /tcc      compiled by clang, on the host
    │  tcc tcc.c -o tcc2
    ▼
  tcc2      TCC, compiled by TCC, on TheTaaJ
    │  tcc2 tcc.c -o tcc3
    ▼
  tcc3      TCC, compiled by itself
    │  tcc3 -c libtcc1.c ...; tcc3 -ar rcs libtcc1.a ...
    ▼
  libtcc1.a TCC's library, rebuilt
```

(From entry 071.)

**Why `with files ./tcc2`.** TheTaaJ is a capability system (see [07-ipc-and-capabilities.md](07-ipc-and-capabilities.md)). The shell gives the file service only to programs it knows by name: `tcc` is on its list, `./tcc2` is not. A program run by its path gets nothing unless asked. Without `with files`, tcc2 starts and says `tcc: error: file 'tcc.c' not found`, because it cannot see any files. That one phrase is the build's whole grant of authority.

**Why the helpers are compiled by bare name.** `build-tcc.sh` used to compile `/home/.../ports/tcc/lib/libtcc1.c`, and TheTaaJ compiles `libtcc1.c` in `/src/tcc/lib`. The objects differed by that file-symbol string. Now the host also changes into `ports/tcc/lib` and compiles each helper by its bare name.

**The checks.** On the host, the cross compiler compiles the same `tcc.c` with the same `config.h`. Then:

- tcc2 and tcc3 are each identical to the cross compiler's output (so also to each other);
- `libtcc1.a` and its objects built by tcc3 are the ones `build-tcc.sh` shipped in `/lib/tcc`;
- tcc3 compiles `hello.c` into `hello3`, which must equal the earlier `hello`, and runs.

Checking against the host as well as tcc2 = tcc3 matters: two wrong compilers can agree with each other. Entry 071's mutation M1 shows the other direction. One byte of the ELF header was set only `#ifdef __TINYC__` (only when TCC compiled TCC). tcc2, compiled by clang's build, still matched the host; tcc3, compiled by TCC, did not. Only comparing generations finds that kind of mistake.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The check | tcc2 = tcc3, both = the cross compiler's, libtcc1.a = the shipped one, hello3 = hello | Only "tcc3 runs": a compiler that runs can still be wrong. Only tcc2 = tcc3: two wrong compilers can agree |
| config.h on TheTaaJ | The one `/tcc` was built with, plus `#define TCC_TARGET_...` | TCC's own guess from `__x86_64__`: the build would depend on a guess |
| Which sources | The 24 files tcc.c reads for that CPU | All of `ports/tcc`, 2.2 MB, including other CPUs, Windows and Mach-O |
| Running tcc2 | `with files ./tcc2 ...` | Adding "tcc2" and "tcc3" to the shell's list: names in the shell for a build's temporary files |
| Installing tcc3 over `/tcc` | Left to a person | In the script: one wrong build, and no working compiler to fix it with |

(From entry 071.)

### See it work

At TheTaaJ's shell, after `make run64` (entry 071's testing note):

| Type | You should see |
|---|---|
| `time source /src/tcc/build` | six commands, each after a `+`, then `built: tcc by tcc, tcc by itself, and its library`, then `took` about 13 to 20 s |
| `ls ..` | `tcc2` and `tcc3` the same size (502425 bytes on the PC in entry 071), because they are the same file |
| `mv tcc tcc.clang`, `cp src/tcc/tcc3 tcc`, `tcc src/libc/programs/cprimes.c -o p`, `p 1000` | `cprimes: 168 primes below 1000`, from a program compiled by the self-compiled TCC |
| `rm tcc`, `mv tcc.clang tcc` | the original `/tcc` back |

`make tcc64-test` runs it in a second boot (`time source /src/tcc/build`, then `with files src/tcc/tcc3 hello.c -o hello3` and `hello3`). Entry 071 timed 13.98 s on the PC and 25.80 s on AArch64.

### Read more

- [071 tcc builds itself](../docs/journal/071-tcc-builds-itself.md)

---

## 5. make on TheTaaJ

### The idea

**make** is the standard build tool. A **Makefile** lists **targets** (files to make), their **prerequisites** (files they are made from) and a **recipe** (the commands). make rebuilds a target only if it is missing or older than one of its prerequisites. That is **incremental building**: after a change to one file, only what depends on it is rebuilt.

make needs three things from the system:

- a **time for each file** to compare ("which is newer?"). On Unix it is `st_mtime`, the modification time;
- a way to **run a command**, usually `system()`, which on Unix starts `/bin/sh -c COMMAND`;
- the usual small Unix functions: `getopt`, the environment, `glob`.

A make program also has a language: **macros** (`CC = tcc`), **inference rules** (`.c.o:` says how to make any `.o` from its `.c`), and **automatic macros** (`$<` the prerequisite, `$@` the target, `$(<D)` and `$(<F)` its directory and file parts).

A careful build also **installs atomically**: it writes the new file beside the old one and then **renames** it into place. A rename replaces in one step, so a program started at that moment, or a power cut, sees the old file or the new one, never half of one.

### An analogy

make is a kitchen helper with a list: "the sauce needs the tomatoes; if the tomatoes were bought after the sauce was made, make the sauce again." It looks only at the dates on the labels. The analogy shows the weak point too: if a label's date is wrong, the helper does the wrong thing. That is why TheTaaJ's stamps must only move forward.

### How TheTaaJ does it

TheTaaJ ported **pdpmake** 2.0.4, a public-domain POSIX make, in `ports/pdpmake`: upstream in one commit, TheTaaJ's change in the next. Entry 078 added what it needed underneath:

**Change stamps instead of clock times.** TheTaaJ has no clock that survives a power cut. So TaajFS (format version 4) gives each inode a 64-bit **stamp**: the generation of the commit the inode was written in (see [10-storage-and-file-systems.md](10-storage-and-file-systems.md)). Every commit raises the generation, so a file written later has a higher stamp, even across reboots. The C library reports the stamp as `st_mtime` (at least 1, because pdpmake takes 0 to mean "no such file"). `utimensat` and its relatives can only move a stamp to "now"; a given time fails with `EPERM`, because a stamp from the past or the future would break "later than" for every file.

**`system()` without a shell, then with one.** In entry 078 there was no shell a program could start, so `system()` split the command into words as `sh` does, started the first word with `posix_spawnp`, and refused anything that needed a real shell. Later entries added a small `sh` (entries 081 and 082). Today the C library runs a simple command or pipeline itself and hands anything else to `/sh -c`, as POSIX says:

`libc/src/spawn.rs:1452-1471`
```rust
/// `system(command)`: runs a command and waits for it; its status, as
/// waitpid gives it.
///
/// A simple command - words as sh would split them (quotes and
/// backslashes work), pipes (`a | b`) and redirections (`<`, `>`,
/// `>>`, `2>`, `2>&1`, `>&2`) - is started from here (words.rs,
/// `pipeline_of`), each command's first word as posix_spawnp starts a
/// name: a bare name is the file of that name in the root. That is
/// what sh would do with it, without starting sh. A pipeline's status
/// is its last command's, as in sh.
///
/// A command that needs more of a shell - `;`, `&&`, `$`, a wildcard,
/// `VAR=x cmd` - is run by `/sh -c command`, as POSIX says system runs
/// every command. If there is no /sh, it is not run: -1, with ENOSYS,
/// and a line on standard error saying why. A program that cannot be
/// started gives status 127, as sh's "not found" does, with a line
/// saying why, and so does a redirection's file that cannot be opened;
/// one that may not be started (no "init" service) -1 with EPERM. An
/// empty command does nothing, 0. `system(NULL)` says 1: commands can
/// be run.
```

`libc/src/spawn.rs:1849-1861`
```rust
#[no_mangle]
pub unsafe extern "C" fn system(command: *const c_char) -> c_int {
    if command.is_null() {
        return 1;
    }
    // SAFETY: the caller's promise.
    let command = unsafe { CStr::from_ptr(command) }.to_string_lossy().into_owned();
    match pipeline(&command, None, None) {
        Ok(ids) => ids.into_iter().fold(0, |_, id| reap(id)),
        Err(Failed::Refused(code)) => crate::descriptors::fail(code),
        Err(Failed::NotStarted(_)) => 127 << 8,
    }
}
```

This is Rust implementing a C function, which shows several Rust features at once:

- `extern "C"` makes the function use the C calling convention, so C code (pdpmake) can call it. `#[no_mangle]` keeps its symbol name exactly `system`; normally Rust **mangles** names (adds a hash and path) so that two crates' functions cannot clash.
- `unsafe fn` means the caller must keep a promise the compiler cannot check: here, that `command` points at a zero-terminated string. Inside, `unsafe { CStr::from_ptr(command) }` is the one place that trusts the pointer.
- `*const c_char` is a raw pointer, C's `const char *`. Rust does not track who owns what it points to.
- `match` on a `Result` (`Ok(...)` or `Err(...)`) handles every outcome; the compiler refuses a `match` that forgets one.
- `127 << 8` is how `waitpid` encodes "exited with status 127" ("not found").

pdpmake's own change in entry 078 (dropping `set -e;` in front of each command, because there was no shell) was undone when `sh` came; `ports/pdpmake` today has no TheTaaJ-specific lines.

**A Makefile for the C programs.** `libc/programs/Makefile.taaj`, on the disk as `/src/libc/programs/Makefile`:

`libc/programs/Makefile.taaj:12-23`
```make
CC = tcc
PROGRAMS = chello cmem cprint cfile cstdio cwords cask cprimes cnet cfloat clib

all: $(PROGRAMS)

# A recipe with a redirection (journal entry 079): the primes below 100,
# in a file. `with programs make primes.txt`
primes.txt: cprimes
	./cprimes 100 > primes.txt

.c:
	$(CC) $< -o $@
```

`.c:` is a POSIX **single-suffix inference rule**: any target `X` with a file `X.c` is made by `tcc X.c -o X`.

**The C library by make (entry 083).** `/src/libc/c/Makefile` (from `libc/c/Makefile.taaj`) builds the same things as `build.taaj`, in the same directories, so the files are byte for byte the same. But it rebuilds only what changed:

`libc/c/Makefile.taaj:36-50`
```make
all: ../libc.a programs

programs: $(PROGRAMS:%=../programs/%)

../libc.a: $(OBJECTS) libm.o
	$(CC) -ar rcs ../libc.a /lib/libc-rust.o $(OBJECTS) libm.o

libm.o: libm/first.o libm/second.o
	cd libm && $(CC) -r first.o second.o -o ../libm.o

libm/first.o: $(LIBM1:%=libm/%)
	cd libm && $(CC) -r $(LIBM1) -o first.o

libm/second.o: $(LIBM2:%=libm/%)
	cd libm && $(CC) -r $(LIBM2) -o second.o
```

`$(LIBM1:%=libm/%)` is a POSIX 2024 **pattern macro expansion**: each word `w` of `LIBM1` becomes `libm/w`. The inference rules compile each file in its own directory, so TCC sees `sin.c`, not `libm/sin.c` (the file-symbol lesson of section 4):

`libc/c/Makefile.taaj:65-74`
```make
install: all
	cp ../libc.a /lib/libc.a.new && mv /lib/libc.a.new /lib/libc.a
	for p in $(PROGRAMS); do cp ../programs/$$p /bin/$$p.new && mv /bin/$$p.new /bin/$$p || exit 1; done

# Each file compiled in its own directory, as build.taaj does.
.c.o:
	cd $(<D) && $(CC) -c $(<F)

.c:
	cd $(<D) && $(CC) -L.. $(<F) -o $(@F)
```

Each recipe is short because a command, its arguments and its environment must fit in one Run request of 1024 bytes (entry 079). That gives about 60 separate compile commands, which is also what lets make compile one file alone.

**Header dependencies** are written by hand (`format.o stdio.o: format.h`, `format.o float.o: u128.h`). Entry 245 found `u128.h` missing from them and added it. Generated dependencies (`tcc -MD`) would need TCC to learn `-MT`, because each file is compiled from its own directory and the dependency file would name its target as that directory sees it.

**`with programs make install` (entry 245)**, in `/src/libc/c`, copies `libc.a` over `/lib/libc.a` (which `tcc` links with) and the twelve programs into `/bin`, each beside its place and then renamed over it: TheTaaJ's `cp` will not replace a file, and its `mv` replaces in one step. One of the twelve programs is `sh`, so the shell that make runs its recipes through is itself built and installed by make.

```
 cd /src/libc/c; with programs make
   ../libc.a  <- $(OBJECTS) libm.o           tcc -ar rcs ../libc.a /lib/libc-rust.o ... libm.o
   libm.o     <- libm/first.o libm/second.o   cd libm && tcc -r first.o second.o -o ../libm.o
   X.o        <- X.c                          cd $(<D) && tcc -c $(<F)        (.c.o:)
   ../programs/P <- P.c, ../libc.a            cd $(<D) && tcc -L.. $(<F) -o $(@F)  (.c:)
 with programs make install
   /lib/libc.a, /bin/chello ... /bin/sh       copied beside, then renamed over
```

(Adapted from entries 083 and 245.)

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a file's time is | The commit generation it was written in | A clock: none lasts across a power cut here, and make only needs "later than" |
| Setting a time | Only "now"; a given time is `EPERM` | Storing any number: a stamp from the past or future breaks "later than" for every file |
| make | pdpmake: one public-domain program, POSIX, small | GNU make: GPL, many times the size, more of the system under it |
| Where the library's Makefile is | `/src/libc/c`, beside the files it compiles | At `/src/libc`: every compile would be `tcc -c c/x.c`, and the objects would differ from `build.taaj`'s |
| `build.taaj` | Kept, and the test compares make's output with it | Replaced by make: the TCC test would then depend on make |
| Header dependencies | Written by hand, coarse | `tcc -MD`: no `include` in POSIX make then, and later tcc's missing `-MT` |
| Installing | Copy beside, then rename over | Copy over: a program started meanwhile, or a power cut, could find half a file |

(From entries 078, 083 and 245.)

### See it work

At TheTaaJ's shell, after `make run64`:

```
cd /src/libc/programs
with programs make
```

builds the eleven C programs with tcc (`with programs` grants the right to start programs as well as the files). Running it again does nothing. For the library (entries 083 and 245):

| Type | You should see |
|---|---|
| `cd /src/libc/c`, then `with programs make install` | make ends with code 0 |
| `with programs /bin/sh -c 'echo $((6 * 7))'` | `42`, from the shell just installed |

On the host:

- `make make64-test` (and `aarch64-make-test`) builds a small project of two files and a header. It types `with programs make`, `./prog`, then appends to `util.c` and `util.h` and runs make again, tries `make -n`, `make -t`, a failing target and a recipe with `&&`. It ends with the line "make on TheTaaJ (x86_64) built prog with tcc, then only what each change put out of date; -n, -t, a failure, a refusal; main.o, util.o and prog byte for byte the host's tcc's".
- `make libmake64-test` (and `aarch64-libmake-test`) types `time with programs make` in `/src/libc/c`, then `with programs make` again, then appends a comment to `ctype.c` and runs make, then runs the built `sh`, then `with programs make install`. It ends with the line "make on TheTaaJ (x86_64) built the C library and its 12 programs (sh one of them, which then ran), then after one change only ctype.o, libc.a and the links, and installed them over /lib's and into /bin; all N files byte for byte the host's tcc's".

### Read more

- [078 make on taaj](../docs/journal/078-make-on-taaj.md)
- [083 the c library by make](../docs/journal/083-the-c-library-by-make.md)
- [245 make install](../docs/journal/245-make-install.md)

---

## 6. The C++ runtime: libunwind, libc++abi, libc++

### The idea

LLVM, clang and rustc's code generator are written in C++. Before a C++ program can run on a system, three runtime layers must exist that C never needed:

- **An unwinder.** When C++ code does `throw`, control goes back up the call stack, frame by frame, to the matching `catch`, running the destructors of every object on the way. This is **stack unwinding**. To do it, the compiler writes **unwind tables** for every function into a section called `.eh_frame` ("exception handling frame"): for each address, where the function keeps its return address and which registers it saved. An index, `.eh_frame_hdr`, lets the unwinder find the right entry by binary search. **libunwind** is code that reads these tables and restores registers frame by frame.
- **The language runtime.** `throw`, `catch`, `typeid`, `dynamic_cast`, `new`, `delete` and the guard around a function's `static` locals are library calls, not CPU instructions. Each language has a **personality routine**, the function the unwinder calls in each frame to ask "does this frame catch this exception, or have cleanups?". On LLVM's side this is **libc++abi**.
- **The standard library**, **libc++**: containers, strings, streams, `<regex>`, `<format>`. Most of it is templates in headers; the compiled part leans heavily on the C library.

A C++ program also has code that runs **before and after `main`**. A global object with a constructor (a global `std::string`, or `std::cout` itself) must be built before `main`. The compiler puts a pointer to each such constructor in a section called `.init_array`; the start-up code calls each one. Destructors go in `.fini_array`, and `atexit`/`__cxa_atexit` handlers registered at run time are called at exit, newest first.

### An analogy

Unwinding is like retracing your steps through a building after a fire alarm. Each room (stack frame) has a card on the door (the unwind table entry) saying which door you came in by and what you put down there. The unwinder reads each card, picks up what was put down (runs the destructors), and goes out the door you came in, until it reaches a room with a fire exit (the `catch`). It stops being accurate at the end: a real person can improvise without cards, but without the tables the unwinder cannot go back even one frame.

### How TheTaaJ does it

TheTaaJ uses LLVM's own three runtimes, imported into `ports/llvm` as upstream released them, with TheTaaJ's changes in commits of their own. Entry 072 imported release 18.1.3; entry 340 replaced the whole of `ports/llvm` with 23.1.5 (section 7). `tools/build-cxx.sh` compiles them into one `libc++.a` without CMake, using upstream's source lists.

**Configuration by hand.** CMake would write a `__config_site` header describing the system. TheTaaJ writes it by hand (`ports/llvm/taaj/__config_site`). Since entry 246, `<filesystem>`, `std::random_device` and wide characters are on; only the time zone database is off:

`ports/llvm/taaj/__config_site:31-44`
```c
#define _LIBCPP_HAS_THREADS 1
#define _LIBCPP_HAS_MONOTONIC_CLOCK 1
#define _LIBCPP_HAS_MUSL_LIBC 0
#define _LIBCPP_HAS_THREAD_API_PTHREAD 1
#define _LIBCPP_HAS_THREAD_API_EXTERNAL 0
#define _LIBCPP_HAS_THREAD_API_WIN32 0
#define _LIBCPP_HAS_THREAD_API_C11 0
#define _LIBCPP_HAS_VENDOR_AVAILABILITY_ANNOTATIONS 0
#define _LIBCPP_HAS_FILESYSTEM 1
#define _LIBCPP_HAS_RANDOM_DEVICE 1
#define _LIBCPP_HAS_LOCALIZATION 1
#define _LIBCPP_HAS_UNICODE 1
#define _LIBCPP_HAS_WIDE_CHARACTERS 1
#define _LIBCPP_HAS_TIME_ZONE_DATABASE 0
```

`std::random_device` takes its numbers from the C library's `arc4random`, as on the BSDs and macOS (entry 246). What the C library had to add for libc++ (`math.h`, `sscanf`, `strftime`, `aligned_alloc`, the wide printf family, `fseeko`, `pathconf` and more) is described in [12-the-c-library.md](12-the-c-library.md).

**Where the unwind tables are.** On Linux, libunwind asks the dynamic loader where each module's tables are (`dl_iterate_phdr`). TheTaaJ's programs are static and there is no dynamic loader, so libunwind is built `_LIBUNWIND_IS_BAREMETAL` and reads the tables between symbols that a linker script defines. C programs use `user/user.ld`, which throws the tables away; C++ programs use `user/cxx.ld`, which keeps them:

`user/cxx.ld:62-89`
```
    /* The constructors and destructors (libc/c/atexit.c calls them):
     * arrays of pointers to functions, which nothing writes once the
     * program is linked - so with the constants. KEEP, because nothing
     * refers to them by name, and --gc-sections would throw them out. */
    .init_array : {
        __init_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
        KEEP(*(.init_array))
        __init_array_end = .;
    } :rodata
    .fini_array : {
        __fini_array_start = .;
        KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*)))
        KEEP(*(.fini_array))
        __fini_array_end = .;
    } :rodata

    /* The unwinding tables: read-only, with the constants too. */
    .eh_frame_hdr : {
        __eh_frame_hdr_start = .;
        *(.eh_frame_hdr)
        __eh_frame_hdr_end = .;
    } :rodata
    .eh_frame : {
        __eh_frame_start = .;
        KEEP(*(.eh_frame))
        __eh_frame_end = .;
    } :rodata
```

`KEEP` matters: the build links with `--gc-sections`, which drops every section nothing refers to, and nothing refers to `.init_array` by name.

**Before `main`.** `_start` in the Rust half of the C library calls `__taaj_run_constructors`:

`libc/c/atexit.c:92-98`
```c
void __taaj_run_constructors(void)
{
    if (__init_array_start == NULL)
        return;
    for (void (**f)(void) = __init_array_start; f < __init_array_end; f++)
        (*f)();
}
```

`exit` runs the `atexit` and `__cxa_atexit` handlers newest first, then `.fini_array` in reverse, and only then flushes the C streams, so a destructor's last `printf` still comes out (entry 072).

**libunwind with threads.** libunwind keeps a cache of the tables it has found. It was first built `_LIBUNWIND_HAS_NO_THREADS`, from before programs had threads, which makes its lock do nothing. Entry 337 found this: two threads throwing at once could each change the cache under the other. It is now built with threads, and the cache is under a `pthread_rwlock` from TheTaaJ's libc (section 11).

**Rebuilding only what changed (entry 225).** Every file of the LLVM port includes libc++'s headers. `build-cxx.sh` used to delete and re-copy all 1,022 headers each time it built libc++, which it did for any change in `libc/include`. Every header then got a new time with unchanged content, and all of LLVM was compiled again: about 13 minutes of each 24-minute night test. Now the headers are assembled in `include.new` and copied only where they differ:

`tools/build-cxx.sh:77-89`
```sh
(cd "$OUT/include.new" && find . -type f) | while IFS= read -r f; do
    if ! cmp -s "$OUT/include.new/$f" "$OUT/include/$f"; then
        mkdir -p "$(dirname "$OUT/include/$f")"
        cp "$OUT/include.new/$f" "$OUT/include/$f"
    fi
done
# And none left that libc++ no longer has.
if [ -d "$OUT/include" ]; then
    (cd "$OUT/include" && find . -type f) | while IFS= read -r f; do
        [ -e "$OUT/include.new/$f" ] || rm -f "$OUT/include/$f"
    done
fi
rm -rf "$OUT/include.new"
```

**A complete C++ program.** `libc/programs/cxxhello.cpp` was the first C++ program on TheTaaJ. It uses `std::vector`, `std::map`, `std::sort`, a lambda and an exception:

`libc/programs/cxxhello.cpp:21-37`
```cpp
// Throws if any word is too long; the caller decides what to do about it.
static void check_lengths(const std::vector<std::string> &words)
{
    for (const auto &word : words)
        if (word.size() > 12)
            throw std::length_error("no word may be longer than 12 letters, and \"" + word + "\" is " +
                                    std::to_string(word.size()));
}

int main(int argc, char **argv)
{
    std::cout << "Hello from C++\n";
    std::vector<std::string> words(argv + 1, argv + argc);
    if (words.empty()) {
        std::cout << "give me some words: cxxhello pear apple pear fig\n";
        return 0;
    }
```

`libc/programs/cxxhello.cpp:64-70`
```cpp
    try {
        check_lengths(words);
    } catch (const std::length_error &e) {
        std::cout << "caught: " << e.what() << '\n';
    }
    return 0;
}
```

When `check_lengths` throws, libc++abi allocates the exception, libunwind walks from `check_lengths` back to `main` using the `.eh_frame` tables, the personality routine finds the `catch`, and the `std::string` temporaries built on the way are destroyed.

```
  libc/programs/cxxlib.cpp ──clang++──► cxxlib.o
                                           │
  ports/llvm ──tools/build-cxx.sh──► libc++.a (libunwind + libc++abi + libc++)
                                           │
  libc/ (Rust + C)  ──────────────► libc.a │
                                           ▼
                     ld.lld --eh-frame-hdr -T user/cxx.ld ──► cxxlib
```

(From entry 072.)

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which C++ library | LLVM's: libc++, libc++abi, libunwind | GNU's libstdc++: built with GCC's own build system against its own runtime. A hand-written runtime: exceptions alone are a large job, and Clang will need the real library anyway |
| Building it | A shell script with upstream's file lists | CMake: its checks expect a known system; teaching it TheTaaJ is more work than the files |
| Changing upstream | `__config_site` plus a few `__TAAJ__` lines, in a commit after the plain import | Patching freely: the next LLVM update would mean finding the changes by hand |
| Where tables are found | `_LIBUNWIND_IS_BAREMETAL` and symbols from the linker script | `dl_iterate_phdr`: there is no dynamic loader, and a static program knows where its own tables are |
| new/delete | libc++abi's | Both libc++abi's and libc++'s: the same symbols twice |
| Order at exit | Handlers, then `.fini_array`, then flush | Flush first: a destructor's output would be lost |
| Installing headers | Copy only those that changed | Delete and copy all: every header newer, all of LLVM compiled again |

(From entries 072 and 225.)

### See it work

At TheTaaJ's shell, after `make run64` (entry 072):

```
taaj:/> cxxhello pear apple pear fig
Hello from C++
4 words, 3 different, in order: apple fig pear pear
pear 2, apple 1, fig 1
the longest: apple (5 letters)
taaj:/> cxxlib throw
libc++abi: terminating due to uncaught exception of type std::runtime_error: nobody catches this
cxxlib exited with code 134
```

`with files cxxfs` runs entry 246's 35 checks of `<filesystem>`, `std::random_device` and wide streams: `c++ files: 35 checks, all passed`.

On the host, `make cxx64-test` (and `aarch64-cxx-test`) types `cxxlib`, `cxxlib throw`, `cxxhello pear apple pear fig`, `cxxhello antidisestablishmentarianism` and `with files cxxfs`, and ends with `C++ on TheTaaJ (x86_64): cxxlib's N checks passed, the destructors ran after main, an uncaught exception ended in std::terminate, cxxhello sorted, counted and caught`. Entry 225's check that headers keep their times:

```
make cxx64
touch libc/include/complex.h
make cxx64
find build/cxx/x86_64/include -newer libc/include/complex.h      (prints nothing)
```

### Read more

- [072 cxx on taaj](../docs/journal/072-cxx-on-taaj.md)
- [225 cxx headers kept](../docs/journal/225-cxx-headers-kept.md)
- [246 cxx files](../docs/journal/246-cxx-files.md)

---

## 7. LLVM on TheTaaJ: llvm-tblgen, llc, llvm-mc, and LLVM 23

### The idea

**LLVM** is a compiler infrastructure: a set of C++ libraries for an **intermediate representation** (IR, LLVM's own assembly-like language), optimisers, **code generators** for many CPUs, and a machine-code layer (assembler, disassembler, object files). Clang (C to IR) and rustc (Rust to IR) are **front ends** on top of it.

A few LLVM programs matter here:

- **llvm-tblgen** runs TableGen, LLVM's small language for describing machines (registers, instructions, intrinsics). LLVM's own build runs it first, over `.td` files, to generate `.inc` C++ files that the rest of LLVM includes.
- **llc** compiles IR to assembly or an object file: it optimises, selects instructions, allocates registers.
- **llvm-mc** is the assembler (and disassembler) underneath.

All of LLVM talks to the operating system through one library, **Support**: files, memory, processes, time, signals, threads. So porting LLVM is mostly porting Support, plus making a C library that Support's Unix code accepts.

Building LLVM normally uses **CMake**, a build generator. CMake first **probes** the system: it compiles small test programs to find out which headers and functions exist, and writes the answers into configuration headers. For a cross build to an OS CMake has never heard of, those probes either fail or answer about the host.

### An analogy

Porting LLVM through Support is like moving a factory to a new country by rewiring only the power distribution room. Every machine on the floor plugs into the same room; if the room gives the right voltage, every machine works unchanged. It stops being accurate where the machines have their own habits: a few LLVM files outside Support still had to be patched (four in the current port).

### How TheTaaJ does it

**A build without CMake.** `tools/build-llvm.py` does CMake's job for this one configuration. It reads LLVM's real `CMakeLists.txt` files for the lists of sources, so the lists stay upstream's:

`tools/build-llvm.py:174-189`
```python
def cmake_calls(path):
    """The calls in a CMakeLists.txt, as (name, [arguments]), comments
    and quotes taken off. Enough of CMake's syntax for LLVM's lists."""
    with open(path) as f:
        text = f.read()
    text = re.sub(r"#[^\n]*", "", text)
    calls = []
    for match in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(", text):
        depth, i = 1, match.end()
        while depth and i < len(text):
            depth += {"(": 1, ")": -1}.get(text[i], 0)
            i += 1
        body = text[match.end():i - 1]
        arguments = [a.replace('"', '') for a in body.split()]
        calls.append((match.group(1), arguments))
    return calls
```

Its docstring lists the four jobs:

1. **Configure**: fill in the `.h.cmake` templates from `ports/llvm/taaj/llvm-config.txt`, where each answer CMake would have found is written by hand (for example `LLVM_ENABLE_THREADS=0`, `LLVM_HAS_X86_TARGET=1`).
2. **TableGen**: run every `tablegen(LLVM out.inc -gen-...)` job with the host's `llvm-tblgen` of the same release.
3. **Compile** each library's sources from its `add_llvm_component_library(...)`, and archive them.
4. **Link** each tool with the libraries it needs, following `LINK_COMPONENTS` for the link order.

It rebuilds an object when its source, any header it read (clang's `-MD` list) or its compile command changed. The command is kept beside each object in a `.cmd` file (entry 076: before this, a new `-D` changed nothing until a source was touched):

`tools/build-llvm.py:748-761`
```python
            # The command it was compiled with, beside it: other options
            # (a new -D) mean compiling again, as a newer source does.
            # An object from before this was kept keeps its build.
            said = obj[:-2] + ".cmd"
            line = " ".join(command) + "\n"
            try:
                with open(said) as f:
                    same = f.read() == line
            except FileNotFoundError:
                same = deps is not None
                if same:
                    write_if_changed(said, line)
            if deps is not None and same and not newer(obj, deps):
                continue
```

**What the C library grew for LLVM (entry 073).** Each missing function was a compile error or undefined symbol in Support's `Unix/*.inc` files: `stat` and directories, `dup`/`fcntl`, pthreads, signals a process sends itself, `mmap` (then: reading the file into new memory), `sysconf`, `getuid` (everyone is 0), and `__emutls_get_address` for C++'s `thread_local`. At the time programs had one thread, so `pthread.c` was "correct for exactly one thread": locking a held mutex returned `EDEADLK` instead of hanging, and `pthread_create` said `EAGAIN`. Real threads came later (entries 095, 099 and 100; see [05-threads-and-scheduling.md](05-threads-and-scheduling.md)), and with LLVM 23, `thread_local` uses real ELF thread-local storage instead of `-femulated-tls`.

**What the kernel and file system grew for llc (entry 074).** `llc` was 34 MB, eight times the old program limit:

- The kernel loads programs straight from the memory object they arrive in (through a small trait, `elf::Source`), instead of copying them into its heap, which never shrinks.
- A program says how much stack it wants in its `PT_GNU_STACK` header (64 KiB to 16 MiB). LLVM recurses deeply; `build-llvm.py` writes 8 MiB into each tool after linking, because lld leaves that size 0 when the linker script lists the program headers:

`tools/build-llvm.py:513-535`
```python
# The stack LLVM's tools are given: 8 MiB, what Clang asks of Linux
# (its parser and code generator recurse as deep as the program they
# read). The kernel gives 64 KiB to a program that does not ask.
STACK = 8 << 20


def set_stack(path, size):
    """Writes `size` into the program's PT_GNU_STACK header, where the
    kernel looks for the stack a program wants. lld writes the header
    (user/cxx.ld names it) but, with the program headers listed in a
    linker script, leaves its size 0 whatever -z stack-size says."""
    with open(path, "r+b") as f:
        header = f.read(64)
        offset, = struct.unpack_from("<Q", header, 32)
        size_of, count = struct.unpack_from("<HH", header, 54)
        for n in range(count):
            f.seek(offset + n * size_of)
            kind, = struct.unpack("<I", f.read(4))
            if kind == 0x6474E551:  # PT_GNU_STACK
                f.seek(offset + n * size_of + 40)  # p_memsz
                f.write(struct.pack("<Q", size))
                return
    fail(f"{path} has no PT_GNU_STACK header to write its stack size in")
```

  This reads the ELF header directly: offset 32 is `e_phoff` (where the program headers start), offset 54 is `e_phentsize` and `e_phnum`; each program header's first 4 bytes are its type, and `p_memsz` is at offset 40 in a 64-bit program header.

- TaajFS version 3 allows files over 4 MiB with index blocks (up to 256 MiB). A new file request, `READ_INTO`, fills a whole memory object 4 MiB per exchange; assembling with llvm-mc went from 10.3 s to 1.76 s.
- The rest of `math.h` came from musl 1.2.5 (see [12-the-c-library.md](12-the-c-library.md)).

**LLVM 23 (entry 340).** rustc 1.100.0 is built with LLVM 23.1.5 and refuses any LLVM older than 21. So the whole port was moved from 18.1.3 to 23.1.5 (`tools/import-llvm.sh`), with TheTaaJ's changes in commits of their own: libc++'s 0/1 configuration macros, libc++'s locale support for TheTaaJ (`libcxx/include/__locale_dir/support/taaj.h`), `ExponentialBackoff` seeded from the clock, and the build scripts for 23's layout. libc++ 23 needs clang 21 or later to build, and the distribution's clang is 18, so the project builds its own **host LLVM 23** (`tools/build-host-llvm.sh`, into `host-tools/llvm-23.1.5`, `make host-llvm`). AArch64's LLVM 23 was left for later as item J110, at the user's choice, to reach rustc sooner; until then `aarch64-clang-test` and `aarch64-llvm-test` are out of `make test64`.

```
 ports/llvm/llvm/              LLVM 23.1.5, as upstream (include, lib, utils/TableGen)
   + a few small patches       marked "TheTaaJ:" in the source
 ports/llvm/taaj/
   llvm-config.txt             what CMake would have found out about the system
 tools/build-llvm.py           reads LLVM's CMakeLists.txt for the lists of sources,
                               writes the configured headers, runs the HOST's
                               llvm-tblgen for the .inc files, compiles, archives, links
          |
          v
 build/llvm/x86_64/bin/{llvm-tblgen, llc, llvm-mc, clang, lld}
          |   linked with libc++.a and libc.a
          v
 TheTaaJ:  llvm-tblgen ... ; llc -O2 x86_64.ll -o x86_64.s ; llvm-mc ...
```

(Adapted from entries 073 and 074.)

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Building LLVM | `tools/build-llvm.py`, reading upstream's `CMakeLists.txt` for the lists | CMake: its system checks run test programs on the host, and a cross build for an unknown OS needs dozens of cache answers anyway. A hand-written file list: stale on the next update |
| The `.inc` files LLVM needs to build itself | The host's `llvm-tblgen` of the same release | Building a host `llvm-tblgen` from the port first: a second build for the same output |
| Which part of LLVM to import | `include`, `lib` with only the X86 and AArch64 targets, `utils/TableGen` | All of `llvm/`: hundreds of MB of tests and every other target |
| A program's stack | Its `PT_GNU_STACK` size | A bigger fixed stack for everyone: every small program would pay for LLVM |
| Getting a big program into memory | `READ_INTO`, 4 MiB per exchange | Bigger `READ` messages: a message is at most 1 KiB by design |
| Which LLVM for rustc | 23.1.5, rustc 1.100.0's own | 21, the oldest rustc takes: rustc's LLVM and TheTaaJ's would differ, and so would their output |
| Building it on the host | A host LLVM 23 of the project's own build | The distribution's clang 18: libc++ 23 does not build with it |
| `llvm-tblgen` | `override`: 23's, whatever the command line says | Trusting the command line: the night runner gave LLVM 18's to 23's `.td` files |
| AArch64 | Later, as J110 | Now: 2-3 hours of building before rustc's step could start, for a CPU rustc does not need first |

(From entries 073, 074 and 340.)

### See it work

LLVM's tools are 177 MB, so they go on a disk of their own. On the host (from `docs/using-taaj.md` and the Makefile):

```
make host-llvm          the host's LLVM 23, once (an hour or two)
make llvm-put           builds LLVM for TheTaaJ and puts it on build/llvm-disk.img (many minutes the first time)
make run64 RUN_DISK=build/llvm-disk.img
```

At TheTaaJ's shell, the commands `llvm64-test` types (keys in `llvm-test.sh`):

```
with readonly llvm-tblgen --version
time with files llc -O2 x86_64.ll -o x86_64.s
time with files llc -O2 -filetype=obj aarch64.ll -o aarch64.o
time with files llvm-mc -triple=x86_64-unknown-none-elf -filetype=obj x86_64.s -o x86_64.o
```

`make llvm64-test` ends with `llvm-tblgen on TheTaaJ (x86_64) read N .td files and wrote, byte for byte as the host's: ...` and `llc and llvm-mc on TheTaaJ (x86_64) wrote, byte for byte as the host's: ...`. Both CPUs carry both code generators: `llc` on the PC writes AArch64 code too.

### Read more

- [073 llvm on taaj](../docs/journal/073-llvm-on-taaj.md)
- [074 llvm code generation](../docs/journal/074-llvm-code-generation.md)
- [340 llvm 23b](../docs/journal/340-llvm-23b.md)

---

## 8. Clang and lld on TheTaaJ

### The idea

A **compiler driver** is the program you type (`clang`, `gcc`). It does not compile by itself: it turns `clang x.c -o x` into **jobs** (preprocess and compile, assemble, link), finds the right headers and libraries, and runs each job. On Unix, the driver usually starts a new process per job, and the link job starts the linker (`ld.lld`).

The driver finds its own files **relative to where it is**. Clang ships headers such as `stddef.h`, `stdarg.h` and the CPU intrinsics in a **resource directory** (`lib/clang/23/include`). It finds that directory from the path of its own executable, which on Linux it reads from `/proc/self/exe`. And many tools decide what to be from **`argv[0]`**, the name they were started by: lld is one program that is `ld.lld` (ELF), `ld64.lld` (Mach-O) or `lld-link` (Windows) depending on its name.

### An analogy

The driver is a head chef who reads the order ("one program from x.c") and hands out the work to the line cooks (compiler, assembler, linker). To find the spice rack, the chef looks around the kitchen they are standing in, which only works if they know which kitchen that is. On TheTaaJ, a program at first did not know its own file, like a chef who wakes up in a kitchen with no idea of its address.

### How TheTaaJ does it

**Clang (entry 075)** comes from the same release tarball as LLVM, unchanged, in its own commit (the libraries the `clang` program is made of, `lib/Headers`, `tools/driver`, `utils/TableGen`). Clang writes its own tables with its own TableGen, `clang-tblgen`, which Ubuntu does not package, so the project builds one for the host. `build-llvm.py` learned clang's ways of declaring libraries (`add_clang_library`, `clang_tablegen(...)`, about 90 jobs) and writes the `main` that CMake would generate for a `GENERATE_DRIVER` tool.

**A program knows its name and its file.** Until entry 075 a C program's `argv[0]` was the placeholder word `program`, and LLVM's `getMainExecutable` returned nothing. Now the shell tells init the program's file as a path from the root, init passes it on the program's arguments channel, and the C library keeps it:

`libc/src/lib.rs:205-213`
```rust
/// The program's own file - "/clang" - or null: what a program on Linux
/// learns from /proc/self/exe. LLVM's sys::fs::getMainExecutable asks
/// (ports/llvm/llvm/lib/Support/Unix/Path.inc), and with it clang finds
/// the headers it brings (/lib/clang/23/include beside /clang). Not part
/// of any standard: declared where it is used.
#[no_mangle]
pub extern "C" fn __taaj_executable() -> *const c_char {
    EXECUTABLE.load(core::sync::atomic::Ordering::Relaxed)
}
```

`EXECUTABLE` is an **atomic** pointer (`AtomicPtr`): a value that can be read and written safely from several threads without a lock. `load(Ordering::Relaxed)` reads it; "relaxed" means no ordering with other memory is needed, because it is set once at start-up. This function is not `unsafe` to call: it only returns a pointer, and it is the C caller who must use it carefully.

The resource directory is a configuration value, `CLANG_RESOURCE_DIR=lib/clang/23` in `ports/llvm/taaj/clang-config.txt`: upstream's default, `../lib/clang/23` from clang's directory, came out wrong with clang at `/clang`, where the root has nothing above it.

**Several jobs in one process.** `clang -c a.c b.c` makes one job per file. Upstream starts a new process per job when there are several; when entry 075 was written, TheTaaJ's libc could not start one, so a patch ran the jobs one after another inside the one process. (Programs can start programs since entry 077, and with LLVM 23 clang "compiled and linked chello in one, starting ld.lld itself", per entry 340.)

**lld (entry 076)** is LLVM's linker. Only its ELF linker was imported (`include/`, `Common/`, `ELF/`, `tools/lld`). It runs as `/ld.lld`, chosen by its name, which works because `argv[0]` is now the real name. On AArch64, lld pulls in LLVM's `Memory::protectMappedMemory`, which calls `__clear_cache`, a compiler-runtime function that makes freshly written machine code safe to run. TheTaaJ never lets a program make memory executable, so it is a no-op with the reason written beside it:

`libc/c/mmap.c:517-528`
```c
/* __clear_cache(start, end): makes code just written to memory safe to
 * run - on AArch64 the instruction cache must be told. Normally the
 * compiler's runtime library has it; LLVM calls it after changing a
 * mapping's protection (sys::Memory::protectMappedMemory). On TheTaaJ a
 * program cannot make memory executable (PROT_EXEC is refused above),
 * so no code it writes is ever run, and there is nothing to make safe.
 * Only the kernel loads code, and it keeps the caches right itself. */
void __clear_cache(void *start, void *end)
{
    (void)start;
    (void)end;
}
```

**The check.** On TheTaaJ, clang compiles TheTaaJ's eleven C programs with the build's own flags (read from a **response file**, `@cflags`, because a long command line is what response files are for), and lld links them with the build's linker flags. The objects must be byte for byte the host clang's, and the programs byte for byte the build's own (`build/c/*`). The test passes `-fno-ident` to both compilers so the `.comment` section does not name the vendor ("TheTaaJ clang version 23.1.5" against the host's).

```
 TheTaaJ:  clang @cflags -c @sources                 eleven objects
           ld.lld @ldflags chello.o lib/libc.a -o bin/chello      x 11
           bin/chello one two                         "Hello from C", ...
 host:     cmp bin/chello build/c/chello              identical, all eleven
```

(From entry 076.)

One finding of entry 076 repeats the file-name lesson: `clib.c` uses `assert`, which writes the source file's name into the program. With the sources at `/src/clib.c` it was the one program of eleven that differed. They now sit at `/libc/programs/*.c`, the names the build compiles them by.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a program learns its file | A second message on the arguments channel, from init | A new start-up handle: every count of handles would change. The name first among the arguments: every Rust program reads `taaj::arguments()` as the words after the name |
| `argv[0]` | The name as typed (`llc`) | The file (`/llc`): the host's programs say `llc: error`, because that is what was typed |
| Where clang finds its headers | `CLANG_RESOURCE_DIR`, a configuration value | Upstream's relative default: with clang at `/clang` it came out right only in the root |
| The vendor string | "TheTaaJ clang version ..." and `-fno-ident` in the test | "Ubuntu clang ...", to make `.comment` match: a false statement |
| Which of lld | The ELF linker only | All five: three need more of LLVM, and TheTaaJ has no use for them |
| `__clear_cache` | A no-op, because no program can make memory executable | Real cache maintenance: the kernel would have to allow it at EL0, for memory that can never hold code |
| What the link test compares | The linked programs with the build's own | With programs the host's ld.lld links in the test: the build's are the ones that ship |

(From entries 075 and 076.)

### See it work

On the llvm disk (`make llvm-put`, then `make run64 RUN_DISK=build/llvm-disk.img`), entry 340's testing note:

| Type | You should see |
|---|---|
| `clang --version` | `TheTaaJ clang version 23.1.5`, `Target: x86_64-unknown-taaj` |
| `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o chello3` | nothing; then `chello3` says hello |

`make clang64-test` types, among others, `time with files clang @cflags -c @sources`, `with files clang @cflags -S libc/programs/cwords.c -o cwords.s`, `with files ld.lld @ldflags chello.o lib/libc.a -o bin/chello` (for each program) and `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o bin/chello2`. It ends with:

```
clang on TheTaaJ (x86_64) wrote, byte for byte as the host's: ...
ld.lld on TheTaaJ (x86_64) linked, byte for byte as the build's own programs: ...
clang on TheTaaJ (x86_64) compiled and linked chello in one, starting ld.lld itself: the build's chello, byte for byte
```

### Read more

- [075 clang on taaj](../docs/journal/075-clang-on-taaj.md)
- [076 lld on taaj](../docs/journal/076-lld-on-taaj.md)

---

## 9. Libraries and tools for building there: zlib, NASM, patch

### The idea

A system that builds itself needs more than compilers. It needs the **libraries** its programs use, installed where its compilers look; the **assemblers** its low-level code is written for; and a way to **apply changes** that come from elsewhere.

**Installing a library** on Unix means two things: the header in the include directory (`/usr/include`), and the archive in the library directory (`/usr/lib`), so a program needs only `#include <zlib.h>` and `-lz`. A library's header may need **configuring**: zlib's `zconf.h` has a line that its `./configure` script changes, and a header that needs a command-line flag to be right is a trap.

**Porting a program with a `configure` script** (the GNU autotools convention) usually means running the script on the target: it probes the C library and writes `config.h`. When that cannot be done, the answers can be written by hand.

**diff and patch**: `diff` describes how two files differ, as **hunks** (blocks of kept, removed and added lines with some context). `patch` applies those hunks to a file. A good `patch` tolerates a file that has moved a little: it looks for each hunk at an **offset** from where the diff says, and with **fuzz** it ignores one or two context lines that no longer match. A hunk that fits nowhere is written to a **reject** file.

### An analogy

Installing zlib is shelving a reference book where every reader looks for it, rather than in one reader's bag. A hand-written `config.h` is a customs declaration filled in by hand: a list of claims ("this C library has `strlcpy`") that the compiler checks at the border. `patch` is a proof-reader applying corrections marked against an older printing: if the page numbers moved, they find the paragraph a few lines further on. Unlike a person, `patch` will not guess beyond the fuzz it is allowed.

### How TheTaaJ does it

**zlib (entry 333).** zlib had been built for TheTaaJ for host-built programs only. `tools/put-zlib.sh` now installs it as zlib's own `install` target would: `/lib/libz.a` and `/include/zlib.h`, plus `zconf.h` configured as `./configure` does, with the `HAVE_UNISTD_H` test set to 1 (the library is compiled with `-DZ_HAVE_UNISTD_H`, so `z_off_t` is `off_t` on both sides):

`tools/put-zlib.sh:30-39`
```sh
CONFIGURED='#if HAVE_UNISTD_H-0     /\* may be set to #if 1 by ./configure \*/'

# headers DIR: zlib.h and the configured zconf.h, written into DIR.
headers() {
    [ "$(grep -c "^$CONFIGURED\$" "$ZLIB/zconf.h")" -eq 1 ] \
        || { echo "put-zlib: zconf.h's HAVE_UNISTD_H line is not there once: a newer zlib? (ports/zlib/zconf.h)" >&2; exit 1; }
    cp "$ZLIB/zlib.h" "$1/zlib.h"
    sed "s|^$CONFIGURED\$|#if 1     /* set to #if 1 as ./configure does (tools/put-zlib.sh): the library is built so */|" \
        "$ZLIB/zconf.h" > "$1/zconf.h"
}
```

The check is a program compiled on TheTaaJ by tcc, `zhello`, which compresses and uncompresses 2,000 bytes and writes `hello.gz`:

`kernel/kernel64/scripts/tcc-test.sh:144-164`
```c
int main(void)
{
    for (int i = 0; i < TIMES; i++)
        memcpy(text + i * (sizeof line - 1), line, sizeof line - 1);
    uLongf size = sizeof packed, length = sizeof back;
    if (compress2((Bytef *)packed, &size, (const Bytef *)text, sizeof text, 9) != Z_OK)
        return failed("compress2");
    if (uncompress((Bytef *)back, &length, (const Bytef *)packed, size) != Z_OK || length != sizeof text
        || memcmp(back, text, sizeof text))
        return failed("uncompress did not give back what was compressed");
    gzFile out = gzopen("hello.gz", "wb9");
    if (!out || gzwrite(out, text, sizeof text) != (int)sizeof text || gzclose(out) != Z_OK)
        return failed("hello.gz not written");
    memset(back, 0, sizeof back);
    gzFile in = gzopen("hello.gz", "rb");
    if (!in || gzread(in, back, sizeof back) != (int)sizeof text || gzclose(in) != Z_OK || memcmp(back, text, sizeof text))
        return failed("hello.gz did not read back as written");
    printf("zhello: zlib %s, %u bytes in %lu and back, crc32 %08lx; hello.gz written and read back\n",
           zlibVersion(), (unsigned)sizeof text, (unsigned long)size, crc32(0L, (const Bytef *)text, sizeof text));
    return 0;
}
```

On the host, Python's `gzip` reads `hello.gz` off the disk and must find the expected text and `crc32`. That second reader is what caught a bug in the first version of the test: it copied 41 bytes for a 40-byte line, so a NUL went into the text, and zlib on TheTaaJ round-tripped the wrong text perfectly. "A test that reads back its own output proves very little" (entry 333).

**NASM (entry 334).** The BIOS loader is written for NASM. `ports/nasm` is NASM 3.01, the release's C as it is, including the files the release generates with Perl, so only a C compiler is needed. Its `config.h` is written by hand, naming only what both TheTaaJ's C library and the host's have:

`ports/nasm/config/config.h:1-18`
```c
/*
 * config/config.h - NASM's configuration, written by hand for TheTaaJ
 * (J23); what nasm's ./configure would find, without running it.
 *
 * One file for every build of this port: TheTaaJ's, x86_64 and AArch64
 * (clang, against TheTaaJ's C library, libc/include), and the host's
 * (tools/build-nasm.sh's own nasm, against the host's C library, which
 * the test compares TheTaaJ's output with). So it names only what both
 * C libraries have - C11 and the POSIX calls TheTaaJ's libc declares -
 * and what clang and gcc both do. Anything else is left out, and NASM
 * then uses its own (stdlib/, nasmlib/): mmap (NASM reads a file
 * whole when it cannot map it), canonicalize_file_name, strlcpy,
 * strrchrnul, mempcpy.
 *
 * The byte order is not here: include/compiler.h takes it from the
 * compiler (__BYTE_ORDER__); both CPUs are little-endian.
 * zlib is ports/zlib's (ZLIB_CFLAGS), not NASM's own copy.
 */
```

`tools/build-nasm.sh` builds `nasm` and `ndisasm` for x86_64, AArch64 and the host (`make nasm64`, `nasm-aarch64`, `nasm-host`), with `-Werror` kept. Running NASM found real gaps: `time_t` belongs in `sys/types.h` too, `FILENAME_MAX` and `FOPEN_MAX` were missing from `stdio.h`, and `fopen` refused NASM's mode `"rt"` (glibc and musl accept `t`, `m` and `e`). And nasm could not write its output at first: a program is given files only by its manifest or `with files`, and nasm had no manifest. It has one now, like tcc's.

The test assembles the real BIOS loader's sources on TheTaaJ, with the loader Makefiles' own command lines (`stage1.bin` and its listing, `mbr.bin`, `diskboot.bin`, `stage2.o`, `longmode.o`, and `mbr.bin` taken apart by ndisasm). On AArch64 this is an x86 assembler running on an Arm machine. All seven files must match the host-built NASM's, except five lines of the listing that show NASM's clock macros (`__?TIME?__` and `__?POSIX_TIME?__`), which the test leaves out of the comparison.

**patch (entry 335).** `libc/programs/patch.c` is POSIX's `patch`, in C. It reads all three forms of diff (unified, context, and POSIX's default `3c3`) into one representation, so the applier does not care which form it was:

`libc/programs/patch.c:56-76`
```c
/* A line: its bytes, without the new line, and whether one ended it. */
struct line {
    char *text;
    size_t length;
    int newline;
};

struct lines {
    struct line *at;
    long count, room;
};

/* A hunk, as one list of lines each kept (' '), removed ('-') or added
 * ('+'), whatever form the patch was in. */
struct hunk {
    long old_start, old_count, new_start, new_count;
    char *ops;
    struct line *lines;
    long count, room;
    char *tail; /* after the second "@@" of a unified header: the function's name */
};
```

It supports offsets, fuzz (`-F N`), rejects, `-p N`, `-R`, `-N`, `-o`, `-b` and "\ No newline at end of file". On the host, `make tools-check` runs 43 cases against GNU patch 2.8, comparing output, exit status and every file (patched, rejects, new and removed), built with AddressSanitizer and UndefinedBehaviorSanitizer.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| zconf.h on the disk | Configured as `./configure` does | Unchanged, with every program told `-DZ_HAVE_UNISTD_H`: a header that needs a flag to be right is a trap |
| Where zlib goes | `/lib` and `/include`, where tcc and clang already look | A `/usr/lib` or a per-library directory: TheTaaJ's disks have one library place |
| The zlib check | The gzip file read by the host's zlib; the binary compared with the cross compiler's | Only "it links": a mismatched header still links, and a broken deflate still reads back its own output |
| NASM's configuration | `config.h` by hand, each line something both C libraries have | Running `configure` against TheTaaJ's libc: a downloaded script run on the machine, and answers that change with whatever the host has |
| What NASM is compared with | The same NASM sources built for the host | The host's `/usr/bin/nasm`: a machine with another version would fail for a reason that is not TheTaaJ's |
| `-Werror` for NASM | Kept, with NASM's own two warnings named | `-w`: it would hide a function the C library does not declare, which is what a port must find |
| patch held to | GNU patch: same output, status and files | POSIX alone: it leaves messages and fuzz open, and every script and person knows GNU's |
| One form inside patch | Every form read into kept/removed/added lines | Three appliers: three sets of bugs |
| A `git`-like tool | Not now | Nothing on TheTaaJ needs one yet; `diff` and `patch` carry changes both ways |

(From entries 333, 334 and 335.)

### See it work

At TheTaaJ's shell, after `make run64`:

| Type | You should see |
|---|---|
| `ls /lib` | `libz.a` beside `libc.a` (entry 333) |
| `nasm -v` | `NASM version 3.01 compiled on ...` (entry 334) |
| `write a.txt one`, `write b.txt two`, `with readonly diff -u a.txt b.txt > ab.diff` | `diff exited with code 1` (entry 335) |
| `with files patch -i ab.diff a.txt`, then `cat a.txt` | `patching file a.txt`, then `two` |

On the host: `make tcc64-test` prints `zhello: zlib 1.3.2, 2000 bytes in ... and back, crc32 ...; hello.gz written and read back`; `make nasm64-test` ends with `nasm on TheTaaJ (x86_64) assembled the BIOS loader: all 7 files byte for byte as on the host (...)`; `make tools-check` runs patch's cases against GNU's.

### Read more

- [333 ports zlib](../docs/journal/333-ports-zlib.md)
- [334 ports nasm](../docs/journal/334-ports-nasm.md)
- [335 ports patch](../docs/journal/335-ports-patch.md)

---

## 10. Rust's std on TheTaaJ

### The idea

Rust's standard library comes in layers:

- **`core`**: what needs no operating system at all (integers, slices, `Option`, `Result`, formatting traits). Every Rust program has it.
- **`alloc`**: what needs a heap allocator (`Box`, `Vec`, `String`).
- **`std`**: what needs an operating system (files, threads, `process::Command`, time, the environment).

A program declares `#![no_std]` to use only `core` (and maybe `alloc`). Until Era 9, every Rust program on TheTaaJ was `no_std`, written against TheTaaJ's own `taaj` crate. But rustc is an ordinary `std` program, and so is nearly every Rust program there is.

Rust names a platform with a **target triple** such as `x86_64-unknown-linux-gnu`: CPU, vendor, OS, environment. A **target specification** says everything rustc needs to know about it: the data layout, the linker, whether programs are static, the panic strategy, and two attributes code can test with `#[cfg(...)]`: `target_os` and `target_family`. For a Unix-like OS, `std` mostly works through the **`libc` crate**, a big set of Rust declarations of the C library's types, structures, constants and functions, one module per OS.

The danger in a `libc` module is **layout**: if Rust's idea of `struct stat` has one field at a different offset from the C library's, every `stat` call silently reads the wrong memory. There is no linker check for this, because a symbol has a name and an address but no type.

### An analogy

`std` over the C library is like a foreign visitor using an interpreter. `std` speaks Rust ("open this file"); the `libc` crate is the phrasebook; the C library does the work. If the phrasebook has one word wrong, the visitor asks for the wrong thing without knowing. TheTaaJ's answer is to write the phrasebook by asking the C library's own headers, and to check every entry at build time. The analogy stops where a human would notice a confused face; a program gets no such signal.

### How TheTaaJ does it

**Two targets.** `ports/rust/x86_64-unknown-taaj.json` and its AArch64 twin describe the targets for the pinned nightly that builds `std`:

`ports/rust/x86_64-unknown-taaj.json:1-31`
```json
{
  "arch": "x86_64",
  "cpu": "x86-64",
  "data-layout": "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128",
  "llvm-target": "x86_64-unknown-none-elf",
  "metadata": {
    "description": "TheTaaJ on x86_64 (J15): std over TheTaaJ's own C library",
    "host_tools": false,
    "std": true,
    "tier": 3
  },
  "os": "taaj",
  "target-family": ["unix"],
  "vendor": "unknown",
  "target-pointer-width": 64,
  "max-atomic-width": 64,
  "linker": "rust-lld",
  "linker-flavor": "gnu-lld",
  "executables": true,
  "dynamic-linking": false,
  "crt-static-default": true,
  "crt-static-respected": true,
  "position-independent-executables": false,
  "static-position-independent-executables": false,
  "relocation-model": "static",
  "has-thread-local": true,
  "disable-redzone": true,
  "panic-strategy": "unwind",
  "stack-probes": { "kind": "inline" },
  "pre-link-args": { "gnu-lld": ["-static", "-nostdlib", "--gc-sections"] }
}
```

`os: taaj` and family `unix` mean that code written `#[cfg(unix)]` works and code can single out TheTaaJ with `#[cfg(target_os = "taaj")]`. Programs are static and not position-independent, because the C half of `libc.a` is built `-fno-pic`. Floating point is the hardware's, as C programs have it. `panic-strategy` was `abort` in entry 336 and became `unwind` in entry 337 (section 11).

**The libc crate's module, written from the headers.** `tools/rust-libc-taaj.py` reads `ports/rust/libc-taaj.manifest` (one line per item: `type wchar_t`, `struct stat`, `opaque pthread_mutex_t`, `consts auto`, ...) and asks clang for everything, compiling with TheTaaJ's headers for each CPU. For structures it uses clang's record-layout dump:

`tools/rust-libc-taaj.py:141-166`
```python
def layouts(arch, records):
    """Each record's fields (name, C type, offset), size and alignment."""
    body = "".join(f"{r} __taaj_l{i};\n" for i, r in enumerate(records))
    out = compile_c(arch, body, ["-S", "-o", "/dev/null", "-Xclang", "-fdump-record-layouts"])
    result = {}
    for block in out.split("*** Dumping AST Record Layout")[1:]:
        lines = block.strip().splitlines()
        head = re.match(r"\s*0 \| (.+)$", lines[0])
        if not head:
            continue
        name = head.group(1).strip()
        fields = []
        size = align = None
        for line in lines[1:]:
            m = re.match(r"\s*(\d+) \|   (\S.*?) (\w+)$", line)
            if m:
                # Direct fields only: two spaces in; nested ones have more.
                fields.append((m.group(3), m.group(2), int(m.group(1))))
                continue
            s = re.search(r"\[sizeof=(\d+),(?: dsize=\d+,)? align=(\d+)", line)
            if s:
                size, align = int(s.group(1)), int(s.group(2))
                break
        if name not in result and size is not None:
            result[name] = (fields, size, align)
    return result
```

Then, for every structure it writes or checks, it writes **compile-time assertions** into the Rust module:

`tools/rust-libc-taaj.py:414-422`
```python
    for record in records:
        rust_name = "crate::" + record.removeprefix("struct ")
        for arch in ARCHES:
            fields, size, align = lay[arch][record]
            out.append(f"#[cfg(target_arch = \"{arch}\")]")
            checks_text = [f"core::mem::size_of::<{rust_name}>() == {size}", f"core::mem::align_of::<{rust_name}>() == {align}"]
            if record not in opaques and record.removeprefix("struct ") not in size_only:
                checks_text += [f"core::mem::offset_of!({rust_name}, {n}) == {off}" for n, _, off in fields]
            out.append("const _: () = assert!(" + " && ".join(checks_text) + ");")
```

The Rust it writes looks like `const _: () = assert!(core::mem::size_of::<crate::stat>() == N && ... );`. In Rust:

- `const _: () = ...;` is an unnamed constant. Its value is computed **at compile time**, so an `assert!` inside it that fails is a compile error, not a run-time panic.
- `core::mem::size_of::<T>()` and `align_of::<T>()` give a type's size and alignment; `offset_of!(T, field)` gives a field's byte offset. All three are compile-time constants.
- `#[cfg(target_arch = "x86_64")]` keeps the line only when compiling for that CPU, because the two CPUs can lay things out differently (`wchar_t`'s sign differs, for example).

So a layout that ever drifts from the headers is a build error of the crate, never memory read wrong. `consts auto` takes every `#define` the crate also knows (527 of them in entry 336). The same generator is used again for rustc (section 12).

**std, patched.** `ports/rust/std-taaj.patch` (14 files in entry 336) adds `std::os::taaj` and names TheTaaJ where std picks a system's way: `posix_spawn` (with `addchdir`) to start programs, because there is no `fork`; `getrandom`; `st_mtim`; `__errno_location`; processors counted by `sysconf`; the program's own file from `__taaj_executable`.

**Building it.** `tools/build-std.sh` (`make rust-std`) makes a copy of the pinned nightly toolchain in `host-tools/rust-taaj`, hard-linked so rustup's files are never written, patches std and the vendored libc crate, writes the generated module, and points std's workspace at it. It does this again only when an input changed, by a stamp over all of them:

`tools/build-std.sh:43-48`
```sh
# The targets too: std is built for them, and a changed one (J16's panic
# strategy) must not find a std built for the old.
stamp=$(cat "$PORT/std-taaj.patch" "$PORT/libc-taaj.patch" "$PORT/libc-taaj.manifest" \
            "$PORT/x86_64-unknown-taaj.json" "$PORT/aarch64-unknown-taaj.json" \
            "$ROOT/tools/rust-libc-taaj.py" "$0" $(find "$ROOT/libc/include" -name '*.h' | sort) |
        sha256sum | cut -d' ' -f1)
```

Programs are built with `cargo -Zbuild-std` into a directory named by that stamp, because `-Zbuild-std` treats std's sources as fixed and does not notice them change (twice in entry 336 a changed std was linked against an old one).

**What the C library grew for std** (entry 336): `readv`/`writev`, `getsockopt`, `pthread_condattr_setclock` (so std's timed waits use the monotonic clock), `posix_memalign`, `posix_spawnattr_setflags`, `posix_spawn_file_actions_addchdir`, and honest refusals for what the system does not have (`setuid`, `setsid` and the like fail with `ENOSYS`).

**The unwinder is the C++ port's.** A Rust std program is linked as a C++ program is, with `user/cxx.ld` and `libunwind.a` made from the C++ port's libunwind objects. A first attempt put a two-function stand-in unwinder into `libc.a`; it was found by reading, before the C++ boots ran, that a C++ program throwing would then pull `_Unwind_Backtrace` from both places ("duplicate symbol"). One unwinder serves both languages.

```
  ports/rust/hello (rusthello)
     │  cargo -Zbuild-std=std,panic_unwind --target x86_64-unknown-taaj.json
     ▼
  std (patched) ── libc crate (module generated from libc/include, layouts asserted)
     │
     ▼  rust-lld -T user/cxx.ld
  libc.a  +  libunwind.a (the C++ port's)  ──►  rusthello, a static TheTaaJ program
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| std's backend | Over TheTaaJ's libc, a Unix like the others | Straight over system calls: std's Unix code is the most used and tested, and libc already exists |
| The libc crate's module | Written from the headers by a tool, every layout asserted | By hand: 2,000 lines where one wrong offset is memory read wrong, silently |
| Starting a program | `posix_spawn`, std's own path, with `addchdir` in libc | `fork`: TheTaaJ starts a program from its file, never by copying one; `fork` stays `ENOSYS` |
| Floating point | Hardware, as C programs | The bare-metal targets' soft-float: every float a library call, for no reason |
| Static, not PIE | `libc.a`'s C part is `-fno-pic` | Static PIE: the C library would have to be built PIC first |
| A capability std asks for that is not here | Named, and refused at run time with the right error | Left out, so std would not build; or pretended, so a program would think it had it |

(From entry 336.)

### See it work

On the host, `make std64-test` (and `aarch64-std-test`) builds `rusthello` (`make rusthello64`, which runs `make rust-std` first) and types `with programs rusthello` at TheTaaJ's shell. The test expects `[rusthello] 28 checks, all passed` and the child started with `Command` to exit with code 7, and ends with `x86_64: a Rust program with std - files, the environment, threads, time, a child process - on TheTaaJ`. At the shell, `rusthello where` prints the current directory, `/` (entry 336's testing note).

### Read more

- [336 std 1](../docs/journal/336-std-1.md)

---

## 11. Panics that unwind

### The idea

When Rust code **panics** (an `unwrap` on `None`, an index out of range, an explicit `panic!`), there are two possible **panic strategies**:

- **abort**: the program stops at once. Simple and small.
- **unwind**: the panic travels up the stack like a C++ exception, running the **destructors** (in Rust, `Drop` implementations) of every value on the way. It can be stopped with `std::panic::catch_unwind`, and a thread's panic becomes the `Err` of its `join`.

Unwinding is what lets a server survive one bad request, lets a thread report its panic to whoever joins it, and lets rustc catch its own panics to report an "internal compiler error". It uses exactly the same machinery as C++ exceptions: the `.eh_frame` tables, libunwind, and a personality routine (Rust's own, in std).

### An analogy

Abort is pulling the fire alarm and the whole building empties. Unwind is a supervisor walking back through the offices, switching off each machine (dropping each value) until reaching a manager who says "I'll handle this" (`catch_unwind`). Like any analogy of unwinding it fails at the edges: a real supervisor can skip an office, but unwinding must visit every frame in order, and a frame without tables stops it.

### How TheTaaJ does it

The change is small because the hard parts already existed (entry 337):

- `panic-strategy: unwind` in both target files, and std built with `-Zbuild-std=std,panic_unwind`. std's `unwind` crate already uses libunwind for every Unix, and it is the C++ port's. No patch to std was needed.
- libunwind made thread-safe (section 6): its cache of tables is now under a `pthread_rwlock`. That race existed in every C++ program that threw on two threads, from the time programs got threads; it was never seen to fail, which is the trouble with races.
- The targets added to std's build stamp (the `build-std.sh` snippet in section 10), so std built for `abort` is not reused for `unwind`.

`rusthello` checks it. This is real Rust, with several features a beginner meets here:

`ports/rust/hello/src/main.rs:156-180`
```rust
fn unwinding(c: &mut Checks) {
    // The panics below are on purpose: none of them printed.
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let caught = panic::catch_unwind(|| -> u32 { panic!("on purpose") });
    let message = caught.as_ref().err().and_then(|e| e.downcast_ref::<&str>().copied());
    c.check(message == Some("on purpose"), "a panic caught by catch_unwind, with its message");
    static DROPPED: AtomicU64 = AtomicU64::new(0);
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            DROPPED.fetch_add(1, Ordering::SeqCst);
        }
    }
    let _ = panic::catch_unwind(|| {
        let _outer = Guard;
        let inner = || {
            let _inner = Guard;
            panic!("through two frames")
        };
        inner();
    });
    c.check(DROPPED.load(Ordering::SeqCst) == 2, "the values on the way dropped as the panic passed");
    let joined = thread::spawn(|| -> u32 { panic!("in a thread") }).join();
    c.check(joined.is_err(), "a thread's panic is its join's error, and the program goes on");
```

- `c: &mut Checks` is a **mutable borrow**: the function may change the `Checks` counter, but does not own it; the caller gets it back.
- `|| -> u32 { ... }` is a **closure**, an anonymous function. `catch_unwind` runs it and returns `Ok(value)` or `Err(payload)` if it panicked.
- The **panic hook** is the function that prints the panic message. It is replaced by one that does nothing (`Box::new(|_| {})`; `Box` puts the closure on the heap), so the deliberate panics print nothing, and restored later.
- `downcast_ref::<&str>()` looks inside the panic payload, which can be any type, and asks "is it a `&str`?".
- `impl Drop for Guard` gives `Guard` a destructor. When the panic passes through the two closures, both `Guard`s are dropped, so the counter reaches 2. Ownership is what makes this automatic: each value has one owner, and when the owner's scope ends (normally or by unwinding), the value is dropped.
- `AtomicU64` with `fetch_add` is a counter safe to change from any thread.

The function goes on to catch 1,000 panics on four threads at once and to capture a backtrace with its frames. C++ got a matching check: four threads throw and catch 2,000 exceptions each, at once.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The unwinder | The C++ port's libunwind, with threads, for both languages | Rust's own vendored copy: a second unwinder in the same program, the clash entry 336 avoided |
| libunwind's lock | Its own `RWMutex`, over TheTaaJ's `pthread_rwlock` | A libunwind with no cache: every throw a linear search, and the race only hidden |
| Panic strategy | Unwind, as on every other Unix | Abort, with `catch_unwind` unsupported: rustc and much else rely on catching |
| The backtrace check | That it is captured and walks frames | Function names: programs are stripped (`-s`), so std prints `<unknown>` |

(From entry 337.)

### See it work

On the host, `make std64-test aarch64-std-test cxx64-test aarch64-cxx-test`. At TheTaaJ's shell, after putting rusthello on the run disk (entry 337's testing note):

| Type | You should see |
|---|---|
| `with programs rusthello` | `[rusthello] 28 checks, all passed` |
| `cxxlib` | `c++: N checks, all passed` (67 in entry 337; more since) |

### Read more

- [337 std 2](../docs/journal/337-std-2.md)

---

## 12. rustc on TheTaaJ

### The idea

rustc is built by Rust's own build system, **bootstrap**, driven by the script `x.py`. Rust's compiler is written in Rust, so it is built in **stages**:

- **stage 0** is a downloaded, already-built compiler (the "beta" or previous release);
- **stage 1** is the new compiler's source compiled by stage 0;
- **stage 2** is the source compiled again by stage 1.

To build a compiler that *runs on* another system, bootstrap is given a **host** triple: `--host x86_64-unknown-taaj` means "build a rustc whose own code runs on TheTaaJ". It still builds stages 0 and 1 on the build machine first, then uses them to cross-compile stage 2 for the new host.

rustc's code generator is LLVM, linked into it as libraries. Normally rustc is a small `rustc` binary plus `librustc_driver.so`, a 164 MB shared library. A system without a dynamic loader needs it as **one static program**.

**Byte-for-byte reproducibility** is harder for rustc than for a C compiler, because rustc records a lot about its run in the **crate metadata** (the part of an `.rlib` that other crates read): source paths, the working directory, a hash of the crate's identity, and inside LLVM bitcode the LLVM version and commit. Rust offers `--remap-path-prefix FROM=TO` to rewrite paths before they are recorded.

### An analogy

Building rustc for TheTaaJ is like printing a book in a new country using the original publisher's press. You take the publisher's own plates (the release tarball and `x.py`), add one page about the new country (the target), and print. Then you compare a page printed in the new country with one printed at the original press. Every difference so far was not a misprint but a page that faithfully recorded where and how it was printed: the street address of the press (working directory), the plate's serial number (LLVM's commit). The analogy fails in that a book's colophon is meant to differ; here every such detail must be made the same on purpose.

### How TheTaaJ does it

**One script, four steps.** `tools/build-rustc.sh x86_64` (run by `make rustc64`) unpacks the rustc 1.100.0 source release, checked by its SHA-256, into `host-tools/rustc-1.100.0`, applies TheTaaJ's changes from `ports/rustc`, and builds:

`tools/build-rustc.sh:51-64`
```sh
# rustc for x86_64 TheTaaJ (build-rustc.sh x86_64):
#   a. x.py builds Rust's LLVM for the host (the fork rustc 1.100.0 is
#      built with: what TheTaaJ's rustc writes must be what the host's
#      rustup 1.100.0 writes, byte for byte - R4), a stage 1 compiler
#      and std for x86_64-unknown-taaj;
#   b. tools/build-llvm.py builds the LLVM libraries rustc needs (the
#      host's llvm-config names them) for TheTaaJ, from the same fork,
#      as J14 builds LLVM - not CMake, which knows no TheTaaJ - and they
#      are laid out in build/x86_64-unknown-taaj/llvm, where rustc's
#      build looks for a cross-built LLVM (the host's paths, its triple
#      replaced);
#   c. taaj-lib/x86_64: TheTaaJ's libc.a, libc++.a and libunwind.a, and
#      the C++ linker script (user/cxx.ld), what rustc is linked with;
#   d. x.py builds the stage 2 compiler for x86_64-unknown-taaj.
```

Steps a and d are calls to `x.py`; step b is the same `build-llvm.py` as section 7, with `lib:NAME` arguments that build only libraries (71 of them), and with threads on:

`tools/build-rustc.sh:183-193`
```sh
# b. LLVM's libraries for TheTaaJ, where rustc's build looks for them.
CONFIG=build/x86_64-unknown-linux-gnu/llvm/bin/llvm-config
LIBRARIES=$("$CONFIG" --link-static --libs ipo bitreader bitwriter linker asmparser lto coverage instrumentation x86 aarch64 \
            | tr ' ' '\n' | sed -n 's/^-lLLVM/lib:/p')
echo "build-rustc: rustc's LLVM for $TARGET ($(echo "$LIBRARIES" | wc -l) libraries)..."
PATH=$HOST_LLVM/bin:$PATH LLVM_PROJECT=$DEST/src/llvm-project LLVM_VERSION_SUFFIX=$LLVM_VERSION_SUFFIX \
    LLVM_REVISION=$LLVM_REVISION LLVM_REPOSITORY=$LLVM_REPOSITORY LLVM_ENABLE_THREADS=1 LLVM_JOBS=$JOBS LLVM_TBLGEN=$DEST/build/x86_64-unknown-linux-gnu/llvm/bin/llvm-tblgen \
    LLVM_AR=$HOST_LLVM/bin/llvm-ar python3 "$ROOT/tools/build-llvm.py" x86_64 "$DEST/build/taaj-llvm/x86_64" \
    "--target=x86_64-unknown-none-elf -std=c++17 -O2 -fno-stack-protector -fno-pic -mno-red-zone -nostdlibinc -D__TAAJ__ -ffunction-sections -fdata-sections -fno-rtti -fno-exceptions -w -nostdinc++ -isystem $ROOT/build/cxx/x86_64/include/c++/v1 -isystem $ROOT/build/cxx/x86_64/include -isystem $ROOT/libc/include" \
    "--target=x86_64-unknown-none-elf -std=c11 -O2 -fno-stack-protector -fno-pic -mno-red-zone -nostdlibinc -isystem $ROOT/libc/include -w" \
    $LIBRARIES > build/taaj-step-b.log 2>&1 || { tail -30 build/taaj-step-b.log >&2; echo "build-rustc: LLVM for $TARGET did not build" >&2; exit 1; }
```

The host's `llvm-config` (from step a) names the libraries; `sed` turns each `-lLLVMX86CodeGen` into `lib:X86CodeGen`. Every warning but one stops the build: "dropping unsupported crate type dylib" is expected, because TheTaaJ has no dynamic libraries.

```
  rustc-1.100.0-src.tar.xz (SHA-256 checked)
     │  + ports/rustc/rustc-taaj.patch, llvm-taaj.patch, libc crate module
     ▼
  a. x.py: Rust's LLVM fork (host), stage 1 rustc (host), std for x86_64-unknown-taaj
  b. build-llvm.py: 71 LLVM libraries for TheTaaJ, with threads
  c. taaj-lib/x86_64: libc.a, libc++.a, libunwind.a, cxx.ld
  d. x.py --host x86_64-unknown-taaj: stage 2 rustc, one static program (178 MB)
     ▼
  host-tools/rustc-1.100.0/build/x86_64-unknown-taaj/stage2/bin/rustc
```

**TheTaaJ's changes to the release** (`ports/rustc/rustc-taaj.patch`, 45 files in entry 347). The targets themselves, as Rust code inside rustc:

`ports/rustc/rustc-taaj.patch:126-151`
```diff
+use crate::spec::{Cc, LinkerFlavor, Lld, Os, PanicStrategy, RelocModel, TargetOptions, cvs};
+
+pub(crate) fn opts() -> TargetOptions {
+    TargetOptions {
+        os: Os::Taaj,
+        families: cvs!["unix"],
+        linker: Some("rust-lld".into()),
+        linker_flavor: LinkerFlavor::Gnu(Cc::No, Lld::Yes),
+        executables: true,
+        dynamic_linking: false,
+        crt_static_default: true,
+        crt_static_respected: true,
+        position_independent_executables: false,
+        static_position_independent_executables: false,
+        relocation_model: RelocModel::Static,
+        has_thread_local: true,
+        panic_strategy: PanicStrategy::Unwind,
+        // Given for the plain GNU flavor: rustc gives the same to its lld
+        // twin, the flavor above (add_link_args_iter).
+        pre_link_args: TargetOptions::link_args(
+            LinkerFlavor::Gnu(Cc::No, Lld::No),
+            &["-static", "-nostdlib", "--gc-sections"],
+        ),
+        ..Default::default()
+    }
+}
```

This is a diff (each added line starts with `+`) adding `compiler/rustc_target/src/spec/base/taaj.rs`. It builds a **struct literal**: `TargetOptions { field: value, ... }`. `..Default::default()` is **struct update syntax**: "every field not named here takes its default value". `Some(...)` wraps a value in an `Option`. The settings are the same as the JSON target of section 10, now compiled into rustc.

rustc as one program: `rustc_driver` becomes an rlib as well as a dylib, so a target without dynamic libraries links it in:

`ports/rustc/rustc-taaj.patch:42-47`
```diff
 [lib]
-crate-type = ["dylib"]
+# TheTaaJ (J21): an rlib too - a target without dynamic libraries (TheTaaJ:
+# rustc as one static program, as R0 measured) drops the dylib and links
+# this; elsewhere rustc goes on linking the dylib.
+crate-type = ["dylib", "rlib"]
```

rustc finds its **sysroot** (the directory holding `lib/rustlib/...`) from the library its code lives in, using `dladdr`. On TheTaaJ that library is the program itself:

`ports/rustc/rustc-taaj.patch:90-96`
```diff
+/// TheTaaJ (J21): rustc is one static program there (no shared
+/// libraries, no dladdr), so the "library" any of its functions is in is
+/// the program's own file.
+#[cfg(target_os = "taaj")]
+pub unsafe fn dll_path(_function: *mut std::ffi::c_void) -> Result<PathBuf, String> {
+    std::env::current_exe().map_err(|e| format!("the program's own file: {e}"))
+}
```

`current_exe()` on TheTaaJ is std's patched version, which calls the C library's `__taaj_executable` (section 8). `map_err` turns the error type into a `String`. The rest of the patch: std's TheTaaJ changes, libunwind linked by the unwind crate, bootstrap told about the new target (no rpath, libc++ rather than libstdc++, lld as linker), and six vendored crates given a `taaj` case (getrandom 0.2, 0.3 and 0.4, tempfile, libloading, ctrlc). The libc crate is the one std uses, its module generated by the same `tools/rust-libc-taaj.py`.

**Byte for byte with rustup's rustc.** The test compiles TheTaaJ's own `taajfs` crate (core and alloc only) for `x86_64-unknown-none` at `-C opt-level=3`, on TheTaaJ, against the release's own `core`, `alloc` and `compiler_builtins`, and compares the `.rlib` with what rustup's rustc 1.100.0 writes on the host. Each mismatch on the way was rustc faithfully recording something that differed:

- **The working directory.** Every object matched, but the metadata did not: the host's held its working directory once per source file, while TheTaaJ's shell runs programs in `/`. The host now compiles from `/` too.
- **A remapped path.** rustc records a remapped path as remapped and hashes it so. The host remapped its paths to `/src/taajfs` and TheTaaJ did not. Now both do (on TheTaaJ the remap is `/src/taajfs=/src/taajfs`, which changes nothing but the recording).
- **LLVM's version and commit.** In each bitcode module's symbol table, LLVM writes its version and commit. The release's is `23.1.5-rust-1.100.0-stable` and rust-lang/llvm-project's commit, which the source tarball does not record. LLVM's CMake had found TheTaaJ's own git checkout around the unpacked tree. Both builds are now told the release's values:

`tools/build-rustc.sh:97-104`
```sh
# The commit of rust-lang/llvm-project that is the release's src/llvm-project
# (rust-lang/rust 1.100.0's submodule; the release's tarball does not say
# it). LLVM writes it, after its version, into what it makes (a bitcode
# module's symbol table): rustup's rustc 1.100.0 says this one, and rustc
# for TheTaaJ must say the same to give the same bytes.
LLVM_REVISION=0a5579eb649d3634a9c30ac873300cc2944fa070
LLVM_REPOSITORY=https://github.com/rust-lang/llvm-project.git
LLVM_VERSION_SUFFIX=-rust-$VERSION-stable
```

  and in `bootstrap.toml`:

`ports/rustc/bootstrap.toml:27-31`
```toml
# The fork's commit, as the release's LLVM was built from a checkout of
# it: LLVM writes it into what it makes (tools/build-rustc.sh says why).
# Without it, LLVM's CMake takes the commit of whatever git checkout the
# unpacked source is in - TheTaaJ's.
build-config = { LLVM_FORCE_VC_REVISION = "@LLVM_REVISION@", LLVM_FORCE_VC_REPOSITORY = "@LLVM_REPOSITORY@" }
```

- **rust-src** (entry 348, next section): with the `rust-src` component installed, the host's rustc writes local paths into inlined panic locations. The test maps them back.

The host side of the test, with all of this pinned:

`kernel/kernel64/scripts/rustc-test.sh:67-70`
```sh
(cd / && $REF_RUSTC $FLAGS --remap-path-prefix="$ROOT/taajfs/src=/src/taajfs" \
    --remap-path-prefix="$SYSROOT/lib/rustlib/src/rust=/rustc/$COMMIT" -o "$WORK/host/libtaajfs.rlib" "$ROOT/taajfs/src/lib.rs") \
    || fail "the host's rustc did not compile taajfs"
$REF_RUSTC -vV | sed 's/^host: .*/host: x86_64-unknown-taaj/' > "$WORK/host/version"
```

**Threads in rustc's LLVM.** The first compile on TheTaaJ panicked: "LLVM compiled without support for threads". TheTaaJ's clang and llc are built single-threaded on purpose (`LLVM_ENABLE_THREADS=0`), but rustc runs LLVM on its own threads. rustc's LLVM is built with threads (`LLVM_ENABLE_THREADS=1` in step b), and it worked at once on TheTaaJ's pthreads.

**Three bugs only a fresh checkout showed** (the rule since entry 340: build toolchain branches from a fresh tree): rustc's `build/` did not exist when the first log was written; a caller's `HOST_CXX` mixed clang and gcc (the script now clears the compiler variables); and `make host-llvm cxx64` in one make built libc++ with clang 18.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which rustc | The release, built by its own `x.py` | A rustc of the project's own build scripts: x.py knows the thousand details that make its output the release's |
| What to compare with | rustup's rustc 1.100.0, the official build | The project's own stage 1 on the host: a mistake in the build would be in both |
| rustc's LLVM for TheTaaJ | `tools/build-llvm.py`, libraries only | LLVM's CMake: it does not know TheTaaJ, and the port already builds the same LLVM without it |
| Threads in rustc's LLVM | On, for rustc's build only | Off, as TheTaaJ's clang and llc: rustc refuses an LLVM without threads |
| The release's tree | Unpacked under `host-tools/`, made again when an input changes (a stamp) | Kept in the repository: 4.5 GB |
| rustc as one program | `rustc_driver` as an rlib too, linked statically | A dynamic loader for `librustc_driver.so`: R0 showed it is not needed |

(From entry 347 and `docs/era-9-rustc.md`.)

### See it work

On the host:

```
rustup toolchain install 1.100.0 --target x86_64-unknown-none --profile minimal
make host-llvm cxx64          (separately; see above)
make rustc64-test
```

The first build of rustc takes about half an hour and 15 GB (the Makefile's comment; entry 347 measured about 25 minutes from nothing; the first build of Rust's LLVM for the host is "an hour or so" by the script's own message). `RUSTC_JOBS` sets how many jobs run at once, 4 unless said, after 24 parallel LLVM compiles ran the 15 GB WSL machine out of memory.

`rustc64-test` boots TheTaaJ with 2 GB and 2 CPUs and types:

```
rustc -vV
time with files rustc --edition 2021 --crate-type rlib --crate-name taajfs --target x86_64-unknown-none -C opt-level=3 --remap-path-prefix=/src/taajfs=/src/taajfs -o /out/libtaajfs.rlib /src/taajfs/lib.rs
```

It ends with a line of the form:

```
x86_64: rustc 1.100.0 on TheTaaJ - rustc -vV the host's; taajfs (N lines) compiled there for x86_64-unknown-none in T s, B bytes, the host's rustc's byte for byte
rustc64-test passed
```

Entry 347 measured 2.41 s on TheTaaJ (0.87 s on the host) for 11021 lines, giving 2340404 bytes.

### Read more

- [347 rustc 1](../docs/journal/347-rustc-1.md)
- [docs/era-9-rustc.md](../docs/era-9-rustc.md), R0 and R4

---

## 13. When the merge numbered upstream code

### The idea

A **port** keeps someone else's code in your tree. Two rules follow. First, the imported files must stay exactly as upstream released them, with your changes kept apart (as commits on top, or as a `.patch` file). Second, no tool of yours may rewrite them, because any automated edit of your own (search-and-replace, a formatter, a licence header) will sooner or later match something in code you did not write.

A **patch made by comparing** a modified copy with upstream is only as right as the copy: if the copy was damaged, the damage becomes part of the patch as if it were an intended change.

### An analogy

It is like a library stamping its own catalogue number onto every page that contains a certain word, and finding that the word also appears in donated books. The donated books are now defaced, and a list of "our changes to the donated books", made by comparing them with the originals, now lists the stamps as changes.

### How TheTaaJ does it

The project's merge script, `tools/merge-item.py`, gives a branch its journal number at merge by replacing a placeholder (three capital letters) on the lines the branch added. LLVM uses the same three letters as a field name in `utils/TableGen/X86ModRMFilters.h` (entry 348):

- **Entry 340** added all of LLVM 23.1.5 under `ports/llvm`. The merge numbered two lines of `X86ModRMFilters.h` (comparisons with the field became comparisons with 340) and a comment in an LLVM libc header. The field's declaration stayed, so it still compiled. But the X86 disassembler's tables, which TableGen writes from that file, now compared every ModRM field with 340. `llvm64-test` checks value types and intrinsics, not the disassembler, so nothing noticed.
- **Entry 347** made `ports/rustc/llvm-taaj.patch` by comparing `ports/llvm` with upstream. So the damage came into the patch as a fifth file, as if it were one of TheTaaJ's changes. Then the merge numbered the patch's own lines too, and the patch no longer applied to Rust's LLVM. `rustc64-test` failed on main for everyone.
- Why rustc-1's own night test passed: the number is given after a branch's night test, so the numbered tree is first tested by the next branch's night test (MaK-WSL's, in this case).

The fix restored the two files from LLVM 23.1.5's source, removed the `X86ModRMFilters.h` part from `llvm-taaj.patch` (it now changes four files: `ConvertUTF.h`, `ExponentialBackoff.h`, `ConvertUTFWrapper.cpp` and `Unix/Path.inc`), and made the merge script leave upstream code alone:

`tools/merge-item.py:111-119`
```python
# Code from elsewhere is never numbered: LLVM names a field with the
# placeholder's three letters (utils/TableGen/X86ModRMFilters.h), and
# numbering it broke ports/rustc/llvm-taaj.patch at rustc-1's merge - the
# patch no longer applied and rustc64-test failed on main (boot-4's night
# test, 2026-12-06); llvm-23b's merge had changed ports/llvm's copy the
# same way. A port's own files (ports/*/UPSTREAM, its journal) are
# written in TheTaaJ, but say nothing that is numbered at a merge.
def upstream(name):
    return name.startswith("ports/") or name.endswith((".patch", ".diff"))
```

**The second finding: rust-src.** With the patch applying again, MaK-WSL's `rustc64-test` still failed: TheTaaJ's rlib was 2340404 bytes, the host's 2340536. The difference was the `rust-src` component. With it installed, rustc writes the local path of core's sources (13 strings under `~/.rustup/toolchains/...`) into the panic locations of core's code inlined into taajfs. Without it, rustc writes the path the release's rlibs record, `/rustc/<commit>/library/...`, as TheTaaJ's rustc does. `rustc-test.sh` now maps `$SYSROOT/lib/rustlib/src/rust` to `/rustc/COMMIT` (the second `--remap-path-prefix` in the snippet of section 12). Without rust-src, the host's rlib is unchanged (same SHA-256).

### Why this way

Entry 348 has no decision table; the choices it made, and why (the reasons are its own):

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What the merge numbers | Nothing under `ports/`, no `.patch` or `.diff` | Numbering every added line: "a placeholder in code we copy from elsewhere is not ours to fill" |
| The damaged files | Copied again from LLVM 23.1.5's source, checked with `diff` | Editing the numbers back by hand: nothing would show the copy is upstream's again (inferred) |
| The host's rust-src paths | Mapped back to `/rustc/COMMIT` | Requiring a minimal rustup profile: the test would depend on how each machine installed rustup (inferred) |

### See it work

There is no separate test: the night test rebuilds TheTaaJ's LLVM and rustc when their inputs change, and runs `llvm64-test`, `clang64-test` and `rustc64-test` among the rest. Entry 348's checks were a `diff` of the two restored files against LLVM 23.1.5's source, and a dry run of `llvm-taaj.patch` against upstream that gives `ports/llvm`'s four files byte for byte.

### Read more

- [348 fix rustc patch](../docs/journal/348-fix-rustc-patch.md)

---

## 14. What is next

### The idea

Two things remain between "the compilers run there" and "the system builds itself":

- a **build driver** for Rust on TheTaaJ. On the host, TheTaaJ's Rust code is built by **cargo**, Rust's package manager and build tool. Cargo is big, and much of it is network code (curl, git, TLS) for downloading crates; TheTaaJ's own crates use no external crates;
- the **milestone build** itself: one `make` on TheTaaJ that builds the kernel, every program, both halves of the C library, both bootloaders and a bootable image, followed by booting that image and running the tests.

### An analogy

The workshop now has every tool; what is missing is the work order that says which tool to use on which part, in which order, and the final assembly of the product. The analogy holds as far as it goes: the work order (a Makefile) is something the workshop can write without new tools.

### How TheTaaJ does it

From `docs/era-9-rustc.md`, and the items as named in the journal:

- **R5, J22: a Makefile without cargo.** A Makefile that drives rustc directly, crate by crate in dependency order (`--crate-type`, `--extern`, `--edition`, and the same `-C` flags cargo passes), for all of TheTaaJ's crates and programs on both CPUs. It must also run on the host and produce the same bytes as cargo there, so the host checks the recipe every time it builds. There are no `build.rs` scripts left to turn into flags and rules: buildrs-1 moved user/'s, crypto's and the kernel's into cargo configuration, source and the Makefile. NASM, the other half of R5, is done (section 9).
- **R6, J25: the milestone.** `make` in `/src` on TheTaaJ builds the kernel for both CPUs, every Rust program and service, both halves of libc (so `/lib/libc-rust.o` no longer arrives ready-made), and both bootloaders, and writes the image with a small ISO 9660 writer of the project's own. The host boots that image and runs `make test64` against it. Then the system built on TheTaaJ builds TheTaaJ again, and the result must be the same bytes.
- **J110: LLVM 23 for AArch64**, which also brings back `aarch64-clang-test` and `aarch64-llvm-test` into `make test64` and allows rustc for `aarch64-unknown-taaj` (the target already exists in the patch).
- Smaller leftovers named in entry 347: a sysroot of TheTaaJ's own (the test uses the release's `core` and `alloc`), and `user/cxx.ld` not merging `.gcc_except_table.*`, which leaves rustc with 41219 sections (it runs, but the file is bigger than it needs to be).

Not in this era (`docs/era-9-rustc.md`): rustc compiling rustc on TheTaaJ, cargo on TheTaaJ, crates from crates.io, incremental compilation.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The build driver | A Makefile calling rustc, checked against cargo on the host | Porting cargo first: weeks for curl/git/TLS that nothing here needs |
| The image | An ISO writer of the project's own | Porting xorriso: large, and TheTaaJ uses one corner of it |
| Where std's backend sits | Over TheTaaJ's libc | Straight over system calls: std's Unix code is the most used and tested |

(From `docs/era-9-rustc.md`.)

### See it work

Nothing to run yet for J22 and J25: they are plans. What runs today is everything above, all of it in `make test64` (except the AArch64 LLVM boots, which run alone with `make aarch64-clang-test` and `make aarch64-llvm-test` until J110).

### Read more

- [docs/era-9-rustc.md](../docs/era-9-rustc.md)
- [347 rustc 1](../docs/journal/347-rustc-1.md), "Not done"

---

## Summary

- Self-hosting means a system builds its own software with tools running on it. TheTaaJ's check for every tool is strict: the same tool, same sources, same flags, on TheTaaJ and on the host, must write the same bytes.
- TCC was the first compiler: one C program that compiles, assembles and links. It runs on TheTaaJ as a new target OS (`__TAAJ__`, static only, no `-run` because of W^X), compiles TheTaaJ's C library and C programs from a script (`source /src/build`), and compiles itself into tcc2 and tcc3, which are the same file.
- The C half of the library is built there; the Rust half arrives ready-made as `/lib/libc-rust.o`. The C library stays inside what TCC can compile (`u128.h` for 128-bit arithmetic, no thread-locals, no atomics in its C files).
- make (pdpmake) builds incrementally using TaajFS change stamps instead of a clock; `/src/libc/c/Makefile` rebuilds only what changed, and its `install` target puts the results in place by rename.
- C++ needed libunwind, libc++abi and libc++, built without CMake, with unwind tables kept by `user/cxx.ld` and found between linker-script symbols. Headers are copied only when they change, so LLVM is not recompiled for nothing.
- `tools/build-llvm.py` builds LLVM, clang and lld without CMake, reading upstream's `CMakeLists.txt` for the source lists. The port is LLVM 23.1.5, the release rustc 1.100.0 uses, with a host LLVM 23 built by the project. AArch64's LLVM 23 is still to do (J110).
- clang and lld on TheTaaJ write the host's objects and the build's own programs byte for byte; to find their files, programs now learn their name (`argv[0]`) and their file (`__taaj_executable`).
- zlib is installed for programs compiled there; NASM assembles the BIOS loader there (even on AArch64); `patch` applies diffs, held to GNU patch.
- Rust's std runs over TheTaaJ's C library as a Unix (`target_os = "taaj"`), with the libc crate's module generated from the C headers and every layout asserted at compile time. Panics unwind through the same libunwind as C++.
- rustc 1.100.0 is built by its own `x.py` as one static program of 178 MB, and compiles `taajfs` on TheTaaJ byte for byte as rustup's rustc, once the working directory, path remapping, LLVM's version and commit, and rust-src paths were all pinned.
- A merge script that numbered a placeholder inside LLVM's code broke the rustc patch; the script now leaves `ports/` and patch files alone.
- Next: a Makefile that drives rustc without cargo (J22), and the milestone, TheTaaJ building TheTaaJ (J25).

## Glossary

- **Archive (`.a`)**: a bundle of object files; the linker takes from it only the members a program needs.
- **Bootstrap (compiler)**: building a compiler with an earlier compiler, then with itself; also the name of Rust's build system (`x.py`).
- **Byte for byte**: two files identical in every byte, checked with `cmp`.
- **Cross compiler**: a compiler that runs on one system (the host) and writes programs for another (the target).
- **Crate metadata**: what an `.rlib` records for other crates to read: types, paths, hashes.
- **`.eh_frame` / `.eh_frame_hdr`**: the unwind tables the compiler writes for each function, and the sorted index to them.
- **Fuzz (patch)**: how many outer context lines of a hunk may be ignored when it does not match exactly.
- **Generation (compiler)**: the compiler compiled by the previous generation; self-hosting means generations 2 and 3 are identical.
- **Hunk**: one block of a diff: kept, removed and added lines with their place.
- **Inference rule (make)**: a rule for any file of one suffix from another (`.c.o:`, `.c:`).
- **Install (atomic)**: copy beside the destination, then rename over it, so readers see old or new, never half.
- **`.init_array` / `.fini_array`**: arrays of constructor and destructor pointers run before `main` and at exit.
- **libc crate**: Rust's declarations of a C library's types, structures, constants and functions, one module per OS.
- **libunwind / libc++abi / libc++**: LLVM's unwinder, C++ language runtime, and C++ standard library.
- **LLVM IR**: LLVM's intermediate language between front ends (clang, rustc) and code generators.
- **Panic strategy**: what a Rust panic does: abort the program, or unwind the stack.
- **Personality routine**: the function the unwinder calls in each frame to ask whether it catches or has cleanups.
- **`PT_GNU_STACK`**: an ELF program header; on TheTaaJ its size field says how much stack a program wants.
- **Remap path prefix**: rustc's option to rewrite source paths before recording them.
- **Reproducible build**: a build that gives the same bytes from the same inputs.
- **Resource directory**: where clang keeps its own headers, found relative to its executable.
- **Response file (`@file`)**: a file whose contents are read as command-line arguments.
- **Self-hosting**: a system able to build its own software with tools running on it.
- **Stage (rustc)**: stage 0 is a downloaded compiler, stage 1 is built by it, stage 2 by stage 1.
- **Stamp (TaajFS)**: a file's commit generation, used as its modification time.
- **Sysroot**: the directory where a compiler finds its target libraries (`lib/rustlib/...` for rustc).
- **TableGen**: LLVM's language for describing machines; `llvm-tblgen` turns `.td` files into C++.
- **Target triple / target specification**: a platform's name (`x86_64-unknown-taaj`) and everything a compiler needs to know about it.
- **Unwinding**: walking back up the call stack after a throw or panic, running destructors, to a handler.
- **W^X**: write xor execute: a page may be writable or executable, never both.
