# Era 25 · Build, toolchain and tests

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


**Done when**: a fresh clone builds and passes on a clean machine with one documented command; every push to a branch is built and tested automatically on a machine of ours, and the result is shown; `make test64` takes under a time set when the era starts, with no test that fails now and then; the tests' coverage of the kernel's crates is measured; and TheTaaJ can rebuild its own kernel and libc. Whose it is, and when, is for the user to say. Pointed to: J51-J54 (Test suite health), J45 and J46 (rebuilding on TheTaaJ), J15/R3 and J21/R4 (Rust's std and rustc, Era 9), K50 and K52 (flaky tests), the race hunt (entries 104, 105).

What is right: `make test64` (about 60 parts, `TEST64_PARTS`, on both CPUs) is run in full before every merge, with main merged in; host tests for every crate that can have them; the race hunt (`tools/race-hunt.sh`) runs the whole suite twenty times under KVM; timing tests follow written rules ("Before merging"); the toolchain is ours (host LLVM 23.1.5 built by `tools/build-host-llvm.sh`, step E) and C, C++ and LLVM itself are built for and on TheTaaJ.

What is missing: **no CI** - tests run only when someone runs them, on their own machine; `make test64` takes about 14 minutes on either machine (Measured times), `boot64-test`'s typing over 6 of them and some parts have failed now and then (K50, K52); nobody knows the tests' coverage; a fresh clone has never been tried on a clean machine (J54); the kernel image is near the BIOS loader's 3 MiB (J51, Era 21); the build is one big Makefile with a host-side script per port; and TheTaaJ cannot yet build its own kernel (no Rust on it before Era 9).

| # | Item | Size | Notes |
|---|---|---|---|
| J92 | **A clean build from a fresh clone**, in a container, with one documented command; the setup script (`tools/setup-wsl.sh`) checked by it | S | **Done (entry 133)**: `sh tools/clean-build.sh` - a fresh Ubuntu 24.04 in a rootless container, setup-wsl.sh from GitHub, a fresh clone over HTTPS, `make test64`; passed the first time |
| J93 | **Our own CI**: a machine of ours (TheJat-WSL suits it) that builds every pushed branch, runs the host tests and `make test64`, and posts the result where the branches are; no outside service gets the code to run | M | **Done (entry 136)**: `python3 tools/night-test.py --all` - `main`, and every branch of ours `main` does not contain whose newest commit was not tested, with `main` merged in; `make test64`; the result posted as a commit status (`MACHINE test64`) on the branch's commit, TheTaaJ's and TheKernel's; nothing pushed. Run when the user says. Never anyone else's pull request (rule 14) |
| J94 | **A faster `make test64`**: parts run in parallel up to the machine's CPUs, one disk image built once and shared, the boot shortened; measured before and after | M | **Done (entry 117)**: the shared builds not run again in the test phase (`make -o`), so LLVM's tools are linked once per run, not twice - 22% less CPU; `smp64-test` alone first; test disks `cache=unsafe`, Ctrl+C after a started program - two failures under load gone. LLVM's tools no longer linked on every run (entry 138: libc.a built again only when its inputs change and replaced only when it differs, TCC likewise - a `test64-shared` with nothing to do 51 s to 17 s). Left: the suite is bound by the machine's CPUs, not by waits - see the entries |
| J95 | **No flaky tests**: every part run 50 times in CI; each that ever fails is fixed or its limits measured again (K50, K52) | M | After J93 |
| J96 | **Coverage** of the host tests of the kernel's crates, kept in the journal; a floor that may only rise | S | **Done (entry 137)**: `make coverage` (`tools/coverage.py`) - 17 crates, rustc's instrumentation and llvm-cov of the pinned Rust, the tests' own lines left out; the floor per crate in `tools/coverage-floor`, raised by `make coverage-raise`; a part of `make test64`, about 20 s. Lowest: console 78%, abi 87%, fileserver 89% |
| J97 | **TheTaaJ builds itself**: libc and the C programs today (J45, J46), the kernel once Rust runs there (after R4) | L | After Era 9 |

### Added 2026-12-09: the user's comparisons with other systems (for later)

| # | Item | Size | Notes |
|---|---|---|---|
| K213 | **A soak test** (the user, 2026-12-09: for later). TheTaaJ under a steady load for 24-72 hours - programs started and ended, files written and read, the network, the desktop - counting stalls, restarts, leaks (memory, handles, frames) and the clock's drift. Run by the night runner on nights with a short queue. Why: the longest runs so far are test boots of minutes; reliability over days is unmeasured | M | In `sched`'s lane (`docs/lanes.md`) |
| K214 | **Faults injected at random times** (the user, 2026-12-09: for later). Any service or driver killed at a random moment, power cut at any point of a write, memory starved: many runs, counting the ones the system did not recover from. Why: `kill64-test`, the power-loss tests and `fuzz64-test` check chosen moments; random ones find the cases nobody thought of. Kills of TheJat-WSL's services (`services`, `network`) told to TheJat-WSL first | M | In `sched`'s lane (`docs/lanes.md`) |
| K215 | **The same failures on Linux** (the user, 2026-12-09: for later). The failures both can survive, done to both on this PC: a user-space service killed, a virtual disk pulled in the middle of a write, power cut during a write, memory starved. What each lost and how long it took to recover, side by side - the first fair reliability comparison with another OS (Windows and macOS would follow the same way where they can be run) | M | In `sched`'s lane (`docs/lanes.md`) |

### Added 2026-12-09: the developer's tools around the compilers (for later)

| # | Item | Size | Notes |
|---|---|---|---|
| K260 | **git on TheTaaJ** (the user, 2026-12-09: for later): **first of these** - with it TheTaaJ works on its own code (clone, commit, push over SSH, after K185); a port of git, or a smaller implementation of the same format | L | In `ci`'s table (`lanes-1`, TheJat-WSL, 2026-12-09) |
| K261 | **cargo on TheTaaJ** (the user, 2026-12-09: for later): Rust's package and build tool, so Rust projects build as they do elsewhere; J22 drives rustc from Makefiles today. Crates from a local mirror first (no network needed) | L | In `ci`'s table (`lanes-1`, TheJat-WSL, 2026-12-09); after J22 |
| K262 | **A real debugger** (the user, 2026-12-09: for later): lldb (LLVM is already ported, entries 73-76, 340) on TheTaaJ's own debugging calls (entry 170) - source lines, breakpoints, threads, C, C++ and Rust | L | In `ci`'s table (`lanes-1`, TheJat-WSL, 2026-12-09) |
| K263 | **CMake and Ninja** (the user, 2026-12-09: for later): the build systems most C and C++ projects need (LLVM's own among them) | M | In `ci`'s table (`lanes-1`, TheJat-WSL, 2026-12-09) |
| K264 | **Python** (the user, 2026-12-09: for later): CPython ported, for the many builds and tools that need it (and TheTaaJ's own `tools/`) | L | In `ci`'s table (`lanes-1`, TheJat-WSL, 2026-12-09); easier after K216 (its extension modules are shared libraries) |
| K265 | **Big tools start fast** (the user, 2026-12-09: for later): on AArch64 `ld.lld --version` takes 7.6 s, its 46 MB loaded at about 6 MB/s, clang's 82 MB 13 s (entry 76's notes) - with K212's prepared images and faster file reads, a big compiler starting in well under a second | M | With K212 (MaK-WSL/sched); measured on branch `spawn-1` (`NNN-spawn-1.md`, `schedbench load`) |

