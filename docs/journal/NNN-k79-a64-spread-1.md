# AArch64's message interrupts spread over the CPUs (k79-a64-spread-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. From `main` (c0a3b1f37). TheKernel: branch `k79-a64-spread-1`.*

## Why

K79 left "AArch64's messages spread". devices-irq-dma (entry 317) made the PC raise a device's MSI-X entry n on CPU n, round the CPUs, so NVMe's four queues are taken on four CPUs. On AArch64 every message still went to the boot CPU. The GIC's distributor sends every shared interrupt there, and a v2m message is a shared interrupt: the frame turns the device's write into "raise SPI N".

The search found that smmu-1, iommu-4 and arch-2 touch v2m only to set it up and to say that it doesn't isolate devices. Nothing else claims this.

## The coordinator's conditions

- Route only to CPUs that are online.
- Move a line back to the boot CPU before a CPU goes offline or the machine suspends, and restore it after the resume.
- Keep x86's entry-n-to-CPU-n rule as the shared one.
- A night check on AArch64 with 4 CPUs, where the log names each line's CPU.
- The ITS as step 2 only if it's small; otherwise write it up as an item.

## What changed

- **`kernel64::smp::entry_cpu(entry, cpus)`:** the one rule, `entry % cpus`, with the boot CPU when no CPU has started yet. x86's `apic_id_of` now calls it (the same arithmetic as before), and so does AArch64's controller.
- **`kernel64::gic::homes::Homes`:** the bookkeeping, host-tested. It keeps each shared interrupt's home CPU (0 unless placed) and the set of CPUs that take interrupts now.
  - `now_at(id)` is the home if that CPU is online, else the boot CPU.
  - `place(id, cpu)` sets the home.
  - `back(cpu)` marks a CPU online and moves the lines whose home it is back home. The boot CPU's `back` moves nothing: it is every line's fallback and never leaves.
  - `leaving(cpu)` marks a CPU offline and moves its lines to the boot CPU. It refuses CPU 0.
  - `before_suspend` takes every CPU but the boot CPU out and remembers which; `after_resume` brings exactly those back, once.
  - Only lines below the controller's count are ever routed. Numbers past 1020 or CPUs past MAX_CPUS are ignored.
- **`arch/aarch64/gic.rs`:** a static `Homes`.
  - `route(id)` writes where the line goes now: version 2's TARGETS byte (the CPU's own bit, read when it started) or version 3's IROUTER (the CPU's MPIDR, from the new `smp::mpidr_of`). A CPU with no bit or name yet falls back to the boot CPU.
  - `enable` (called again at every re-arm) and `enable_shared` use it. Before, both wrote the boot CPU, so a re-arm would have undone the placement.
  - `init` marks the boot CPU online, and each other CPU's `init_here` calls `cpu_back`.
  - `cpu_leaving`, `before_suspend` and `after_resume` are there for whoever adds CPU-off or suspend on AArch64. Nothing does either yet: suspend-1..3 are x86's, and PSCI CPU_OFF isn't used. Their logic is tested on the host.
- **`arch/aarch64/controller.rs`, `message`:** a v2m line is placed on `entry_cpu(entry, started CPUs)`, and the kernel logs every one: `[irq] message interrupt N (v2m), entry E: raised on CPU C`. C is where it went: the home, or 0 if that CPU isn't online.
- **The ITS is not in this branch** (see "The ITS, written up" below).
- **TheKernel, `aarch64-pci-test.sh`:**
  - `boot` takes a CPU count (`-smp`, and as many boot slots).
  - The NVMe boot has 4 CPUs.
  - On GICv2 (`aarch64-pci-test`, `aarch64-noncoherent-test`) the log must show entries 0 to 3 each raised on its own CPU. `aarch64-its-test` (GICv3) is unchanged apart from the 4 CPUs.

## The ITS, written up (not step 2)

A GICv3's ITS sends LPIs to a collection, and there is one: the boot CPU's. Spreading them needs four things:
- a collection per CPU, each mapped to that CPU's redistributor (MAPC with its address or processor number, depending on GITS_TYPER.PTA) as it starts;
- MAPTI naming the home's collection;
- MOVI and a SYNC to move an event when its CPU leaves or comes back;
- each redistributor's LPI tables (PROPBASER/PENDBASER) set up on every CPU, not only the boot CPU's, which is today's `init_its`.

That's four new ITS commands' worth of code, and per-CPU redistributor work in the CPU start path (`arch/aarch64/smp.rs`, `init_here`). It isn't small. It's written up as **K79-its** in era-15's K79 row.

## How I checked it

- **Kernel host tests** (`cargo test --lib`): 335 pass, 2 of them new.
  - `entry_n_is_raised_on_cpu_n_round_the_cpus`: 4 entries on 4 CPUs, on 2 CPUs, on 1, and on none.
  - `lines_go_to_their_home_cpu_only_while_it_is_online`:
    - a line placed before its CPU starts goes to the boot CPU, and moves home when that CPU starts;
    - only lines whose home it is move;
    - a CPU leaving sends its line to the boot CPU and leaves the others alone;
    - the boot CPU can't leave;
    - suspend moves every placed line to the boot CPU, and resume moves them back, once;
    - nothing past the controller's lines is routed.
  - **A bug the test found:** my first `back(0)` at `init` routed every line whose home was 0, which is all of them, each with a register write. The fix is that the boot CPU's `back` routes nothing.
- The kernel builds for x86_64 and AArch64 with no warnings, and clippy's unsafe-block lints pass on both.
- `sh -n` passes on aarch64-pci-test.sh.
- **Boot tests:** for the night: `aarch64-pci-test` (the new check), `aarch64-noncoherent-test`, `aarch64-its-test`, `aarch64-test`, `nvme64-test` (x86's rule, now through `entry_cpu`), `aarch64-route-test`, `aarch64-e1000-test`.

## Bugs

- **`back(0)` routed every line** (found by the new host test before any boot).
  - **Cause:** every line's home is 0 by default.
  - **Fix:** the boot CPU's `back` moves nothing.
  - **Proof:** the test.

## Testing note

- Every AArch64 log has a line for each message interrupt a driver takes: `[irq] message interrupt 80 (v2m), entry 0: raised on CPU 0`.
- `aarch64-pci-test`'s NVMe log (`build/aarch64/pci.log.nvme`) shows entries 0 to 3 on CPUs 0 to 3.
- A line raised on CPU 0 for an entry above 0 means that CPU wasn't started (or wasn't taking interrupts) when the driver asked.
