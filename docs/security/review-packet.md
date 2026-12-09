# TheTaaJ: a packet for an outside security review (K250)

*For a reviewer who has not seen TheTaaJ before. Written by MaK-WSL/devices, 2026-12-09. Every claim here names the file that makes it true; where the claim is only a plan, it says so. The longer explanations are in `documentation/16-security.md` (security) and `documentation/07-ipc-and-capabilities.md` (capabilities).*

## 1. What TheTaaJ is

- A microkernel operating system written from scratch, mostly in Rust, for x86-64 PCs (BIOS and UEFI) and AArch64 (QEMU's `virt`). Two repositories: **TheKernel** (the kernel, its ABI crate `abi`, the boot tests) and **TheTaaJ** (everything else: drivers, services, the C library, programs, tools), plus **TheBootloader**.
- The kernel keeps memory, threads, scheduling, interrupts, IPC (channels) and the capability tables. Drivers, file systems, the network stack, the display and the audio service are ordinary user programs started by `init`.
- No third-party Rust crates. Audited C crypto libraries are vendored under `ports/` (see 6).

## 2. The threat model

The project's goal is one line (`docs/who-does-what.md`, the goals table): *"Capabilities: a program reaches only what it was handed, with only the rights it was handed. Least authority by default; untrusted input checked."* The attackers the work defends against (summarised in `documentation/16-security.md`, "The threat model and the goals"):

| Attacker | Can | Expected to be stopped by |
|---|---|---|
| A buggy or hostile program | any system call with any arguments; memory errors in itself; timing | capabilities and rights (`kernel/kernel64/src/cap.rs`, `ipc.rs`); SMEP/SMAP/PAN; KASLR; stack protector; the speculation mitigations |
| A buggy or hostile driver | its device's DMA | the IOMMU where there is one (`kernel/kernel64/src/vtd.rs`, `iommu.rs`) - **not** where there is none (see 8) |
| The network | any bytes; change traffic | parsers fuzzed; TLS 1.3 |
| Someone with the disk while the machine is off | read, change, roll back | encrypted swap; the keyring's sealed files; signed packages; signed kernels |
| Someone who can write the boot partition | replace the kernel or loader | signed kernels, Secure Boot, measured boot (`documentation/16-security.md`, "Secure Boot and measured boot") |

**Out of scope** today: physical attacks on a running machine (DMA from a hot-plugged device without an IOMMU, cold boot), firmware (SMM, the EC), side channels beyond the documented mitigations, multi-user separation (TheTaaJ has one user).

## 3. The trusted computing base

What must be correct for the guarantees above to hold.

| Part | Where | Size (approx.) | Why it is trusted |
|---|---|---|---|
| The kernel | `kernel/kernel64/src/` (x86-64: `arch/x86_64/`; AArch64: `arch/aarch64/`, `aarch64.rs`) | ~34 000 lines of Rust, x86 part included | everything |
| The ABI | `kernel/abi/src/lib.rs` | - | the system-call numbers and the shapes of their arguments, shared by kernel and programs |
| The BIOS loader | `bootloader/src/boot/stage1`, `stage2` (assembly) | - | loads and checks the kernel |
| The UEFI loader | `bootloader/src/boot/uefi` | - | as above; Secure Boot's next link |
| init | `user/src/bin/init.rs` | large | holds every device, memory and power handle at start and decides who gets what; restarts services |
| The registry | `user/src/bin/registry.rs` | - | hands out named services, by the program's manifest (`user/manifests/*.manifest`) |
| The package checker | `user/src/bin/pkg.rs`, `pkgcheck.rs`, `tools/pkgtool` | - | refuses unsigned programs and manifests |
| The file service | `user/src/bin/fs.rs` and the TaajFS crate | - | enforces the read-only (`files.look`) and per-namespace views |
| Crypto | `crypto/` (ours) and `ports/` (audited C) | - | keys, signatures, swap, the keyring |

Every `unsafe` block in the kernel and the Rust user space carries a `// SAFETY:` reason; `tools/unsafe-check.sh` refuses one without (run by `make unsafe-check`).

## 4. The capability model, in one page

- **Handles.** A program holds numbers into its own handle table (`kernel/kernel64/src/cap.rs`); each entry is an object (a channel end, a memory object, a process, a thread, an interrupt, a device, the system, the power, ...) and a set of **rights** (`abi::rights`: SEND, RECEIVE, DUPLICATE, TRANSFER, READ, WRITE, KILL, DEBUG). A handle number carries a generation: a closed one does not come back as another object.
- **Every system call that touches an object** looks its handle up with the right it needs (`handles.lock().get(handle, Rights(...))` throughout `kernel/kernel64/src/ipc.rs`). There is no ambient authority: no user ids, no global names in the kernel.
- **Rights only shrink.** `duplicate(handle, rights)` gives at most the rights held, and only with DUPLICATE; a handle sent in a message must have TRANSFER (`documentation/07-ipc-and-capabilities.md`, sections 3 and 5).
- **Programs start with what init or their parent gives them**; services are found by name through the registry, and only the names the program's signed manifest lists (`uses NAME` lines) are given.
- **Memory** is reached only through memory objects mapped by handle; device registers through device handles init gives to one driver each; DMA memory through objects init made for that driver.
- **The system handle** (`Object::System`) is the right to *look*: memory totals, the process list, temperatures, the machine's description. With WRITE it may set the clock; with DEBUG it may snapshot and restore memory (hibernation). See 8.

## 5. What to read first

In this order - about a day:
1. `documentation/16-security.md` - the whole chapter; its "Measured, not claimed" table (K249, on `escape-1`) says, for each kind of Linux CVE, whether it can happen here.
2. `documentation/07-ipc-and-capabilities.md`, sections 1-5.
3. `kernel/kernel64/src/syscall.rs` - the dispatcher: every call and its handler.
4. `kernel/kernel64/src/cap.rs`, then `kernel/kernel64/src/ipc.rs` (the handlers: each `require_*` and `get(handle, Rights(..))`).
5. `kernel/kernel64/src/process.rs` (copy to and from user memory: `copy_to_user`, `copy_from_user`), `memory_object.rs`, `paging.rs`, `spaces.rs`.
6. `kernel/kernel64/src/arch/x86_64/entry.rs`, `syscall.rs`, `idt.rs`, `spec.rs`, `split.rs` (the entry paths and the speculation work).
7. `user/src/bin/init.rs` (what each service is given - search for the `named` table) and `user/src/bin/registry.rs`.
8. `user/src/bin/pkg.rs`, `tools/pkgtool`, `docs/signatures.md` (one signature format for packages and kernels).
9. `crypto/src/suite.rs` and `crypto/src/audited.rs` (which algorithms come from which library).

## 6. Crypto

- **Real secrets use the audited libraries** (the user's decision of 2026-11-26), vendored as C in `ports/`, called through `crypto::Audited` (`crypto/src/audited.rs`). TheTaaJ's own implementations (`crypto/src/*.rs`) are differential-tested against them and take over one algorithm at a time (K180, not done).
- Used for: swap (ChaCha20-Poly1305, a key made at each boot, never stored: `user/src/bin/swapd.rs`), the keyring (Argon2id from a passphrase: `user/src/bin/keyring.rs`), signed packages and kernels (Ed25519: `docs/signatures.md`), TLS 1.3, the hibernation image (Argon2id + ChaCha20-Poly1305: `user/src/bin/hibernate.rs`, branch `power-3`).

## 7. How to build and run the tests

On Ubuntu 24.04 with the packages in `docs/start-here.md`:

```sh
make iso64                 # the PC's image: build/image64.iso
make run64                 # boot it in QEMU
make test64                # every test (hours); parts are listed in TEST64_PARTS
make kernel64-test         # the kernel's host tests (cargo test --lib), the abi's, the crates'
make escape64-test         # K248 (branch escape-1): sandboxed programs try every way past their handles
make fuzz64-test           # the system-call fuzzer (tools/fuzz.sh)
make unsafe-check          # every unsafe has its reason
```

`escape` (branch `escape-1`, TheJat-WSL) runs 20 programs holding three handles each with few rights and tries ~790 000 ways past them; its report line is `escape: done - 20 sandboxed programs, N probes, 0 escapes, 0 odd`.

## 8. Known weak spots and open items

| | Where | State |
|---|---|---|
| **Without an IOMMU a driver's device can DMA anywhere.** Drivers are user programs, but their devices are not confined unless VT-d is there and turned on. | `kernel/kernel64/src/vtd.rs`, `iommu.rs`; `documentation/16-security.md`, "Bus mastering and the IOMMU" | QEMU's tests run mostly without it; real PCs with VT-d are confined |
| **The system handle is one object for many readers.** Every program whose manifest says `uses system` (top, ps, temp, energy, sysinfo) gets it - served with no rights (`serves system system none`, `user/services/init.conf`): the calls that only look need none. `ENERGY_INFO` lets such a program set the power profile (a preference, judged harmless). | `user/services/init.conf`, `kernel/kernel64/src/ipc.rs` (`require_system`) | open: a finer split (look / set) may be wanted |
| **Hibernation reads and replaces all of memory** (branches `power-3`, `power-4`, not merged). HIBERNATE_SNAPSHOT and HIBERNATE_RESTORE need the system handle **with DEBUG**, served only as `system.debug` and asked for only by `hibernate.manifest`; only on a disk marked `hibernate-test`; the image sealed with Argon2id + ChaCha20-Poly1305. Found while writing this packet: before the fix, any `uses system` program could take a snapshot. | `kernel/kernel64/src/ipc.rs` (`require_system_debug`), `user/src/bin/hibernate.rs`, `devices/src/hibernate.rs` | fixed on `power-3`; review the restore path (it jumps into the image's kernel) |
| The kernel's own crypto (`crypto/src`) is not yet trusted for secrets | K180 | by decision |
| One user, no login separation | - | by design so far |
| Init is large and holds everything at start | `user/src/bin/init.rs` | a bug there is a TCB bug |
| The C library and the ported C programs (`libc/`, `ports/`) are memory-unsafe | - | they run as ordinary programs, confined by their handles |
| K248/K249 results | branch `escape-1` (TheJat-WSL): 0 escapes in ~790 000 probes; the CVE-kind table | to be merged |

## 9. The questions we want answered

1. Can a program with only the handles its manifest gives it reach any object it was not handed - through a missing rights check, a handle generation that wraps, a race between close and use, or an object freed while mapped?
2. Are `copy_to_user`/`copy_from_user` and every place the kernel reads a user pointer safe against kernel addresses, non-canonical addresses, and pages unmapped by another thread during the copy?
3. Is the system-call entry and exit on x86-64 (`arch/x86_64/entry.rs`, `syscall.rs`) and AArch64 correct with respect to SWAPGS/speculation, SMAP's AC flag, and the user's register state?
4. Is init's distribution of handles (the `named` table, `init.conf`'s `serves` lines and each service's `uses` and `grant` lines in `user/services/*.service`) least-authority - which services get more than they use?
5. Are the signatures (packages, kernels) checked on every path a program or kernel can arrive by, including updates and the A/B kernels?
6. Are the uses of the audited crypto correct: nonce uniqueness (swap, hibernation), key derivation parameters, wiping?
7. What would you look at next that this packet does not mention?

## 10. Contacts and process

Findings go to the project's repositories as issues, or to the maintainers directly; a finding in the kernel is fixed on a branch, tested with the full `make test64`, written up in a journal entry (`docs/journal/`), and merged only with the owner's yes (`docs/who-does-what.md`).
