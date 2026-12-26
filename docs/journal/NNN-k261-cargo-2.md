# k261-cargo-2 (K261): build-code passed to nothing a holder starts - a review's security fixes for k261-cargo-1

*Journal entry · TheJat-WSL, 2026-12-25. On `k261-cargo-1` (TheTaaJ d0e2c8bfc, TheKernel 302fc283; unmerged). An independent review of k261-cargo-1 found three ways build-code reached code it was never meant for (A, C), one rule that was weaker than it read (B), and three smaller gaps. The user's decision stands: cargo carries the `build-code` right and hands it only to the signed system rustc; build scripts never get it. Files: `libc/src/spawn.rs`, `libc/src/imaged.rs`, `libc/programs/codecheck.c`, `codeload.c`, `codecarry.c`; `registry/src/protocol.rs`, `table.rs`, `lib.rs`; `user/src/bin/registry.rs`; `idl/registry.idl` (and what `make idl` writes from it); `servicefile/src/lib.rs`, `tests.rs`, `tests/user_files.rs`; `user/services/shell.service`; `user/src/bin/shell/login.rs`; `user/manifests/cargo.manifest`, `codeload.manifest`, `list.rs` (`codecarry.manifest` removed); `docs/shared-libraries.md`; K261's row; the `Makefile` (EXPECT_NAMES); TheKernel's `kernel64/scripts/imaged-test.sh` and `procmacro-test.sh`.*

## What was there (searched first)

- **K261's row** ends at k261-cargo-1 (unmerged); `git branch -r | grep -i k261` lists k261-1, k261-arm-1, k261-cargo-1, k261-macros-1, k261-macros-2, k261-tls-1 - nothing after cargo-1. This branch is cargo-1 plus new commits.
- **k261-macros-2's and k261-cargo-1's journals**: build-code is imaged's second channel; the shell gives it by manifest; names were inherited by everything a program starts (posix_spawn duplicated its registry handle) unless the program was a carrier; the carrier test (`carrier()`) was asked of the registry once and kept; the shell made `carried.build-code` from its own `build-code` by NARROW.
- **No test-only manifests exist** as a kind: list.rs builds every `.manifest` into every shell (codeload's, `uses build-code`, among them since k261-macros-2). How imaged64-test already names programs - codecheck copied as /bin/rustc to get rustc's manifest - is the way out used here (Bugs 8).

## The findings, and what was done

**A. A failed list made a carrier a non-carrier for good** (`carrier()` cached any answer, an error as "no"), and a non-carrier duplicated its whole registry - `carried.build-code` with it - to everything it started.
- posix_spawn now asks the registry for this program's names **at every start** (`start`, before the signature check), keeps nothing, and refuses the start (EPERM) if the list cannot be had. `carrier()` and its static are gone.
- Whenever the names hold anything withheld (`imaged::withheld`: a carried name, or build-code itself), the child gets a namespace of its own without it - not "if this program is a carrier" but "if this namespace holds one", from the answer of this start (`imaged::handing`).
- A namespace that cannot be made refuses the start; it never falls back to a copy (`imaged::registry_for`, host-tested with a refusing narrow).
- The registry's LIST answered OK with an empty list when the names did not fit (`encode(...).unwrap_or(0)`): now NOT_FOUND alone (`protocol::list_reply`, host-tested; idl/registry.idl says so). It cannot happen today (64 names of 32 bytes are 2112 of a 16 KiB message), but an empty OK is exactly "holds no withheld name".

**B. NARROW lets a carrier mint `build-code` for itself.** Inherent, and now said plainly - registry/src/lib.rs, servicefile's docs, cargo.manifest's comment, docs/shared-libraries.md: *a carrier is trusted to hand it only to rustc; the guarantee is about everything the carrier runs*. That is why only a signed program's manifest may say `carries`. What was cheap is enforced:
- **Only init makes a carried name.** NARROW and GIVE refuse `carried.X` from a plain `X` (before: the shell made cargo's `carried.build-code` from its `build-code` that way - and so could rustc, or a proc-macro in it, have made itself a carrier). The shell's namespace now has `carried.build-code` from init (`shell.service`: `uses carried.build-code`), and a carried name in a namespace init makes means the service it carries (`Table::add_namespace`). The shell gives it to cargo as itself (servicefile's `manifest` gives `carries build-code` as (`carried.build-code`, `carried.build-code`)), and to a user's session (USER_NAMES).
- **No `carried.carried.x`, no `carried.`**, in NARROW, GIVE, init's namespaces or a restored one (`protocol::carried`, `well_carried`); no service registered under a carried name; no handle given (GIVE) under one; a service file may use no carried name but `carried.build-code` (servicefile), and only the shell does (user_files).

**C. rustc's children inherited build-code.** rustc holds a plain `build-code` and is no carrier, so its linker - and a project's `linker = "./evil"` in `.cargo/config.toml`, or `RUSTFLAGS=-C linker=...` - had it.
- posix_spawn hands build-code itself to **no** program (`imaged::handed_on`): the only way a started program gets it is a carried name handed to the signed /bin/rustc. rustc's own children never do. k261-cargo-1's test that a plain build-code was inherited (`handed_on("build-code", "bin/sh", false)`) now checks the opposite (`build_code_itself_is_never_inherited`).
- A program in a tree of its own gets neither a carried name nor build-code (`sandbox_registry`).
- **Proc-macros run inside rustc** and so hold build-code in that process: inherent to proc-macros (arbitrary code at compile time), said in libc/src/imaged.rs and docs/shared-libraries.md. What a macro starts through libc gets nothing - checked by codecheck (as /bin/rustc, holding build-code) starting a child, and by procmacro-test's "rustc gave ..." lines for the real linker.

**Weaker, handled:**
- **`program_signed` took `Answer::NotChecked` (no key trusted) as signed**, so with no trusted keys any /bin/rustc got build-code from a carrier. Now only `Answer::Signed` counts. (The shell's own rule for manifests on a disk with no key is unchanged - Not done.)
- **`codecarry.manifest` was in every shell.** Removed: imaged64-test puts codecarry on its disk as /bin/cargo (signed), so it gets cargo's manifest - as codecheck is /bin/rustc. Only `cargo` carries (`who_may_load_unsigned_code_says_so`).
- **The 256-namespace pressure** (below) and **a failed narrow fails closed** (`a_start_gets_a_namespace_of_its_own_whenever_something_is_withheld`; the registry's own refusals in `a_carried_name_is_handed_on_never_found`).

**The registry's namespaces (256, `NAMESPACES_MAX`).** Every program a holder starts now has a namespace of its own while it runs: each rustc's linker, as each rustc, build script and test program of cargo's already had. `cargo build -jN` holds about 2N at once (N rustc, N linkers) besides the shell's ~1 per program. A full table refuses the NARROW, so the start fails with EPERM - a failed build, never a right handed down. Worth watching with big `-j`; not seen in the boots.

**What a start costs now:** one registry LIST per start for every program (it was one per process, kept): a round trip to the registry, small beside reading the file and init's spawn. A program holding nothing withheld still duplicates its handle as before; the signature (the whole image hashed) is checked only when a carried name may go to that program.

## Bugs

1. **A carrier whose first registry list failed handed `carried.build-code` to everything it started, for the rest of its life** (review, A).
   - *Evidence:* spawn.rs `carrier()`: `services.list().ok()...is_some_and(...)` stored as 1 ("not a carrier") on any error; `child_registry` then returned a duplicate of the registry handle.
   - *Cause:* a cached answer that treated an error as "no", and a decision on "is a carrier" instead of "what does this namespace hold".
   - *Fix:* the list at every start, an error refusing it; a namespace of the child's own whenever any withheld name is held. *Proof:* imaged.rs tests; mutants L2-L4; imaged64-test.
2. **The registry's LIST answered an empty OK when the names did not fit** (review, A).
   - *Evidence:* user/src/bin/registry.rs: `abi::arguments::encode(...).unwrap_or(0)` then `send(&answer[..=length])` - [OK] alone.
   - *Cause:* "the names always fit" (a comment from when namespaces had 16 names).
   - *Fix:* `protocol::list_reply` - NOT_FOUND alone if they do not fit. *Proof:* `a_list_that_does_not_fit_is_refused`; mutant R7.
3. **Anyone holding build-code could make itself a carrier** (review, B).
   - *Evidence:* table.rs `narrowed`: `carried(new) == Some(old)` allowed (`carried.build-code`, `build-code`); the cargo-1 test made cargo's namespace that way.
   - *Cause:* the shell's way of giving the carried name was the general rule.
   - *Fix:* only init makes carried names (shell.service, `add_namespace`); NARROW/GIVE refuse it; `carried.carried.x` refused everywhere. *Proof:* registry tests; mutants R1-R6; imaged64-test ("shell gave cargo: ... carried.build-code").
4. **rustc's linker, or a project's own linker, got build-code** (review, C).
   - *Evidence:* `child_registry` duplicated the registry for any non-carrier; rustc is one.
   - *Cause:* build-code itself was inherited, as every name was.
   - *Fix:* `handed_on` never gives build-code; a holder's children get a namespace of their own. *Proof:* imaged64-test: "rustc gave codecheck: files tmp dev proc packages init swap imaged", "codecheck: a program it starts is given no build-code", "codeload gave codecheck: files init swap imaged"; procmacro tests' "rustc gave" lines; mutant L1, boot mutant B1.
5. **With no trusted key, any /bin/rustc was given build-code** (review).
   - *Evidence:* `program_signed`: `Answer::Signed | Answer::NotChecked`.
   - *Cause:* the shell's rule for a disk with no key, copied.
   - *Fix:* `Answer::Signed` only. *Proof:* read; no boot has a carrier on a disk with no key (Not done).
6. **A test program's carrier manifest was in every shell** (review).
   - *Evidence:* list.rs: ("codecarry", ...), `carries build-code`.
   - *Fix:* removed; codecarry runs as /bin/cargo on imaged64-test's disk. *Proof:* user_files (`["cargo"]`); imaged64-test.
7. **posix_spawn read the trusted keys from the current directory, so cargo-1's signature check never ran in cargo's boots** (found by cargo-procmacro64-test here).
   - *Evidence:* first run of cargo-procmacro64-test: "FAIL: cargo did not hand build-code to rustc: [registry] cargo gave rustc: files tmp dev proc packages init swap imaged" - every rustc without build-code, though /bin/rustc was signed and build.pub trusted; imaged64-test, whose carrier ran from /, passed.
   - *Cause:* `program_signed` loaded `Trust::load(files, "")`: "" is the program's current directory, and cargo builds in /app - no packages/trusted there, so `Trust::NoKeys` and `NotChecked`. k261-cargo-1 counted NotChecked as signed, so its boots passed with nothing checked: an unsigned /bin/rustc would have been given build-code by cargo run from any project. With NotChecked refused (Bugs 5), nothing was handed on at all.
   - *Fix:* `Trust::load(files, "/")`: the root's keys and list whatever the directory. imaged64-test now runs the carrier from /target (`cd /target`, `cargo`). *Proof:* imaged64-test passed from /target; cargo-procmacro64-test (Tests).
8. **The test's carrier needed a manifest of its own only because of its name.**
   - *Evidence:* the shell names a program by its file's name; imaged64-test already copied codecheck as /bin/rustc.
   - *Fix:* the same for codecarry, and codecarry names each child by its file (argv[0] "rustc"), so the registry's log says "cargo gave rustc" and "rustc gave codecheck". *Proof:* imaged64-test.

## Tests

**Host:**

- `cd registry && cargo test --release`: 40 passed (new: `a_give_never_makes_a_carried_name`, `a_list_that_does_not_fit_is_refused`; `a_carried_name_is_handed_on_never_found` with init's carried name, the refused mints and `carried.carried.x`).
- `cd servicefile && cargo test --release`: 54 + 6 + 0 passed (a service's carried name; `carries` as the shell's own; only the shell uses carried.build-code; only cargo carries).
- `make libc-test`: passed - `imaged.rs` 23 (new: `build_code_itself_is_never_inherited`, `a_start_gets_a_namespace_of_its_own_whenever_something_is_withheld` - with a refusing narrow that must fail the start, never copy; `a_carried_name_goes_to_the_signed_rustc_alone` without k261-cargo-1's inheritance line).
- `make idl-check`: passed (only a comment of registry.idl changed; no layout).
- iso64, cprogs64, libc-shared64, cargo64: no new warnings.

**Hand mutants** (each alone, under `systemd-run ... MemoryMax=3G`, then put back):

| # | mutant | caught by |
|---|---|---|
| R1 | NARROW makes `carried.X` from `X` again | registry test |
| R2 | `carried.carried.x` accepted by `protocol::carried` | registry test |
| R3 | init's carried name meaning itself, not what it carries | registry test (not listed) |
| R4 | `add_namespace` without the carried check | registry test |
| R5 | a service registered under a carried name | registry test |
| R6 | GIVE hands a handle under a carried name | registry test |
| R7 | LIST answers OK with nothing when the names do not fit | registry test |
| S1 | a service may use any carried name | servicefile test |
| S2 | `carries build-code` made from build-code again | servicefile test |
| S3 | used and carried both allowed | servicefile test |
| L1 | build-code inherited as before | libc test |
| L2 | build-code not withheld (carried names only) | libc test |
| L3 | a failed narrow falling back to a copy | libc test |
| L4 | nothing kept: a copy instead of no names | libc test |
| L5 | the signature asked (the image hashed) at every start | libc test |
| B1 | posix_spawn always duplicating (`Handing::Same`) | imaged64-test: "codecheck did not pass its three runs (codeload's child given build-code?)" (a boot) |

16 of 16 caught. Bugs 7's `Trust::load(files, "")` was caught as the code stood, by cargo-procmacro64-test's first run; imaged64-test's new `cd /target` step is there for it (not run against it as a mutant).

**Boots** (TheJat-WSL, x86_64 with KVM, one at a time in this worktree; rustc's trees, cargo's vendor/ and lld read from other trees, read-only):

- `make imaged64-test`: passed - "shell gave cargo: files tmp dev proc packages init carried.build-code swap imaged", "cargo gave codecheck: files tmp dev proc packages init swap imaged", "cargo gave rustc: ... build-code=carried.build-code ...", "rustc gave codecheck: files tmp dev proc packages init swap imaged", "codecheck: a program it starts is given no build-code", "codeload gave codecheck: files init swap imaged"; again after Bugs 7, the carrier from /target: passed.
- `make cargo-procmacro64-test`: failed first (Bugs 7), then passed - 23 rustc "cargo gave rustc: ... build-code=carried.build-code", 5 build scripts without it, 11 "rustc gave rust-lld: files tmp dev proc packages init swap imaged" (none with build-code); the derive crate in 18.0 s, serde in 36.2 s.
- `make procmacro64-test`: passed - "rustc gave rust-lld: files tmp dev proc packages init swap imaged" twice.
- `make cargo64-test`: passed (the static rustc of before K261's dynamic one).
- `make boot64-test`: failed once on check-boot's leak rule (settingsd and power one channel more each, fs restarted with 4 more - the registry 77 handles at both `ps`; k261-macros-2's entry saw the same), passed on the rerun with nothing changed; the shell's names (EXPECT_NAMES) with `carried.build-code` after build-code.
- `make quickboot64-test`: passed.

**Disk** (C:, the lanes' floor 25 GB): 62 GB free at the start; cargo's tree 0.7 GB and the test disks, deleted after.

## The goals

`cargo build` with proc-macros works as before, and build-code reaches only the signed rustc that cargo starts: not cargo's other children, not what rustc starts, not a box, not through a failure, not with no key trusted; and the one thing it cannot stop - code inside a carrier or inside rustc - is said where it is decided.

## Not done

- **The shell's own rule on a disk with no trusted key** still gives a /bin program its manifest's names unchecked (`signed_manifest`: `NotChecked`) - rustc its `uses build-code` among them. As the shell says: whatever could write /bin could write a key. Not changed here (the review asked for posix_spawn's rule).
- **codeload.manifest** (`uses build-code`, imaged64-test's) is in every shell too, as codecarry's was. It could go the same way (a copy named as a manifest's program); left, as the review named codecarry's only.
- **A boot with a carrier on a disk with no key**, for Bugs 5's other side: not written.
- **Namespace pressure** under a big `cargo build -j`: not measured.
- **Programs linked with libc.a before this branch** keep the old rule until built again: the static rustc (`make rustc64`, cargo64-test's) hands its children whatever it holds - rustc.manifest gives it build-code by name, though it cannot load a proc-macro. The dynamic rustc uses libc.so and has the new rule at once.

## Testing note

tested on TheJat-WSL, 2026-12-25 (x86_64 with KVM), one boot at a time in this worktree:

- Host: `cd registry && cargo test --release` - 40 passed; `cd servicefile && cargo test --release` - passed; `make libc-test` - passed (imaged.rs 23); `make idl-check` - passed. 16 hand mutants (15 host, 1 boot): all caught.
- `make imaged64-test` - passed (the carrier as /bin/cargo from /target; the signed /bin/rustc's child and codeload's child given no build-code).
- `make cargo-procmacro64-test` (needs `make rustc-dynamic64` and `make cargo64`) - failed once (Bugs 7), then passed: cargo hands build-code to its rustc alone, rustc's linker gets none.
- `make procmacro64-test`, `make cargo64-test`, `make quickboot64-test` - passed.
- `make boot64-test` - failed once (check-boot's leak rule: settingsd and power one channel more each, the flake k261-macros-2's entry saw), passed on the rerun.
- Reviewed: the whole diff of both repos before each commit, as a reviewer - error paths (the list and the narrow both refuse the start; nothing falls back to a copy; handles closed on each early return in `start`), the cache gone (no static left), bounds (`list_reply` with an empty buffer, 2112 bytes of names in 16 KiB), the registry's rules for every way a name enters a namespace (init, NARROW, GIVE, restore, register), capability rules (build-code given only by a carried name to a really signed /bin/rustc; a box and every other child get neither), and no debug output left. Found by the review: the shell's sessions would have lost cargo's carried name once NARROW stopped making it - USER_NAMES now has `carried.build-code`; the program of a user's own signed list (k106-dev-1) that says `carries` gains nothing its session does not hold. Found by the boots: Bugs 7.
