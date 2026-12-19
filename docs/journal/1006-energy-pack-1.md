# Woken threads packed onto awake cores under the saver profile (energy-pack-1, K257)

*Journal entry #1006 · MaK-WSL/sched, 2026-12-18. On `main` (TheKernel de6d596). TheKernel: kernel64/src/energy.rs, kernel64/src/energies.rs.*

## Why

K257 is energy-aware placement: with little work, keep it on few cores so the rest sleep.
- sched-10 built the placement: `Scheduler::set_energy_saving(true)` makes `offer_from` prefer an idle hardware thread whose core is already awake, instead of an idle core.
- Nothing ever turned it on. On x86 the build even warned `set_energy_saving is never used`.

Meanwhile the kernel already knows when energy matters. The profile in force (K246, thermal-1) is the saver when the user chose it, when `auto` is on and power says the machine runs on battery, or when a thermal zone asks for passive cooling.

## What changed (TheKernel)

- `kernel64::energy::packs(profile)`: packing is on under the saver profile, and only then. It's host-tested.
- `energies::set_profile`: when the profile in force changes, the scheduler is told `packs(now)`. It's one atomic store, safe under the profile's lock.
- No ABI change: power already sets the source and passive cooling through ENERGY_INFO's profile argument.

## Bugs

None found. My second reading checked:
- that the store under `STATE` takes no other lock;
- that the default (balanced, or the source not known) leaves placement as before: spread;
- that a machine without hyper-threads is unaffected. With no sibling threads, `offer_from`'s first pass already takes any idle CPU, so packing there is a later step (below).

## Tests

- New host test `woken_threads_are_packed_only_under_the_saver_profile`: on battery under `auto`, passive cooling and the saver chosen all pack; mains under `auto`, an unknown source, and performance chosen on battery don't.
- sched-10's own test of the packed placement stays.
- The kernel's host tests: 655 pass. `cargo check` on x86_64 (main's `set_energy_saving` warning gone), AArch64 and LoongArch: clean.

## What is still missing

- **Packing without hyper-threads:** under the saver, a woken thread could also wait a moment for a busy CPU rather than wake a sleeping one, if its work is short. That needs power-2's per-process wake counts (which threads wake often for little work), and must never leave a thread waiting while a core is free for long.
- **Overlap with idle-depth-1 and hybrid-place-1** (both pushed, both reorder `offer_from`): this branch doesn't touch `offer_from`, so it composes with both. On a hybrid CPU the saver might also prefer E-cores for everything, which is a later choice.
- **Seeing it:** QEMU's CPUs have no hyper-threads unless asked (`-smp ...,threads=2`), and only the real PC shows the energy saved.

## The goals

- **Energy:** on battery or when hot, idle cores stay asleep, with no setting to find.
- **One policy:** placement follows the same profile the CPU's speed does.

## Testing note

Tonight: `kernel64-test` (the host tests), `smp64-test`, `schedbench64-test`, `power64-test` (power sets the source; the profile follows), `boot64-test`. Results are added here before a merge.
