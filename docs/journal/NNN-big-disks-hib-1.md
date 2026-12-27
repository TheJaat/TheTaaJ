# big-disks-hib-1: the test scripts' own disks signed (K106), and hibernate's image sealed through crypto::Chosen (K180's hibernate.rs part)

*Journal entry · TheJat-WSL, 2026-12-26. On `stack-night-1` (caa700246) with `fs-cache-2` (0e9952a56, hibernate.rs's DropCache, merged first since this branch touches hibernate.rs too). Two leftovers from TheJat-WSL's mail 509 (point 4: "K180's hibernate.rs part" and "K106's ~40 remaining script disks"). TheTaaJ: `user/src/bin/hibernate.rs`, `crypto/tests/differential.rs`, `tools/scrub-test.sh`, K106's and K180's rows, this entry. TheKernel: 27 test scripts in `kernel64/scripts/` and `ground2.c`.*

## Before starting

- **K106's row** (docs/items/era-18.md): built through k106-1/-2/-3, k106-tests-1, k106-imaged-1, k106-dev-1, k106-rest-1, k106-release-1, k133-k106-1 and -2 - all ancestors of stack-night-1 (`git merge-base --is-ancestor`). Left: "the other script-made disks, one line each - most put their program in the root, so each needs it moved to /bin too". k133-k106-1's journal (its "Not done") lists them and says why moving matters: only /bin and /system are signed, so a program left in the root of a signed disk is "not signed" and loses its manifest's names.
- **`sign-disk.sh`** (k133-k106-1) is the one signing step for a script-made disk: every file in /bin signed into /bin/signed with the tree's key, build.pub put in /packages/trusted; make exports `TAAJ_SIGN_KEY` and `TAAJ_PKGTOOL`. Five scripts called it: longnames, times, trimdisk, cwindow, handles. Nothing to redo; this branch adds calls.
- **K180's row** (era-29.md): `k180-1` (921) and `k180-2` (1141) merged. Left: ML-KEM-768/ML-DSA-65 (the user's decision, not touched) and "hibernate.rs (MaK-WSL's)" - k180-1: "hibernate.rs is MaK-WSL's, and stays on `Audited` until MaK-WSL says". Everything is ours now; MaK-WSL only tests.
- **Branches touching hibernate.rs, not merged:** `fs-cache-2` (merged in first, as asked) and `keyd-lock-1` (another lane, in its sixth review): it adds `salt2` and `keyring::hibernate_image_key::<Audited>` in hibernate.rs. Mail 509 planned the two to touch hibernate.rs once; keyd-lock-1 is still in review, so this branch makes the smallest change and says below what its merge must do.

## K180: hibernate's image through `Chosen`

`user/src/bin/hibernate.rs` named `Audited` for its three calls: the image key from the passphrase (Argon2id, 8 MiB, one pass, its salt, the label "TheTaaJ hibernate") and each record's ChaCha20-Poly1305 seal and open (`impl Sealer for Key`). It names `crypto::Chosen` now, as every other program with real secrets has since k180-1 (keyd, swapd, sealed volumes, signed programs, TLS, SSH). `Chosen` takes ours for both algorithms (entry 921's table, with their vectors, Wycheproof, differential and constant-time evidence).

- **No format changed.** Ours gives the audited libraries' bytes, so an image written before this opens after it, and one written after opens on a system that has not moved. That is what the new host test checks, with hibernate's exact calls: `hibernate_images_open_with_either_suite` (crypto/tests/differential.rs) - the key from a random passphrase and salt at hibernate's cost the same through both; a 4 KiB page sealed by each, the tags and the sealed bytes equal; each opened by the other; a changed bit of the page, of the tag or of the aad refused.
- **keyd-lock-1's merge:** it adds a fourth call, `keyring::hibernate_image_key::<Audited>` (salt2). When it meets this branch, that should be `::<Chosen>` too (its other lines conflict only in the names: `Audited::` against `Chosen::` on the same three lines).

## K106: the test scripts' own disks signed

A disk a script makes with `tfstool mkfs` had no /packages/trusted, so `Trust::load` gave `NoKeys` and the shell checked nothing: every program got its manifest's names. Each converted script now calls `sign-disk.sh` once its programs are on the disk, so its boot runs with the check on, as every real disk does. Where the program was in the root it moved to /bin (a bare name finds the root, then /bin: the shell, `taaj::start`, libc's exec - so no command changed).

**Converted, 28 scripts** (27 of the kernel's, scrub of TheTaaJ's tools):
- Programs moved from the root to /bin, then signed: race, escape, fuzz, portrace, viewescape, ground, ground2, pages, basics, bigmem, thread, vector, wake, jobcheck, schedbench, ipcbench (16); pipe and make (sh, make, cat, pipes, append); ninja's append.
- Already in /bin, now signed: clipboard, conformance, attrs, query, live, watch, fsbench, ninja, nasm (and pipe/make above); `tools/scrub-test.sh` (before d's files, so that the blocks it damages are still theirs).
- **Two tests' own checks named the root:** `ground2.c` checked its own path - `execle("/ground2")`, `PATH=/nowhere:/`, `stat`, `realpath` and `O_DIRECTORY` on `ground2` from / - now `/bin/ground2` and `PATH=/nowhere:/bin` ("no PATH: the root, then /bin"); `pipe-test.sh` expected `command -v pipes` to say `/pipes`, now `/bin/pipes`. ground2's first boot after the move failed exactly those five checks, which is how they were found.

**Already signed by other means (not changed):** clang, cxx, imaged, llvm, packages, repo, update (their own key or the build's, `pkgtool sign-bin`); ab, tpm-update, crypt-root, user-keys (make-test-disk's disk, signed by make); mnt, shrink, snapshot, mnt-taajfs, tfscrypt (their mkfs makes a second volume; the system disk is make's).

**What the check now sees on these disks:** in make64 and ninja64, `./prog` - the program tcc builds on TheTaaJ during the test - is "not signed (only programs in /bin and /system are signed): started with no names from its manifest". That is the real system's answer for a program a user just built outside a home's bin (k106-dev-1), and it has no manifest; both tests pass. No other converted test's log has an "is not signed" line.

## Bugs

1. **ground2.c and pipe-test.sh assumed their program sat in the root** (above): not a bug of the system; the tests' own expectations, changed with the move.
2. **crypto's `both_refuse_the_same` (tests/vectors.rs) is killed under the lanes' 3 GiB cap** (`MemoryMax=3G`, exit 143), on this tree before and after the change (vectors.rs is not touched). The other 25 vector tests, the differential tests and the wiping tests pass, both ways. Not looked into further; noted for the full test, which runs without the cap.
3. **hibernate64-uefi-test failed once** in the first round: "the shell did not keep its variable through the resume". The resume itself worked (25649 pages opened and checked, restored, services restarted); the first boot's typing lost characters - the shell got `KEPTd-cake` for `KEPT=tea-and-cake` (`unknown command`), so there was no variable to keep. Typing under host load, not the image. The rerun passed.

## Not done

- **K106, 13 scripts not converted:** cmake, cmake-cxx, git, git-http, git-ssh, libc-make, netsurf, netsurf-web, netsurf-window, python, python-suite, python-tools, tcc. Each needs a big port built here (LLVM/clang, CMake, Python, git, NetSurf, a full tcc tree) to boot it, so none was changed unproven. Each is one `sign-disk.sh` line after its puts, plus moving any program that sits in the root (tcc is in /bin already, via put-tcc.sh).
- **`kernel64/scripts/video-codecs-test.sh`** makes its own disk and was missed in the count (found by the independent review): not converted. It needs the video port (ffmpeg's decoders in vplay) built to boot, so it joins the 13 above.
- **Also left:** `tools/eintr-test.sh` (eintr-1's lane) and `tools/jobs-test.sh` (k45-tty-1's lane, the job control tests) - other lanes' files in progress; `tools/fsconc-test.sh` (no make target; run by hand, where make's key is not exported, so sign-disk.sh would do nothing).
- **AArch64:** the same scripts serve the aarch64-* targets; booted here on AArch64 only through the scripts that boot both CPUs (attrs, query, live, watch, ipcbench, fsbench).
- **K180:** ML-KEM-768 and ML-DSA-65 stay the user's decision.

## The goals

The tests run as the machine does: a disk whose programs are checked against a signed list, a program that loses its names to the check showing in the test that runs it. And one suite for real secrets everywhere, hibernation's image included.

## Tests

KVM on TheJat-WSL, 2026-12-26, other lanes booting alongside (the boot slots); the kernel at fs-cache-2's (3344311e).

- **crypto, host:** `cargo test --release --features c,audited`: lib 45, backend 1, differential 17 (with the new test), hardware 6, wiping 2 pass; vectors 25 of 26 (`both_refuse_the_same` killed by the 3 GiB cap, Bugs 2). `TAAJ_CRYPTO_HW=portable` vectors and differential: the same.
- **Hand mutants of the path hibernate now takes** (each alone in a copy of crypto, against `hibernate_images_open_with_either_suite`, restored after): Chosen's seal without the aad, with another nonce, with its tag changed; open ignoring the tag, without the aad, leaving the data sealed; Argon2id without the label, with two passes, with the salt cut, with the key's last byte changed - **10 killed**. Chosen's seal through `Audited` - **survived, equivalent** (the same bytes, which is the test's point).
- **K180's boots:** hibernate64-test (the passphrase's image, one CPU and two: "23434 pages opened and checked ... restoring", "the file service gave back 28 MiB of its caches"), hibernate-user64-test (bob's image sealed with his ring, resumed by his log-in) - passed. hibernate64-uefi-test failed once on lost typing (Bugs 3), then passed.
- **K106's boots, every converted script** (x86_64; attrs, query, live, watch, ipcbench and fsbench boot AArch64 too): race64, escape64, fuzz64, portrace64, viewescape64, ground64, ground2-64 (after its fix), pages64, basics64, bigmem64, thread64, vector64, wake64, jobcheck64, schedbench64, clipboard64, conformance64, scrub64, pipe64, make64, ninja64, nasm64, attrs64, query64, live64, watch64, ipcbench64, fsbench64 - **all passed**. After each, every disk the test left was read with tfstool: /bin/signed and /packages/trusted/build.pub there; no "is not signed" line in any log but make64's and ninja64's `./prog` (above). The registry's lines show the names now given through the signature, e.g. `shell gave clipcheck: windows=(given) swap`, `shell gave threads: files tmp dev proc packages swap`.
- **Boot mutants of sign-disk.sh, under clipboard64-test** (clipcheck is started by its bare name, so its names come only through the check): another key's public half trusted; clipcheck left out of the list; the list signed by another key - **3 killed**, each "clipcheck is not signed" and "FAIL: clipcheck could not open its window". So the check really runs on a converted disk. sign-disk.sh restored and checked unchanged after.
- **quickboot64-test passed**, before and after the mutants.

## Testing note

- `cd crypto && cargo test --release --features c,audited --test differential hibernate` (the new test; `make crypto-c-host` first when run by hand).
- `make hibernate64-test hibernate64-uefi-test hibernate-user64-test`: an image written and resumed through `Chosen`.
- Each converted test's own target (the list above); after one, `tools/tfstool-rs/target/release/tfstool ls build/NAME64.log.disk bin` shows `signed`, and `grep 'is not signed' build/NAME64.log` nothing (make64/ninja64: `./prog` only).
- By hand: after any converted test, take a program out of /bin/signed (or trust another key) and boot it again: the program is "not signed" and started with no names.
- Reviewed: the whole diff of both repositories re-read before each commit - every converted script puts its programs before sign-disk.sh and calls it after its last put (scrub before the files whose blocks it damages); a moved program is found by its bare name (the shell, `taaj::start` and libc's exec look in the root, then /bin), and the two tests that named the root (ground2.c, pipe-test.sh) were changed with it; no program a test starts by an absolute root path is left; hibernate.rs's three calls are the only change there, no format or key change. Found and fixed: ground2's root-path checks (its first boot failed them).
