# swap-readahead-1 (K208, gap 6): a page-in reads its next eight pages with it, and gives them back only if swapd has the latest STORE of each

*Journal entry · TheJat-WSL, 2026-12-29 (M5). On swap-margin-1 (cdbd96fb2; its kernel 106a7408). TheTaaJ: `user/src/bin/swapd.rs` (`fill`'s read ahead, `give_ahead`, `Ahead`, `ahead_window`), `user/src/files.rs` (`Files::read_from_with`, `ReadWindow::reserve`), `user/src/lib.rs` (`memory_give_back_ahead`, `Ahead`), `swapkeep/src/lib.rs` (`ahead`, `AHEAD_MOST`), `swapkeep/src/tests.rs` (the simulation writes to its file and reads ahead). TheKernel `swap-readahead-1`: `abi/src/lib.rs` (`pager::GIVE_BACK_AHEAD`, `pager::NOT_NOW`), `kernel64/src/ipc.rs` (`memory_supply`'s give-back of a page read ahead). An ABI addition (a flag in MEMORY_SUPPLY's fourth word, a new answer); no IDL, no .service or .manifest.*

## Why

Gap 6 of the coordinator's list (the user, 2026-12-29: "we have to resolve all known gaps too tonight"; the user's "speed first"): services' heaps stay out of swap (NAMES_AT_HEAPS off) because each page-in is one synchronous read through the file service (reclaim-recency-1). A swapped heap read back in order paid one FILL, one read and one answer per 4 KiB page. The coordinator approved the plan: "8 neighbours in one read, handed back through give-back, taken only if swapd has seen the latest store".

## How

- A FILL of page n that swapd reads from the file (nothing of it waiting to be written) reads the run of pages after it that are worth reading: at most `swapkeep::AHEAD_MOST` (8), none past the object's end, and each stored, not given back since its last STORE, and with nothing waiting to be written (`swapkeep::ahead`; the first page that is not ends the run - one read, no gap). Page n and its run come in one READ_INTO_AT (`Files::read_from_with`) into a window made at swapd's start, 36 KiB with 4 KiB pages.
- Page n is answered as before. Then each neighbour is opened (its seal checked: one that fails is left for its own FILL, which says it lost, K294) and given back with the new flag `pager::GIVE_BACK_AHEAD` and swapd's count of its STOREs (`memory_give_back_ahead`).
- The kernel takes a neighbour only as it takes any give-back (K288, `Paged::give_back`): if the page is not there and the count is its own - no later STORE sent, so swapd's copy is the latest. Then swapd drops its copy (`mark(m, false)`, `counts.given_back(m)`), and a FILL of the page already on its way is passed over, as for a give-back.
- A guess is never given room. With the flag the kernel answers `NOT_NOW`, and takes nothing, while memory is short (`reclaim::short()`: under the swap level) or while the object's program is within a sixteenth of its own limit (at least 64 pages): there a guess would leave its next real touch refused, and it ended. It calls no `make_room` for a guess, and does not keep the object's pages from reclaim for a second after one (`paged.hold`, which a give-back of a page the pager cannot keep still gets).
- The first neighbour not taken for want of memory ends the run. A kernel before this answers InvalidArgument (the word does not fit u16 there): swapd reads no more ahead and says so once. A file service without READ_INTO_AT refuses the first one: the same.

## Bugs

1. **One read per page brought back** (gap 6): see How.
2. **Found by the review: a guess could use up its program's own limit.** The first version checked only that memory was not short overall. A program just under its limit had eight guesses charged to it, and its next real touch was refused and the program ended. Fixed: NOT_NOW within a sixteenth of the limit (at least 64 pages).
3. **Found by the review: three smaller ones, fixed.**
   - A refusal of a READ_INTO_AT for want of memory in the file service turned read-ahead off for the boot. It is turned off only if no read ahead ever worked.
   - A hung file service cost a FILL its READ_INTO_AT's wait and then READ_PATIENCE_TICKS more. The patience is counted from before the read ahead.
   - The window was made at the first FILL with neighbours - just when memory is short. It is made at swapd's start.

## Not done

- **A guess never touched costs a write.** A neighbour taken is its object's again and swapd's copy is dropped, as for any give-back. If it is evicted untouched it is written again in full. Keeping the copy until the page's next STORE would need the kernel to know a page is unchanged since the pager gave it - a clean bit per swap page. The NOT_NOW rule keeps guesses out while memory is short, which is when that churn would hurt.
- **Forward only.** The run is the pages after n, as a heap or swapcheck reads; pages before n are not read.
- NAMES_AT_HEAPS stays off: turning it on is its own decision (init-watchdog-1's reasons are not only speed).

## Measurements

The coordinator's ask: heaps-on swapcheck, NAMES_AT_HEAPS on in a throwaway build. Four builds of the code before the review's fixes (which change no path this measures): NAMES_AT_HEAPS on or off, read ahead off (`Ahead::on` false) or on. Each booted with `swap-test.sh` (192 MiB, KVM, `swapcheck 160` twice, the second with fs killed meanwhile), one at a time under the perf lock, alternating. Other lanes' boots shared the host. In ticks (ms); 40960 pages written and read back each time:

| Build | first swapcheck | second (fs killed during it) |
|---|---|---|
| heaps on, read ahead off | 22474 | 11437 |
| heaps on, read ahead on | 15288 | 9944 |
| heaps off, read ahead off | 3890 | 3831 |
| heaps off, read ahead on | 3756 | 4945 |

- Heaps on: the first swapcheck 32% faster (22.5 s to 15.3 s), the second 13%. 32771 pages were read ahead and taken in that boot, of 81920 read back.
- Heaps off: within the noise (3.9 s to 3.8 s; the second run, with fs killed, is the noisiest number here), though about as many pages were read ahead and taken (32774). So with only swapcheck's own memory swapping, its reads are not where its time goes. Heaps on, the services' pages swap too, and the gain is there; which waits it cut most was not measured.
- One boot each: the second round was stopped to free the host for the tests. With heaps on, both swap tests passed in both builds; before read-ahead a heaps-on boot was 22 s for what took 4 s with heaps off, and read-ahead closes about a third of that gap, not all of it.

## Tests

- Host: `swapkeep` 26 (new: `the_run_read_ahead_stops_at_the_first_page_not_wanted_and_the_object_s_end`; `pages_read_ahead_are_never_old_and_never_lost`, the simulation with a disk that writes and FILLs that read ahead: 400 seeds, never an old page, never a lost one, and more than 3000 pages read ahead. It fails when the run does not leave out pages waiting to be written: "page 4 is older than its program wrote").
- `cargo check` of kernel64 for the host target.
- Boots: see the testing note.

## The goals

- Eight neighbours in one read: yes, one READ_INTO_AT of the page and up to eight after it.
- Handed back through give-back, taken only if swapd has seen the latest STORE: yes, the kernel's K288 check with swapd's count, and none whose bytes still wait to be written.
- Measured heaps-on: the table above.

## Testing note

On TheJat-WSL, 2026-12-29, the final build (the review's fixes in; NAMES_AT_HEAPS off, as committed):
- host: `swapkeep` 26;
- swap64-test (pages read ahead and taken in both swapcheck runs, the second across fs's restart), heapswap64-test, swaplimit64-test, pagerrestart64-test, aarch64-heapswap-test, aarch64-swap-test: all passed;
- the measurements above: four throwaway builds, one boot each, KVM, the host shared with other lanes.

For the full test: the swap tests above, and test64's others that swap (memd's, swapdefault). A `[swapd] the kernel takes no page read ahead` line means a kernel without this branch's TheKernel half. Heaps on stays a throwaway build's question.
