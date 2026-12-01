# Sealed memory, and programs that share their code with their file

*Journal entry #270 · J58 and J29, in one branch (`memory-2`), stacked on `ipc-1`. Written on TheJat-WSL/ci. J29 is Era 9's; entry 103 said why it waited for J58.*

## Why

A program started from the disk was in memory twice. The shell or `posix_spawn` read its file into a memory object, and the kernel then copied every page of it into fresh frames for the new process. For rustc's 182 MB, that is 364 MB at the moment it starts.

Entry 103 explained why the obvious fix was not safe. The kernel could map the object's frames straight into the process as its code. But the object was made and filled by someone else, and either of them might still hold a writable mapping or handle. Another program could then change this one's code while it runs. Every page on TheTaaJ is writable by someone or executable by someone, never both, and that would break the rule. What was missing was **sealing**: an object made read-only for good, checked by the kernel, before it shares its frames.

## What it is

### J58: sealed memory objects

- A new call, **`MEMORY_SEAL` (55)**. It makes a memory object read-only for good: from then on nobody maps it writable, whatever their handle's rights.
- The handle needs WRITE.
- It is refused (`AccessDenied`) while any writable mapping of the object exists, in any process.
- Only plain memory can be sealed (`InvalidArgument` otherwise). A device's memory, and DMA memory a device or the kernel may write, can change whatever the mappings say.
- Sealing a sealed object does nothing.
- For programs: `taaj::memory_seal`.

### J29: a program's read-only pages are its file's

- When the image a program is started from is sealed, its read-only pages are the object's own frames, not copies: its code, and its constants. Writable pages, and any page with zero-fill in it, are copied as before.
- The process holds the object while it lives, so the frames are not freed under it.
- `taaj::start` and libc's `posix_spawn` seal the image once the file service has filled it. The file service unmaps the object before it replies, so the seal is not refused.
- The shell's own path to start a program is in `shell.rs`, the desktop lane's file, so programs typed at the shell are still copied.

**The debugger.** It wrote straight into whatever frame a page maps. A breakpoint in a shared code page would have changed the sealed object, and so every program started from it. Now a debugger's write to a read-only page the program does not own first gives the program a copy of its own. In the mapping area (a memory object mapped read-only) the write is refused.

## How it works

The object counts its writable mappings in one word. The top bit is "sealed":

```rust
pub fn seal(&self) -> Result<(), Error> {
    if !self.sealable { return Err(Error::InvalidArgument); }
    match self.writers.compare_exchange(0, SEALED, AcqRel, Acquire) {
        Ok(_) | Err(SEALED) => Ok(()),
        Err(_) => Err(Error::AccessDenied),
    }
}

pub fn writable_mapped(&self) -> bool {
    self.writers.try_update(AcqRel, Acquire, |n| (n & SEALED == 0).then_some(n + 1)).is_ok()
}
```

A seal and a writable mapping cannot both pass their checks at once: each is one atomic step on the same word. A writable mapping's region holds an `ObjectMapping`, whose drop gives the count back. That covers an unmap, a failed map, and a process that ends with the mapping still there.

At load time a page of a read-only segment is shared when two things hold:

- the whole of it, as far as the segment goes, is the file's bytes (none of it zeroed);
- its file offset is on a page boundary, with the whole page inside the object.

The page is mapped without the OWNED flag, so tearing down the process's tables does not free it, and it is not charged to the new program: the object is charged already, to whoever made it. On AArch64 the instruction cache is told about a code page, as for a copied one.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who may seal | Anyone with WRITE, when no writable mapping exists | Sealing that downgrades existing writable mappings: it walks other processes' page tables, for a case nobody needs |
| Handles with WRITE after the seal | Left as they are; a writable mapping is refused at MEMORY_MAP | Revoking rights in every table that holds the object: the check at the one place a write could come from is enough |
| What can be sealed | Plain memory only | DMA memory: the device writes it whatever the CPU's mappings say |
| What is shared | Read-only pages that are all the file's | Writable pages copied on first write (copy-on-write): more machinery for the smaller part of most programs; a later step |
| Paging from the file service | Not yet: the whole file is still read once, by whoever starts the program | A pager protocol (page faults that wait for a user-space service): K88's |
| The debugger's breakpoints | A private copy of the page | Refusing to set breakpoints in shared code: a debugger that cannot break in code is no debugger |

## Bugs met

- **The breakpoint landed in the wrong place.** `debug64-test` failed on its first run: "forever did not stop at the breakpoint". The debugger's copy of a shared page copied from the translated address, which is in the middle of the page, not from its start. Then the int3 was written at the copy's first byte, not at the address's place in it. The program ran on past where the breakpoint should have been. Both now use the page's start and the address's offset in it.
- **`pages.c` did not compile.** I named the child's new function `used`, and the file already has a `used()` that says what the program holds. Both pages tests failed at the compiler. It is `write_used` now.

- **`fetch_update` is deprecated** on the pinned Rust in favour of `try_update`, which the first build warned about.
- **A lock guard shadowed** by the tables it guarded, so `drop(tables)` dropped a reference and the lock was still held for the shootdown that followed. The compiler warned; the guard has its own name now.

## How I checked it

- **`echoc`** (every boot), new checks from ring 3:
  - sealing is refused while the object is mapped writable, and through a handle without WRITE;
  - a second seal does nothing;
  - a sealed object cannot be mapped writable, can be mapped readable, and keeps its bytes.
- **`pages64-test`**: `pages` starts itself as a child through `posix_spawn`, which seals the file. The child, at the start of `main`, holds less than the parent started by the shell (which does not seal). The log line: `pages: held at the start of main: 1804 KiB started by the shell, 1592 KiB by posix_spawn`
- **`debug64-test`**: `debug` starts its target through `taaj::start`, which seals it now. Its breakpoint, its catch and its removal go through the copy.
- **Boot tests by hand, all passed:** `boot64-test`, `aarch64-test`, `smp64-test`, `kill64-test`, `bigmem64-test`, `fuzz64-test`, `pages64-test`, `aarch64-pages-test`, `debug64-test` (the last three after the two fixes above).
- The full `make test64` is for the night.

## Not done

- **The shell seals nothing.** Its path to start a program from the disk is `shell.rs`, the desktop lane's. One line there (`taaj::memory_seal(image)` after the read), when that lane agrees.
- **Writable pages copied on first write**, not at load.
- **Paging from the file itself** (the file not read whole first): needs K88's pager.
- **Shared code between two programs started from one file**: each start reads its own object today, so two `cc`s share nothing with each other. That is J90's (a shared libc) and K87's ground.

## What I learned

Sealing costs one word per object and a check at the one place a writable page could appear. The idea deserved its own step, as entry 103 said. Once it existed, J29 needed no new machinery: the copy simply isn't made.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot, `echoc`) | `[echoc] sealed memory: refused while writable, then never writable again` |
| `with programs pages` | `pages: held at the start of main: ... KiB started by the shell, ... KiB by posix_spawn` - the second smaller - and `pages: N checks, all passed` |

Automated: `make test64`.
