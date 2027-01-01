# bt-fuzz-fix-1: the bt_classic fuzz target builds again (the `class` field of a classic bond)

*Journal entry #NNN · TheJat-WSL, 2027-01-01. TheTaaJ: fuzz/src/bin/bt_classic.rs. Found by MaK-WSL while building pdf-1 (mailbox 672).*

## Why

`tools/fuzz.sh build` failed on main: `fuzz/src/bin/bt_classic.rs` makes a `classic::Bond` without the `class` field that k219-reconnect-1 added (bluetooth/src/classic.rs: a bond's class of device, 0 when it is not known). The fuzz crate is outside the workspace's host tests, so nothing caught it at k219-reconnect-1's merge. Every fuzz target failed to build, not just this one, because `fuzz.sh build` builds them all.

## What changed

The target's "add a bond" step now gives `class: 0`: not known, the value a bond kept by bond format 2 has, and the one bluetooth's own tests use (classic_tests.rs, sim_tests.rs). The fuzz target's step 13 still chooses the connecting device's class from its input, so the path where a bond with no class meets a connection request is fuzzed.

## Bugs

The build break above. No bug in bluetooth's code.

## Tests

- `cargo check --release --bins` in fuzz/: 2 errors without the change, none with it.
- `tools/fuzz.sh build`: every target built.
- `tools/fuzz.sh run 120 bt_classic`: 120 s, coverage 551, corpus 1054, no crash.

## Testing note

Host only: fuzz/ is built by tools/fuzz.sh, not by a boot. The merge's full test needs nothing more for this branch than `tools/fuzz.sh build`.
