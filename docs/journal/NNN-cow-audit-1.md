# Copy-on-write audited for a Dirty COW (cow-audit-1)

*Journal entry #NNN · MaK-WSL, 2026-12-15. On `main` (40b3818e27). Asked by the user after cow-race-1: is that bug related to Dirty COW?*

## The question

Linux's Dirty COW (CVE-2016-5195, 2016) was a race in copy-on-write. A kernel-side write into a process's private read-only mapping (through `/proc/self/mem`) raced with `madvise(MADV_DONTNEED)`, which threw the private copy away. The retry found the file's own page and wrote into it. Any user could change files they could only read (`/etc/passwd`, setuid programs) and become root.

cow-race-1 was the opposite failure: a read during a copy was refused, and the program was killed. That fails closed. This entry checks the dangerous direction in TheTaaJ: every way a page shared with a file or an object could be written.

## What was checked

1. **The program's own writes** (`copy_on_write`, K87; private mappings, K201). The copy is made with the mappings lock held through it, and mapped writable only once it is the process's own frame. A write that finds the shared page read-only faults into that path; cow-race-1 makes a retry return only for a page writable *now*.
2. **The kernel writing for a system call** (`copy_to_user`, the futex and robust-list words: `with_user_pages`; `copy_between`, a message into a receiver). Each makes its copies first, then takes the locks and looks again, and writes only to a page mapped writable at that moment (`user_page` demands `WRITABLE`). A page swapped back to the shared one in between is refused (`BadAddress`), never written. Dirty COW's retry is exactly that case.
3. **The debugger's `WRITE`** (`debug_memory`: breakpoints). A page that is neither the process's own nor writable (the file's code, the zero page) gets a private copy first, and the bytes go into the copy. In the mapping area such a write is refused. The look, the copy and the write are under one hold of the page-tables lock, so no unmap comes between.
4. **`MEMORY_PROTECT`** (mprotect). It works only inside a `Reserved` mapping, whose pages are the process's own frames or the zero page. The zero page is kept read-only whatever is asked. A program's image pages are not `Reserved`, so they cannot be made writable in place.
5. **`MEMORY_DISCARD`** (as `MADV_DONTNEED`). It also works only on `Reserved` pages, which hold no shared frames. It cannot drop a copy of a file page and leave the file's page behind.
6. **Sealed objects** (J58) are mapped writable by nobody: `map_memory` refuses.

All of it rests on one invariant: **a frame shared with a file or an object is never mapped writable where the mapping is private.** All of the above keeps it.

## Bugs

1. **`map_memory` would have mapped a private mapping writable**, had it ever been asked to.
   - Evidence: `map_memory(object, writable, private)` built its flags with `WRITABLE` whenever `writable`. The paged branch took it off again for a private mapping; the plain branch (owned, plain memory) did not.
   - Cause: the system call `MEMORY_MAP` is the only caller, and it never asks for both (`PRIVATE` is `(false, true)`, needing only READ). So nothing reached it, but the function's own contract allowed it. Adding a "private, writable" mode, as POSIX's `MAP_PRIVATE` with `PROT_WRITE` is, would have mapped the object's frames writable: writes from a handle that may only read would land in the object every other process sees. That is Dirty COW's outcome.
   - Fix: `WRITABLE` only for `writable && !private`, in the flags both branches use, with the reason in a comment.
   - Proof: behaviour is unchanged for every caller today (`cargo check` of the kernel). Two tests already check the Dirty COW property itself: the escape fuzzer (`escape64-test`, `aarch64-escape-test`), where a sandboxed child maps the memory it was handed PRIVATE and writes it while its parent checks the object is unchanged; and clib (`boot64-test`), where a writable private file mapping is the program's own copy and the file and its other mappings keep what they had. RESULT.

## Not done

- No test asks `map_memory` for both, since no caller can. The private-mapping tests show the hardening changes nothing that is used.

## Testing note

- An audit: no test of its own. The Dirty COW property is checked by the escape fuzzer (`escape64-test`, `aarch64-escape-test`) and `cow-race-1`'s test, as "What was checked" says. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
