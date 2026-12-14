# M0, "land what's built": your test by hand

*For the user. M0 is done only when you say so. About 20 minutes, and an hour and a half of one automatic test that needs nobody. Steps 1 to 4 were tried on 2026-12-14, with the same machines and the same keys, on a new disk: all worked. Building took about 3 minutes there, with most of it built before; the first time is longer.*

Before you start: close heavy programs on Windows (7 GB of memory free, 30 GB on C:). Then, in the WSL terminal:

```
cd ~/projects/TheTaaJ
git fetch
git -C bootloader checkout headers/revision.h
git checkout --detach origin/main
git submodule update --init --recursive
```

(The second line puts back a file that every build changes.) `git fetch` needs your SSH key unlocked.

Your own files in TheTaaJ are in `build/taaj-disk.img`. The steps use a disk of their own, `build/m0-disk.img`, so they do not touch yours. **Never type `make clean`**: that deletes both.

Why a disk of their own: every `make run64` puts TheTaaJ's programs on its disk, and a disk made before December may be too small for today's (16 MB; a new one is 128 MB). Then `make run64` stops with `put: no free blocks`. The last section says how to make an old disk bigger.

For each step write down: worked, or what you saw instead.

## 1. The PC, to the desktop

1. Type `make run64 RUN_DISK=build/m0-disk.img`. The first time builds everything, which takes a while.
2. A window opens, and in it a desktop with a terminal and the prompt `taaj:/>`.

## 2. The commands

1. In that terminal type `help`.
2. It lists the commands.
3. Try a few: `ls`, `ps`, `mem`, `uptime`. Each answers and gives the prompt back.

## 3. A file outlives a reboot

1. `write m0test hello from me`
2. `cat m0test` shows `hello from me`.
3. `reboot`. The machine stops its services and starts again, to the desktop.
4. `cat m0test` shows the same.
5. `rm m0test`, then `poweroff`. The window closes.

## 4. ARM, to the desktop

1. `make run-aarch64-screen`. (`make run-aarch64` is the same machine with no window: only the serial line, in your terminal.)
2. The same desktop and prompt come. ARM is emulated on this PC, so it is slower: about 12 seconds to the desktop.
3. `help`, and step 3 again with `m0arm` for the name.
4. `mem` there says about 1 GB too much, both used and in all. That is known, and not a failure of this step.

## 5. The automatic tests

These are the tests `docs/tier1-tests.md` names. The sessions have run them on three nights running; this is the same run, seen by you.

**Not in `~/projects/TheTaaJ`**, where your disk is. Ask a session to start it and to show you the end. It ends with no failed part.

## Your own disk, made bigger

Only if you want to use your old disk again, and not part of the test. With TheTaaJ off:

```
cp build/taaj-disk.img build/taaj-disk-before.img
tools/tfstool-rs/target/release/tfstool grow build/taaj-disk.img 32768
make run64
```

The first line keeps a copy. The second makes the disk 128 MB; your files stay.

## The answer

- All five worked: say "M0 is done".
- Something did not: say which step and what you saw. A photo or a copy of the text helps. It is fixed, and only that step is done again.

## The result, 2026-12-14

The user did steps 1 to 4 on TheJat-WSL, on main's code (TheTaaJ 0a9746150a, TheKernel 0fb74a2086, TheBootloader 886e433d5d), on copies of the images the commands above make: x86_64 and AArch64 booted to the desktop, `help` listed the commands, and a file written before `reboot` was there after it. All passed. Step 5 is that morning's `make test64` there, on the same code: 276 parts, none failed.

M0 itself is not closed by this: the 50 rounds of the risky tests (J95) and the third clean full run are still to come, and then the user's word.
