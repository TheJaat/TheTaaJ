# Milestones

The user's decision, 2026-12-12: **the work goes milestone by milestone.** Every open item of the work list (`docs/items/*.md`), whoever's it was, is in one milestone below. This file says which milestone comes when, what "done" means for each, and how the user tests each one by hand before the next begins.

It changes nothing in how an item is built, tested or merged (`docs/start-here.md`). It changes **what is worked on next**. The work list still says what each item is and when it is done; `docs/lanes.md` still says which files go together.

## The rules

1. **One milestone at a time.** Both machines work on the current milestone's items. An item of the next milestone is started only by a session with nothing left it can do in the current one, and it says so in the mailbox when it starts.
2. **A milestone is done when** every item in it is merged on `main` (or moved by the user to another milestone), its **Done when** passes on `main`, and the user has tested it by hand (rule 5) and said yes.
3. **Before an item starts**, its number and branch are posted in the mailbox and checked against the newest night batch, `attachments/done-not-on-main.md` and the other side's posts (agreed 2026-12-12, so that nothing is done twice).
4. **Bugs found in a milestone** become items of that milestone, not the next.
5. **The user's manual test.** When the last item of a milestone is merged, the session that merged it writes `docs/milestones/Mn-manual-test.md`: every feature the milestone added, each with the exact commands to type (`make run64`, then what to type in TheTaaJ), what should appear, and what counts as a failure. Each step names the feature's journal entry. The user runs it; whatever fails becomes an item of the same milestone (rule 4), and the milestone is not done until the user says so. The outlines below say what each test covers; the file written at the end gives the exact steps.

## Who does what: not fixed

The user, 2026-12-12: *roles are not fixed. Who does what depends on the situation, and the user decides it in that situation.*

- **Night tests and merging** can be run by either machine. TheJat-WSL has more power (24 CPUs) and may be asked to run them; MaK-WSL may be asked to develop instead.
- **Items** can go to either machine, whichever lane they were in before. A lane (`docs/lanes.md`) says which files go together, so two sessions don't change the same files at once. It does not say whose an item is for ever.
- **When the user assigns** something, that holds over the lanes and over anything in this file. The machine that had it hands over in the mailbox:
  - the branch and its heads;
  - what is done and what is not;
  - what to watch for.
- **When the user hasn't said**, each machine keeps to what it was doing. Either may offer to take work from the other in the mailbox, and the other may agree.
- **Another side's files** (TheBootloader, the shell, the drivers, init and so on) are still changed only after asking the side working on them, unless the user has given the work to the asker.

## The milestones

The items are from the work list on `night-b19` (2026-12-12). An item marked partly done in its row is checked first: if what's left is small it stays here, otherwise its rest is a new item in the same milestone.

### M0 · Land what's built

**Done when:** every night batch and every queued branch is on `main`, every work-list row says what's really true, and the full night test (`test64`) is green three nights running.

| Side | Items |
|---|---|
| Merging | the 19 night batches, then the queue (`~/.cache/taaj-night/queue` on TheJat-WSL, ~120 branches), in its order; K209 (`netinfo-1`) is one of them |
| Flaky tests | J95, K50, K52. Each *risky* part 50 times, not every part (the user, 2026-12-13): those that ever failed now and then, and those whose result hangs on time. The three green nights cover the rest |
| Rows to check and mark truthfully | every row with "Done" in it that isn't marked wholly done - about 100 (MaK-WSL's count, 196). Those named in later milestones too: J29, J58, J67, J68, J78, J79, J82, J84, J86, J88, J103, J106, J108, J109, J111-J113, J120-J123, K15, K47, K51, K59, K69, K70, K85-K94, K97-K99, K102, K107, K110, K113, K143-K150, K156, K161-K165, K167, K183, K186, K191, K192, K199-K201, K204, K205, K207, K210. Each row is read against its journal entries: if it is done, it is marked done and leaves its later milestone; if a part is left, the row says what, and that part stays where it is |

**The user's manual test:**
- `make run64` and `make run-aarch64` boot to the desktop.
- `help` lists the commands.
- Files survive a `reboot`.
- The tests named in `docs/tier1-tests.md` pass from one `make test64`.

### M1 · A day on the real PC

**Done when:** K3 - TheTaaJ used for a full day on the real PC, installed on its internal disk, with what that finds fixed (K4).

| Items |
|---|
| K1, K2 (USB hubs), K3, K4, K5 and K6 (network cards), K7, K9, K12 (installer), K13 and K14 (ACPI), K15 and K16 (shutdown), K22, K76 (device manager), K78 (USB as a bus), K191, K192, K196, K197, K51 |
| J67 (a second disk or USB stick), J68 (FAT32 as a service), J119 (other systems' disks: exFAT, NTFS, ext4), K186 (files after a disk driver restarts) |

**The user's manual test:**
- Install from a USB stick onto the internal disk, then boot from it.
- The network card gets an address: `netinfo`, then fetch a page.
- A USB stick through a hub: FAT32, exFAT, NTFS and ext4 sticks mounted and read; FAT32 and exFAT written.
- The power button shuts down cleanly.
- Use it for a day and write down everything that goes wrong.

### M2 · Reliable

**Done when:** a 24-hour soak test with faults injected at random times passes, and every service (init and the registry included) can be restarted without losing work.

| Items |
|---|
| K213 (soak test), K214 (faults injected), K215 (the same failures on Linux), K222-K227 (dump key, hardware watchdog, crash record, network debugging, USB 3 debug port, system information) |
| E2, E3, K143-K150 (services described in files, `service` commands, watchdogs, restarts, shutdown in order, settings), K146 and K147 (state across a restart; init and the registry restartable), K204, K59, K85, K86, K66 |

**The user's manual test:**
- `service list`; restart the file service, the network service and the display while programs use them: the programs keep working.
- Kill init's watchdog target: it comes back.
- Change a setting, reboot: it stays.
- The dump key shows the kernel's state.
- Pull the power, then boot: the crash record is shown.

### M3 · Secure and updatable

**Done when:** TheTaaJ installs with Secure Boot, a user logs in, the disk is encrypted with a key from the login, the kernel and the packages update by A/B with a rollback that works after a failed boot, and the fuzzer and Linux's past bugs (K248, K249) are done; the outside review (K250) comes later, before a public release.

| Items |
|---|
| K107 (Secure Boot, measured boot), K132-K135 (A/B kernels, boot menu, relocatable kernel), K25 (ASLR), K27 and K221 (IOMMU), K80, K248, K249 (fuzzer, Linux's past bugs; K250's outside review moved to "Later", the user, 2026-12-29), K277, K278, init's automatic rollback (for J102) |
| K106 (signed programs), K108 (users and login), K109, K182, K183, K184 (disk encryption, the key service, encrypted swap, per-user encryption), K180, K181, K110, K113 (audit log), K94, J99-J102 (packages, repository, system updates) |

**The user's manual test:**
- Enroll the key and boot with Secure Boot on; a changed kernel is refused.
- Log in as two users: each sees only their own home.
- `pkg update` from a repository; `reboot`; `pkg rollback`.
- Break a kernel on purpose: the boot menu falls back to the other one.
- The disk read from Linux shows no plain text.

### M4 · A developer platform

**Done when:** J97 - TheTaaJ builds itself, and a developer can SSH in and work on it: git, cargo, CMake, Python and a debugger.

| Items |
|---|
| J90 and K216 (shared libraries), J59, K211, K253, K265 (big tools start fast), K45 (job control at the keyboard) |
| Kernel items from the mailbox, numbered when they start: a signal sent to one thread, sigqueue's value with SI_QUEUE and the kernel's si_pid/si_code, queued real-time signals; the CPU's features for AArch64 programs. **Status (2026-12-20):** a signal to one thread (`pthread_kill`, libc's `__taaj_signal_thread`) and the CPU's features (`hwcap-1`) were done already; sigqueue with SI_QUEUE, the kernel's si_pid/si_code (CLD_* for SIGCHLD too) and queued real-time signals in `sigqueue-1` (on `named-sem-1`, unmerged; journal NNN-sigqueue-1) |
| K260 (git), K261 (cargo), K262 (a debugger), K263 (CMake and Ninja), K264 (Python), J22, J25, J110 (rustc on both CPUs), J97, J57, J86, J88, J91, J106, J108, J120-J123, J82, J84 (the shell), J29, J58, K185 (SSH) |

**The user's manual test:**
- `ssh` in from the host.
- `git clone` a repository, `cargo build` a crate with dependencies, `cmake` and `ninja` a C++ project, run a Python script, and break into a running program with the debugger.
- Run the build of TheTaaJ itself on TheTaaJ.

### M5 · Storage complete

**Done when:** TaajFS has every feature of its items (snapshots, repair, compression, quotas, TRIM, resizing, attributes and queries, encryption), and small files are as fast as Linux's ext4 (J115's benchmark).

| Items |
|---|
| J109, J111-J118, the rest of J74-J79, K201, K87, K88, K89, K208, E5 |

**The user's manual test:**
- `snap take`, change files, `snap rollback`.
- `shrinkfs` and `growfs` a volume.
- Compress a directory and check the space with `df`.
- Corrupt a block from the host: the scrub mends it.
- A query finds files by attribute.
- J115's benchmark beside Linux's numbers.

### M6 · As fast as Linux

**Done when:** the benchmarks named in these items meet or beat Linux's numbers on the same machine: IPC, program start, the network, a thread woken on a busy machine, and a boot in about a second.

| Items |
|---|
| K212, K252, K254-K258, K97-K100, K102, K72, K259 |
| K251 (IPC), K228 (network), K203, K210, K54, K58, K199, K200, K69, K70, K73, K61-K63, K65, K90-K93, K74 |

**The user's manual test:**
- `make bench` (or each item's named benchmark) beside the Linux figures in its journal entry.
- Boot time from the power button to the desktop, with a stopwatch.

### M7 · Laptop

**Done when:** a laptop is used for a day on TheTaaJ: Wi-Fi, suspend and resume, battery, the lid, sound, and the screen off when idle.

| Items |
|---|
| K17, K18, K157-K159, K243-K247 (power, temperature, hibernate, profiles, measuring), K218 (Wi-Fi), K219 (Bluetooth), K220, K83, K79, K47, K237-K242 (sound) |
| J103 (time zones), K156 (network time) |

**The user's manual test:**
- Join a WPA2 network.
- Close the lid, open it: everything comes back.
- The battery level and the time remaining are shown.
- Play a sound; change the volume.
- Pair a Bluetooth keyboard.
- The clock is right in your time zone.

### M8 · Desktop

**Done when:** a web browser runs on a desktop drawn by the GPU, with a terminal that does everything K269-K274 say.

| Items |
|---|
| K217, K229, K230 (graphics cards, the GPU-drawn screen, OpenGL and Vulkan), K231-K236 (looks, high-DPI and several monitors, windows, typing every language, the browser, applications), K269-K274 (the terminal), K266-K268 (the prompt), K275, K279, K125, K127 |

**The user's manual test:**
- Open a web page with images in the browser.
- Two monitors.
- Type in another language.
- Split the terminal, scroll back and search.
- Open a file with the file chooser.

### M9 · Every architecture

**Done when:** every Tier 1 test passes on every Tier 1 CPU, and RISC-V 64 and the others in K169-K175 boot to the shell.

| Items |
|---|
| K161-K175, K205-K207, E7 (E6 moved to "Later", the user, 2026-12-29) |

**The user's manual test:**
- `make run-riscv64` and each other architecture's run target: the shell, files and the network.

### Later: only when the user says

Era 8 (the AI engine), Eras 10 and 11 (sound and voice), Era 30 (the assistant), K276 (a Linux compatibility layer, U10), J51, and our own ML-KEM-768 and ML-DSA-65 taking over from the proven mlkem-native and mldsa-native once the system is mature (K180; the user, 2026-12-29). K215's Windows half: the same failures done to a Windows guest (the user, 2026-12-29: Linux only for now). E6: TheKernel standalone (the user, 2026-12-29). K250: the outside security review, before a public release (the user, 2026-12-29).

## Why this order

- **M0 first:** about 120 built branches are waiting to merge, and every new one built on top makes the merges harder.
- **M1 to M3 make a system someone can trust**, on real hardware: it runs, survives faults, and is secure and updatable.
- **M4 makes it build and grow itself.**
- **M5 and M6 are depth and speed.**
- **M7 to M9 are breadth.**

In each milestone one side has more items than the other. The side with fewer helps with the rest, as the user decides (see "Who does what").
