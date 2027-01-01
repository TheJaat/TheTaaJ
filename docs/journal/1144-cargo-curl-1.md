# cargo with no mirror ends with an error, not a panic (cargo-curl-1)

*Journal entry #1144 · TheJat-WSL, 2026-12-20. On `mak-1222` (d6dec55d2, TheKernel 5273f33). K261's port (`ports/cargo`, this side's): cargo-mirror-1's "Found, not fixed" (journal NNN-cargo-mirror-1, on `k261-1`). One change to `ports/cargo/cargo-taaj.patch` (curl-sys's build script), a boot step, no libc or kernel change.*

## Why

cargo-mirror-1 found that cargo on TheTaaJ, with no mirror named, panics:

```
thread '<unnamed>' (2) panicked at .../curl-0.4.50/src/multi.rs:132:13:
assertion failed: !ptr.is_null()
```

cargo goes for crates.io's index; the registry does not give it `net`; curl says "Unsupported protocol" (no TLS); and a thread panics because `curl_multi_init` returned NULL. cargo still printed its error, but a panic in a release tool reads as a crash, and the next person would chase curl.

## What it was

curl 8.21's multi handle makes a **wake-up pair** when it is made (`multi.c`: `Curl_wakeup_init`, under `ENABLE_WAKEUP`, which is on for every build with threads). `socketpair.c` picks how, in order: eventfd (`USE_EVENTFD`), a pipe (`HAVE_PIPE`), `socketpair` (`HAVE_SOCKETPAIR`), else **`wakeup_inet`: a TCP listener on 127.0.0.1, a connect to it, an accept**. curl-sys's build script defines none of the first three on TheTaaJ: it defines no `HAVE_PIPE` anywhere (upstream it relies on `HAVE_SOCKETPAIR` for Unix), and K261's patch took `HAVE_SOCKETPAIR` away on TheTaaJ (no Unix sockets in its C library). So curl fell through to `wakeup_inet`, whose first `socket(AF_INET, ...)` fails for a program without the network service - cargo, whose registry entry does not name `net` - and `curl_multi_new` gives NULL; the `curl` crate's `Multi::new` asserts it is not.

Nothing in the C library was missing: `pipe2` with `O_NONBLOCK | O_CLOEXEC` (pipe-nonblock-1), a non-blocking pipe read failing with EAGAIN, and `poll` over pipes and sockets together (`libc/src/poll.rs`) are all there. curl just was not told.

## Design

`HAVE_PIPE` and `HAVE_PIPE2` defined for `-taaj` targets in curl-sys's build script (the patch's existing `if !target.contains("-taaj")` gets an `else`). Then `wakeup_pipe` makes the pair with `pipe2(O_NONBLOCK | O_CLOEXEC)`; `Curl_wakeup_signal` writes a byte (EAGAIN on a full pipe is "already woken"), `Curl_wakeup_consume` reads to EAGAIN, and the read end is polled with the transfer's sockets. No network is needed to make a multi handle; one with network uses a pipe instead of a loopback connection (one channel instead of a TCP connection through the network service).

Weighed and not taken:
- `CURL_DISABLE_SOCKETPAIR`: no wake-up at all; `curl_multi_wakeup` would fail. cargo does not call it today, but a later cargo might.
- `socketpair` in the C library: a real piece of work (AF_UNIX), not needed for this.
- `HAVE_FCNTL` too: only for setting FD_CLOEXEC after a plain `pipe`; `pipe2` does it, and `HAVE_FCNTL` changes cf-socket.c's socket path as well. Left out.

**The test** (`tools/cargo-nomirror-test.sh`, `make cargo64-nomirror-test`): a project naming `itoa = "1"` and no `.cargo/config.toml`; on TheTaaJ `with programs cargo generate-lockfile` (resolving needs the registry; nothing is compiled, so no rustc on the disk). It must go for crates.io's index, say why it could not ("download of config.json failed"), end with 101, and nothing may print `panicked at`.

## Bugs

1. **cargo panicked in curl when no mirror was named** (evidence: cargo-mirror-1's mutation; here the control run below). Cause: curl's multi handle's wake-up pair fell back to a TCP connection to 127.0.0.1, which a program without the network cannot make (no `HAVE_PIPE` or `HAVE_SOCKETPAIR` on TheTaaJ). Fix: `HAVE_PIPE`, `HAVE_PIPE2` for TheTaaJ. Proof: the new step fails with fix10's cargo (built before the change) on the panic, and passes with this branch's cargo.

## Not done

- AArch64: cargo for AArch64 not rebuilt (the same patch builds both); `aarch64-cargo-test` and an AArch64 no-mirror run not made.
- With a network (a mirror over HTTP, or `net` given to cargo) the pipe is used the same way; not tried (no HTTP mirror exists for cargo on TheTaaJ; no TLS).
- `HTTP/2`: cargo's log still says "failed to enable HTTP/2, is curl not built right? ... Unsupported protocol" - cargo's own probe; TheTaaJ's curl has no HTTP/2 or TLS by design (K261). Harmless, not changed.

## The goals

Reliable: a tool that cannot reach the network says so and ends; no panic for the person to chase.

## Testing note

TheJat-WSL, KVM, under `flock /tmp/taaj-test64.lock`; the ISO of `mak-1222` (d6dec55d2) for every boot here. cargo rebuilt with `tools/build-cargo.sh build/cargo` (7 min), reading fix10's `host-tools` (rustc 1.100.0's release, LLVM) and `build/cxx/x86_64` without writing there.

- **Control**, `tools/cargo-nomirror-test.sh` with fix10's cargo (made before this change): **failed**, `FAIL: a program panicked: assertion failed: !ptr.is_null()` (`curl-0.4.50/src/multi.rs:132:13`), after cargo's own error.
- **Fixed**, the same with this branch's cargo: **passed** - "Updating crates.io index", `error: failed to get itoa ... download of config.json failed ... [1] Unsupported protocol`, `cargo said 101`, no panic.
- **cargo64-test's script** (`kernel64/scripts/cargo-test.sh`, run directly as `make cargo64-test` runs it) with this branch's cargo, fix10's rustc, lld and std: **passed** - hello with itoa from vendor/ built offline and ran, nothing built again, incremental after an edit 6.96 s (in full 12.09 s), `cargo test` 1 passed. So the pipe does not change what worked.
- **The mutation**: the fix taken out is the control above (fix10's cargo is this patch without the two defines): the new step fails on the panic.

Not run: `make cargo64-nomirror-test` as a make target (its recipe is the script with `$(CARGO_DIR)/cargo`; `cargo64` would have rebuilt cargo into this tree's `build/cargo`, which I built by hand with the same script), the AArch64 runs (Not done), `cargo-mirror-test.sh` (on `k261-1`, not here).

**How it combines with `k261-1`**: that branch changes `docs/items/era-25.md`'s K261 row too (one line), so the row conflicts textually - take both sentences. Its `cargo-mirror-test.sh` checks for a panic after a mirror-less mutation; with this fix that mutation fails on "cargo went for crates.io" alone, as its journal says it does now.
