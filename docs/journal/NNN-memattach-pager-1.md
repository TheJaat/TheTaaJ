# memattach-pager-1 (K88): MEMORY_ATTACH needs PAGER on a file's shared object, as MEMORY_SUPPLY does

*Journal entry · TheJat-WSL, 2027-01-01. On main (fab70a843; TheKernel dfa23ac). TheKernel: kernel64/src/ipc.rs (`pager_in`, `memory_attach`), abi (MEMORY_ATTACH's and `rights::PAGER`'s docs only), scripts/pagerrestart-test.sh. TheTaaJ: user/src/bin/pagerrestart.rs, user/src/bin/escape.rs, docs/items/era-16.md (the K88 row). No call number, message or right changed.*

## Why

A reviewer found that MEMORY_ATTACH (call 110, k88-restart-1) asked only for WRITE on the object's handle. MEMORY_SUPPLY (`pager_of`) asks for WRITE and, on a FILE object (j79-shared-1), `rights::PAGER` too. The report: after the file service's pager dies, a program holding a file's shared object with WRITE could attach itself as its pager first, refuse the restarted service, and serve the file's pages.

## What was found

The hole was real, but narrower than reported.

- **Which handle.** The file service's `map_shared` gives a program that maps a file writable a handle to the file's shared object (`pager::FILE`) with READ, WRITE and TRANSFER. It never has PAGER. Only the file service's own handle has PAGER.
- **What the program could do.** Once fs ended (crashed, or `service kill fs`), the object's pager channel was closed, and MEMORY_ATTACH through that handle, with a channel of the program's own, was taken. From then on:
  - every other program's touch of a page not there was a FILL sent to that program. It cannot answer (MEMORY_SUPPLY still needs PAGER), and a live pager has no deadline, so the touch waited for good instead of failing after `pager::ORPHAN_WAIT_NS`;
  - reclaim (K89), which passes over an object with no pager, took its pages again. Every dirty page was sent to that program in a STORE and dropped, and nobody else could ever have those bytes again;
  - with no channel, it could also tell the kernel no pager will come, so every mapper's next missing page was a SIGBUS at once.
  
  That is a denial of service and a loss of other programs' written data, against the rule `rights::PAGER` states: a program given a handle to map the file can never act as its pager.
- **What it could not do.** It could not serve the file's pages: every MEMORY_SUPPLY op on a FILE object already needs PAGER. It could not refuse the restarted service either, because fs never takes FILE objects back: only clean objects (J29 part 2) go in its hold (`take_back_pagers`). No program holds WRITE on a clean object: fs hands them out with READ, DUPLICATE and TRANSFER (`given`), and an alias made by MEMORY_COMPOSE never has WRITE (`Rights::composed`).
- **The journal's argument** (entry 1477): "It needs WRITE, which a pager's handle has." That is true, but for FILE objects WRITE is not the pager's alone.

## What changed

- **The kernel.** `pager_of`'s check is now `pager_in`, taking a locked handle table. MEMORY_SUPPLY and MEMORY_ATTACH both use it: WRITE, and for a FILE object PAGER too, checked under one lock. A FILE object's handle without PAGER gets AccessDenied, with a channel or with none.
- **No legitimate caller changes.** The file service attaches only clean objects, whose pager handle (WRITE, DUPLICATE, TRANSFER) is checked exactly as before. A FILE object's maker holds ALL and PAGER. pagerrestart's own objects are plain paged ones. FILE objects are not kept in any hold, so no restarted service needs PAGER back from one.
- **abi.** MEMORY_ATTACH's doc says it needs PAGER on a FILE object. `rights::PAGER`'s doc names MEMORY_ATTACH.
- **Tests.**
  - pagerrestart's new `file_pager` makes a FILE object and a program's copy of its handle (READ, WRITE, TRANSFER), then closes the pager's end. The copy must be refused MEMORY_ATTACH with a channel, MEMORY_ATTACH with none, and MEMORY_SUPPLY, all AccessDenied. The maker's handle (PAGER) then attaches, a thread's touch of the copy's mapping asks it with its key, and its page is placed. scripts/pagerrestart-test.sh checks the line.
  - escape's children each make a FILE object of their own every round, and try the same three calls through a copy without PAGER. Any that works is an escape.

## Bugs

None found in this branch's own work. The hole above is the bug it fixes. The independent review (security explicit) was clean in its first round. Its nits were taken: two abi doc lines reflowed.

## Not done

- **Plain swap objects** (SWAP, not FILE) still need only WRITE for MEMORY_ATTACH and MEMORY_SUPPLY. A program that shares one writable lets the other holder attach itself once swapd has gone. That holder could already write every byte, and swapd keeps no pager handles in a hold (entry 1477's Not done), so this is left as it was. A right for swap pagers would be its own design.
- **aarch64-pagerrestart-test:** there is no make target. Run by hand, the script's timing check for a touch while fs is gone failed on TCG (see Tests). A target would need that check loosened, or /pagerlate told to touch sooner.

## Tests (only what ran)

- kernel64 host tests (`cargo test --lib`, capped): 1401 passed, 3 ignored. abi: 165 passed.
- pagerrestart64-test: passed, with the new line `pagerrestart: a file object's pager gone, a program's handle (WRITE, no PAGER) was refused MEMORY_ATTACH and MEMORY_SUPPLY; the pager's handle attached and gave the page`.
- escape64-test: passed, `20 sandboxed programs, 809274 probes, 0 escapes, 0 odd`.
- **The old check put back (mutant), both tests killed it:**
  - pagerrestart64-test failed: `a file object's pager gone, a program's handle (WRITE, no PAGER): MEMORY_ATTACH of a channel said Ok(()), not AccessDenied`;
  - escape64-test failed: `escape: ESCAPE seed 1: a file object's pager attached through a handle without PAGER - call 110(...) gave 0x0`, in every round.
- The fix back: paged64-test passed; boot64-test passed (with smp64-test before it).
- aarch64-escape-test: passed, `20 sandboxed programs, 809262 probes, 0 escapes, 0 odd`. aarch64-paged-test: passed.
- pagerrestart on AArch64, by hand (the script's aarch64 branch with a disk made as pagerrestart64-test's; make has no target for it): every pagerrestart line passed, the new one included, and fs said `2 given a new pager, 1 whose file's version is gone`. The script still failed one check of its own: `no touch came while fs was gone`. fs was back (log lines 416-428) before /pagerlate touched a page, so the kernel's `pager is gone` line for it never fell between the kill and fs back. That is the script's timing on TCG, not this change: the check is about when a touch comes, and MEMORY_ATTACH's rights do not touch it.

## Testing note

Nothing changes for a program that uses files normally. To see the check by hand:
- `pagerrestart` at the shell (its manifest gives it the files, init and init.services; it needs the test disk's /bin/pagedprog). It also kills and restarts fs. It prints the line above and ends with `paged programs ran on through a restart of their pager`.
- `with programs escape 4 4` should end with `0 escapes`.
- After `service kill fs`, programs that mapped a file shared (mmap MAP_SHARED) and touch a page not read yet should fail by SIGBUS after about 20 s. A wait for good there means something attached as the object's pager that should not have.
