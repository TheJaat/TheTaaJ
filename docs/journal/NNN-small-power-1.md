# small-power-1 (K247, K281, K279): the leftovers - time at each speed and D-state, fs's copies, the chooser's extension rules

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1 caa700246; TheKernel on stack-night-1 cc28ac63. Three small rows' leftovers, a section each, committed item by item.*

## Before starting (no rework)

- **Rows read in full** (`git grep -n -E '^\| ?KNNN \|' -- docs/items/`): K247 in era-27.md, K281 in mak-wsl.md, K279 in era-19.md.
- **Branches searched** (`git branch -r | grep -i` for each item, power, doorbell, memrw, chooser): every K247/K281/K279 branch named in the rows is in stack-night-1 (m7-power-1, doorbell-1/2, memrw-1/2, k279-chooser-1, k279-restart-1, k279-door-1, desktop-k232-1's DragFile/Dropped). `platform-dev-1` (pushed, not in stack-night-1) changes power.rs: a merge of it was tried for K247 and gave conflicts in nine kernel files (paging.rs ten times) - a security branch with six reviews, not this lane's to resolve. So **power.rs is not changed here**: `energy` reads the new counters from the kernel itself, and the merge stays platform-dev-1's own.
- **Journals read:** NNN-m7-power-1 (K247's savings), 944-memrw-1, 1059-doorbell-1, 1060-doorbell-2, 1061-memrw-2 (its table of per-request mappings and its two proposals), NNN-k279-chooser-1, 1308-k279-restart-1, 1310-k279-door-1.
- **What each row's "left" was:**
  - K247: time at each P-state (the cap's and the governor's savings); devices' D-state time.
  - K281: the measure (memrw-1's A/B on KVM); batching several requests to one doorbell; a doorbell count in `nvme`'s statistics; fs's `read_into`/`write_from` and `nic`.
  - K279: extension rules (an IDL change); sharing the one-file grant with K233's drops.
- **Found in the code:** the kernel already counted each CPU's time at each P-state (`perf::RESIDENCY`, written by `choose_speed`, cleared on a new table) but nothing read it out. K233's file drops (`Request::DragFile`, `Event::Dropped`) are in the tree, so the grant sharing does not need the unpushed k233-popup-1.

## K247: the time at each CPU speed, and each device's time in its D-states

### Why

`energy`'s savings said of the speed cap "its saving not worked out (no time at each speed is told yet)", and nothing said how long a device its driver put to sleep stayed asleep.

### What changed

- **TheKernel, abi::energy:** ENERGY_INFO's longest reply - `IDLE_ASK | MORE | cpus` (MORE is bit 31 of the room's half; `ROOM_MASK`): after the idle part, the **speeds' part** (SPEEDS_VERSION, the table's entries, the CPUs reported, each entry's MHz and `_PSS` milliwatts; then per CPU its changes and microseconds at each entry) and the **devices' part** (DEVICES_VERSION, the functions changed, those reported; per function its address, D-state now, times it left D0, microseconds in D1, D2, D3hot). A kernel before this caps the room at its CPUs and stops after the idle part; the reader tells by the words returned. `words_with_more(cpus)` sizes the buffer.
- **kernel64::perf::speeds_words** (host-tested): `RESIDENCY.read` said in microseconds; entries past the table's count never said.
- **kernel64::dtime (new, host-tested):** `Times::changed(address, from, to, now)` and `words(now)` - at most `DEVICES_MAX` (32) functions timed; one more only noted, by address, each once however often it changes (another 32, then `DEVICES_MORE`, "more than that" - Bug 3); a state past D3 taken as D3; a change to the state it is in counts nothing; the current stay's time counted when read. **devices.rs** notes every change `power` (abi::device::POWER) makes.
- **devices::power_time (new, host-tested):** the two parts read (`parse`, refusing a count past the words or another version) and said: the time at each speed with the changes, and `about N J saved against the fastest's P mW` - (P_fastest - P_entry) x time, only where the firmware gave the power of every speed run at (the speed cap's share is in it: a capped CPU's time is at the slower entries); each function's time in D1/D2/D3hot - time only, as a D-state carries no power figure.
- **energy** asks with `taaj::energy_info_with_more` and prints the speeds' and the devices' lines before the power service's savings; `devices::savings::cap` now says its saving is in the speeds' lines.
- **Boots:** thermal-test boot 3 requires `speeds: none chosen by the kernel (no P-state table taken ...` (QEMU's CPU has no EIST) and a devices line, and the speed cap line's new end; net-test's e1000 restart (82574L) runs `energy` after it and requires `  00:04.0 now D0: left D0 1 time(s); D3hot N.NN s`.

### K247 tests

- `make thermal64-test`: **passed**, all 10 boots. Boot 3's `energy`:

```text
speeds: none chosen by the kernel (no P-state table taken: the CPU chooses its own (HWP), a virtual machine, or no _PSS) - no time at each speed to say
devices: no driver has changed its device's power state (D-state) since boot
savings (the power service's):
  ...
  speed cap: 75 % of the fastest - its saving is in the speeds' lines (the time at each speed)
```
- `make e1000-64-82574l-test`: **passed**. After `service restart e1000`, `energy`:

```text
devices' power states (D-states set by their drivers; time only - a D-state gives no power figure):
  00:04.0 now D0: left D0 1 time(s); D3hot 0.01 s
```
- Host: kernel64 `perf::` and `dtime` (`cargo test --lib --target x86_64-unknown-linux-gnu`: `the_speeds_part_of_energy_info`, `each_functions_time_in_each_d_state`, `a_full_table_counts_no_more_and_says_so`; 22 passed); devices `power_time` 4, `savings` 2, the whole crate 239 passed.
- Hand mutants (each alone, restored; scratch script): 10, all killed - the microseconds left in nanoseconds; entries past the table's count said; `left_d0` counted on the way back instead of out; the current stay not counted when read; the not-kept functions left out of the count; a state past D3 not taken as D3; a speed with no power taken as 0 mW; a CPU's times read from its changes word; a function just put in D1 not said (survived at first - a test added: a function in D1 with no time yet); the fastest's unknown power saved against.

## K281: fs's copies without a mapping, and nvme's doorbell count

### Why

memrw-2 (1061) found fs's READ_INTO and WRITE_FROM (common/serve.rs, for fs, dev, proc and mnt) mapping the client's whole object for every request, the pattern memrw-1 measured on a disk write (a 128 KiB window unmapped for 4.8 KB: the unmap flushed 32 pages, 9.6 us, six times the copy) - and called it "probably the largest gain of the lot, because every file read and write goes through it". Its second proposal: files.rs's `write_through_memory` filling a fresh object through a mapping. doorbell-2 asked for a doorbell count in nvme to see the shadow doorbells' saving without a stopwatch.

### What changed

- **fileserver:** `IntoMemory` and `FromMemory`, the two ways a lent object is reached - `[u8]` (a mapping, the host tests' memory) or a type of the service's own; `serve_into`/`serve_from` and `Nodes::serve_into`/`serve_from` take either. The window and its checks are unchanged (now against `size()`).
- **common/serve.rs `Lent`:** a READ_INTO or WRITE_FROM of up to `MEMORY_COPY_MAX` (128 KiB) goes through a buffer of fs's own and one MEMORY_WRITE / MEMORY_READ (`memory_write_or_map`/`memory_read_or_map`: a paged object is mapped as before); a larger one maps the object once, as before (its unmap is small beside a transfer that size); a WRITE_FROM's mapping lives until the write is done (`Drop`). An object the client lent without WRITE is refused with ReadOnly (BadRequest before the review) - the file's bytes never reach it. Nothing read, nothing copied (MEMORY_WRITE refuses a copy of no bytes - Bug 1).
- **files.rs `write_through_memory`:** data up to 128 KiB copied into the new object by MEMORY_WRITE, no mapping.
- **nvme:** `Disk::rings` (`nvme::Rings`: the I/O queues' tail and head moves, and how many wrote the register; the admin queue not counted), said at the driver's shut down: `[nvme] the I/O doorbells: R of M tail and head moves rung (P%)`; nvme-test requires it on q35.

### K281 tests

- `make quickboot64-test`, `make thermal64-test`, `make chooser64-test`, `make chooser-view64-test`, `make e1000-64-82574l-test`: every file read and write through a window goes through `Lent` - all **passed** (after Bug 1). The kernel's file self-test (fscheck: reads at every edge of a kept window) is in each boot.
- `make nvme64-test`: **passed**; q35's count at its shut down: `[nvme] the I/O doorbells: 583 of 1106 tail and head moves rung (52%)` - QEMU's nvme with the shadow doorbells asked for about half of them.
- Host: fileserver 262 (`read_into_and_write_from_through_copies`: a copy-backed object - the window copied to exactly its place, nothing else touched, a window past the object refused before any copy, WRITE_FROM's piece taken from its place, one past the end refused with the file unchanged); nvme 49 (the counts with and without the shadow doorbells, the line's form).
- Hand mutants (each alone, restored): 6, all killed - READ_INTO_AT's window not bounded by the object's size; READ_INTO's window not bounded by READ_INTO_MAX; WRITE_FROM's piece taken from the object's start; the rung count not kept; the admin queue's moves counted; the percentage of the moves.

## K279: the chooser's extension rules, and drops sharing its grant

### Why

A program saving PNG files got whatever name the user typed - `picture` saved as a PNG without `.png` - and an open listed every file, most of which the program cannot read. And a file dropped on a toolkit window was thrown away: `App` ignored `Event::Dropped`.

### What changed

- **IDL (appended to abi.lock):** window request **ChooseKinds 30** (save, title, name as text8, kinds) - 30, not 24, leaving 24-29 for K233's popups (k233-popup-1, not pushed) - and chooser request **ForwardKinds 4** (the same with the window). A choice without kinds is still Choose 16 / Forward 1, byte for byte as before. `make idl` regenerated protocols/; protocols' test checks both against gui's encoders.
- **gui::chooser:** `kinds_valid` (1 to 8 extensions, comma-separated, each 1-8 lower-case ASCII letters or digits), `of_kind` (the extension after the last dot that is not the first character, any case), `with_kind` (a name of none of the kinds gets the first kind's extension - `notes.txt` saved as `notes.txt.png`, since the program writes a PNG whatever it is called; None if that is too long); `Forward` carries `kinds`; `Browser::of_kinds` - only folders and files of the kinds listed (others not counted towards ENTRIES_MAX), a save's name given its extension at Enter (shown in the field; replacing asked as before; too long said in the window).
- **gui::protocol:** `Request::Choose { .., kinds }`, CHOOSE_KINDS's encoding and decoding (kinds valid and not empty, the name plain); `escape::disruptive` counts CHOOSE_KINDS as it counts CHOOSE (a fuzzer leaves it out).
- **display:** passes the kinds on in the Forward, and says them (`asks for a file to save (kinds png): passed to the file chooser`). **chooser:** `Browser::new(..).of_kinds(forward.kinds)`, the kinds in its window (`Folder: / (only png)`) and in its log line.
- **toolkit:** `Window::choose_kinds`, `App::choose_open_of`/`choose_save_of`; **paint** opens and saves PNG files only, **view** opens PNG and JPEG.
- **Drops share the grant:** `AppEvent::Dropped { name, writable, file }` - the same one-file grant as `Chosen` (`app::granted`: the handle as a `File`, closed if it is none), only while `App::take_drops(Some(kinds))` is on and only of those kinds (another is closed unseen, logged `[app] a dropped file not taken`). **view** takes dropped pictures and shows them as a chosen one.
- **chooser-test:** step 1 types four Backspaces (`picture.png` becomes `picture`) and Enter saves `picture.png`; the display's and the chooser's lines with `kinds png` required; the negative checks of the session boots allow the kinds in the line.

### K279 tests

- `make chooser64-test`: **passed** - step 1's four Backspaces and Enter: `[display] window 2 asks for a file to save (kinds png): passed to the file chooser`, `[chooser] choice 1 for window 2: save "Save the picture", kinds png, starting in /`, `[chooser] choice 1: /picture.png saved`; the open in step 3 and the session boots' saves with their kinds. `make chooser-view64-test`: **passed** (view's open now with `png,jpg,jpeg`).
- `make idl-check`: **passed** (ChooseKinds and ForwardKinds appended to abi.lock; the C headers compile).
- Host: gui 384 (`the_kinds_of_file_an_application_takes`, `a_choice_of_kinds_lists_them_and_names_a_save_so`, the protocol's round trips and refusals, escape's disruptive requests); protocols 54 (`window::ChooseKinds` and `chooser::ForwardKinds` byte for byte as gui writes them).
- Hand mutants (each alone, restored): 8, all killed - a name starting with its dot taken as an extension; `with_kind` keeping a name of another kind; folders filtered by kind too; CHOOSE_KINDS taken with no kinds; CHOOSE_KINDS not counted disruptive; Forward's kinds not checked on decode; more than 8 kinds taken; the save's name not given its extension.
- Not booted: a picture dropped on `view` (Not done).

## Bugs

1. **fs's copy of an empty read failed, and fscheck with it.** Evidence: thermal64-test's first boot stopped at the kernel's file self-test - `[fs] a READ_INTO's 0 bytes could not be copied: InvalidArgument`, `[fscheck] FAILED: read through the kept window, at every edge of it`, then the kernel's panic on the self-test. Cause: `Lent::read_into` copied what was read with MEMORY_WRITE even when nothing was read (a READ_INTO at the window's very end, or past the file's end), and the call refuses a copy of no bytes (`copy_object`: `length == 0` is InvalidArgument); a mapping had no such case. Fix (08a5259ef): nothing read, nothing copied; a WRITE_FROM of no bytes reads nothing either. Proof: every boot above passed after it, fscheck's edges in each.

2. **The toolkit's lock was not written.** Evidence: the independent review ran gui's whole `cargo test --release`: `the_toolkit_is_as_its_lock_says` failed - `App::choose_open_of`, `choose_save_of`, `take_drops`, `AppEvent::Dropped` added, the version still 2.2. Cause: only `cargo test --lib` was run in gui/, which leaves out `tests/toolkit_api.rs`. Fix (382291442): toolkit 3.0 (a variant added to `AppEvent` is a major change by docs/app-guide.md's table, as `Chosen` made 2.0), the lock written by `TOOLKIT_LOCK=write`, the history line. Proof: gui's whole `cargo test --release` passes (lib 384, toolkit_api 4, the other test files).
3. **The devices' count counted changes, not functions, once the table was full.** Evidence (the review): a 33rd function going in and out of D3hot 50 times made `energy` say "100 more not counted". Cause: `Times::changed`'s full-table arm added one for every change. Fix (TheKernel b703689a, TheTaaJ 8a70c0104): a second fixed table of `DEVICES_MAX` addresses not timed, each noted once; past it the flag `DEVICES_MORE` (bit 63 of the count), and `energy` says "at least N more". `Times::words` now fills room the caller reserved before taking the spinlock (`Times::WORDS_MAX`), no allocation under it. Proof: `a_function_not_kept_is_one_function_however_often_it_changes` (the 50 changes, a second table filled, then more); 10 hand mutants, below.
4. **Smaller, from the same review (d6be3b8b9):** a READ_INTO into an object fs may not write now answers ReadOnly, not BadRequest (no new status); a save's name ending in a dot gets its kind with one dot (`picture.` is picture.png; dots alone are no name), tested.

## Not done

- **K247:** a power figure for a device in a D-state (the PCI power management capability's optional Data register, ACPI `_PR0`-`_PR3` power resources) - time only for now; USB devices' suspend time (K83's classes); a boot with a P-state table (QEMU's CPU has no EIST: the speeds' lines are host-tested, the boot shows the "none taken" line). **By hand, on an Intel laptop without HWP (or HWP off) whose firmware has `_PSS`:** `energy` - `speeds (the kernel's choice from the firmware's _PSS), N CPU(s), M changes:`, the time at each speed growing between two runs, and `about N J saved` where `_PSS` gives powers.
- **K281:** the measure - memrw-1's A/B (`QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` on KVM, two runs each side) needs the AArch64 kernel and programs built too, more than this lane's time; it should show the small files' reads and writes faster by the unmap's flush. Batching several queued requests to one doorbell (`block_service`'s queued path: a change of its request loop, more than a day with its tests). `nic`: nic_service maps each lent buffer once per client (memrw-2's table), not per request - nothing to do.
- **K279:** K233's popups (k233-popup-1, another lane); a boot that drops a picture on `view` (the drop path is host-tested through `of_kind` and compiled; monitors-test's drag choreography could take it); more applications naming their kinds (edit, player, video).

## Testing note

- Boots, all on this branch's last build: `make quickboot64-test` (passed, the shell in 2.2 s under KVM), `make thermal64-test` (all 10), `make e1000-64-82574l-test`, `make nvme64-test`, `make chooser64-test`, `make chooser-view64-test` - all passed.
- After the review's fixes (Bugs 2-4), on their last build: `make quickboot64-test` passed (the shell in 2.9 s, KVM); `make thermal64-test` passed (all 10) on its second run - the first failed boot 8's check only because two writers' lines ran together on the serial port (`[process][power] battery critical: 3% - switching off, through init ...`: the line was there, the check's `^` missed it; power did switch off), not this branch's code.
- `make idl-check` passed.
- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu -- perf:: dtime`; `cd devices && cargo test --lib`; `cd fileserver && cargo test --lib`; `cd nvme && cargo test`; `cd gui && cargo test --release` (the whole crate: lib 384 and `tests/toolkit_api.rs` - `--lib` alone missed the lock, Bug 2); `cd protocols && cargo test` - all passed.
- Hand mutants: 24 in all (K247 10, K281 6, K279 8), each applied alone and restored, all killed; one survived at first and was killed by a test added (above). After the review, for Bug 3: 10 more (the distinct check, the more flag, the second table's bound, the count word, the flag in the words, the room, the reader's mask, its flag, its "at least" and the line's condition): 9 killed; the line's condition (`over > 0 || more`) survived as an equivalent - the kernel sets `more` only with some over - so it is now `over > 0` alone, with a comment.
- Not run: smallfiles64/fsbench64 (they need the AArch64 build; K281's measure is under Not done); the platform-dev-1 merge (see the top: power.rs not changed, so not needed for this branch).
- Reviewed: each commit's whole diff before it - the ENERGY_INFO reply's size against the reader's buffer (`words_with_more`, the room capped at the CPUs, the devices' part at 32), the parsers' counts past the words (refused, tested), the D-state table's lock (never taken in an interrupt), a READ_INTO into an object lent without WRITE (refused, the bytes never copied), the WRITE_FROM mapping's lifetime (dropped after the write), the protocol's lengths (CHOOSE_KINDS's name length checked, kinds validated both ways, the display's and window's buffers sized for the longest), the chooser's save names (a path typed still refused before the extension is added). Found: the empty copy (Bug 1, by the boot); a comment left above the wrong match arm in app.rs (moved); the doc naming fs's type wrongly (fixed).
- By hand: K247 on a laptop with `_PSS` (Not done); K281's A/B on KVM.
