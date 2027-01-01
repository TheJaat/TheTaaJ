# gaps-1: the known gaps of stack-night-5 - Files starts a package's programs, the lock fails closed while a passphrase is chosen, the registry asks the hold again, four ports take the watchdog stubs, a stall dump for K65's many calls

*Journal entry · TheJat-WSL, 2026-12-29. On main 662eef33e (stack-night-5 merged; TheKernel 96ce7222). One commit per gap. TheTaaJ: `user/src/start.rs` (`locate`, `package_names`, `Given::own_names`), `pkg/src/packaged.rs` (`granted`), `user/src/bin/fileman.rs`, `Makefile` (`put-menu-package`); `gui/src/trusted.rs` (`key_kept`), `user/src/bin/display.rs`; `user/src/bin/registry.rs` (`Held`'s asks); `user/src/bin/threadcheck.rs` (`Probe`, `stall_dump`). TheKernel `gaps-1`: `kernel64/src/arch/{mips64,powerpc64,s390x,sparc64}/mod.rs`, `kernel64/src/arch/watchdog_none.rs` (its comment), `kernel64/scripts/gui-test.sh`. No IDL, no ABI, no .service or .manifest.*

## Why

The user, 2026-12-29: "we have to resolve all known gaps too tonight". The coordinator's list of six, from the merged journals' "Not done" and MaK's mail 638:

1. Files cannot start programs in /system/bin (desktop-basics-1).
2. keeper-leak-1: owed keeps and forgets die with the service that owes them; the registry's TAKEs at a start do not wait for room.
3. power-watch-1: a display that stops while a passphrase is being chosen comes back unlocked.
4. MIPS64, PowerPC64, s390x and SPARC64 take `../aarch64/watchdog.rs`, AArch64's real watchdog since k223-arm-1 (stack-night-5.md, MaK 638).
5. lend-race-1 and lend-stall-1: "call 9664 of many was not answered in 2 s", seen once, unexplained.
6. Services' heaps in swap (NAMES_AT_HEAPS off): each page-in is one synchronous read through the file service (reclaim-recency-1). Its own commit, after these five.

## Bugs

1. **Files could not open a file whose program is a package's** (gap 1). `taaj::start`, which Files uses (`gui::launcher::opener`: view, player, video, browse, edit), looked in / and /bin only.
   - Fix: `locate` looks in the root, then /bin, on the starter's file service as before. Then it looks in /system/bin, **only through the packages service** mounted at /system on a copy of that view, as every program's own view has it (`with_mounts`). The runtime's kept "files" is the disk alone, where /system is not the packages in use. The first boot showed it: "could not open /0films/clip.avi with video: no such program on the disk".
   - A program found in /system goes through `taaj::signed::package`: its sealed image is hashed against its package's signed hash.
     - Not signed: not started, and the start's error says why ("{path} is not signed (...)"). The shell and libc start such a program with no names and say why on the screen, which Files does not have.
     - Signed: given its package's names that the starter has (`pkg::packaged::granted`, libc's `command::granted` rule), on a registry of their own (`narrow`). Never the starter's whole registry, never more than its package's manifest. Only when the starter asks for names: `Given::services`, or the new `Given::own_names`, which Files sets. Without either, none, as for any program started so.
   - Programs in / and /bin start as before. A name with a '/' is that path from the root; it no longer falls back to /bin/a/b.
2. **A passphrase being chosen was kept only after it was set** (gap 3).
   - The second Enter set the lock and locked the screen, and the display kept that with init afterwards (`trusted_said`). A display that stopped between came back unlocked, with no passphrase.
   - Fix: `Trusted::key_kept`. That Enter hands the keep what a restarted display needs: locked, the new salt's hash, the same 50 bytes `kept()` gives after. Only then does it set the passphrase and lock.
   - The display sends every trusted-screen key through it with its hold's LOCK_KEPT keep. L on the menu still goes through `lock_kept_first`.
   - Fail closed: the display comes back locked with the passphrase that was typed twice.
3. **The registry's LIST and TAKEs at its start were sent once** (gap 2).
   - One refused because init's queue was full was not asked again: the program's namespace stayed in keeper for ever, and the program lost it. One answered FAILED (init could not ask keeper, keeper-leak-1's `settle`) was dropped the same way.
   - Fix: they go through a `servicefile::backlog::Backlog`, asked again in order at a doubling wait by the registry's wake, never sent ahead of an older one.
   - A FAILED one is asked again later (`ask_later`, its own wait doubling with each try), up to ASK_AGAIN_MAX (20) times each.
4. **Four ports took AArch64's real watchdog** (gap 4) and failed on its `gic` and `pnmi`. They now take `../watchdog_none.rs`, as arm, x86, RISC-V and LoongArch do.
5. **Found by the review: the first stall dump mislabelled two states.**
   - It called "between its answer and its next receive" "holding a request", and that is the very moment lend-race-1 suspects.
   - It said an answered request "did not arrive".
   - Both are now split by received against answered.
6. **Found by the review: the first `locate` read /system/bin through the disk's own view** when the disk had a system/bin of its own. A program put there with a `taaj:grants` attribute of its own making would have been given its starter's names. /system is now only ever the packages service's.
7. **Found by the review: one global count of FAILED answers.** It gave each of K TAKEs about 60/K tries, and re-asked at once. The count is per ask now, and each re-ask comes after its wait.

## Gap 2's other half: owed keeps and forgets lost with their service

Read, not changed:
- **A forget owed when its service crashes is re-derived at the restart.**
  - Every service with a hold takes back every name of its kinds: fs `node.`, `watch.`, `live.` and ports; the registry `ns.`; display, net and term likewise.
  - It forgets the old name, finds the client's end closed, and lets it go.
  - So keeper does not keep it past the restart.
- **A keep owed dies with the process that owed it.**
  - Its record and the channel copy exist nowhere else. The client's handle then answers PeerClosed, as after a crash with no hold.
  - Keeping it alive would need a second place to put it while init's queue is full: a queue the kernel holds, or the service waiting for room. keeper-leak-1 rejected waiting, because init may be waiting on the service.
  - Left for a lane with that design.

## Gap 5: the stall dump, and what it can tell

`threadcheck`'s loop of many calls now keeps a few counters in relaxed atomics:
- the server's "M" requests received and answered;
- whether the server is at its receive, and since when;
- each busy thread's rounds of 4096 spins.

When a call is not answered in 2 s, it prints these before the test fails:
- the server's state;
- the requests sent and not yet received (a timed-out call leaves its request sent, `taaj::call`);
- the same a second later;
- how far the busy threads got in that second.

It ends with one verdict:
- the host stalled (nothing ran);
- late, not lost (the server went on);
- a lost wake-up (at its receive with a request queued, a second more);
- not run while holding the request;
- not run between its answer and its next receive (its loan given back there: lend-race-1's moment);
- answered, but its caller not woken in time.

No kernel change: the threads' states come from the threads themselves, and the queue from the counts.

ipc-direct-1 (not in main; it is in stack-batch-1) found that the policy kept one sync wake-up per CPU, and each new one replaced the last. The one replaced was left in its waker's queue, offered to no idle CPU "until that CPU came to it". On main such a thread still runs at that CPU's next choice: the server, lent nice 0, against busy threads at nice 5, within a tick, not 2 s. So that fix does not explain the stall by itself. It could, if the replaced wake-up's thread had given its loan back first. The dump says which.

## Tests

- Host:
  - `pkg`: 130 tests, with the new `granted_is_the_package_s_names_the_starter_has`.
  - `gui` trusted: 27 tests, with the new `a_passphrase_chosen_is_kept_before_it_is_set`. The keep sees the screen unlocked and no passphrase set, and is handed exactly `kept()`'s bytes. A display restored from them is locked; the new passphrase opens it and another does not.
  - `servicefile` backlog: 12 tests.
- Gap 4: `cargo check` of kernel64 for the four targets (build-std and the json targets, as the Makefile builds them), before and after.
  - The `gic` and `pnmi` errors are gone on each, and no error is new.
  - What is left on them is older:
    - `FpArea::new` (threads.rs 160, 1204);
    - the argument at threads.rs 1633;
    - `Bus::Console` (and s390x's `Bus::Subchannel`) not matched at device.rs 1039;
    - the arguments at boot_powerpc64.rs 198;
    - the programs they embed, not built.
  - The kernel commit's message says "OPREGION's Bus match" for device.rs; it is `Bus::Console`.
- gui64-test has a new last step. Files is started from the menu, goes into /0films, and opens clip.avi with the package's `video` (a copy of counter): `[fileman] opened /0films/clip.avi with video`, and that counter's window opens.
  - The package's bin/video also makes the menu show "Video player": ui-polish-1 shows an optional entry for a program /system/bin lists. The menu's checks count it.
- thread64-test (`183532 calls one after the other ... every one answered`), power64-test, suspend64-test, inithang64-test (the registry taking back its namespaces), and boot64-test with smp64-test.

## The goals

- Files opens what the shell opens, a package's program included. It gives no more names than the package grants and its starter has, and nothing from a /system that is not the packages service's.
- A display that stops at any moment of locking or choosing comes back locked, never open.
- A full queue at the registry's start leaves no namespace behind in keeper.
- The next "call N not answered" says why.

## Testing note

On TheJat-WSL, 2026-12-29, the final build of gaps 1-5:
- host: `pkg` 130, `gui` trusted 27, `servicefile` backlog 12;
- gui64-test (Files opened /0films/clip.avi with the package's video; the menu's Video player row), aarch64-gui-test (the same);
- thread64-test (197346 calls one after the other, every one answered), aarch64-thread-test (17133);
- power64-test, suspend64-test, inithang64-test, boot64-test with smp64-test - on the build before the review's last two fixes (`locate`, the stall dump's last verdict), which touch neither;
- gap 4: `cargo check` of kernel64 for mips64el, sparc64, powerpc64le and s390x, before and after (Tests).

For the full test: gui64-test and aarch64-gui-test (Files' new step, the menu's Video player row), suspend64-test, inithang64-test, thread64-test and aarch64-thread-test. A "call N of many was not answered" now comes with a `threadcheck: stall dump` line: keep it with the report.
