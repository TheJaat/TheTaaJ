# build-lock-1: one build of a port's directory at a time; full-1217's git tests never ran

*Journal entry #960 · TheJat-WSL, 2026-12-17. On main (85e38ce33). TheTaaJ only: tools/build-git.sh, build-tcc.sh, build-nasm.sh, build-cxx.sh.*

## Why

Preparing full-1218's run, I read full-1217's test64 log again, because its failed list had said `test64-parts` (meaning "make's output not understood: every part again") rather than part names. The log had two failures that were not parts:

    cp: cannot stat '.../build/git/x86_64/git-2.56.1/git': No such file or directory
    make[1]: *** [Makefile:4448: git64] Error 1
    make[1]: *** [Makefile:4455: git-aarch64] Error 1

**The four git parts (git64-test, aarch64-git-test, git-ssh64-test, aarch64-git-ssh-test) do not appear in that log at all**: not passed, not failed, not "not remade". So full-1217's test64 did not run them, and my count of "every part passed but two" was wrong. tools/test64.sh's `test64-parts` was the honest answer: it couldn't map the failures to parts, so it asked for all of them again. My run script had taken that list for a part's name and stopped at its retry step.

## What changed

**The cause.** Two test64 parts, `stick64-test` and `llvm64-test` (and its AArch64 twin), reach a recipe that runs `$(MAKE) run-disk`: a second make process. run-disk builds git64, tcc64, cxx64 and nasm64. The top-level make builds git64 too, for git64-test, at the same time, in the same directory. build-git.sh removes `git` before relinking it ("linked again each time, so a changed libc.a is in it"), so one run's `rm` can come between the other's link and its `cp`. Built alone, git builds (checked tonight: 4431720 bytes).

**The fix.** Each of the four scripts takes a lock on `$OUT/.build.lock` (fd 8) for its whole run, right after `$OUT` exists. Two runs for the same directory now go one after the other, and the second just relinks. The download locks (fd 9, on the tarball) are unchanged. Runs for different directories (x86_64 and AArch64) still run side by side.

Not changed: run-disk's recursive make. Giving stick64 and llvm-put run-disk's prerequisites, so the top-level make builds them first, would also keep make-built objects from being compiled twice at once. stick64 is the installer's (MaK-WSL's), so that is offered to them, not done here.

## Bugs

1. **full-1217's git tests never ran, and it was merged anyway.**
   - Evidence: the cp and make lines above; no line naming the four parts in build/test64-parts.log; `build/test64-failed` said `test64-parts`.
   - Cause: the race above. And my run script and my reading of the log took "everything but two passed" from the part count, not from test64's own list.
   - Fix: the lock. And full-1218, which holds main and so full-1217, runs the four parts tonight with it.
   - Proof: two `make git64` started a second apart, both exit 0, each finding git to copy. That the old scripts fail the same way couldn't be staged on demand: the window between one run's link and its cp is short. The failure is the one in full-1217's log.

## Testing note

- `sh -n` on the four scripts.
- Two concurrent `make git64` runs: both exit 0, with git built (4431720 bytes).
- The full test: full-1218 tonight runs every test64 part with this, the four git parts included.
