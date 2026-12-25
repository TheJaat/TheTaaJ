# J100, j100-run-disks-1: the run disks made of packages

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758), not on j99-system-1/2 (below). TheTaaJ: the Makefile (put-signed-program, install-run-packages, run-disk, run-aarch64-disk, cput, repro-disks, rundisk64-test), tools/pkgtool (install --adopt; its tests), tools/rundisk-test.sh (new), J100's row. TheKernel unchanged.*

## Step 0: what was there before

The user's rule: nothing built twice. So, before any code:

- **J100's row** (docs/items/era-26.md): done for the test disks in `crypto-1` (entry 324): every program a package of its own, signed with the tree's key, installed and recorded in var/packages. Left, "checked 2026-12-12": "the run disks (kept from run to run) made of packages too: their programs are still put, for J99's updates to replace".
- **crypto-1's journal** (324) chose the test disks first and left the run disks on purpose: "they are kept from run to run and hold files no package put there, which `install` refuses". That refusal is the whole of what stood in the way.
- **Branches.** `git branch -r | grep -iE 'j99|j100|pkg|package'`: pkg-rollback-1, pkgboot-kept-1, pkgfs-hash, pkgsig-pq-1 are merged; **j99-system-1 and j99-system-2** (MaK-WSL's, unmerged) are J99's: the shell and libc start a package's programs from `/system/bin`. Every unmerged branch whose Makefile diff touches the run disk's recipe or `PKGTOOL) install` (`git log --all -G` and a diff of each unmerged branch): merge-stop-2 (the run disk's prerequisites as a variable), mesa-3 (glspin through put-signed-program), term-taaj-1 (a terminfo package as a prerequisite). None makes the run disk of packages; the two that add a program do it through `put-signed-program`, whose arguments this keeps, so their programs become packages when they merge.
- **So the run disks were wholly undone:** `run-disk`, `run-aarch64-disk`, `cput` and `repro-disks` put every program with `tfstool put` (put-program) and signed them into /bin/signed (k106-3).

### Does J100 depend on j99-system-1/2?

Read both (their journals and diffs) to fit what J99 expects. They do not change how a program gets onto a disk, and the run disk here needs nothing of theirs; so this branch is on origin/main. What they settle is where the system's programs can live:

- j99-system's lookup is `/`, `/bin`, then `/system/bin`: a package can add a command, never take one /bin has;
- a program from `/system` is given only `pkg::system::ALLOWED` (a user's program's names and `packages`): nothing that administers.

So the system's own programs (`mnt`, `pkg`, `useradd`, `keyring` ...) cannot be packagefs packages in `/system` without changing that design, which is MaK-WSL's and not to be changed here. They stay in `/bin`, installed as packages the way the test disks' are (unpacked, recorded in `var/packages`): the "disk made of packages" of J100's own text. What the row's "for J99's updates to replace" asks next - `pkg update` on TheTaaJ replacing them - is left as a question (below).

## What was done

- **put-signed-program DISK NAME FILE** no longer puts the file: it writes `NAME FILE` into `DISK.topack` (and FILE into `DISK.tosign`, as before).
- **install-run-packages DISK** (new), before `sign-run-disk` in run-disk, run-aarch64-disk, cput and repro-disks:
  - each name's last file (`tac | awk`, as sign-run-disk takes the last), in byte order (`LC_ALL=C sort`, for repro-2);
  - each a package of its own with `pkgtool programs` (bin/NAME, mode 0755, its manifest from user/manifests if it has one, signed with the tree's key, version 0.1.0) - the test disks' recipe;
  - all installed with one `pkgtool install --adopt`, each recorded in var/packages;
  - a name's old copy in the root (a disk older than /bin, J55) removed, as put-program did;
  - `FAIL:` if a file is missing, or put under a name not its own (a package's program takes its file's name).
- **`pkgtool install --adopt`** (new): a file of no package's where a package has one is taken over - on a kept run disk, the program make put there before J100 - and said (`pkgtool: N files of no package's taken over: ...`). Never another package's file (refused, as always), never a directory where a file is or the other way, and a file no package names - a program the user put in /bin - is not touched.
- **A second run** in place finds every program its own package's, replaces each (its files the new version lacks removed), and takes nothing over.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the run disk's programs go | `/bin`, installed and recorded (the test disks' form) | packagefs (`/system`): j99-system looks there last and gives a package's program no name that administers - the system's programs would lose theirs |
| A kept disk's old programs | Taken over by the package that has the file (`--adopt`) | Deleted by make first: a list kept in the Makefile of what used to be put; refused (crypto-1's reason for waiting); a new disk each run: the disk is kept for the user's files |
| Which files `--adopt` takes | Only a file of no package's, at a path a package being installed has | Any file: another package's would be written over silently |
| One install or one a program | One `pkgtool install` for all, in byte order | One each: the records read again a hundred times, and an order set by the shell |

## How I checked it

- **Host:**
  - `cd tools/pkgtool && cargo test --release`: 7 passed, `a_kept_disk_s_put_programs_are_taken_over_by_their_packages` new: without `--adopt` refused and nothing written; with it (anywhere among the words) the put program taken over and said, the user's own file left, the package recorded; the next run says nothing of taking over; another package's file refused; a file where a package has a directory refused.
  - `make repro-disk-test`: passed - its run disk (DISK_PROGRAMS) is now made of packages (`pkgtool: 101 packages installed in build/repro-disk/one/run.disk`, the same in the second place) and the two run disks, made apart, are still the same bytes.
- **Hand mutants on `--adopt`, each alone, restored after:** 5, all caught by the new test: taking over without `--adopt`; `--adopt` never seen; `--adopt` left among the words (read as an option not known); another package's file taken over too; the message turned around.
- **A mutant in the Makefile:** `--adopt` taken out of install-run-packages: rundisk64-test failed before its boot, as it must - `pkgtool: bin/ls is there already, and is no package's` (the kept disk's put ls). Put back.
- **Boots** (through the shared boot lock):
  - `rundisk64-test` (new): passed at its first run - the first fill `pkgtool: 165 packages installed in build/rundisk64/taaj-disk.img` and `1 file of no package's taken over: bin/ls`, the second the same 165 and nothing taken over; 165 packages in `pkgtool installed`; bin/mine left as it was; booted, `cat /var/packages/ls` said `package ls` and `ls /bin` listed mine, no program refused;
  - `quickboot64-test`: passed (the test disks are made as before).

## Bugs

1. **My test's expectation, not the code:** a file where a package has a directory was expected to be refused as "share/x would be inside share, which is not a directory"; pkgtool said "share is a file there; dirs has a directory", since a package lists its directories too (`with_parents`). The refusal was right; the test now expects it.

## Not done

- **`pkg update` replacing the run disk's programs on TheTaaJ.** It replaces packagefs's packages (`/packages/active`, shown at `/system`); the programs here are installed in `/bin`. Either an installer for `var/packages` on TheTaaJ, or J102's system updates moving the system's programs to `/system` - which needs j99-system's rules for `/system` (looked in last, no administering names) to change for packages signed by the system's key. A question for MaK-WSL and the user, not decided here.
- Still put, not packages: tcc's tree (put-tcc.sh: tcc and its headers and libraries), zlib, the sources, LLVM's tools (put-llvm.sh, in the root), the fonts, time zones, roots and the site. tcc and LLVM's tools are still signed into /bin/signed (sign-run-disk, sign-disk-for).
- The AArch64 run disk has the same recipe and was not booted.

## Testing note

| Run | You should see |
|---|---|
| `make run64` on a disk kept from before | make says `pkgtool: N packages installed in build/taaj-disk.img` and, the first time, `N files of no package's taken over: bin/...`; in TheTaaJ, `cat /var/packages/ls` says `package ls`, `file bin/ls` and its manifest; every program runs as before |
| `make run64` again | `N packages installed`, nothing taken over |
| `make rundisk64-test` | a disk as one from before J100 (bin/ls put by make, bin/mine the user's) filled twice: ls taken over the first time only, mine left, every program a package, then booted: `cat /var/packages/ls` and `ls /bin` run with their names; "rundisk64-test passed" |
| `make repro-disk-test` | its run disk of packages, the same bytes from two places |
