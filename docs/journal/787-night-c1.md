# night-c1: the branches behind the batches, combined and tested once

*Journal entry #787 · MaK-WSL and TheJat-WSL, 2026-12-13.*

## Why

After batches 9-19 went in together (entry 770), the branches waiting behind them are put into `main` the same way: combined in one version, one full test, and `main` becomes exactly the version that passed. Combining found what each branch alone could not show.

## What is in it

test-races-1, j95-flaky-1, k50-bigmem-1, coverage-skip-1, milestones-1, rows-1, netinfo-1, sigmask-thread-1, pipe-nonblock-1, sigwait-1, sh-jobs-2, cargo-2, rustc-aarch64-1, rustc-startup-1, cmake-2, cmake-3 (MaK-WSL merged these); the TaajFS and ext4 chain and the cryptography chain (TheJat-WSL).

Where two branches changed the same thing:

| What | How it is now |
|---|---|
| `_start` (lldb-1 and sigmask-thread-1) | It ends the call stack for debuggers, as lldb-1 made it, and passes the stack pointer it started with to `__taaj_c_start`, which counts the stack's end from it exactly |
| `__taaj_handlers_run` (locks-2 and sigmask-thread-1) | The calling thread's count: a handler on another thread does not end a lock's wait |
| `tools/build-rustc.sh` (its library check and rustc-aarch64-1) | One record for each CPU; `check-libs [ARCH]`; aarch64-rustc-test checks too |
| `tools/build-cmake.sh` (its lock and cmake-3) | The host's cmake is built while the lock is held, as both CPUs share it |

## Bugs

1. **The C library did not compile: `struct hostent` twice.** dns6-1 and cmake-2 each added it to `netdb.h`, in different places, so the merge had no conflict. dns6-1's stays. Every header is now known to compile alone and all together, in C and C++.
2. **`clib.c` had two functions named `big_byte`** (big reads' and rustc-startup-1's). The second is `mapped_byte`.
3. **clib hung in `boot64-test` and `imaged64-test`.**
   - Evidence: no check after the shells for descriptor 9; its main thread asleep in steps of 60 s.
   - Cause: `sigwait` of a set with no signal. `main`'s answered EINVAL; sigwait-1's waited for ever. `main`'s check of it (cargo-1) and sigwait-1 had never met.
   - Fix: EINVAL again, as nothing could end such a wait.
4. **The test disks were full.**
   - Evidence: `boot64-test`'s disk had 4024 of 4096 blocks in use at its end; clib's index, its 1 MiB file to map and its big file were refused.
   - Cause: every C program carries libc, which grew with these branches.
   - Fix: the test disks are 32 MiB (`TEST_DISK_BLOCKS` and the others that were under it).
5. **`kernel64-test`: the host's test of inet.c did not link** ("undefined reference to taaj___errno_location").
   - Cause: cmake-2 put net/if.h's functions, which set errno, in inet.c; dns6-1's test of that file had no errno to give.
   - Fix: the test has one, as the library's other host tests do, and checks the two lookups' ENXIO. Their names are in `host_names`, so the host's own are not replaced.

## Testing note

- `make test64` (the whole of it). For the bugs above: `make boot64-test imaged64-test`.
- init's stops of services in passing boots were looked into too (seven boots' logs, TheJat-WSL): each comes right after the test's own order to stall, so init's limits are not too strict.

## night-c1-fix-1 (TheJat-WSL, run c1)

- Evidence: `aarch64-netinfo-test` in run c1: "the defaults shown were not the lease's, the admin's, the lease's: dhcp 10.0.2.2|route default none|admin 10.0.2.3|dhcp 10.0.2.2|". The table had shown the three defaults it should, and the service had said each change; init stopped nothing.
- Cause: the kernel wrote "[net] IPv6: ... on the wire" just after the prompt ("taaj:/bin> [net] IPv6: ..."), so the echo of the next typed line, "route default none", landed alone on its line. netinfo-test.sh read the defaults with `^route +default ` and the table's order with `^route +`, and a typed route command matches both.
- Fix: both read only table lines, which always say how their network is reached: `^route +[^ ]+ +(by way of|straight on) `. The script's other matches either want a whole table line (`... on 0, admin$`) or a program's answer (`route: `, `ping: `), which no typed command gives. Checked over run c1's failed aarch64 log (new: dhcp 10.0.2.2|admin 10.0.2.3|dhcp 10.0.2.2|, the echo left out) and its passing x86_64 one (the same, the table's eight lines either way). TheKernel night-c1-fix-1 (on b8157afe8c).

## night-c1-fix-3 (TheJat-WSL, run c1)

- Evidence: `libmake64-test` in run c1: "make install did not exit with code 0"; on TheTaaJ, "cp: /bin/sh.new: the file system is full", after libc.a (3434572 bytes) and eleven programs (2004610 to 2186398 bytes each) were installed. The disk (libc-make-test.sh, 16384 blocks) had 13000 free at the start. init stopped nothing.
- Cause: libc grew, as expected. The x86_64 libc.a was 355 members, 2895922 bytes, in run 4 (night-b8-b19); it is 361 members, 3431008 bytes, at night-c1 (AArch64: 352 → 356 members, 3084216 → 3390836 bytes). The six new members are ML-KEM and ML-DSA (`mlkem-native*`, `mldsa-native*`, 405552 bytes together), and libc's one Rust object, now 1188344 bytes, calls them (`taaj_mldsa_verify` and the others are undefined in it). A program linked by clang and lld loses what it does not use (`--gc-sections`): chello is 158784 bytes and has none of them. tcc has no such step: a program that needs anything from the Rust object takes all of it, and with it the post-quantum code, so each program tcc builds on TheTaaJ is about 2 MiB. Twelve of them, built and then installed, no longer fit beside the two libraries. No regression: the growth is the crypto chain's, and only tcc's links carry it.
- Fix: the test's disk is 32768 blocks, 128 MiB, for both CPUs' libmake boots (the same script). TheKernel night-c1-fix-3 (on night-c1-fix-1).

## night-c1-fix-2 (MaK-WSL, run c1)

- Evidence: `intremap64-test` in run c1: `cat long` printed its 300 lines and "[process] 389 cat exited with code 0" was logged, but "[shell] ran" never came: the last line typed "did not run". The state dump had the shell blocked, every CPU idle and process 388 "forever" asleep, though its line had been stopped with Ctrl+C long before.
- It looked like a lost wake-up of the kernel's and was not. The shell was waiting for 388, the command before. From `service restart init` on, each "[shell] ran X" came before "[init] started X", and each Ctrl+C ended the process of the line before (386, then 387). The line before all that was `with programs askoff`, which had said "no answer from init".
- Cause: the shell's answers from init came back on the request channel, whose end every program given "init" shares. askoff (K28's test) reads there too. It gave up before its answer came: most likely it met the shell's own "ok" first - with a handle, for which it had no room, so its receive failed at once (BufferTooSmall; that askoff did not say which error, and the only other way is 5 s without init). init's answer to it came after, with nobody left to read it, and the shell took it for the answer to its next command. From there it was one answer behind, and waited for the process of the line before: unnoticed while that one had ended, for ever when it slept. A program given "init" could also have taken an answer, and the process handle in it, that was the shell's.
- Fix: the shell brings a channel of its own for each answer (`abi::init::REPLY`), as every other asker already did. An init that ends with the request in hand is then an error the shell says, not a wait for ever. init's log knew the shell by its having no REPLY; it is now told (`abi::init::SHELL`, a bit of the request's flags that is not a startup flag), so "started X for the shell" stays as the tests read it. askoff says which error it met.
- Checked from now on: askoff asks twice and reads one answer, so one is left on the shared channel in every boot that runs it, not one in many. The commands typed after it (`service restart init`, the `forever`s, `cat long`) then fail with a shell that reads there.

## night-c1-fix-4 (TheJat-WSL, run c1)

- Evidence: `aarch64-conformance-test` and `conformance64-test` in run c1, on the host before either booted: "put: no free blocks", "cannot put math_yn" / "cannot put math_sqrtf".
- Cause: 314 conformance programs build now (night-c1's pthread_atfork lets `regression_pthread_atfork-errno-clobber` build; run 4 built 313). Their files take 16144 blocks on AArch64 and 17224 on x86_64; a 64 MiB volume has 16379 free when it is made. In run 4 the disks started 10.8% (AArch64) and 4.4% (x86_64) free. The programs carry no post-quantum code (clang's `--gc-sections`); the growth is the test's own.
- Fix: conformance-test.sh's disk is 32768 blocks, 128 MiB (both CPUs). Checked on the host: every program of each CPU's list put on a new disk, with 16110 (AArch64) and 15023 (x86_64) blocks left. TheKernel night-c1-fix-4.
- The other disks the tests make, from how full TaajFS found each when it mounted it (run c1's logs; run 4's for the parts c1 had not reached):
  - Under 15% free, and grown here: rustc64-test's, 11996 of 81920 blocks free (14.6%) in run 4; both rustc boots' disks are 98304 blocks, 384 MiB (Makefile). aarch64-rustc-test had not run here before.
  - Under 15% free on purpose, not changed: fsbench (fills the volume: 92 and 108 of 8192 left), logspace (fills it to 1.2 MiB on the host: 288 of 8192), times (a 300 MiB file on 320 MiB: 4826 of 81920).
  - Under 15% free, not changed here: install64-test's installed TaajFS, 1038 of 7931 (13.1%). Its size is the installer's layout of the 64 MiB target (32 MiB EFI partition, 30 MiB TaajFS), which the test checks word for word; growing it changes what the installer is expected to say, a change of its own.
  - Every other disk had more than 15% free (ab64's 16.0-16.7% the least, clang64's 18.6% next).

## night-c1-fix-5 (TheJat-WSL, run c1)

- Evidence: the coverage part of run c1: "keyring 99.7% lines, 100.0% funcs, 315 lines, floor 100, BELOW ITS FLOOR". Measured alone (`tools/coverage.py keyring`), the one line no test ran is `keyring/src/lib.rs:584`, `return Err(Error::Length)` in `import_kept`.
- Cause: the check that an imported secret is as long as its kind's (a sign-hybrid key's 64 bytes, the others' 32), added when taajfs-chain-c1 was merged into night-c1 (taajfs-chain-c1-on-c1). No test asked for it.
- Fix: the import test (`imports`, run with both suites) imports 32 bytes as a sign-hybrid key and 64 as a seal key: both LENGTH, no key kept by either name, the ring's names unchanged. keyring at 100% of its 315 lines again; the floor is as it was. TheKernel unchanged (night-c1-fix-4's, cf3d49f).

## night-c1-fix-6 (TheJat-WSL, run c1)

- Evidence: `pages64-test` and `aarch64-pages-test` in run c1: "held at the start of main: 1616 KiB ... by posix_spawn; the program's segments: 1620 KiB writable, 276 KiB code and constants" (AArch64: 280), then "a child from a sealed file has its code shared with it" failed. init stopped nothing.
- Cause: night-b19-fix-19's check wanted the child to hold at least its writable pages, so that the comparison would mean something. pages grew with night-c1 (its RW segment, 405 pages), and the child held 4 KiB less than that: not every last page of zeroed data is counted when a program starts. The sharing itself held: 1616 + 64 KiB against 1896 (x86_64) and 1900 (AArch64) for a copy of every segment.
- Fix: the child must hold no less than its writable pages less 16, and no more than every segment less 16 pages; a failure says which bound broke and by how much. Checked with the numbers of run c1 (1616 against 1620 writable: 60 KiB to spare; 216 and 220 KiB under a copy) and of night-b19's run 3 and its retries (1608 and 1612 against 1600: 72 to 76 KiB to spare). A child with its code copied holds about 276 KiB more and still fails; one whose data were not counted at the start would hold a few hundred KiB and fail the other side. TheKernel night-c1-fix-6 (on night-c1-fix-4).

## night-c1-fix-8 (TheJat-WSL, run c1)

- Evidence: `power64-test` in run c1: "build/power64.log.q35-off: fs did not go on without the disk driver that gave up". The boot had done it: "[init] ahci ended (code 5) 5 times in 30 s - giving up on it", then, seven lines on, "[fs] no disk (no disk (or its driver stopped)): files in memory only". init stopped nothing.
- Cause: power-test.sh wanted fs's line within three lines of the giving-up (`grep -A3`). Between them came three of the registry's "may ask for" lines, mnt's (which, with the TaajFS chain, names encrypted volumes too) and imaged's: the order services start in, not a fault. In the q35-reboot boot fs's line came next, and it passed.
- Fix: after each "ahci ... giving up on it", the first "[fs] " line must be "no disk ... files in memory only", however far on; nothing before the giving-up counts, and there must be at least one. It was the script's only fixed window. Checked: run c1's q35-off (old window fails, new passes) and q35-reboot (both pass, two give-ups); the logs of an earlier run on main, 2026-11-26 (both pass); and three made-up logs - without fs's line, with another fs line first, and without the giving-up - which the new check fails. TheKernel night-c1-fix-8 (on night-c1-fix-6).

## night-c1-fix-7 (TheJat-WSL, run c1)

- Evidence: `crypto-ct-test` in run c1: "a function has a branch nobody has read". More branches than branches.txt holds in six functions: x86_64 mlkem-native `indcpa_dec` 16 (15 read) and `indcpa_enc` 20 (16), mlkem-native-avx2 `dec` 3 (2) and `shake256` 9 (8), AArch64 mldsa-native `pack_sig_h` 8 (7) and `signature_internal` 27 (26); about 25 others had fewer. It passed on crypto-chain-c1's tree, and on a fresh tree of night-c1-fix-5.
- Cause: the compiler, not night-c1's code. branches.py runs `clang` from PATH, and the Makefile puts host-tools' LLVM 23 first on PATH where host-tools is built - in the run tree, not in a fresh one, which has the system's clang 21.1.8. Nothing branches.py compiles changed between crypto-chain-c1 and night-c1: crypto/ and ports/ are the same; of the libc headers it reads, stdlib.h gained a `ptsname` declaration and sys/types.h an `id_t`, neither used. The fresh night-c1-fix-5 tree with LLVM 23 put first on PATH gives the run's six counts exactly; with clang 21 it passes.
- The new branches, read in LLVM 23's assembly against clang 21's:
  - `indcpa_enc`: four loops by a counter to a constant: `cmpq $128/$256/$384, %rdx` (the public key's 12-bit coefficients unpacked, 4 at a time, each polynomial its own loop) and `cmpq $128, %rax` (v compressed to 4 bits, 4 bytes at a time). The other 16 are clang 21's, the same in form.
  - `indcpa_dec`: clang 21's two nested counters (64, then 3) and its 128 became six counters: 128 (the ciphertext's v), 128, 256 and 384 (s's 12-bit coefficients, loop indexes only), 256 and 256. All `cmpq $N` on an index incremented by 4 or 8. The middle eight are clang 21's.
  - mlkem-native-avx2 `dec`: `cmpq $1112, %rax`, the index of the constant-time ciphertext comparison (1088 bytes from offset 24, XORed and ORed together 32 bytes a pass): clang 21 unrolled it whole.
  - mlkem-native-avx2 `shake256`: `cmpq $64, %rcx` with rcx = the squeezed length (at most 136) and 192: whether a second 64-byte copy is needed. The output length is public.
  - `pack_sig_h` (AArch64): a 16-byte vector loop (`cmp x14, #128`) beside clang 21's byte loop, chosen by a pointer-overlap check (`tbz` on `cset lo` of the two buffers' ranges): counters and addresses. The hint branches are clang 21's (and public by mldsa-native's design, entry mldsa-2).
  - `signature_internal` (AArch64): the same vector loop inlined there (`cmp x12, #128`).
  - None depends on secret data: each is a loop counter against a constant, a public length, or the vectoriser's overlap check.
- Fix: those six counts raised in branches.txt to LLVM 23's; the 25 that are lower under LLVM 23 keep clang 21's. Each count is now the larger of the two compilers', so crypto-ct-test passes with either (both run here). branches.py says so, and that `--update` with one clang must keep the other's larger counts. TheKernel unchanged (night-c1-fix-8's, 22641d2).

## night-c1-fix-9 (MaK-WSL, run c2)

- Evidence: `speech64-test` in run c2 (night-c1 96a6656834), its first failure: "the recording does not hold the voice". The voice was there: 6040 ms recorded, 4000 ms voiced, median pitch 116 Hz, and the card had 0 underruns.
- Cause: the test added up what `say` and the screen reader said *whole* (1531 + 2120 + 1122 = 4773 ms) and allowed the recording a quarter more or less. The reader had also begun an utterance that newer text cut off ("[speaker] cut off by newer text"), as it should. It was heard for about 1.3 s, and recorded, and nobody says how long it was. When the keys come a little later, more of it is heard: here 27% over.
- Fix: the recording is compared with what the card played, which the audio driver counts ("[audio] played N bytes", at the rate its "playing" line says), within a fifth; and the card must have played all that was said whole. Over the recordings kept here: the failed run 6040 of 6234 ms played (-3%); two older passing runs 4320 of 4773 (-9%), where played and said whole are the same to the millisecond. A tenth, the limit first tried, would have been too near those. A recording cut to 2520 ms, and a log with no "played" line, still fail.
