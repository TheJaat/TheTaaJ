# A generic pager, pages given back when memory is short, and swap

*Journal entry #307 · K88, K89 and E5, in one branch (`memory-8`), stacked on `arch-2`. Written on TheJat-WSL/ci, the night of 2026-12-02 (the user asleep: built the recommended way). K88 and K89 are Era 16's; E5 was in the list of either lane.*

## Why

Every page a program had was the kernel's to fill (zeros, or a copy) and the program's to keep until it gave it back. Nothing could be dropped when memory ran short, so the machine's memory was the hard limit of everything running on it. And the only memory a service could share was memory it had filled whole beforehand.

- **K88.** A memory object whose pages a program provides as they are touched: the mechanism J79's shared page cache, and swap, need. The kernel knows pages; the pager knows what is in them.
- **K89.** Such pages can always be had again, so they are what the kernel can give back when memory is short (K86 says when).
- **E5.** Pages written by programs can be given back too, if someone keeps their bytes: a swap file.

## What it is

### K88: paged objects

- **`memory_paged(size, channel, key, flags)`** (call 65) makes an object with no pages. Its maker, the pager, keeps the other end of `channel`.
- **A missing page is asked for when it is first touched.** A program's touch faults; the kernel sends `pager::FILL` (key, offset) on the channel, once, and the thread waits.
  - The kernel's own writes into one (a `read()` into its pages) fetch it first, before any lock, as K87 copies do.
  - A full channel is asked again a tick later; a pager that is gone makes the touch a fault.
- **`memory_supply(object, offset, page)`** (call 66) is the answer: a page of the pager's memory copied into a fresh frame, every waiter woken, and each maps it.
- **Mapping it** maps the pages there now. The others are mapped on their first touch, under the object's page lock, so an eviction cannot start between the look and the mapping.
- **A page is in one of four states:** missing, asked, present, evicting. Its frame is counted against the object's maker when it arrives, and given back when the page or the object goes.

### K89: pages given back

`reclaim.rs` runs where waiting for the other CPUs is safe - on the way out of every system call, and before a pager's answer takes a frame - while free frames are under the pressure level (twice the kernel's reserve), at most 64 pages at a time, until 256 above it:

1. **clean pages first**: those of paged objects nothing maps writable, which the pager can fill again as they were;
2. **then swap pages** (E5).

Each page goes in steps no touch can get between:

1. marked evicting (a touch now waits instead of asking);
2. taken out of every mapping (the object keeps where it is mapped), every CPU told;
3. for a swap page, its bytes sent to the pager (`pager::STORE`);
4. marked missing, its frame freed, the waiters woken - who ask for it again.

The pager's channel is in order, so it always has a page's STORE before that page's next FILL. Each object has a hand that moves on from where the last eviction stopped.

### E5: swap

- **`swapd`**, a service (`swapd.service`, started after settingsd), answers on "swap" (`idl/swap.idl`, described like every other protocol): `Memory` gives a swap object of the asked size - a paged object with the SWAP flag, swapd its pager - and a `life` channel; when the asker closes it, or ends, the memory and its stretch of the file are given back.
- **`taaj::swap::Swap::new(size)`** asks for it and maps it writable. A program's manifest says `uses swap`.
- **The pages live in `/var/swap`**, a stretch of the file per object, made fresh at each boot, at most 1 GiB:
  - a STORE is gathered with the others waiting, and each run of pages side by side in the file is written in one request (a request to the file service is a commit);
  - a FILL first writes what is waiting, then reads its page back, or gives zeros for a page never stored.

```
pagecheck: 512 pages read: 512 asked of the pager, 0 more read again
pagecheck: memory short after 148 MiB taken; 512 pages given back meanwhile and asked of the pager again; every byte as the pager gave it
[memory] memory short: 512 clean pages of paged objects given back, 7778 sent to their pagers first (K89, E5)
swapcheck: 160 MiB of swap memory: 40960 pages written and read back in 670 ticks; every page as written
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who fills a page | A program, the pager, through a channel | The kernel reading files: it knows memory objects, never files (Era 16's rule) |
| A touch of a missing page | Waits in the fault, on the object's wait queue | Failing it with a signal for the program to retry: every program would need a handler |
| Mapping | What is there at once, the rest on first touch | All at once: a pager would have to fill everything first |
| What is given back first | Clean pages, then swap pages | Swap first: writing costs more than asking again |
| Which page of an object | The next after the last one taken (a hand) | Least recently used: the kernel would have to note every touch (accessed bits on two CPUs) for a first version that does not need it |
| Where reclaim runs | On the way out of system calls, and before a pager's answer takes a frame | In the fault, or in the allocator: both hold locks that unmapping everywhere would need |
| Swap for whom | Memory asked of swapd | Every program's own memory (malloc's) - reserved memory backed by swap: K208, on this |
| The swap file | `/var/swap`, through the file service | A partition of its own: the file service already does the disk; a partition is for later, if the speed calls for it |
| swapd's writes | Gathered, a run of pages a request | A page a request: a commit each - 90 KB/s, 12,000 pages in nine minutes |

## Bugs met

- **Swap crawled:** a request to the file service is a commit, and swapd made one a page - about 90 KB/s. It gathers what is waiting now and writes each run in one request: 160 MiB in, and back out, in two minutes.
- **swapcheck was killed by a fault** once swapd gathered pages: its channel filled with STOREs, a FILL could not be sent, and the touch was taken for one with no pager. A full channel is now asked again a tick later.
- **`memory_paged` refused every channel:** it asked for WRITE, which a channel never has; SEND is what sending takes. swapd's copy of an object had no TRANSFER, so it could not be sent.
- **The shell could not give swapcheck "swap"**: the shell reaches only the names its service file lists.
- **pagecheck ran the machine out of memory** before the pressure signal came: the kernel looks at free memory each tick, and touching pages crossed the whole margin in less. Its ballast pauses a tick every MiB.
- **The swap test typed nothing on AArch64**: the boot script gave the serial driver 5 s after the kernel's last line to say it was ready; with little memory and many boots at once it took longer. It has 30 s now.
- **`boot64-test` counts the disk's root**: the swap file moved from `/swap` to `/var/swap`.

## How I checked it

- **`swap64-test` and `aarch64-swap-test`**, new: a 192 MiB machine, `pagecheck` (512 pages asked once, memory made short, all 512 given back and asked again, every byte right) and `swapcheck 160` (160 MiB of swap: about 7,800 pages sent to swapd and read back, every page as written).
- **Boot tests, all passed:** boot64, aarch64, pages64, aarch64-pages, smp64, fuzz64, kill64, bigmem64, conformance64, handles64, basics64, tcc64, gui64, log64, usb64, aarch64-pci; unsafe-check, idl-check.

## Not done

- **K208: every program's memory swappable.** Only memory asked of swapd swaps; malloc's (reserved memory) does not.
- **J79, the shared page cache**, the pager's first user besides swap: `taajfs-10`.
- **Least-recently-used choice**: a hand per object, not the machine's coldest pages.
- **The swap file's space** is not given back to the disk when objects go, only reused; and it is fresh each boot.

## What I learned

A page fault that waits for another program turns every lock into a question of order. A pager answers on one CPU while the kernel takes the same page from another process on a second, and the toucher maps it on a third. The answer was one lock, the object's, held for the look and the mapping alike, and an eviction that marks the page before it starts. That came before any of the code.

## Testing note

Start: `make run64`, then (with less memory to see swap work) as the test does.

| Type | You should see |
|---|---|
| `pagecheck` | `512 pages read: 512 asked of the pager`, then after memory ran short `512 pages given back meanwhile and asked of the pager again; every byte as the pager gave it` |
| `swapcheck 64` | `64 MiB of swap memory: 16384 pages written and read back ...; every page as written` |

Automated: `make swap64-test`, `make aarch64-swap-test`, `make test64`.
