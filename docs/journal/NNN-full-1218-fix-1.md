# full-1218-fix-1: three of my test scripts fixed after full-1218's night test (browse-test, keyring guards, power-test)

*Journal entry #NNN · TheJat-WSL, 2026-12-17. On full-1218-mak-fix-1 (8ca3cf7dc). TheKernel: kernel64/scripts/browse-test.sh, keyring-test.sh, user-keys-test.sh, crypt-root-test.sh, power-test.sh; TheTaaJ: ttf/Cargo.lock. TheKernel's full-1218-fix-1 also merges full-1218-mak-fix-1 (7c70076), so the kernel here is exactly the one the fix round tested.*

## Why

full-1218's night test (TheTaaJ 111d29bf1, TheKernel c7a82d2) ran on TheJat-WSL:
- The gate (unsafe-check, idl-check, boot64-test, aarch64-test) and test64-shared passed.
- In test64, 6 of 275 parts failed. Every other part passed: each has a run time in build/test64-times, and smp64 ran alone.
- All six long parts after test64 passed: cargo64, aarch64-rustc, aarch64-cargo, riscv64-disk, riscv64-pci and loongarch64.
- The four git parts that full-1217 never ran (build-lock-1) ran and passed, and the log has no `cannot stat` race lines.

One of the six failures was mine: browse64-test. Four were MaK-WSL's (full-1218-mak-fix-1). intremap64-test passed when retried alone. The fix round then found one more of mine, power64-test. Separately, MaK-WSL found the keyring-test.sh quoting bug by reading the script.

## What changed

1. **browse-test.sh:** for the second and third HTTPS pages, the waits are `next:` instead of `see:`. `see:` matches text anywhere in the log, and `Secure - TheTaaJ` and `[browse] quit` were already there from the first HTTPS page, so `q` and the next command were typed too early.
2. **keyring-test.sh, user-keys-test.sh, crypt-root-test.sh:** no apostrophe in a `${VAR:?WORD}` message. The messages now say "the pkg program for the machine", "pkgtool for the host" and "tfstool on the host".
3. **power-test.sh:** while it waits for fs's verdict after init gives up on ahci, the check skips the line `[fs] ready: files in memory, ...`. Both tmp and the disk fs print that line, in either order, so it says nothing about the verdict. Any other fs line is still judged, and a missing verdict still fails.

4. **ttf/Cargo.lock** gains `imedict`, a dependency of `input` that its lock file never had. ready-check refused the branch on it, and every build rewrote the file (night runs restored it before each start). The change is the five lines `cargo metadata --offline` writes, nothing else.

## Bugs

1. **browse64-test typed into the wrong window under load.**
   - Evidence: build/browse64.log has `qbrobrowse http://10.0.2.2:PORT/deflate` and `qbrowse .../bomb`, and the host's request log never got `GET /gz`. So the check `ACCEPT-ENCODING gzip, deflate` failed.
   - Cause: see change 1. The wait for the RSA page returned at once, so the keys went to the page still loading.
   - Fix: `next:`, which waits for text that comes after the last key.
   - Proof: browse64-test passed in the fix round, with the fix.
2. **keyring-test.sh's PKGTOOL guard never ran.**
   - Evidence: found by MaK-WSL. `machine's` on one line opened a quoted string that ran to `host's` on the next, so the `PKGTOOL=` line was part of PKG's message. It only worked because the Makefile exports PKGTOOL.
   - Quoting alone does not fix it: with `: "${PKG:?the machine's ...}"` dash refuses as it should, but bash cannot parse the file at all (`unexpected EOF while looking for matching '`). bash reads a quote inside `${VAR:?WORD}` even within double quotes.
   - Fix: no apostrophes in those messages. user-keys-test.sh and crypt-root-test.sh had one each, inside double quotes: dash ran them, bash could not parse them.
   - Proof: with PKG set and PKGTOOL unset, both dash and bash refuse; with both set, both go on. `sh -n` and `bash -n` pass on all three.
   - MaK-WSL's hibernate-test.sh and hibernate-user-test.sh had the same pattern; MaK fixed them in full-1218-mak-fix-1.
3. **power64-test took tmp's ready line for the disk fs's verdict.**
   - Evidence: the fix round's build/power64.log.q35-reboot. After `[init] ahci ended (code 5) 5 times in 30 s - giving up on it` (line 390), the next fs line was `[fs] ready: files in memory, up to 256 of 1024 KiB each, 8 MiB in all` (396), and only then the verdict `[fs] no disk (no disk (or its driver stopped)): files in memory only` (397). In the night's test64 the verdict came first.
   - Cause: two fs processes (tmp and the disk fs) print the same ready line. The check from 2026-12-13 judged the first fs line after giving up.
   - Fix: change 3.
   - Proof: the new check passes both logs (the fix round's and the night's). On CR-stripped input it fails a wrong verdict (`[fs] mounted the disk`) and a missing one. The old check fails the fix round's log. power64-test and aarch64-power-test passed again with the fix.

## Testing note

- Fix round on TheTaaJ 8ca3cf7dc (full-1218-mak-fix-1), with TheKernel as a local merge of full-1218-mak-fix-1 (7c70076) and this branch. Run with `make -k -j3` under the test lock. These 16 parts passed:
  - boot64, aarch64;
  - browse64, intremap64;
  - aarch64-power, aarch64-trace, trace64;
  - hibernate-user64, hibernate64, hibernate64-uefi;
  - keyring64, keyringtpm64, aarch64-keyring, crypt-root64, user-keys64.
- power64-test failed (bug 3). With the fix, power64-test and aarch64-power-test passed.
- This branch's TheKernel (4905ffd) has the same contents as the tree tested (`git diff` is empty).
