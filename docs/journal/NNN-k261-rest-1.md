# k261-rest-1 (K261): proc-macros on AArch64, and git over HTTPS - git's own helper checked and told http.sslCAInfo, cargo's git dependencies through curl

*Journal entry · TheJat-WSL, 2026-12-26. On `stack-night-2` (TheTaaJ 9171fd579, TheKernel 08de3a2d); TheKernel k261-rest-1 bc12e1c7, then c59fb290 after the review, then e977b942 after the re-review. K261's row (`docs/items/era-25.md`) ends "Left: proc-macros on AArch64, git over HTTPS". Two parts. Files: `tools/build-rustc-dynamic.sh`, the `Makefile`, TheKernel's `kernel64/scripts/procmacro-test.sh` (proc-macros on AArch64); `user/src/bin/common/git_trust.rs` (new), `connect.rs`, `git_remote.rs`, `user/src/bin/git-remote-http.rs`, `git-remote-https.rs`, TheKernel's `kernel64/scripts/git-http-test.sh` and `git-http-host.py`; `ports/cargo/cargo-taaj.patch`, `ports/cargo/UPSTREAM`, `tools/build-cargo.sh`, `tools/cargo-https-test.sh`, `tools/cargo-https-host.py` (git over HTTPS); K261's row.*

## What was there (searched first)

- **K261's row and journals** (k261-tls-1, k261-arm-1, k261-macros-1, -2, k261-cargo-1, -2, cargo-1): cargo for x86_64 and AArch64, curl's TLS TheTaaJ's own (`ports/cargo/curl-taaj-tls.c` over libc's `taaj/tls.h`, the certificate always checked against /etc/tls or `http.cainfo`), sparse registries over HTTPS on both CPUs; proc-macros on x86_64 only: a dynamic rustc (`tools/build-rustc-dynamic.sh`, x86_64 alone), the macro an unsigned library loaded through build-code, which since k261-cargo-2 init alone hands - `abi::startup::CODE`, on a start asked with `CARRY_CODE` on `carried.build-code`'s channel, only to the signed, dynamic /bin/rustc.
- **Branches**: `git branch -r | grep -i k261` lists k261-1, k261-arm-1, k261-cargo-1, k261-cargo-2, k261-macros-1, k261-macros-2, k261-tls-1 - every one an ancestor of stack-night-2 (`git merge-base --is-ancestor`), nothing of theirs left to take. No branch had started either thing left.
- **git over HTTPS was there for git itself, not for cargo** (a finding that changes the brief): K260's `git-remote-http`/`git-remote-https` (`user/src/bin/common/git_remote.rs`, journal of K260's git-http work) is TheTaaJ's own remote helper - the `http` crate over `connect.rs`, the `tls` crate's TLS 1.3 trusting /etc/tls - and `githttp64-test` already cloned, pushed and fetched over HTTPS. git is built `NO_CURL` (ports/git/config.mak). So "git's remote-https over curl's vtls backend" would have been a second HTTPS client for git beside a working one, over the same TLS code (taaj/tls.h is the C face of the same `tls` crate): not built (no rework). What was missing there: the refusals were never tested (a wrong name, an untrusted CA), and `http.sslCAInfo` was not read - the helper trusted /etc/tls whatever git was told. git's manifest has `uses net` (checked).
- **cargo's git dependencies over HTTPS were missing**: cargo fetches with libgit2 (gix only under `-Zgitoxide`), and on TheTaaJ git2 is built without `https` and git2-curl was cut out (`utils.rs`'s TheTaaJ case dropped the handle) - so `https://` git sources failed ("unsupported URL protocol").
- **AArch64's pieces for a dynamic rustc**: libc.so, libc_nonshared.a, library_note.o for AArch64 (`make libc-shared-aarch64`), libc++.so and libunwind.so (`cxx-shared-aarch64`), the taaj target's `dynamic_linking` shared by both CPUs (`base/taaj.rs`), late libraries' thread-locals through TLS descriptors on AArch64 (k261-macros-1's aarch64-std-test, aarch64-imaged-test), init's build-code rule in arch-neutral Rust. Missing: the dynamic rustc for aarch64-unknown-taaj and its tests.

## Design (written before the code)

### 1. Proc-macros on AArch64

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The rule | Unchanged and shared: init's `carried_code` (flag, the carry channel, /bin/rustc as /bin/signed lists it, linked against shared libraries) is the same Rust on both CPUs; nothing AArch64-only in the trust path | An AArch64 copy of any check: two rules to keep equal |
| rustc | `build-rustc-dynamic.sh ARCH` (x86_64 if none): the same four steps for aarch64-unknown-taaj - stage 1 and std (rlibs and libstd-HASH.so, crt-static off), LLVM position-independent for AArch64, taaj-lib-dyn/aarch64, stage 2 as a dynamic program - in the same build-dyn, sharing the host's stage 1 with x86_64's | A second build directory: a second host stage 1 (some 2.5 GB, half an hour) for nothing |
| The configuration | Both TheTaaJ sections made dynamic (each its own taaj-lib-dyn/ARCH), the target list the one being built | Dropping the other CPU's section (x86_64's way): the two builds would each rewrite the other's out |
| Tests | `procmacro-test.sh` with ARCH in the environment, as rustc-test.sh: the same steps and checks, the AArch64 boot under TCG (the disk on virtio-mmio, as aarch64-cargo-mirror-test's), waits longer; `aarch64-procmacro-test`, `aarch64-cargo-procmacro-test` | Copies of the script: the checks would drift apart |

### 2. git over HTTPS

| Decision | Chosen | Rejected, and why |
|---|---|---|
| git itself | Keep TheTaaJ's own helper (K260). It reads git's `http.*` settings for the address (`git config --get-urlmatch http URL`, one process at its start; GIT_SSL_CAINFO over them, as git's http.c): `http.sslCAInfo` names a file - PEM certificates or one DER - trusted *in place of* /etc/tls (curl's CAINFO), read whole or the helper stops; `http.sslVerify` false or GIT_SSL_NO_VERIFY set is **refused**, said, before any connection - never honoured, never silently ignored (as curl-taaj-tls.c refuses VERIFYPEER off) | git rebuilt with curl and the vtls backend (the brief's words): a second client for the same job over the same TLS; and the helper's logins, redirects and streaming would be curl's instead, all retested |
| Reading the settings | Pure, host-tested: `git_trust.rs` (`ca_file`, `certificates`), compiled alone by rustc on the host | Inline in git_remote.rs: testable only by boots |
| Output of `git config` | Read up to 64 KiB; longer is refused - a cut line could be the sslCAInfo that narrows trust | The 2 KiB the helper keeps of `git credential`: cut silently |
| cargo's git dependencies | git2-curl registered always on TheTaaJ: libgit2's HTTP and HTTPS go through cargo's curl - TheTaaJ's TLS, `http.cainfo` or /etc/tls, the rest of `[http]` - exactly as the registry's; git2-curl patched to take curl without its default `ssl` (OpenSSL) feature | `net.git-fetch-with-cli` (cargo starting git): git and its helper on every disk cargo runs on, another program in cargo's namespace, and a second trust configuration (git's, not cargo's); gix's curl transport: gix fetches only under -Zgitoxide |
| The test | The cargo HTTPS test's server serves a bare repository by the host's `git http-backend` under /git/ (same certificate, a third name git.taaj.test); on both CPUs cargo fetches it, builds with it, refuses it under wrong.taaj.test and with another CA alone in `http.cainfo`. githttp64-test gets four more scripts: a wrong name, `-c http.sslCAInfo=` another CA, `-c http.sslVerify=false`, and a clone with /etc/tls's root removed and the root given by `http.sslCAInfo` | A separate boot test: the same registry, CA and checks twice |

## What changed

### Proc-macros on AArch64

- **`tools/build-rustc-dynamic.sh [ARCH]`**: x86_64 when none, or aarch64. The C flags and headers' directory (`build/c-aarch64`, `--target=aarch64-unknown-none-elf`) and llvm-config come from ARCH. Wrappers in `taaj-bin-dyn` and the configuration are written for both CPUs, and the log names carry the target (`step-a-aarch64-unknown-taaj.log`). Steps and checks are unchanged: a proc-macro and a dynamic program built at step a, 71 LLVM libraries for the CPU at step b, then stage 2.
- **Makefile**: `rustc-dynamic-aarch64`, `procmacro-files-aarch64`, `aarch64-procmacro-test` and `aarch64-cargo-procmacro-test`. The variables RUSTC_DYN_A64, RUSTC_DYN_A64_STAMP, RUSTC_DYN_A64_STD, PROCMACRO_A64_LIB and PROCMACRO_A64_LLD can each be overridden as x86_64's are. The disks hold the AArch64 libc, libunwind and libc++ packages, signed by sign-disk-for.
- **`procmacro-test.sh`** (TheKernel): ARCH comes from the environment. For AArch64 the boot goes through aarch64-boot.sh with SLOTS=3 and MEMORY=2G, and the disk sits on virtio-blk-device. The waits are longer (rustc's 161 MB image is hashed by init and linked by imaged under TCG). The final lines name the CPU. Steps and checks are the same for both CPUs.
- **imaged: a big program is no longer composed from its own file** (`PAGE_BIG_PROGRAMS = false`, Bugs 1). Big libraries are still paged.

### git over HTTPS

- **`user/src/bin/common/git_trust.rs`** (new, pure, host-tested):
  - `ca_file(config, environment)`:
    - `GIT_SSL_NO_VERIFY` set, or `http.sslVerify` false (false, no, off, 0, or empty, as git's `git_config_bool`), gives an error that says the check is never turned off;
    - otherwise it gives `http.sslCAInfo`'s file, with GIT_SSL_CAINFO over it, an empty value meaning none and `~/` taken from HOME.
  - `certificates(bytes)`: one DER certificate, or a PEM file's CERTIFICATE blocks. Other blocks are skipped. Base64 is checked strictly. An unended block, a block inside a block, an empty certificate, or neither form is an error.
- **`connect.rs`**: `Network::trust_only(from, anchors)` puts the given certificates in place of /etc/tls. An empty list, or a certificate the `tls` crate cannot take as an anchor, is refused. Errors name the file trusted, not /etc/tls.
- **`git_remote.rs`**: `trusted()` runs at the helper's start, before any connection:
  1. it asks `git config --get-urlmatch http URL` (exit 1 means none; read up to 64 KiB, anything longer refused);
  2. it calls `ca_file`;
  3. it reads the file through the helper's own namespace;
  4. it calls `certificates`, then `trust_only`.

  Any error prints `fatal: URL: why` and exits 128. `credential()`'s process code moved into `git()`, which both use.
- **`ports/cargo/cargo-taaj.patch`**: git2-curl is kept as a dependency on TheTaaJ, patched to take curl without its default `ssl` feature (`patched/git2-curl-0.22.0`, added to `tools/build-cargo.sh`'s CRATES). `init_git_transports` registers it on TheTaaJ always. cargo's `needs_custom_http_transport` is already true there, because `http_config` sets `multiplexing = Some(false)`. The arm makes registration not depend on that. git2-curl takes the handle from cargo's `http_handle`, so `http.cainfo`, the proxy, the timeouts and TheTaaJ's TLS apply as they do for the registry. `ports/cargo/UPSTREAM` says so.
- **`tools/cargo-https-host.py`**: takes an optional git root. GET and POST under `/git/` go to `git http-backend` (smart HTTP), and each is logged with its Host.
- **`tools/cargo-https-test.sh`**:
  - The leaf certificate also names git.taaj.test. A bare repository `taaj-gitdep.git` (crate gitdep) is made, and three projects use it: gitapp (the right name), gitwrong (wrong.taaj.test) and gitother (`http.cainfo` another CA).
  - Host and TheTaaJ: fetch, build and run gitapp, and check that its Cargo.lock names the commit. gitwrong and gitother must fail with 101, with no `/git/` request served under the wrong name. On TheTaaJ the TLS reasons are checked as well ("not for this name", "signed by no one trusted").
- **`git-http-test.sh`** (TheKernel): adds four scripts:
  - `/g/badname`: wrong.taaj.test is refused;
  - `/g/badca`: `-c http.sslCAInfo=/g/other.pem` is refused, "signed by no one trusted";
  - `/g/noverify`: `-c http.sslVerify=false` is refused, and says why;
  - `/g/pemca`: /etc/tls's root is removed, and the clone with `-c http.sslCAInfo=/g/root.pem` succeeds.

  `git-http-host.py` logs each request's Host.

## Bugs

1. **Every proc-macro load into rustc was refused on stack-night-2** ("[imaged] refused loading the unsigned libhello_derive.so later: an image that could not be read").
   - *Cause:* j29-paged-2 composes a program past PAGED_MIN (4 MiB) from its own file, which makes its image a mixed object. A mixed object cannot be mapped (MEMORY_MAP refuses it, as j29-paged-2's journal says), but a library loaded later is linked by mapping the running program's images (`images_of`). rustc (161 MB) is such a program. Every dlopen into a big linked program failed the same way. procmacro64-test was not in j29-paged-2's boots.
   - *Fix:* imaged reads and composes a big program whole again, as before j29-paged-2 (`PAGE_BIG_PROGRAMS`, with a comment on why). This was not the whole fix: see Bugs 6, from the review.
   - *Proof:* procmacro64-test failed on the branch as it was, then passed. The AArch64 boots pass. dynpaged64-test passed.
2. **`http.sslVerify` with an empty value** is false in git (`git_config_bool("")`), and a key with no value is true. The first parse took both as "set". It now keeps None and Some("") apart.
   - *Proof:* `checking_is_never_turned_off` (it failed first); mutants M3 and M4.
3. **githttp64-test: `rm` was not on the disk** ("unknown command: rm" in /g/pemca). bin/rm is now taken from HELPERS.
4. **libgit2 sends Host without the port** for the default-less https URL it was given, so the server line is `git.taaj.test 200`. The checks take `(:PORT)?`.
5. **The output of `git config` was cut at 2 KiB**, the limit `git credential` uses. A cut line could be the sslCAInfo that narrows trust, so the helper would have trusted /etc/tls instead. It now reads up to 64 KiB and refuses anything longer (found by the review).

Found by the independent review of the first commit (74db687c9), fixed in a second:

6. **A program linked with a big library still could not load anything later.** imaged still composed a mixed image for a program linked with a signed library over 4 MiB (`composed`), and `images_of` maps every image of the asker.
   - *Evidence:* dynpaged-test's new step `dynbig late liblatedep.so`, with the kernel's half taken out (mutant K1): "[imaged] refused loading liblatedep.so later: an image that could not be read".
   - *Fix:* the preferred one, not turning paging off. MEMORY_READ (TheKernel ipc.rs) now reads a mixed object, the one kind that cannot be mapped. It goes page by page through `read_paged`: a file page is asked of its pager and waited for with no lock held, and a plain page is copied from its frame, into a kernel page and then to the caller. It needs READ and is bounded as plain memory's reads are. imaged's `images_of` maps an image as before. If that fails, it reads the image whole (`read_image`, at most 256 MiB, in MEMORY_COPY_MAX pieces) into its own memory, and `Held::read` parses the copy as it parsed the mapping. Big programs stay unpaged (`PAGE_BIG_PROGRAMS`): for rustc that copy would be 135 MB per proc-macro.
   - *A second dlopen after a big late library* is not this case. A late image is linked into imaged's own bytes and sealed (`load_late`: `sealed(&image.bytes)`), so it is plain memory and maps as before. Only images composed ahead of time can be mixed.
   - *Proof:* dynpaged64-test with `== late ==` passed; mutant K1 caught.
7. **cargo followed a redirect from https to http.** git2-curl turns `follow_location` on and takes the new base from the effective URL, so a 301 to http:// was followed in clear text: the host's cargo does this today (see the host run below).
   - *Fix:* the patched git2-curl sets CURLOPT_REDIR_PROTOCOLS_STR on every request through curl-sys: "https" for an https base, "http,https" otherwise, since the handle is shared. After the transfer, a response to an https request whose effective URL is not https is refused before anything in it is used. git2-curl now depends on curl-sys, also without default features, and the Cargo.lock entry says so.
   - *Proof:* cargo-https-test's new /gitredir/ answers 301 to a second, clear-text server of the same repository, which logs "PLAIN ..." lines. On TheTaaJ cargo now fails with `Protocol "http" is disabled (in redirect)`, and no PLAIN request is made. On the host, the host's cargo follows the redirect, which the test checks for, showing it can see one followed. Mutant C2 (the protocols always "http,https") was caught: PLAIN requests appeared, and cargo then stopped on the second check ("redirected off https: refused").
8. **git's settings were asked for without the address's user**, so `http.https://ann@host/.sslCAInfo` never matched. The helper now asks with the user and never the password (`git_trust::config_url`).
   - *Proof:* githttp64-test's /g/userca; boot mutant G2 (the user dropped) caught; host test `the_address_asked_for_keeps_its_user_only`.
9. **What the helper does not read was passed over and fell back to /etc/tls:** an empty GIT_SSL_CAINFO, an `http.sslCAInfo` with no value or an empty one, `http.sslCAPath`, GIT_SSL_CAPATH, `http.pinnedPubkey`. Each is now refused and said; the pinned key as "not supported". *Proof:* `what_is_not_read_is_refused`.
10. **`http.sslVerify` was read with only git's words**, so `00`, `+0`, `0k` and `0x0`, all false to git (`git_parse_maybe_bool`: strtoimax in base 0 and a k/m/g unit), passed as true. `git_bool` now reads it as git does. A value git refuses is refused here too. *Proof:* `booleans_as_git_reads_them`.
11. **`git config`'s standard error came back with its output**, so a warning line could be read as a setting. For the config call it is no longer given an error channel; `git credential`'s errors are still read, for its message.

Found by the re-review of the second commit (634faf972), fixed in a third:

12. **Memory exhaustion against imaged (a security bug).** Bugs 6's `read_image` read any mixed object the asker handed in, through its pager, up to 256 MiB an image and 32 images a Load, zero-filled at once and charged to imaged. Any program can make a mixed object: a clean paged object with itself as the pager, composed with a sealed page. So imaged could be made to hold gigabytes while it waited, inside MEMORY_READ, on a pager that never answers, and every dynamic program's start would stall behind it.
    - *Fix (the re-review's first choice): imaged reads only mixed images it composed itself.*
      - When `composed` makes a mixed object, a program's image with a big library's file pages, imaged marks it with the kernel's linker handle (MEMORY_MARK_LINKED). The kernel now lets a mixed object be marked; it is sealed from birth.
      - MEMORY_READ reads a mixed object only if it is marked (`abi::may_read_mixed`) and answers AccessDenied at once otherwise. Only imaged holds the linker handle.
      - PROCESS_MAP_IMAGE never maps a mixed object, even a marked one (`abi::may_map_late`), so the mark's old meaning is unchanged for late images.
      - The file pages of a marked image are a signed library's, served by packages, never by a pager the asker runs.
      - imaged probes one byte with MEMORY_READ before it allocates anything. That checks READ and who made the object.
      - The 256 MiB budget is now for the whole Load, not each image. When memory is short it is nothing.
    - *Identity is not by handle comparison:* no kernel call says which object a handle is (k261-cargo-2's journal). The mark is the kernel's record that imaged made the object.
13. **The older hang path: a clean paged object handed in as an image.** imaged mapped it, and the first read in `Held::read` waited on the asker's pager.
    - *Fix: refused, not bounded.* MEMORY_MAP has a new mode, RESIDENT: read-only, WrongType for any object whose pages a pager gives (a paged object, an alias of one, a mixed one; `abi::memory_map::resident_refused`). imaged maps every asker's image with it. A paged image then fails the one-byte probe as well (WrongType), so it is refused.
    - Every image imaged makes is plain sealed memory or a composed object of plain pieces, so those map as before. The mixed ones are read as Bugs 12 describes.
    - *A guard for later (the re-review of the third commit):* imaged marks a composed image only if none of its file pages are the program's own file (`share::markable`: no `Source::File(0)` run), only libraries' pages imaged got from packages. With `PAGE_BIG_PROGRAMS` turned back on, a big program's image would hold pages of the file the asker handed in, perhaps with a pager the asker runs. That image is left unmarked and the log says so, so MEMORY_READ never reads it. Host test `marked_only_without_the_programs_own_file_pages` (in `make libc-test`'s imaged-share-test), with a mutant (File(1) in place of File(0)) caught.
    - *Proof for 12 and 13:* imagedask now sends two Loads whose image it made itself, with its own pager never answering: a mixed image and a clean paged one. imaged64-test checks both are refused within the second. They were, in 20 and 17 us, with nothing allocated before the probe. dynpaged64-test's late load still works (the image is marked).

## How I checked it

- Host: `make git-trust-host-test`, 7 passed. Hand mutants M1-M12 on git_trust.rs were each applied alone and restored, and all 12 were caught:
  - GIT_SSL_NO_VERIFY ignored;
  - "0" or "" not false;
  - a key alone taken as false;
  - the config taking precedence over GIT_SSL_CAINFO;
  - no `~/` expansion;
  - an empty file name kept;
  - DER not taken;
  - an unended block accepted;
  - padding mid-text accepted;
  - any BEGIN block taken;
  - a bad length accepted.
- `sh tools/cargo-https-test.sh host`: the git dependency was fetched, built and run, and both refusals held.
- Boots, one at a time in this worktree:
  - `make githttp64-test` failed once (Bugs 3), then passed.
  - `make cargo64-https-test` and `make aarch64-cargo-https-test` passed, git dependency included.
  - `make aarch64-procmacro-test` passed. rustc was linked ahead of time in 4.4 s under TCG, and the macro was linked late in 188 ms.
  - `make aarch64-cargo-procmacro-test` passed: serde_derive, syn and quote from the mirror, cargo's argument file, and the build script's rustc refused.
  - `make procmacro64-test` failed (Bugs 1), then passed.
  - `make cargo-procmacro64-test`, `make dynpaged64-test` and `make quickboot64-test` passed.
- Boot mutants, each restored and rebuilt after:
  - **G1**: `trust_only` keeps /etc/tls (the anchors not replaced). githttp64-test failed: "with another CA alone in http.sslCAInfo, the server's certificate was not refused". Caught.
  - **C1**: cargo's git transport given a bare curl handle instead of `http_handle(gctx)` (edited in build/cargo's tree). cargo64-https-test failed: "cargo did not fail on the git repository with only another CA trusted". Caught. This shows `http.cainfo` reaches libgit2's HTTPS only through cargo's handle.
  - **I1**: `PAGE_BIG_PROGRAMS` true, which is the branch as it was. procmacro64-test failed (Bugs 1). Caught.

## Not done

- **git built with curl** (the brief's "remote-https uses the same TLS"): not done, because TheTaaJ's own helper already serves https:// for git over the same `tls` crate (What was there). `http.sslCAInfo` and the refusal of `http.sslVerify` false are what it lacked. sslCAPath, GIT_SSL_CAPATH and pinnedPubkey are refused (Bugs 9). The client-certificate settings (sslCert, sslKey) are not read: the helper does no client certificates at all.
- **A big linked program paged from its own file** is off (Bugs 1). A late load into one would now work (Bugs 6), but by reading the whole image each time. To turn paging back on, link_late would have to read only the pages it needs (headers, the objects' table, the dynamic sections and symbols), or imaged would have to keep a readable copy of those. That belongs to j29's lane.
- **imaged can still wait on a pager the asker runs, through Prepare and LoadFile** (this predates the branch and is outside it). Any process may make a CLEAN paged object. Prepare maps the program file it is handed (`memory_map(file, false)`) and the plan reads page 0. LoadFile's unsigned library is read the same way. Either can wait on that pager. The fix belongs in an item of its own: make CLEAN a right that only fileserver and packagefs hold, or bound imaged's wait.
- **A late load into a program linked with a big library reads that image whole** (Bugs 6): its file pages are asked of packages once more, and copied into imaged's memory for the link (up to 256 MiB for one Load, `READ_LOAD_MAX`; none while memory is short). Only images imaged composed and marked are read this way, through packages (Bugs 12). A program can still hand in such an image of its own at every dlopen. No kernel host test was added for the mixed MEMORY_READ; dynpaged-test's late step boots it on both CPUs.
- **The AArch64 dynamic rustc is built by hand** (`make rustc-dynamic-aarch64`, about 40 minutes and 5.3 GB of build-dyn after x86_64's stage 1). Neither CPU's is in a package; the tests copy it onto their disk.
- **`[hold] node.N could not be kept: init's queue is full`** appeared some 30 times in aarch64-cargo-procmacro-test, while init hashed rustc's 161 MB for build-code under TCG. The test passed. fs's node holds were dropped, and said; a restart of fs would lose them. This was already the case: hold.rs's message comes from the full test of 2026-12-16. Not changed here.
- cargo's git transport needs `needs_custom_http_transport` no longer. The upstream function is untouched.

## The goals

Proc-macros now work on both CPUs under one init-enforced rule. git's https:// trusts what it is told and nothing less: a certificate check that cannot be turned off, with `http.sslCAInfo` honoured. cargo fetches git dependencies over HTTPS with the same trust as its registry.

## Testing note

tested on TheJat-WSL, 2026-12-26 (x86_64 with KVM; AArch64 under TCG), one boot at a time in this worktree:

- Host: `make git-trust-host-test`, 7 passed; 12 hand mutants (host), all caught; `sh tools/cargo-https-test.sh host`, passed; `cd servicefile && cargo test --release` not needed (no .service or .manifest change).
- `make githttp64-test` failed once (Bugs 3), then passed; boot mutant G1 caught.
- `make cargo64-https-test` passed; boot mutant C1 caught. `make aarch64-cargo-https-test` passed.
- `make aarch64-procmacro-test` and `make aarch64-cargo-procmacro-test` (after `make rustc-dynamic-aarch64`) passed.
- `make procmacro64-test` failed (Bugs 1), then passed (boot mutant I1).
- `make cargo-procmacro64-test` (lane-b's x86_64 dynamic rustc, read-only), `make dynpaged64-test` (big libraries still paged), `make quickboot64-test` (1.264 s) - passed; `make libc-test` passed after the last imaged.rs edit.
- After the review: githttp64-test's /g/pemca check made strict (below), then `make githttp64-test` passed again, and a script mutant (pemca given other.pem) was caught.
- After the independent review, second commit:
  - Host: `make git-trust-host-test`, 10 passed. 14 more hand mutants (R1-R14: each refusal passed over, the env not taking precedence over the config, integer zero, units, hex, sign, octal, a bad boolean, the password kept, the user dropped), each applied alone and restored: all caught. `sh tools/cargo-https-test.sh host` passed, and showed the host's cargo following https to http.
  - Boots:
    - `make dynpaged64-test` passed, with the late step;
    - `make githttp64-test` passed, with /g/userca;
    - `make cargo64-https-test` passed, with /gitredir/;
    - `make aarch64-dynpaged-test` passed: the late step took 242 ms under TCG;
    - `make aarch64-cargo-https-test`, `make procmacro64-test`, `make cargo-procmacro64-test` and `make quickboot64-test` passed;
    - `make libc-test` passed.
  - Boot mutants, each restored and rebuilt: K1 (the kernel's mixed read off) failed dynpaged64-test; G2 (the user dropped) failed githttp64-test; C2 (redirect protocols left open) failed cargo64-https-test. All caught.
  - The effective-URL check alone is a second layer: with the protocols open (C2) it was the one that stopped cargo, so it is shown working, but with the protocols set it never fires.
- After the re-review, third commit:
  - Host: kernel/abi `cargo test --release`, 146 passed, including `late_maps_and_mixed_reads_k261_rest_1`. kernel64's lib tests, 1316 passed.
  - Boots:
    - `make imaged64-test` failed once: imagedask sent Load version 4, which only LoadFile has. Load's version is 2, and the test then passed, with both of imagedask's own images refused (20 and 17 us);
    - `make dynpaged64-test`, `make procmacro64-test`, `make cargo-procmacro64-test` and `make quickboot64-test` passed;
    - `make aarch64-dynpaged-test` and `make aarch64-imaged-test` passed.
  - The guard (fourth commit): imaged-share-test 40 passed, with a mutant caught; `make dynpaged64-test`, `make procmacro64-test` and `make quickboot64-test` passed (dynbig still marked: its late load works).
  - Boot mutants, each applied alone and restored:
    - K2: the kernel reads any mixed object. imaged64-test failed: imaged waited on imagedask's pager, so no answer came within the second.
    - I2: imaged maps without RESIDENT. imaged64-test failed: the paged image hung imaged.
    - I3: imaged does not mark its mixed images. dynpaged64-test failed: the log line said "not marked", and the late load was refused ("an image imaged did not make, ...").
    - All three caught.
- Reviewed: the whole diff of both repos before each commit, as a reviewer would. Checked:
  - error paths: every failure in `trusted` stops the helper before any connection, and nothing falls back to /etc/tls once a file is named; `trust_only` changes nothing when it refuses;
  - bounds: `git config` output read to 64 KiB, then refused; the credential read keeps its 2 KiB; `piece[1..n.min(1 + max - said.len())]` stays within `n` and `max`;
  - handles: `git()` closes both of its channels and the process on every path, as `credential` did;
  - capability rules: build-code is untouched (init's rule is shared by both CPUs, and nothing AArch64-only was added); cargo's libgit2 HTTPS uses only cargo's curl handle;
  - no debug output left; the patch applies with no offset or fuzz.

  Reviewed again for the second commit, as a reviewer would:
  - the kernel's mixed read: it takes no lock across `read_paged` (the handle table's guard is dropped when the `let` ends), its bounds and READ are as for plain memory, it uses a kernel page buffer, and the caller's buffer is checked first;
  - imaged's copy: bounded at 256 MiB, reserved with `try_reserve_exact`, the handle closed on every early return, no unmap of a copy;
  - git2-curl: the option is set on every request, so a shared handle never carries one repository's setting to the next, and the effective-URL check comes before anything in the response is used;
  - the new refusals: each is said, none falls back to /etc/tls.

  Reviewed again for the third commit: the mark is set only on a mixed object imaged composed (`from_files > 0`), and only with the linker handle. A marked mixed object is never mapped late. RESIDENT refuses an alias of a clean object, because `clean_of` resolves the alias first. The one-byte probe comes before any allocation. The budget is one for the whole Load and is nothing while memory is short. Every early return in `images_of` closes the handle.

  Found by the review: the `git config` output was cut at 2 KiB (Bugs 5). /g/pemca's check was an `echo` that would have printed even if the clone failed; it now checks the clone's own commit (`pemca:SUBJECT`), and the script mutant shows it. The AArch64 comments called the disk "in memory"; they now say virtio-mmio. In imaged.rs the constant was among the `use` lines; it now comes after them.
