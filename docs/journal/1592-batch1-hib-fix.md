# batch1-hib-fix (K245, K208): hibernate's heap out of swap, and the image resumed before removed before a new one, so hibernate64-uefi-test passes on stack-batch-1

*Journal entry · TheJat-WSL, 2026-12-30 (M5). On stack-batch-1 (9b3513eaf; its kernel 456e7c65, bootloader 2e78afb). TheTaaJ: `user/manifests/hibernate.manifest`, `user/src/bin/hibernate.rs`. No kernel change.*

## Why

MaK's night test of stack-batch-1: hibernate64-uefi-test failed, where main passed 2 of 2. It blocked the batch's merge. It showed two symptoms:
- A: the image's write ended with `the file service cannot be reached (Unreachable(BadAddress))`. MaK's bisect put this from swap-margin-1 on.
- B: the kernel's `memory short ... N sent to their pagers` climbed by 4096 at a time, memory never came back, and hibernate waited until the test's time-out. This came from fs-pages-1 on.

Reproduced here: unmodified stack-batch-1 failed about 2 runs in 3 (UEFI, KVM, two runs at a time), showing both symptoms. A third failure turned up after the first fix (Bug 2).

## Bugs

1. **Hibernate's own heap was the only memory reclaim could take while it held the image, so reclaim took its buffers as fast as it touched them again.**
   - The shell gives "swap" to every program whose manifest does not say `swap no` (swap-default-1). So hibernate's heap was a K208 heap session: a 256-page swap object.
   - While hibernate makes an image (the kernel's snapshot) or reads one back (the image's copy, about 110 MiB, in a plain object), those hold most of a 256 MiB machine, and neither can be reclaimed.
   - The stack's services hold 4-6 MiB more than main's at idle: net-fast-2's 1 MiB rings (+3 MiB), and swapd's memory taken at its start from swap-margin-1 (+1.3 MiB). That moved free memory from above the swap level to on it: about 5480 free frames against a swap level of 5469, with a reserve of 1823.
   - At the swap level, hibernate's 256 pages were the only swap pages on the machine. Reclaim stored them, hibernate touched them, they were filled, and reclaim stored them again: a livelock.
   - Evidence, from a temporary kernel print of every 2048th store and fill: every one, in passing and failing runs alike, was a page of that one object. Passing runs had 8192 or more stores; a failing run had 160000 of the same 256 pages. A temporary print at each "memory short" showed free memory stuck at 5480 frames with every process's size.
   - **Symptom A** is the write's copy out of hibernate's batch buffer: `user_pages` retries a page taken back FILE_PAGE_TRIES (64) times and then gives BadAddress. **Symptom B** is the resume or the image getting nowhere while the pages go round.
   - **Fix:** `swap no` in hibernate.manifest, as keyring and mkvol already have. Its heap also holds the passphrase, the key made from it and the image's key, which should never reach swap anyway (K292's reason). init's own hibernate runs (the boot's resume, the power button's image) were already given no "swap", so only the shell's runs change.
   - A kernel-side attempt was tried first and dropped: in Hand::in_turn, counting only an account's swap pages for going in turn. The thrashing went on (106586 stores in a passing run), because nothing else was there for reclaim to take.
2. **The image resumed before stayed on the disk, so the next image no longer fitted.**
   - `resume` puts /var/hibernate aside as /var/hibernate.used before the restore, and puts it back only if the kernel refuses. After a resume that worked, nothing removed it.
   - On the test's 256 MiB disk, boot 3's resumed image (about 110 MiB) stayed. Boot 4's two-CPU image then ended with `the file system is full (Refused(Full))` at page 29152 of about 29150. On main it fitted: images were about 104 MiB, and the disk kept about 31600 blocks free after the resume against 29500 here.
   - **Fix:** `image()` removes USED before it writes. A resumed image is never resumed again. A refused restore has already renamed it back to FILE, and the IOMMU case removes it. A failed removal is ignored: NotFound is the usual case, and any real failure shows again at the write.

## Not done

1. **A general guard against the reclaim livelock in Bug 1.** When one program's own pages are the only thing reclaim can take, reclaim and that program swap the same pages hundreds of thousands of times and get nowhere. Any program near the swap level could meet it. This branch only takes hibernate out of it. A follow-up should detect it in reclaim, as Linux does with refault (workingset) detection: do not evict a page that was refaulted within the last N ticks, or throttle (let memd choose) instead of thrashing.
2. **The stack's 4-6 MiB of extra memory at idle:** net-fast-2's rings (3 MiB) and swapd's area (1.3 MiB). It is worth trimming, for example by sizing the rings to the link's speed or growing them lazily. A test build with the large rings only on machines of 512 MiB or more brought net back to 1908 KiB and the failures down to 1 in 6, but did not remove them, so it is not this fix.
3. The independent review's two low notes, neither new with this fix:
   - A shell image run racing a resume that is then refused could remove USED in its window, and the resume's "is back" message would be wrong.
   - `with files hibernate check` and `with readonly ...` still give swap, as for keyring and mkvol; only `check` can run that way.

## Tests

- `cd servicefile && cargo test --release` (capped): 88 + 9 passed.
- hibernate64-uefi-test, the unchanged stack: about 2 failures in 3 (u1 symptom A, u2 symptom B, u3; d3, d5, d6 failed of six).
- With Bug 1's fix alone: 3 of 5 passed. k1 failed with Bug 2; k4 failed with the virtio console taken back from logd while the host was loaded with other lanes' builds (the machine stalled for a second: `init looks 56 ticks late`). In all five runs, no "memory short" in the image or the resume.
- With both fixes: the Testing note.
- An independent review of the diff: no problem; the two low notes above.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Better: hibernate's passphrase and image keys no longer go to swap from a shell run |
| Fast | The image and the resume no longer thrash; the old image's removal costs one file removal |
| Reliable | hibernate64-uefi-test passes on the stack; the disk keeps room for the next image |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-30, all passed:
- hibernate64-uefi-test (KVM, two runs at a time): 5 of 5 on a quiet host, then 5 of 5 with 8 busy loops on the host; no "memory short" in any image or resume;
- hibernate64-test, swap64-test, heapswap64-test, paged64-test, aarch64-paged-test.

For the full test: hibernate64-uefi-test several times, as MaK's night did. A failure with `memory short ... sent to their pagers` climbing by 4096 is Not done 1 in another program; `the file system is full` while writing an image would be Bug 2 again.
