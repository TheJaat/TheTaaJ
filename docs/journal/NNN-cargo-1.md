# cargo on TheTaaJ (cargo-1)

*Journal entry #NNN · cargo-1, written on TheJat-WSL, 2026-12-10. K261's first step, in the `ci` lane; stacked on cmake-1 (with python-1, git-1 and ninja-1's C library). Repos: TheTaaJ and TheKernel (the boot test, basics.c).*

## Why

rustc runs on TheTaaJ (J21, entry 347), but a Rust project builds with cargo. J22 drives rustc from Makefiles today. K261 asks for cargo itself, building from a local mirror of crates first, with no network needed. On TheTaaJ, cargo now builds a project with a dependency from a directory of crates beside it, runs it, and runs its tests.

## What it is

**cargo 1.100.0** (its own version 0.101.0), for x86_64 TheTaaJ, by `tools/build-cargo.sh` (`make cargo64`):
- **Its sources and every crate it uses come from the rustc release `tools/build-rustc.sh` already unpacked:** `src/tools/cargo`, and `vendor/`, pinned by cargo's own `Cargo.lock` and checked by each crate's `.cargo-checksum.json`. Nothing is downloaded.
- **How it is built:** cross-compiled on the host, with the host's cargo 1.100.0 and the release's stage 1 rustc with its std for TheTaaJ. Its C (libcurl, libgit2, zlib, SQLite) is compiled by TheTaaJ's clang wrapper and linked by lld with TheTaaJ's C library, as rustc is. The program is 33 MB, stripped.
- **TheTaaJ's changes** (`ports/cargo/cargo-taaj.patch`, applied to copies of cargo's workspace and nine vendored crates):

| Where | What |
|---|---|
| cargo's `Cargo.toml` | On TheTaaJ only (target-specific dependencies): curl and curl-sys without TLS or HTTP/2; git2 without HTTPS or SSH (its credential helpers kept, `cred`); no git2-curl; clap without `wrap_help`. A new feature, `http-transport-none`: gix's client with no HTTP transport. `[patch.crates-io]` for the libc crate for TheTaaJ (rustc's, ports/rust) and the nine below. Everywhere else, cargo's features as before |
| cargo's `sources/git/utils.rs` | No git2-curl on TheTaaJ |
| cargo's `context/mod.rs` | With no `$HOME` (TheTaaJ has no users), the root's `/.cargo`, as the shell's `cd` takes `/` |
| cargo's `build_context/target_info.rs` | With an empty stderr from rustc, dylib, cdylib and proc-macro are taken as unsupported on TheTaaJ (Bugs, 4) |
| cargo's `workspace/profiles.rs` | Incremental compilation off by default on TheTaaJ, as on CI: rustc locks its session directory, and TheTaaJ's files keep no locks (ENOLCK) |
| tempfile 3.27, gix-index 0.53, gix-prompt 0.15 | Without rustix, which has no TheTaaJ: std's own rename, unlink and stat; no terminal prompts |
| getrandom 0.2.17, 0.3.4 | The C library's getrandom, as rustc's patch did for 0.2.16 and 0.3.3 |
| filetime 0.2.29 | utimensat, as on the BSDs |
| curl-sys 0.4.90 | libcurl configured for TheTaaJ: no peer names, no Unix sockets, thread-safe getaddrinfo |
| socket2 0.6.4 | msghdr's iovec count a size_t |
| jobserver 0.1.34 | Its pipe made inheritable in cargo itself, not in a `pre_exec` hook: std uses posix_spawn only when there is none, and TheTaaJ cannot fork |

**The C library:**

| What | Why, and checked |
|---|---|
| `sigwait` | libgit2 takes a pending SIGPIPE with it. clib on TheTaaJ: a pending signal taken without its handler, an alarm waited for, EINVAL |
| `_POSIX_THREADS` (unistd.h) | libgit2 asks it whether there are threads. clib |
| `SOCK_RAW`, `SOCK_RDM`, `SOCK_SEQPACKET`, `MSG_OOB`, `MSG_EOR`, `SO_OOBINLINE`, `IP_TOS` and kin, `TCP_KEEPIDLE` and kin, `struct ip_mreqn`, `struct ip_mreq_source` | Named for socket2, with Linux's numbers; refused as every option the sockets do not keep is (ENOPROTOOPT, EPROTONOSUPPORT) |
| **A pipe or a file as a child's standard error** (`spawn.rs`, `descriptors.rs`) | Handed down as descriptor 2, as 3 and up are (Bugs, 1). basics.c on TheTaaJ: a child's stderr read from a pipe |
| **A process named by a path over 64 bytes** (`spawn.rs`) | Named by its file's own name (Bugs, 2). cargo64-test: cargo runs its test binary by a 77-byte path |
| the libc crate's `madvise`, `sendmsg`, `recvmsg`, `msghdr`, `ip_mreqn`, `ip_mreq_source` (`ports/rust/libc-taaj.manifest`) | memmap2 and socket2; the C library has them (cmake-1) |

**`cargo64-test`** (`scripts/cargo-test.sh`): on TheTaaJ,
- in `/hello`, a project depending on `itoa`, which the host's `cargo vendor` put in `vendor/`, its source replacement in `.cargo/config.toml`;
- `cargo build --offline` compiles itoa, then hello; TheTaaJ's lld links it, and it says `hello: 42 is 42`;
- a second build compiles nothing;
- `cargo test --offline` builds the test binary and runs it: 1 passed.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which cargo | 1.100.0's, from the rustc release already built: the same Rust as rustc on TheTaaJ | A crates.io cargo: another download, and a different set of vendored crates to check |
| Its crates | The release's `vendor/`, already pinned and checked | `cargo vendor` from the network into `build/`: 300 MB more, downloaded, for the same crates |
| Network | None: curl without TLS (it still builds, for `file://` and plain HTTP), git2 without HTTPS or SSH, gix with no HTTP transport | OpenSSL for TheTaaJ (`vendored-openssl`): its Perl configure for a new system, and TLS is not what a local mirror needs. Ripping curl and git2 out of cargo: far more of the source changed |
| rustix (no TheTaaJ there) | Kept out of cargo's tree for TheTaaJ: three crates use std's calls instead; clap's terminal width dropped | A TheTaaJ backend for rustix: 245 errors, a port of its own |
| The kernel's process-name limit | libc names a long path's process by its file | Raising PROGRAM_NAME_MAX (abi, the kernel): the name is for logs; the file goes apart already |
| A child's stderr into a pipe | As descriptor 2 in the descriptors channel | Teaching the taaj crate's stderr to be a stream: every program, the abi's startup flags, MaK-WSL's init |
| rustc on TheTaaJ for the test | The release's stage 2 compiler already built (TheTaaJ-night's tree, read-only) | Building rustc again in this tree: 15 GB, more than C: has room for |
| Incremental builds | Off by default on TheTaaJ | File locks in the file service: a design of their own (Not done) |

## Bugs

1. **A child's stderr never reached a pipe.** Evidence: on TheTaaJ, cargo read rustc's answers on stdout, but rustc's warnings appeared on the screen and cargo saw an empty stderr. Cause: libc's spawn handed a pipe given as descriptor 2 to the new program as its startup STDERR handle, and the taaj crate writes stderr to the screen only (`user/src/lib.rs`: "for now that is always the screen"). Fix: a pipe or a file as descriptor 2 goes down the descriptors channel, as 3 and up do. The C library then writes it as a pipe or a file, and std's `eprintln!` writes through the C library. `2> file` is fixed the same way. Proof: basics.c, "a child's stderr into a pipe". rustc for TheTaaJ, linked before this fix, still writes to the screen: Bugs, 4.
2. **A program started by a path over 64 bytes failed with EIO.** Evidence: `cargo test` built the test binary and could not run it ("the file service or the disk failed"). Cause: the kernel holds a process's name to 64 bytes (`PROGRAM_NAME_MAX`), and libc named the process by its path, 77 bytes here. init passed on the kernel's refusal, and spawn made it EIO. Fix: such a process is named by its file's own name. Proof: cargo64-test's `cargo test`.
3. **cargo could not find a home.** TheTaaJ has no users, and no `$HOME` unless one is set. Fix: `/.cargo`, as above.
4. **cargo found rustc's answers one line short.** Evidence: "output of --print=file-names missing". rustc drops dylib, cdylib and proc-macro for TheTaaJ, and says so on stderr, which did not reach cargo (Bugs, 1). Fix: on TheTaaJ, an empty stderr means those three are unsupported. Once rustc is rebuilt against this C library, its stderr says so itself, and this fallback is not used.
5. **rustc could not start its linker.** It runs `rust-lld` by name, with a PATH of its own making, and std starts a program found so only by forking. Fix: the project names the linker by its path (`linker` in `.cargo/config.toml`).
6. **The build script did not link again after a new C library**: cargo tracks sources, not the libraries it links with. `build-cargo.sh` now removes the program when `libc.a` is newer.

## How I checked it

- `make cargo64`: from the release and the patch alone, `--frozen` (the lock is the patch's), 33 MB.
- `make libc-test`: unchanged (the new functions are checked on TheTaaJ, in clib and basics).
- `cargo64-test`: as above.
- Also: `basics64-test` (stderr into a pipe), `tcc64-test` (clib's `sigwait` and `_POSIX_THREADS` checks, and the C library compiled on TheTaaJ), and the boot tests touched-parts names.

## Not done

- **rustc for TheTaaJ against this C library** (`make rustc64` afresh): then rustc's warnings and its JSON messages reach cargo. Today they are shown on the screen, and Bugs 4's fallback is used.
- **File locks** (`fcntl`'s F_SETLK): rustc's incremental builds, and cargo's global-cache tracker (`database is locked`, a warning) need them.
- **Proc-macros** (serde's derive, and many others): rustc loads them as dynamic libraries, which TheTaaJ has none of (K216).
- **Network sources:** TLS for curl (rustls, or OpenSSL for TheTaaJ), git over HTTPS and SSH, and crates.io itself. A local registry (`cargo vendor`, or a directory of `.crate` files) is what works.
- **AArch64:** rustc for AArch64 TheTaaJ waits for J110.
- **std's `Command` with a changed PATH:** it starts a program found in that PATH only by forking. posix_spawnp with the new environment's PATH would do.

## Testing note

- `make cargo64` (needs `make rustc64` first, and rustup's 1.100.0): "CARGO .../cargo (33 MB)".
- `make cargo64-test CARGO_LLD=<lld for TheTaaJ>`: "cargo 1.100.0 on TheTaaJ built hello with itoa from vendor/ (offline), it ran; nothing built again; cargo test passed".
