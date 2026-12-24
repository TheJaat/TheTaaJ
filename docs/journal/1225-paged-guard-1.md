# paged-guard-1: a Fresh page in an object without ZERO is asked for, not spun on

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheKernel `paged-guard-1`: `kernel64/src/memory_object.rs` (`Paged::ask`).*

## Why

TheJat-WSL's hand-over (mail 395, from k208-zero-1's "Not done"): `paged_fault` spins if a page is Fresh in an object that is not ZERO. Fresh means "never stored, the kernel's zeros", so only a ZERO object's toucher zero-fills it. `ask` asked only for a Missing page and took any other state as already on its way, so the toucher's loop found it Fresh again, for ever.

It is unreachable today. Pages are made Fresh only in a ZERO object, at its making (`list.resize(.., if zero { Fresh } else { Missing })`), and by a discard, which `discard_paged` allows only in a ZERO object's mapping. A guard keeps a later change from turning into a CPU spinning in the kernel.

## Design

`Paged::ask` asks for a Fresh page of an object without ZERO as it does for a Missing one: the pager answers and the toucher runs on. A ZERO object's Fresh page is unchanged (the toucher zero-fills it before it ever asks).

## Bugs

None found in a boot. The latent spin is above, found by TheJat-WSL by reading.

## Tests

- Host: the kernel's `cargo check --release` (x86-64; its embedded programs stood in by empty files, made and deleted for the check), no warnings.
- **To run:** `make heapswap64-test`, `make swap64-test` (paged objects with and without ZERO: its `pagecheck` step is a paged object of its own pager).

## The goals

Reliability: a state that should never happen costs a pager's answer, not a CPU.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `pagecheck` | its lines, as before |

Automated: `make swap64-test`.
