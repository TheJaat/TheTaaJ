# box-allowlist-1: a program in a tree of its own keeps only what a box may hold

*Journal entry · TheJat-WSL, 2027-01-01. On random-failsafe-1 (752853fff, itself on main fab70a843; TheKernel dfa23ac3); branch `box-allowlist-1`, not pushed, not merged. The libc fix of webkit-1's 3baf286a2, carried to main on its own so it need not wait for WebKit. It is based on random-failsafe-1, not on main, because its clib test sits next to that branch's `random_failures` in clib.c's `ports` part (and its Makefile targets come from there): merge random-failsafe-1 first, or both together.*

## Why

Found by the review of WebKit's phase 4 process design on webkit-1. A program started with `posix_spawn_file_actions_addroot_np` (a box: its "/" is one directory) kept every name of its starter's but a written-out list of file services: files, files.look, tmp, tmp.look, dev, proc, packages. The list missed /mnt's and /efi's services (`mnt`, `mnt.look`, `efi`, `efi.look`), so a boxed program started by one holding them still had /mnt and /efi: a way out of its tree. The fix's own review on webkit-1 found more: the raw disks (`disk.look`, `install.disk`, `usb.disk`, ...), `system` and `system.debug`, `trace`, `files.slots` and `files.unlock`, and `windows`, whose file chooser and drops hand over files from outside.

**Who was exposed:** nothing shipped on main calls addroot_np. Its callers are TheKernel's test programs (at.c, tmp.c, dev.c, proc.c, in handles64-test). A third-party C program using it got a box with those holes. The hole was latent; WebKit's network process will be the first real box.

## What changed

- **libc/src/spawn.rs**: a box keeps only an allow-list, `BOX_KEEPS`:
  - `init`: init hands a program only the registry its starter sends, so a box's children are boxed as it is;
  - `imaged`: images of dynamic programs, from /system/lib only, read-only;
  - `swap`: its heap's pages;
  - `net`: the network;
  - `jit`: code pages made one way, writable then executable.

  Both paths use it: `sandbox_registry` for a program outside /system, and `package_registry`'s confined filter for a package's program. A service added later is not handed into a box until someone decides it may be. addroot_np's doc comment now says that descriptors from 3 up without close-on-exec are the starter's to close (`addclosefrom_np`).
- **taaj_names_held** (libc/src/namespace.rs, libc/include/taaj.h): the names this program holds, NUL-separated; 0 with none, -1 with ERANGE or EIO. For a program that must check it holds no more than it should, and for the test. taaj.h now includes sys/types.h for ssize_t.
- **clib's `held`** (libc/programs/clib.c, in the `ports` part and the full run): the starter's names are listed and ERANGE checked; a child with a Root (`clib held-boxed`) must hold only BOX_KEEPS names, and /mnt must be ENOENT there.
- **tools/clib-part-test.sh** with `CLIB_FAT=1`: a FAT volume as a second disk, and clib put on the disk a second time as `fileman`. The test disk trusts no key, so the shell gives it fileman's compiled-in manifest (windows, init, files, tmp, mnt, dev, proc, packages). `fileman held-probe` then runs `held` with a starter holding `mnt` and `windows`, and the script fails if no such starter ran.
- **Makefile**: libcports64-test and aarch64-libcports-test run `held` after `random_failures`, with CLIB_FAT=1.

Adapted from webkit-1: only `held`, `held_boxed`, `held-probe` and the taaj.h include were taken into clib.c; webkit-1's other ports checks (message catalogs, GLib gaps, intmax, futexes, named sockets) stay there, and the Makefile's part lists name only `random_failures held`. spawn.rs, namespace.rs, taaj.h and clib-part-test.sh applied unchanged but for their comments, which named webkit-1's design document (not on main).

## Bugs

1. **A program in a tree of its own kept ways out of it** (libc, addroot_np). Its registry dropped a written-out list of file services, which missed /mnt's and /efi's, the raw disks, `system`, `trace`, `files.slots` and `windows`. A box now keeps an allow-list (init, imaged, swap, net, jit). The test fails with the old list.

## Not done

- **Descriptors from 3 up without close-on-exec still pass into a box**, as into any program. A directory's descriptor left open would let `openat` out of the tree. A starter that means a box must call `posix_spawn_file_actions_addclosefrom_np(actions, 3)`; addroot_np's comment says so. Closing them in addroot_np itself would change what the kernel test programs and other callers expect, and is left for when WebKit's starter is written.
- A name is matched as the starter holds it, not by the service behind it: a manifest's `uses net from net.admin` would pass net.admin into a box as "net". No such program (httpd, netfilter, route, timesync, tcpecho, udpecho, netsurvive) holds `init`, so none can start a box; said in BOX_KEEPS's comment. A servicefile check refusing `uses init` together with a kept name from another service would enforce it.
- `net` reaches this machine's loopback: a boxed program can connect to a service listening on 127.0.0.1. debugserver does so by default while it runs, and whoever connects controls the program it debugs. This is not new (a box always kept net); BOX_KEEPS's comment now says a loopback service must check its client.

## Tests

- `make libc-test` (host): passed.
- libcports64-test and aarch64-libcports-test: 15 checks passed each in the `ports` part, and `held-probe`'s 4 as fileman. The starter there held `init files tmp mnt dev proc packages swap imaged windows`; its boxed child held only BOX_KEEPS names and had no /mnt.
- The mutant: `box_keeps` given the old deny-list again. libcports64-test failed ("held: a child in a tree of its own holds only init, imaged, swap, net, jit; no /mnt", and the script's "the held checks with a starter holding mnt did not all pass"). Restored, it passes.
- handles64-test: passed. It covers at, tmp, dev and proc, whose children run in a tree of their own.
- conformance64-test: passed.
- boot64-test: passed.
- An independent security review of the diff, tracing each kept name to its server: clean, nothing blocking.
  - init starts programs only with the registry and mounts the asker sends, and takes build-code only on carried.build-code's channel.
  - imaged serves only /system/lib, read-only, and refuses LoadFile on its "imaged" channel.
  - swap works on the asker's own paged objects.
  - jit only makes the box's own memory read-execute.
  - net gives no way to named sockets, which go through the file service.
  - Both registry paths use the allow-list; taaj_names_held's copy is bounded.
  
  Taken from the review: two stale comments in `ask_init` now name BOX_KEEPS, and the loopback caveat is in BOX_KEEPS's comment. Both are comment-only changes, made before the tests above ran except libc-test and the first libcports64-test. Its other notes are under Not done.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Better: a box holds no file service, disk, window or trace, and no service added later until it is put on the list |
| Fast | Unchanged: the same one-pass filter of the starter's names |
| Reliable | The kernel's box tests (at, tmp, dev, proc) unchanged and passing |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's build, on TheJat-WSL, 2027-01-01, all passed: libc-test, libcports64-test, aarch64-libcports-test, handles64-test, conformance64-test, boot64-test.

For the full test: libcports64-test and aarch64-libcports-test now boot with a second disk, a 32 MiB FAT volume (mkfs.fat on the host, removed after the boot), and run `fileman held-probe` after the ports part. A `clib: held-boxed: still holds NAME` line, or "clib as fileman did not hold mnt", is this fix undone or its test made empty. Merge random-failsafe-1 first (this branch is built on it).
