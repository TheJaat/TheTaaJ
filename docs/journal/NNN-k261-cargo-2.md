# k261-cargo-2 (K261): build-code passed to nothing a holder starts, and handed by init alone - two reviews' security fixes for k261-cargo-1

*Journal entry · TheJat-WSL, 2026-12-25. On `k261-cargo-1` (TheTaaJ d0e2c8bfc, TheKernel 302fc283; unmerged). An independent review of k261-cargo-1 found three ways build-code reached code it was never meant for (A, C), one rule that was weaker than it read (B), and three smaller gaps. The user's decision stands: cargo carries the `build-code` right and hands it only to the signed system rustc; build scripts never get it. Files: `libc/src/spawn.rs`, `libc/src/imaged.rs`, `libc/programs/codecheck.c`, `codeload.c`, `codecarry.c`; `registry/src/protocol.rs`, `table.rs`, `lib.rs`; `user/src/bin/registry.rs`; `idl/registry.idl` (and what `make idl` writes from it); `servicefile/src/lib.rs`, `tests.rs`, `tests/user_files.rs`; `user/services/shell.service`; `user/src/bin/shell/login.rs`; `user/manifests/cargo.manifest`, `codeload.manifest`, `list.rs` (`codecarry.manifest` removed); `docs/shared-libraries.md`; K261's row; the `Makefile` (EXPECT_NAMES); TheKernel's `kernel64/scripts/imaged-test.sh` and `procmacro-test.sh`. A second review (2026-12-26) found the carrier itself still the rule's only guard; init now enforces it ("The second review", below) - more files: `user/src/bin/init.rs`, `user/services/init.conf`, `imaged.service`, `user/manifests/rustc.manifest`, `user/src/bin/shell.rs`, `user/src/lib.rs`, `libc/src/dynamic.rs`, `idl/imaged.idl`, TheKernel's `abi/src/lib.rs` and `kernel64/scripts/cargo-test.sh`.*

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

## The second review: init enforces it

A second independent review read the branch as it stood (parts 1-3) and said that B was no "inherent" limit but the hole: the rule lived in cargo's libc - any holder of the carried name could narrow `build-code` for itself (`carried.build-code` -> `build-code`, which NARROW allowed for that pair), so the carried name only marked a convention. A first answer (part 4, Bugs 10-13) closed the smaller holes; the coordinator then chose **Option B**: build-code goes in no namespace at all, and init hands it.

- **build-code is a startup handle**: `abi::startup::CODE` (bit 12; in `HANDLES`, so it goes in flag-bit order, before GROUP, which stays last). init holds imaged's build-code channel (`build_code_out`) and hands a copy with SEND alone. libc's dlopen of an unsigned file uses that handle (`taaj::build_code()`); with no handle there is no build-code, and nothing is looked up. No service file serves `build-code` (imaged.service's `serves` line is gone; user_files checks it).
- **A start asks for it**: `abi::init::CARRY_CODE`, bit 14 of Run's 16-bit flags (bit 15 is SHELL; bits 0-10 are startup flags, 11-13 free). Both numbers are final - MaK-WSL agreed to them (CARRY_CODE = 1 << 14, startup::CODE = 1 << 12) - and each is one named constant. A request with CARRY_CODE and EXEC, or BUILT_IN, or no IMAGE, is refused as an unknown request; CARRY_CODE is taken out of the flags the kernel sees.
- **init's four checks, on the very object it starts** (`carried_code` in init, the decision in `imaged::code_refusal`, host-tested; checked in this order, the first that fails is logged):
  1. **The flag** is set.
  2. **The asker holds `carried.build-code`**: the request came on that name's channel. A carried name now means a service of its own - `carried.X` is the registry's `X.carry` (`protocol::carried_service`), and `build-code.carry` is init's `carry.requests` (init.conf: `serves build-code.carry carry.requests send`). A request that arrives there was sent by a holder of the name; on init's own channel ("init") nothing is handed.
  3. **/bin/rustc as /bin/signed lists it**: the start sends the program's sealed file, never an image; init reads the trusted keys and /bin/signed from the root (`Trust::load(files, "/")`, files with a 5 s patience) and hashes that object at the size /bin/rustc has now. A disk with no key trusted signs nothing (`Answer::Signed` only).
  4. **Linked against shared libraries** (`imaged::dynamic` on the mapped object): a static rustc loads no proc-macro.
  init then asks imaged to prepare that same object and starts the image. **On a failure the program starts without build-code** (the choice asked for: start without CODE, or refuse - this branch starts it, so a rustc that cannot load a proc-macro fails with dlopen's EPERM and the reason, and a build without proc-macros works), and init logs "[init] build-code not handed to NAME: WHY". Handed, it logs "[init] build-code handed to NAME: ...".
- **init keeps supervising**: hashing rustc's 161 MB takes a while, so a CARRY_CODE start on `carried.build-code`'s channel is served on a thread of init's (`serve_request`, at most `CARRY_THREADS_MAX` 8 at once, 256 KiB stacks, finished threads joined at each request). Since the third review never on init's loop: past that, with no thread, or once a shutdown began it is refused busy (`abi::init::BUSY`, its handles handed back), and CARRY_CODE on "init" is ignored (Bugs 18).
- **Who asks**: libc's posix_spawn for every non-exec start of `/bin/rustc` outside a box, not started stopped, by a program that holds `carried.build-code` (`imaged::asks_on_carried`; CARRIED_TO) - on that name's channel (since the third review only then; before, also on "init", where init handed nothing); the channel is looked up for that start and let go of after it (not found: EPERM). The shell for a program typed by name whose manifest says `uses build-code` that it would give build-code to (`code_checked`: signed by a trusted key, dynamic, a usual session's grant): it strips the name, sets CARRY_CODE, sends the file and asks on `carried.build-code`'s channel - so the shell's path is init's too (the coordinator's question: simple, done). The shell no longer `uses build-code` (shell.service, USER_NAMES, EXPECT_NAMES); it keeps `carried.build-code`.
- **The registry**: a carried name's service is never renamed and never turned into what it carries - NARROW's carried -> plain is gone for everyone, and `code_named` lets no other name mean build-code or `X.carry`, nor those mean anything else. A lookup of a carried name is allowed now: it returns the channel to ask on, which loads nothing.

**A deviation from the brief, and why.** The brief asked init to check "the requester holds carried.build-code" with a LIST of the namespace the requester sent, failing closed. That proves nothing: the registry handle in a request is any channel the requester chose, and a fake registry answers any LIST it likes (there is no kernel call that says which service a channel's other end is). So the proof is the channel the request came on: only a holder of `carried.build-code` can send on `build-code.carry`, and init knows which of its channels it read the request from. No extra handle, no LIST, nothing to forge. The other three checks are as the brief says.

**What it does not stop - inherent to proc-macros.** Holding `carried.build-code` means being able to run code with build-code inside a rustc: the carrier chooses what rustc compiles and which proc-macros it loads. A proc-macro is arbitrary code run inside rustc at compile time, and so is a dependency's proc-macro and a library passed with `--extern`: in rustc's process they hold build-code and can load more code with it (the guard is rustc's own: a release rustc takes no `-Z` option, unstable target or feature without RUSTC_BOOTSTRAP, which init takes out of its environment; init's argument, path and `--sysroot` checks are defence in depth an asker sidesteps, since it chooses rustc's namespace - Bugs 19, 22, 23, 26). A build script cannot hold build-code, but it writes files cargo then uses - it can overwrite a proc-macro in target/deps that a later rustc, given build-code, loads: so code a build script wrote can still run with build-code, inside rustc. rustc's copy has no DUPLICATE and no TRANSFER, so none of it can hand build-code to another program, and a /bin/rustc it starts asks on "init" and gets nothing. The rule stops build-code spreading by accident - to build scripts, test programs, linkers, a rustc a build script starts; it does not protect the user from a dependency they chose to compile, nor from themselves. Said in libc/src/imaged.rs, registry/src/lib.rs and docs/shared-libraries.md.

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

**Bugs found by second review** (and by this branch's own work on it):

9. **Any holder of the carried name could make build-code for itself** (second review; Bugs 3 had called this inherent).
   - *Evidence:* table.rs `narrowed` allowed (`build-code`, `carried.build-code`) - the one pair a carried name was turned into what it carries; cargo, or anything in it, could narrow a namespace with build-code and start any program with it.
   - *Cause:* the rule was enforced by the carrier's libc, which the carrier runs.
   - *Fix:* Option B (above): build-code is no name; init hands it as a startup handle after its four checks; NARROW turns a carried name into nothing. *Proof:* registry tests (`a_carried_name_is_init_s_channel_never_what_it_carries`, `a_carried_name_s_service_is_never_renamed`); libc's `init_hands_build_code_only_when_all_four_hold`; mutants F1-F6; imaged64-test (exactly one "[init] build-code handed to rustc", the two refusals), boot mutant G1.
10. **LIST hid a withheld name nothing was registered under**, so while imaged restarted posix_spawn saw no build-code and handed the whole namespace on (second review).
    - *Fix:* a withheld name is listed, registered or not (part 4; `a_withheld_name_is_listed_registered_or_not`). Moot for build-code now (it is in no namespace), kept for carried names. *Proof:* mutant M1.
11. **build-code could be renamed** - NARROW, GIVE or a restored namespace could give it as another name, which libc's withholding by name did not see (second review).
    - *Fix:* `protocol::code_named` (part 4), now also for the carry service. *Proof:* `build_code_is_never_renamed`; mutants M2-M5, F10.
12. **The shell gave build-code to a static rustc, and on a disk with no key** - a static rustc's libc.a predates the withholding rule (second review).
    - *Fix:* `servicefile::code_checked` (part 4): only signed and dynamic; the carried name only signed. Now init checks both again on the object it starts. *Proof:* `build_code_needs_a_signature_and_a_dynamic_image`; mutants M6-M8; cargo64-test ("the program is not linked against shared libraries" for the static rustc).
13. **codeload.manifest (`uses build-code`) was in every shell** (second review, as codecarry's was). *Fix:* removed (part 4); imaged64-test starts codeload with programs only. *Proof:* user_files.
14. **CARRIED_TO could have named a /system program**, which `Trust::check` answers Signed by its path without hashing (second review). *Fix:* a test that CARRIED_TO names only /bin programs (`carried_to_programs_are_hashed`). *Proof:* mutant M10.
15. **The brief's own check could be forged** (found here, before code): a LIST over the requester's registry channel - see "A deviation from the brief". *Fix:* the request channel is the proof. *Proof:* imaged64-test's codecarry: a rustc started by a program without the name is asked on "init" and refused "not asked on carried.build-code's channel".
16. **A shadowed close would have closed `carried.build-code`'s channel twice** after a sent request (found by reviewing spawn.rs before building). *Fix:* the early-return closer (`give_up`) is used only before the send; the channel is closed once after it. *Proof:* read; boots.

**Found by third review** (k261-cargo-2's third review, 2026-12-26: the core held - build-code reaches only the signed rustc's bytes through the carry channel, sealed before hashed on one handle, no key fails closed, the shell's path widens nothing, the ABI right; Bugs 15's channel proof kept):

17. **init answered a start given build-code with rustc's process handle with DEBUG, DUPLICATE and TRANSFER** (third review).
    - *Evidence:* init.rs start_program sent the kernel's handle as it came (`spawn_from`; kernel ipc.rs: `DUPLICATE | TRANSFER | KILL | DEBUG`). The asker - cargo, or anything holding carried.build-code - could debug rustc (write its memory and registers, step it) and so make it LoadFile on build-code for anything, or pass the handle to any program.
    - *Fix:* when init hands build-code it answers with a copy with `abi::init::CODE_PROCESS_RIGHTS`: KILL - wait, end, signal and scheduling are all a parent needs (posix_spawn, waitpid, kill, the shell's jobs) - and TRANSFER, which the kernel needs for init to send it at all (a message's handles must have it and keep their rights: ipc.rs, cap.rs `remove_all`; the first boot with KILL alone refused every carried start, error 5). Handed on, it is still a handle that can only wait and end; no DEBUG, no DUPLICATE; a copy that cannot be made ends rustc and the start is refused. CARRY_CODE with STOPPED is refused (`imaged::carried_request_ok`), and posix_spawn never asks build-code for a start stopped for a scheduling level. *Proof:* abi's `a_process_given_build_code_cannot_be_debugged`; libc's `a_carried_start_is_a_file_with_a_reply_channel_never_stopped` (failed first); imaged64-test's codecarry looks through its own handles while each child runs for one it can copy with DEBUG - one for /codecheck's, none for the signed /bin/rustc's; mutants H1 (a boot), H5, H17, H18.
18. **init's loop could be made to wait on imaged and the file service** (third review).
    - *Evidence:* serve_request took CARRY_CODE on plain "init" onto its threads too, and with 8 busy (or in a shutdown) served it on the loop: imaged waited on 10 s twice, Trust::load against the file service, 161 MB hashed - by any program holding "init", build scripts among them.
    - *Fix:* CARRY_CODE on "init" is ignored - taken off, the start served as any other with no imaged or file-service work of init's; on the carry channel a start is served on a thread or refused busy (`abi::init::BUSY`, the request's handles handed back on the asker's reply channel), never on the loop, and no thread starts once a shutdown began (`imaged::carry_serving`). posix_spawn asks for build-code only when it holds carried.build-code, and asks again on busy (8 times, a tick more each, some 0.3 s), then starts rustc without build-code from imaged's image on "init"; the shell asks again as often, then says so. *Proof:* `a_carried_start_never_waits_on_init_s_loop` (failed first); mutants H2-H4; the boots' counts (every init decision is a cargo or carrier start of /bin/rustc).
19. **Weaker, done** (third review): REPLY is required with CARRY_CODE (`carried_request_ok`); an object larger than the signed file rounded up to a page, or not zero past it, is refused (`object_fits`, code_refusal's `fits`); given build-code, rustc may not take `-Z codegen-backend` or `-Z llvm-plugins` (every spelling: `-Zx`, `-Z x`, `=`, `_`), `--sysroot` or `@FILE` arguments (`code_arguments_refusal`: it is started without build-code, the reason logged - as every failed check), and is not given RUSTC_BOOTSTRAP (`environment_kept`); `--extern` proc-macros stay. *Proof:* `an_object_larger_than_the_signed_file_is_refused`, `rustc_given_build_code_loads_no_backend_and_no_other_sysroot`, `rustc_given_build_code_is_not_bootstrapped` (each failed first); mutants H6-H16.
20. **In a remote session, rustc typed by name was not started at all** (found here, checking the third review's SSH question).
    - *Evidence:* the shell asked for build-code by rustc's manifest alone, then looked `carried.build-code` up in its own namespace to ask on; a remote session (REMOTE_NAMES) has no such name, so the lookup failed and the shell said "build-code cannot be asked for" - since part 5.
    - *Fix:* the shell asks for build-code only if it holds the name (the main shell, or a session given it); otherwise rustc starts from imaged's image like any dynamic program. *Proof:* read; no boot runs a remote session's rustc (Not done).

**Found by fourth review** (k261-cargo-2's fourth review, 2026-12-26: KILL|TRANSFER cannot be widened, the environment strip is whole, `-C llvm-args` and `-C linker` load nothing into rustc, the size check and the serving refusals hold):

21. **A regression: cargo's argument file lost build-code** (fourth review). *Superseded by the fifth review (Bugs 26): the reading below was taken out; init takes the file unread. Kept as it was found.*
    - *Evidence:* a start whose request does not fit (16 KiB) fails with E2BIG - 7, as Linux's, so cargo's `command_line_too_big` matches - and cargo runs rustc again with `@/tmp/cargo-argfile.X`. Bugs 19 refused build-code for any `@FILE`: a big crate's proc-macros failed every time, since the third review.
    - *Fix:* init reads the file as rustc will (`argument_file`): through the namespace the program is given (the SERVICES handle the asker passes - the same rustc gets), from the directory it starts in, with every mount a program makes of its names (`taaj::with_mounts`); at most 1 MiB, at most 4 files; one level, as rustc (a word `@...` in the file is a word); lines as `str::lines` (`\r\n` too). The arguments are checked as rustc will see them; only a file that cannot be read (or is not text, or too big) refuses. init logs "[init] rustc: its argument file PATH read for build-code's checks". What rustc reads later may differ if its writer changes it between: the guard against that is the release rustc itself (below). Each look-up through the asker's namespace waits ANSWER_WAIT at most, on one of init's carry threads - never its loop. *Proof:* `an_argument_file_is_read_as_rustc_reads_it` (a 1200-flag file passes; a `-Z` in a file, `--target` at a file's end with its value after it, unreadable, binary, too big and too many files refuse); mutants P1, P12-P14; cargo-procmacro64-test's new `/long_app` step: 1200 `--cfg`s for every rustc, cargo's argument file read by init, build-code handed, the derive loaded, long_app run.
22. **The -Z filter missed grouped short options and custom targets** (fourth review).
    - *Evidence:* rustc's getopts reads `-OZcodegen-backend=x` and `-vZ codegen-backend=x` as `-O`/`-v` then `-Z`; `code_arguments_refusal` looked for `-Z` at a word's start only. `-Zunstable-options --target evil.json` names a target file that can choose its own codegen backend.
    - *Fix:* read as getopts reads: a word with one dash is a group of short options - those that take no value (`-h -g -O -v -V`) followed by the next letter, the first that takes one ending the group - and a Z in it refuses: **any** `-Z` now, not two names. `--target` naming a `.json` file refuses (`--target x` and `--target=x`), and RUST_TARGET_PATH is taken out of the environment (where a target named without `.json` would be looked for). **The first guard is not this filter**: a release rustc takes no `-Z` option and no unstable target unless RUSTC_BOOTSTRAP says so, and init takes RUSTC_BOOTSTRAP out of a rustc's environment when it hands build-code (Bugs 19); the filter is the second. *Proof:* `rustc_given_build_code_takes_no_z_option_target_file_or_sysroot` (failed first, on `-OZ...`); mutants P2, P8, P9, P11, P15.
23. **--sysroot through the path rustc is started as** (fourth review).
    - *Evidence:* init checks the signature of /bin/rustc's bytes, but started the object as whatever Run's `file` said. rustc finds its standard library - and codegen backends - beside its own path: the signed file started as /tmp/x/bin/rustc would take /tmp/x's.
    - *Fix:* init hands build-code only to a start whose `file` is exactly `/bin/rustc` (`imaged::started_as`, code_refusal's `named`); otherwise rustc starts without it, the reason logged. *Proof:* `build_code_only_for_rustc_started_as_bin_rustc`, `init_hands_build_code_only_when_all_four_hold` (failed first); mutants P3, P4; the boots' rustc - typed by name, started by cargo and codecarry - still handed.
24. **The busy fallback was silent** (fourth review).
    - *Evidence:* after 8 busy answers posix_spawn started rustc without build-code and said nothing; its proc-macros then failed with EPERM, for no reason a user could see. The 8 tries took some 0.3 s, all askers in step.
    - *Fix:* `imaged::after_busy`: asked again after 10 + 5n ticks and a part drawn from the clock and the pid (0-15 ticks) - 2.1 to 3.15 s in all, askers out of step - then posix_spawn writes "posix_spawn: rustc started without build-code: init busy" on standard error; the shell waits as long, then says init is busy. **Not done: a cache of init's hash verdict per sealed object.** It cannot be made safe: no kernel call says which object a handle is (no object id: a handle number is the holder's, and reused), and the file service hands a new sealed object for each read - the same bytes are a different object, and the same number a different object later. Keyed on anything a program can see, a verdict could be taken for an object it was not given for. *Proof:* `a_busy_answer_is_asked_again_for_2_to_3_seconds_then_said` (failed first); mutants P5-P7. The busy path is still not booted (Not done).
25. **Smaller, done** (fourth review): `refuse_busy` without a reply channel writes nothing on the carry channel every holder shares - its handles are let go of, that is all. `object_fits` takes the granularity from the object: whole kernel pages (call::PAGE_SIZE, what memory_object.rs counts frames by), or - a paged object, whose size is exact - the file's size exactly (mutant P10). **Not done: a refused argument's reason to the asker.** Not cheap: posix_spawn hands rustc's standard error inside the descriptors' table (abi::startup::DESCRIPTORS), not a channel init could write a line on, and every asker matches init's reply `ok` exactly - a reason in it would change the protocol for all. The reason is in init's log ("[init] build-code not handed to rustc: ..."); rustc itself then says its proc-macro needs build-code.

**Found by fifth review** (k261-cargo-2's fifth review, 2026-12-26: the line splitting matched rustc 1.100's, the getopts reading its option table, the borrowed handle and the asker's rights right; but init's reading of the file was itself the hole):

26. **init's argument-file read (Bugs 21) could be made to read for ever, and to lend init's memory** (fifth review).
    - *Evidence:* `@/dev/zero`, or a file of the asker's own file service, never ends: Files::read went on (the 1 MiB cap only stopped keeping bytes; TRUST_PATIENCE bounds each exchange, not how many), so eight such starts held every carry thread, and every rustc after them started without build-code until a reboot. And Files::read lends memory objects of init's (up to 4 MiB, READ|WRITE|TRANSFER) to the service it reads from - an untrusted one, charged to init's account, with no bound on how many. Besides, the read guarded nothing: the asker chooses rustc's whole namespace (any service may be named "files"), so it could show init one file and rustc another with no race - and so for `file` (Bugs 23) and `--sysroot`: /lib/rustlib is reached through that namespace too.
    - *Fix (the coordinator's decision, the simplest safe design):* init reads no argument file. A word `@PATH` is taken unread, and init says so - "[init] rustc: argument file PATH not read; the stable channel guards it". The arguments' check, the path check and the environment's strip stay, as cheap second lines; the journal and docs/shared-libraries.md now say plainly that **the guard is the stable channel plus the strip of RUSTC_BOOTSTRAP** (rustc 1.100's UnstableFeatures reads that variable alone), and that the argument, path and `--sysroot` checks are defence in depth an asker controlling the namespace can sidestep. `argument_file`, and the SERVICES handle carried_code was given for it, are gone. *Proof:* `an_argument_file_is_taken_unread` (`@/dev/zero` among them: nothing read, nothing refused; `--target @file evil.json` not taken for a target file; the words beside a file still checked); mutants Q1, Q2; cargo-procmacro64-test's /long_app: cargo's argument file taken unread, build-code handed.
27. **init printed an asker's strings as they came** (fifth review): a program's name or a path with a newline would have made lines of init's log - "[init] build-code handed to rustc" among them, which the boots read. Every untrusted string init prints on this path - the program's name in each build-code line and in "ended ... its handle could not be cut down", the argument file's path - goes through `imaged::Escaped`: printable ASCII as it is, a backslash doubled, any other byte `\xNN`, cut after 200 bytes with "...". *Proof:* `an_untrusted_string_is_escaped_and_cut_in_init_s_log`; mutants Q3-Q7.

**Found by sixth review** (k261-cargo-2's sixth review, 2026-12-26):

28. **init still printed a program's name raw on the ordinary start path** (sixth review).
    - *Evidence:* start_program's "[init] started NAME for a program" and "[init] did not start NAME for ...: ERROR" lines printed `run.name` as the asker sent it. Any program, not only a rustc, could start one named "x\n[init] build-code handed to rustc: ..." and forge the line the boots - and a reader of the log - take as build-code handed. Bugs 27 had escaped only the carried path.
    - *Fix:* both lines go through `imaged_decide::Escaped`, so now every println! of start_program and carried_code does. *Proof:* `init_prints_an_askers_strings_only_escaped` reads init's source, from start_program to the end of carried_code, and fails on any println! that shows `run.name`, `run.file` or `run.directory` other than as `Escaped(...)`; mutants R1-R3, one for each kind of line.
29. **The "argument file not read" lines were unbounded, and said before imaged had answered** (sixth review): one line for each `@` word - a thousand words, a thousand lines of init's log - and printed even when imaged then refused the program (the Err path). *Fix:* `imaged::UnreadFiles` keeps the first ARGFILES_SAID (4) paths and counts the rest. init names those, then says "[init] NAME: and N more argument files not read", and only once imaged has prepared the object and build-code is about to be handed, beside the "build-code handed" line. *Proof:* `at_most_four_argument_files_are_named_then_counted` (none, two, exactly four, six with a word between them, a thousand); mutants R4-R7.
30. **Custom targets under the sysroot - checked, no change** (sixth review): `--target TUPLE` without `.json` is looked up as `lib/rustlib/TUPLE/target.json` under the sysroot (after RUST_TARGET_PATH, which init strips), so init's `.json` check does not see it. rustc 1.100's `Target::search` refuses every custom target, by any of the three routes, without `-Zunstable-options` - the stable channel's guard, said now in docs/shared-libraries.md.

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

**After the second review** (parts 4 and 5, the same worktree):

- Host: `cd registry && cargo test --release` 43 passed (`a_carried_name_is_init_s_channel_never_what_it_carries`, `a_carried_name_s_service_is_never_renamed`, `a_withheld_name_is_listed_registered_or_not`, `build_code_is_never_renamed`); `cd servicefile && cargo test --release` 55 + 6 passed (no service uses or serves build-code; nobody but init holds carry.requests or serves `build-code.carry`; the shell's carried name served as `build-code.carry`); libc's `imaged.rs` 25 passed (`init_hands_build_code_only_when_all_four_hold`, `only_a_start_of_the_system_s_rustc_asks_for_build_code`, `carried_to_programs_are_hashed`, `a_withheld_name_is_never_handed_down`); `cd kernel/abi && cargo test --release` 103 passed (CODE's index, GROUP still last); `make idl-check` passed. iso64, cprogs64, libc-shared64, cargo64 built with no new warnings.
- Hand mutants, each alone, then put back:

| # | mutant | caught by |
|---|---|---|
| F1 | init skips the channel check | libc test |
| F2 | init skips the flag check | libc test |
| F3 | init skips the signature check | libc test |
| F4 | init skips the dynamic check | libc test |
| F5 | an image whose kind is unknown counts as dynamic | libc test |
| F6 | NARROW turns a carried name into plain again (for everyone) | registry test |
| F7 | NARROW's carried rule alone loosened | **survived**: equivalent - `code_named` refuses the same NARROW (defence in depth; F6 removes both) |
| F8 | a carried name means what it carries again | registry test |
| F9 | a lookup of a carried name refused again | registry test |
| F10 | the carry service under any name | registry test |
| F11 | asked on carried.build-code's channel without holding the name | libc test |
| F12 | every start asks for build-code | libc test |
| F13 | a carried name handed down | libc test |
| F14 | CODE not one of HANDLES | abi test |
| F15 | the shell `uses build-code` again | servicefile test |
| M1 | LIST hides unregistered withheld names | registry test |
| M2 | NARROW renames build-code | registry test |
| M3 | `code_named` one way only | registry test |
| M4 | GIVE hands a handle as build-code | registry test |
| M5 | a restored namespace without the rule | registry test |
| M6-M8 | the shell's build-code to a static image / with no key; the carried name with no key | servicefile test |
| M10 | CARRIED_TO names a /system program | libc test |
| G1 | init takes every request as asked on carried.build-code's channel | imaged64-test: "init did not hand build-code once" (a boot) |
| G2 | init takes every program as signed | imaged64-test: the changed /bin/rustc handed it too (a boot) |

24 of 25 caught, the one left equivalent.
- `make cargo-procmacro64-test`: passed - 26 "[init] build-code handed to rustc", 13 "not asked on carried.build-code's channel" (the build scripts' rustc and the cargo with nothing to carry); no namespace with a build-code name; the derive crate in 20.0 s, serde in 46.2 s.
- `make procmacro64-test`: passed - rustc typed by name handed build-code by init (3), the denied part none.
- `make cargo64-test`: passed - the static rustc refused: "not asked on carried.build-code's channel" (cargo `with programs`, 16) and "the program is not linked against shared libraries" (cargo by name, 4); none handed.
- `make imaged64-test`: passed (exactly one handed, the two refusals, codecarry and codecheck all passed) - first with part 5's code, and again at the end on the third try: the two tries before stood still in the kernel's own thread self-test (the "churn" of 100 yielding threads, before any program; both CPUs with interrupts off in the scheduler, `Queue::take` and `account_locked`; qemu-boot's NMI for the dump, "nothing new on the serial line for 40s"), with the host busy with other lanes' boots (load 12-15). The same stand-still as journal 932's Bugs 1, in code this branch does not touch; boot64-test and quickboot64-test passed with the same kernel between them.
- `make boot64-test`: passed (the shell's names, EXPECT_NAMES, with `carried.build-code` and no build-code).
- `make quickboot64-test`: passed (the shell in 4.3 s).

**After the third review** (Bugs 17-20, the same worktree):

- Host: libc's `imaged.rs` 30 passed (new, each failing first against a stub: `a_carried_start_never_waits_on_init_s_loop`, `a_carried_start_is_a_file_with_a_reply_channel_never_stopped`, `an_object_larger_than_the_signed_file_is_refused`, `rustc_given_build_code_loads_no_backend_and_no_other_sysroot`, `rustc_given_build_code_is_not_bootstrapped`; `init_hands_build_code_only_when_all_four_hold` with `fits` and the arguments); `make libc-test` passed; `cd kernel/abi && cargo test --release` 104 passed (`a_process_given_build_code_cannot_be_debugged`); `cd servicefile && cargo test --release` 55 + 6 passed. iso64, cprogs64, libc-shared64, cargo64: no new warnings.
- Hand mutants, each alone, then put back:

| # | mutant | caught by |
|---|---|---|
| H1 | init answers with rustc's handle as the kernel made it (DEBUG) | imaged64-test: "the signed /bin/rustc, given build-code, could be debugged by its starter" (a boot) |
| H2 | CARRY_CODE on "init" served on a thread | libc test |
| H3 | no free thread: served on the loop | libc test |
| H4 | a thread started after a shutdown began | libc test |
| H5 | CARRY_CODE with STOPPED | libc test |
| H6 | CARRY_CODE without REPLY | libc test |
| H7 | any larger object fits | libc test |
| H8 | `-Z codegen-backend` allowed | libc test |
| H9 | `-Z llvm-plugins` allowed | libc test |
| H10 | the `_` spellings allowed | libc test |
| H11 | `--sysroot=` allowed | libc test |
| H12 | `@FILE` allowed | libc test |
| H13 | `-Z name` as two words allowed | libc test |
| H14 | `RUSTC_BOOTSTRAP=1` kept | libc test |
| H15 | code_refusal ignores `fits` | libc test |
| H16 | code_refusal ignores the arguments | libc test |
| H17 | CODE_PROCESS_RIGHTS with DEBUG | abi test |
| H18 | CODE_PROCESS_RIGHTS with DUPLICATE | abi test |

18 of 18 caught.
- Found by the boots: the first imaged64-test with the handle cut to KILL alone refused every carried start ("cannot start /bin/rustc: error 5"; cargo-procmacro64-test with it: no build script started) - the kernel sends a handle only with TRANSFER (Bugs 17, fixed: KILL and TRANSFER). And codecarry's first look counted any handle that could be copied with DEBUG: a memory object is made with every right, DEBUG's bit among them, so the rustc runs counted one more (unsigned 2 for 1) - now each copy is asked whether it is a process's (process_wait_events, NOHANG), relative to the count just before the start.
- `make imaged64-test`: passed - "/codecheck: 1 handle(s) to debug it", "[init] build-code handed to rustc", "/bin/rustc: 0 handle(s) to debug it"; the changed /bin/rustc refused, its full handle seen ("/bin/rustc: 1"); exactly 2 init decisions in the carry part.
- `make cargo-procmacro64-test`: passed - 26 "[init] build-code handed to rustc" (23 in the cargo part, one per "cargo gave rustc:"), no refusal; the build script's rustc and the cargo with nothing to carry ask nothing.
- `make procmacro64-test`: passed - 3 handed (rustc typed by name in the main shell).
- `make cargo64-test`: passed - 4 "the program is not linked against shared libraries" (cargo by name, the static rustc), none of the second review's 16 "not asked on carried.build-code's channel": nothing asks without the name.
- `make boot64-test`, `make quickboot64-test`: passed (the shell in 1.6 s).

**After the fourth review** (Bugs 21-25, the same worktree):

- Host: libc's `imaged.rs` 33 passed (new: `an_argument_file_is_read_as_rustc_reads_it`, `rustc_given_build_code_takes_no_z_option_target_file_or_sysroot` in place of the third review's -Z test, `build_code_only_for_rustc_started_as_bin_rustc`, `a_busy_answer_is_asked_again_for_2_to_3_seconds_then_said`; `init_hands_build_code_only_when_all_four_hold` with `named`; the paged object and RUST_TARGET_PATH cases); `make libc-test` passed. abi, registry and servicefile unchanged. iso64, cprogs64, libc-shared64, cargo64: no new warnings.
- Hand mutants, each alone, then put back (all libc test):

| # | mutant | caught by |
|---|---|---|
| P1 | an argument file refused, as in the third review | `an_argument_file_is_read_as_rustc_reads_it` |
| P2 | grouped short options not followed (`-OZx` passes) | the -Z test |
| P3 | run.file ignored (`started_as` always true) | `build_code_only_for_rustc_started_as_bin_rustc` |
| P4 | code_refusal ignores `named` | `init_hands_build_code_only_when_all_four_hold` |
| P5 | the busy fallback silent (no line) | the busy test |
| P6 | the busy wait not drawn | the busy test |
| P7 | the busy wait as before (a tick more each, 0.3 s) | the busy test |
| P8 | `--target FILE.json` allowed | the argument-file test |
| P9 | `--target=FILE.json` allowed | the -Z test |
| P10 | a paged object larger than the file fits | `an_object_larger_than_the_signed_file_is_refused` |
| P11 | RUST_TARGET_PATH kept | `rustc_given_build_code_is_not_bootstrapped` |
| P12 | an argument file of any size | the argument-file test |
| P13 | any number of argument files | the argument-file test |
| P14 | an argument file's lines not checked | the argument-file test |
| P15 | -Z refused only as the first letter | the argument-file test |

15 of 15 caught.
- `make imaged64-test`: passed - "/codecheck: 1 handle(s) to debug it", one "[init] build-code handed to rustc" (codecarry's /bin/rustc, started as /bin/rustc), "/bin/rustc: 0"; the changed /bin/rustc refused.
- `make cargo-procmacro64-test`: passed, with the new `/long_app` step - three "[init] rustc: its argument file /tmp/cargo-argfile.X read for build-code's checks" (cargo's target probe, hello_derive, long_app), 32 "[init] build-code handed to rustc" in all and no refusal, "Compiling long_app", "long_app: derived by a proc-macro on TheTaaJ: Point" (and its `cfg!(k261_padding_1199)` held: the last of 1200 flags reached rustc).
- `make procmacro64-test`: passed - 3 handed (rustc typed by name: the shell's `file` is /bin/rustc).
- `make cargo64-test`: passed - 4 "the program is not linked against shared libraries", none handed.
- `make boot64-test`, `make quickboot64-test`: passed (the shell in 1.8 s).

**After the fifth review** (Bugs 26-27, the same worktree):

- Host: libc's `imaged.rs` 34 passed (new: `an_argument_file_is_taken_unread` in place of the fourth review's reading test, `an_untrusted_string_is_escaped_and_cut_in_init_s_log`); `make libc-test` passed. abi, registry and servicefile unchanged. iso64, cprogs64, libc-shared64, cargo64: no new warnings.
- Hand mutants, each alone, then put back (all libc test):

| # | mutant | caught by |
|---|---|---|
| Q1 | an argument file refused unread | `an_argument_file_is_taken_unread` |
| Q2 | `--target`'s value taken past an argument file | `an_argument_file_is_taken_unread` |
| Q3 | a newline shown as it is | the escape test |
| Q4 | any control byte shown as it is | the escape test |
| Q5 | a backslash not doubled | the escape test |
| Q6 | not cut | the escape test |
| Q7 | cut without "..." | the escape test |

7 of 7 caught. The fourth review's P1 and P12-P14 were of the reading, now gone; the rest still stand on code this round did not change.
- Boots, all passed: `make cargo-procmacro64-test` - three "[init] rustc: argument file /tmp/cargo-argfile.X not read; the stable channel guards it" (cargo's target probe, hello_derive, long_app), 32 "build-code handed", none refused, long_app run ("long_app: derived by a proc-macro on TheTaaJ: Point"); `make procmacro64-test` (3 handed); `make imaged64-test` (codecarry); `make cargo64-test` (4 "not linked": the static rustc refused build-code, as before); `make boot64-test`; `make quickboot64-test`. The dynamic rustc these need was rebuilt in this worktree (tools/build-rustc-dynamic.sh, RUSTC_JOBS=3; no other worktree written).

**After the sixth review** (Bugs 28-30, the same worktree):

- Host: libc's `imaged.rs` 36 passed (new: `at_most_four_argument_files_are_named_then_counted`, `init_prints_an_askers_strings_only_escaped`); `make libc-test` passed.
- Hand mutants, each alone, then put back (all libc test):

| # | mutant | caught by |
|---|---|---|
| R1 | the "started ... for" line prints the name raw (init.rs) | `init_prints_an_askers_strings_only_escaped` |
| R2 | the "did not start" line prints the name raw (init.rs) | `init_prints_an_askers_strings_only_escaped` |
| R3 | the "build-code handed" line prints the name raw (init.rs) | `init_prints_an_askers_strings_only_escaped` |
| R4 | no count of the files past the fourth | the argument-files test |
| R5 | every file named | the argument-files test |
| R6 | the last four kept, not the first | the argument-files test |
| R7 | five named, not four | the argument-files test |

7 of 7 caught.
- Boots, all passed: `make cargo-procmacro64-test` - three "argument file /tmp/cargo-argfile.X not read; the stable channel guards it" (each beside its "build-code handed"), no "more argument files" line (one file a start), 32 handed, none refused, long_app run; `make procmacro64-test` (3 handed); `make boot64-test`; `make quickboot64-test`.

**Disk** (C:, the lanes' floor 25 GB): 62 GB free at the start; cargo's tree 0.7 GB and the test disks, deleted after.

## The goals

`cargo build` with proc-macros works as before, and build-code reaches only the signed rustc that cargo starts: not cargo's other children, not what rustc starts, not a box, not through a failure, not with no key trusted; and the one thing it cannot stop - code inside a carrier or inside rustc - is said where it is decided.

## Not done

- **SSH**: a remote session (logind's REMOTE_NAMES: init, imaged, net, dev, settings, packages) has no `carried.build-code`, so cargo over SSH builds no proc-macro, and rustc typed by name there runs without build-code (Bugs 20). Whether REMOTE_NAMES should carry it for a remote developer: not added - the user decides.
- **A cache of init's hash verdict, and a refused argument's reason sent to the asker**: neither can be made safe or cheap (Bugs 24, 25).
- **The busy path is not booted**: 9 rustc asking at once never happened in the boots; `carry_serving` is host-tested, libc's and the shell's asking again read only.

- **AArch64's cargo-test step changed, not booted**: cargo-test.sh's `test` step now runs cargo by name (for every architecture); only x86_64 was booted here.
- **F7** survives as an equivalent mutant (above).
- **A boot with a disk with no key trusted**: init's signature check then fails (no key signs anything), host-tested only.
- **The thread self-test's stand-still** (Tests, imaged64-test): seen twice here, not looked into - kernel scheduler code, not this branch's.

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
- After the second review: host tests as listed (registry 43, servicefile 55 + 6, imaged.rs 25, abi 103), 25 hand mutants (23 host, 2 boots) - 24 caught, F7 equivalent; `make cargo-procmacro64-test`, `make procmacro64-test`, `make cargo64-test`, `make imaged64-test`, `make boot64-test`, `make quickboot64-test` - see Tests.
- After the third review: host tests as listed (imaged.rs 30, abi 104, servicefile 55 + 6), 18 hand mutants (17 host, 1 boot) - all caught; `make imaged64-test`, `make cargo-procmacro64-test`, `make procmacro64-test`, `make cargo64-test`, `make boot64-test`, `make quickboot64-test` - passed (see Tests; imaged64-test failed twice first, Bugs 17's rights and codecarry's look, both fixed).
- After the fourth review: host tests as listed (imaged.rs 33, `make libc-test`), 15 hand mutants (host) - all caught; `make imaged64-test`, `make cargo-procmacro64-test` (with cargo's argument file: /long_app), `make procmacro64-test`, `make cargo64-test`, `make boot64-test`, `make quickboot64-test` - passed.
- After the fifth review: host tests (imaged.rs 34, `make libc-test`), 7 hand mutants (host) - all caught; `make cargo-procmacro64-test`, `make procmacro64-test`, `make imaged64-test`, `make cargo64-test`, `make boot64-test`, `make quickboot64-test` - all passed.
- After the sixth review: host tests (imaged.rs 36, `make libc-test`), 7 hand mutants (host) - all caught; `make cargo-procmacro64-test`, `make procmacro64-test`, `make boot64-test`, `make quickboot64-test` - all passed.
- Reviewed: the whole diff of both repos before each commit, as a reviewer - error paths (the list and the narrow both refuse the start; nothing falls back to a copy; handles closed on each early return in `start`), the cache gone (no static left), bounds (`list_reply` with an empty buffer, 2112 bytes of names in 16 KiB), the registry's rules for every way a name enters a namespace (init, NARROW, GIVE, restore, register), capability rules (build-code given only by a carried name to a really signed /bin/rustc; a box and every other child get neither), and no debug output left. Found by the review: the shell's sessions would have lost cargo's carried name once NARROW stopped making it - USER_NAMES now has `carried.build-code`; the program of a user's own signed list (k106-dev-1) that says `carries` gains nothing its session does not hold. Found by the boots: Bugs 7. Second review, reviewed again as a reviewer: init's new path's error paths (every handle closed on each refusal: the passed handles, the image, the group, the code copy; the carried channel closed once, after the send - Bugs 16), threads (start_program shares no mutable state; finished threads joined; a shutdown serves on the loop), bounds (`given` 9 handles: CODE adds one), capability rules (build-code only as a startup handle with SEND; no namespace holds it; a lookup of the carried name gives only the channel to ask on), and the LIST-forgery deviation (Bugs 15). Third review, reviewed again as a reviewer: every handle on each new path - busy hands the request's handles back on the asker's reply channel or closes them, the asker closes them when it gives up, error replies' handles closed by libc and the shell, a busy fallback's image made from the returned file (closed if imaged refuses it); the reduced process handle (the original closed after the copy; no copy: rustc ended, the asker told); the CARRY_CODE bit stripped before the kernel's flags, on "init" too; no carried start served on the loop or in a shutdown (shutdown serves "init" alone); the zero tail read within the mapping; the shell's `carry` decided once, before the image and the channel (Bugs 20). Fourth review, reviewed again as a reviewer: the argument file read through the program's own namespace handle, borrowed - never closed by init - and the files channel init looked up closed after (Files closes no channel of its own; its mounts' File do); every look-up and read bounded (ANSWER_WAIT, TRUST_PATIENCE, 1 MiB, 4 files), on a carry thread; the getopts reading against rustc's short options (`-h -g -O -v -V` take no value); the busy line written once, before the fallback; refuse_busy without a reply channel writes nothing. Fifth review, reviewed again as a reviewer: no file read and no handle of the asker's used by init for the arguments any more (`argument_file` and carried_code's SERVICES handle gone); every untrusted string printed on this path escaped (`Escaped`) - and, after the sixth review, on the ordinary start path too, which a test of init's source now holds; the docs' guard said once, plainly, in docs/shared-libraries.md, imaged.rs's `code_arguments_refusal` and this entry.
