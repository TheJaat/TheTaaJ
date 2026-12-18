# Asking the registry's list first makes a start slower, and the refusals no longer cost (with-mounts-1, journal only)

*Journal entry #956 · MaK-WSL/sched, 2026-12-17. On `irq-time-2`. K212. onecpu-1 (mail 332) measured the registry's two refusal lines at about 1.6 ms of a start on one CPU, and proposed (a): `taaj::file_service` asks the registry's `List` once, then looks up only the mounts present. TheJat-WSL said yes (mail 250). Built and measured, it made every start about 0.8 ms slower, and the refusals turned out to cost nothing measurable on this line of branches. Not pushed as code: this entry records why.*

## What was built (and not kept)

`taaj::file_service` (user/src/lib.rs), as the shell already does for its own mounts:

```rust
let given = services.list().ok();
let present = |name: &str| given.as_ref().is_none_or(|names| names.iter().any(|known| known == name));
Some(with_mounts(files, |name| if present(name) { services.lookup(name).ok() } else { None }, false))
```

C programs get it too: libc's file service is `taaj::file_service` (descriptors.rs, quota.rs).

## Measured (KVM, one CPU, `TAAJ_CPU=host`)

`time sh p24` (24 `chello`s printing) and `time sh n24` (24 to /dev/null), twice each per boot. Disks built from `build/oc.disk` with this build's `sh` and `chello` put on, both C programs on libc. Three variants, interleaved, three boots each:

| 24 starts | base: all five of MOUNTS asked for | (a): `List`, then the present ones | skip "mnt" and "packages" by name, no `List` (a throw-away check) |
|---|---|---|---|
| printing | 0.05-0.07 s | 0.07-0.09 s | 0.05-0.07 s |
| silent | 0.04 s | 0.06-0.07 s | 0.03-0.04 s |
| `[registry] ... is not in its namespace` lines in the boot | 200 | 0 | 0 |

- **The refusals cost nothing measurable now.** Skipping the two lookups and their log lines gives the base's times.
- **`List` costs about 0.8 ms a start**, more than the two lookups it replaces. The registry's side is small (registry.rs: the names encoded into one message), so the cost is on the asking side or in the round trip. Not taken further: it is TheJat-WSL's code (the registry and `Services`), told in mail 341.

## A trap on the way: an older disk's programs

The first comparison put this build's `chello` on `build/oc.disk` and kept the disk's `/bin/sh`, built earlier in the day. It showed 24 starts going 0.12 to 0.05-0.08 s, and was nearly taken for this change's effect. Most of that was the newer `chello` against the older one: this line of branches has call-reply-1's faster start request, which the disk's programs predate. The 8 refusals left came from the disk's old `sh`, also a C program on libc. Only with both programs built from the same tree, with and without the change, did the comparison isolate it (the table above). The same trap as irq-time-2's `top`: measure programs from the build being measured.

## Why onecpu-1's number no longer holds

onecpu-1 measured the refusal line removed from registry.rs, on `onecpu-1`'s own tree. Since then this line of branches has display-present-1, irq-time-1, term-scroll-1, display-frame-1 and call-reply-1. Which of them made the lines stop costing a start is not known, and not measured: with nothing left to gain, it was not worth the boots. (A guess, not a finding: the lines' bytes still go out, but now while the start is not waiting.)

## What is left

- The refusals are noise in the registry's log, not cost. Proposal (b), the registry not logging a refusal for a MOUNTS name, would clean the log. It is TheJat-WSL's choice.
- Why `List` costs 0.8 ms: theirs to look at, if `List` is to be used on a hot path.

## Bugs

None in the code: the change was measured and not kept. One measurement mistake was caught before it misled ("A trap on the way"): programs on an older disk made the change look faster than it is. Measured again with both programs built from the same tree.

## Testing note

- Measurement only; nothing changed. `pn-run2.sh` (the scratch script: KEYS as above, `SRC=` disk) on `build/image64.iso` of `irq-time-2`, with the three disks described.
