# hibernate64-test: the resume wrote two words into a sleeping thread's stack (hib-fix-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-15. On `combined-m3-1` (c5655c29dc). Found while testing K135 step 3 (its control, without K135, failed too). The user's standing order for the night: develop, test each branch, push, no merges.*

## Bugs

1. **The resume path pushed onto a stack that, in the image, belongs to another thread.**
   - **Evidence:** `hibernate64-test` failed in boot 3 about 3 runs in 4 on `combined-m3-1`. The image is restored and the program that made it goes on. Then init restarts the drivers (`[init] resumed: stopped net`), and:
     ```
     *** CPU EXCEPTION 13: general protection fault
         rip 0xffffffff80109166 ...  rsp 0xffffd8000015fc20
         rax 0x8ed08e00000010b8 ... rdi 0xffffffff80100133 ... r15 0xffffffff8010012b
         in thread "user" (283)
         #0  <kernel64::ipc::Waitable>::ready+0x16
         #1  kernel64::threads::wait_any_until_ns+0x3e8
         #2  kernel64::ipc::wait_for+0x257
     ```
     - It was the same thread, the same stack slot (21) and the same values in every failure.
     - A thread asleep in a wait woke after the resume and read a pointer off its own stack. That pointer was a kernel code address.
     - What it read through it (`b8 10 00 00 00 8e d0 8e`) is `mov eax, 0x10; mov ss, eax; mov ds, eax`: the code at label `7:` of `context_resume`, the return address its far return pushes.
     - The rest of the stack page was intact: the backtrace walked cleanly.
   - **Cause:** `context_resume` (the image kernel's way back in, after a hibernation's restore and after an S3 wake) loads the image's CR3 first. It then reloads CS with a far return (suspend-3, 4f52cb7: `push CS; push 7f; retfq`), while RSP is still the stack of whoever jumped there. On a restore, that is the restoring boot's own kernel stack, the restore program's thread's slot. The two pushes go through the image's page tables, into whatever the image has at that address: here, slot 21, the stack of a thread blocked in `object_wait_until`. Whether that slot is in use in the image depends on how many threads the first boot had made and ended. pkg-rollback-1's pkgboot, one more short-lived program at each start, moved it onto a sleeping thread. Before that it happened to be a free slot, and the two words went nowhere that mattered.
   - **Fix (TheKernel, `arch/x86_64/hibernate.rs`):** `mov rsp, [r8]`, the saved stack pointer, before the far return. Below it is the saved thread's own unused stack (the kernel is built with no red zone), and `4: mov rsp, [r8]` loads the same value again after the MSRs.
   - **How it was found (and a wrong turn, recorded so it isn't repeated):**
     - A bisect with one run per point first blamed pkgboot's timed receive. A workaround built on that failed 3 of 4.
     - With 4 runs per point: `main` passed 5 of 5; `combined-m2-1` 5 of 5; `pkg-rollback-1` failed 2 of 4 (3 counting the first run); `pkg-rollback-1` with init not starting pkgboot passed 4 of 4.
     - So pkgboot was the trigger, not the cause. The pointer's target bytes then led to `context_resume`.
     - **A one-run bisect of a 3-in-4 failure proves nothing.**
   - **Proof** (KVM, MaK-WSL, one CPU as the test runs):
     - `hibernate64-test` on `combined-m3-1` with the fix: **6 of 6 passed**. Without it, the same tree: 5 of 7 failed (2 of 2, then 3 of 4 with an unrelated pkgboot change). At 1 in 4 passing, 6 in a row would be a 1-in-4,000 chance.
     - `suspend64-test` (the S3 wake goes through the same `context_resume`): passed, with 1 CPU and with 4.
     - Only x86-64 has hibernation; the other architectures have no such path.

## Testing note

- Automated: `hibernate64-test`, 4 or more runs per point, because it failed 3 runs in 4 (Bugs above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
