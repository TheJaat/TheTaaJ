# J100, j100-updater-1: the system's programs updated on TheTaaJ

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758), with origin/k106-release-1 (the release key) and origin/j100-run-disks-1 (the run disks made of packages) merged in. TheTaaJ: pkg/src (system.rs and its tests new; switch.rs's `Disk` two default methods), user/src/signed.rs (`release_trusted`), user/src/bin/pkg.rs (`pkg system`), user/src/bin/pkgboot.rs, user/src/bin/common/pkgdisk.rs, tools/pkgtool/tests, the Makefile (sysupdate64-test), tools/sysupdate-test.sh (new), J100's row. TheKernel unchanged.*

## Step 0: what was there before

The user's rule: nothing built twice. So, before any code:

- **J100's row** (docs/items/era-26.md), after j100-run-disks-1: the run disks' programs are packages, installed in /bin and recorded in var/packages; "`pkg update` replacing them on TheTaaJ" was left as a question for MaK-WSL and the user, since `pkg update` replaces packagefs's packages (/system) and j99-system keeps /bin first and gives /system's programs no name that administers.
- **MaK-WSL's answer** (mail 543, MaK-WSL owns J99, packagefs and /system): the system's programs stay in /bin, signed by the release key, their manifests from the system's own list, as now; an updater on TheTaaJ replaces the var/packages-installed programs in /bin, checks each new package against the release key (not a user's or a third party's), and keeps the old version for init's rollback (J102); /system's `pkg update` stays for packages, and j99's rule (nothing in /system gets an administering name) is /system's only. If the updater changes `taaj::signed` or the shell's lookup, MaK-WSL reviews it.
- **What there was to build on:**
  - `pkg update` (J101, J102's packages half): an index signed and fresh (`repo::open`, `Index::fresh`, /packages/seen), packages fetched against its size and SHA-256 (`fetch::Download`), each checked where it lies (`common/packagefile.rs`), the set switched by one RENAME (pkg::switch), the old set kept until `pkg confirm`;
  - pkgboot (J102, `pkg-rollback-1`): an update's set tried at the next start, put back by itself if that start never came up;
  - k106-release-1: `release::trusted` - the keys certified by a root in packages/roots, less the revoked list's - inside `taaj::signed::trusted`, which also takes every `.pub` in packages/trusted;
  - pkgtool install (J100): the record format, `var/packages/NAME`.
- **Nothing installed anything into /bin on TheTaaJ**: pkgtool install is the host's alone, and pkg only writes /packages. `git branch -r | grep -iE 'j99|j100|j102|sysupdate|updater'` found nothing else of this. So the updater was wholly undone.

## What was done

### Which packages: the release key's alone

- **`taaj::signed::release_trusted`** (new, beside `trusted`): the keys a `.cert` in packages/trusted carries, signed by a root in packages/roots, less the revoked list's - never a `.pub` there (a development build's key, or a key an administrator trusts for /system's packages), never a developer's (packages/developers), never a root. One flag added to the existing private `trusted_and_asked`, which the shell's and pkg's `trusted` call as before (`true`): the certificates read, checked and logged the one way they were.
- **`pkg system update SOURCE`** takes, from a repository as `pkg update` does (a directory or HTTPS):
  - the index signed by a release key, and fresh (its sequence not below the last seen of that repository, not expired);
  - each installed package (var/packages) the index has a newer version of, and the release's list of programs, the package **`system-list`** (one file, `bin/signed`);
  - refused whole if the index offers any installed package at an **older** version (an update never goes back); a version the same is not taken;
  - each package fetched to /tmp against the index's size and SHA-256, then checked where it lies against the release keys alone - a package signed by any other key is "signed by a key not trusted";
  - the update's list opened with the release keys, and naming **every program the update puts in /bin with that program's size and SHA-256** - so no new program runs without its names;
  - nothing new: a package not installed is not taken (only `system-list`, whose `bin/signed` the build put, no package's, is taken over).

### All of it or none: pkg::system

```text
  var/sysupdate/
    new/N          the update's Nth file, written whole before the plan
    previous/N     what the Nth file replaced or dropped, while kept
    plan           the update, committed: being put in place
    kept           the update, in place
    back           a rollback, committed: being undone
    boot.tried     a start is trying the update (pkgboot)
    boot.good      a start with the update came up
```

- **The plan** names each file the update changes - each program and each package's record in var/packages - as `replace`, `add` or `drop`. `plan()` refuses before anything is written: a package not installed, a version not newer, a link, a file of another package's or of none (bin/signed aside, for system-list), a file where a directory is or inside a file, two packages with one path.
- **Every new file written first**, as new/N (each as new/N.part, renamed; a program's bytes copied out of the checked package with their SHA-256 checked again on the way, since the package is read twice); each record written as pkgtool writes it (`system::Record::text`, the same bytes - a host test checks that against pkgtool's own record).
- **Then the plan committed**: `plan.new` RENAMEd to `plan`, one step. Before it nothing in /bin has changed; after it the update is finished, here or by pkgboot at the next start.
- **Each step done so that doing it again does nothing more**: `replace` copies PATH to previous/N (as previous/N.part, renamed), then RENAMEs new/N over PATH - so PATH is never missing, not for a moment; `add` RENAMEs new/N to PATH; `drop` RENAMEs PATH to previous/N. A step is done once new/N is gone, or previous/N is there; a cut anywhere is finished by running the whole plan again. Then `plan` RENAMEd to `kept`.
- **Rollback**: `kept` RENAMEd to `back` (one step), each previous/N RENAMEd back over its PATH, each added PATH removed, `back` removed. **Confirm**: `kept` removed (one step), then previous/.
- **One update kept at a time**: another is refused until the one kept is confirmed or rolled back - the versions to go back to are always the last confirmed.
- TaajFS's RENAME replaces what is at the target in the same commit, across directories (`Volume::rename`), which is what the steps rely on - as pkg::switch does.

### Rollback by init: pkgboot

pkgboot (built into the kernel, so nothing of it is in /bin) runs `system::at_boot` first at each start, before /system's `switch::at_boot`: a plan committed and cut off is finished; a rollback cut off is finished; an update kept and not yet seen to come up is tried (`boot.tried`) - or, if the start before was trying it and never came up, undone. After init's "up" and the grace, or at a clean shutdown, `system::came_up` marks it (`boot.good`), as `switch::came_up` does for /system. A plan or a kept update that cannot be read leaves /bin as it is, said at every start (`pkg system confirm` lets it go). pkgboot now waits for "up" when either is being tried.

### pkg system

`pkg system list` (the installed packages, and an update kept), `pkg system update SOURCE`, `pkg system rollback`, `pkg system confirm`. Each finishes an update or a rollback that was cut off first. pkg is the administrator's (its manifest: `files`, the disk's whole tree), as for `pkg update`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What the system's programs are signed by | The release key alone: certified keys, revoked ones out (`release_trusted`) | `taaj::signed::trusted` as `pkg add` uses it: it takes every `.pub` in packages/trusted - a development key, or a key an administrator added for /system's packages - and MaK-WSL's decision was the release key only |
| The new programs' names | The release's list `/bin/signed`, carried by a package of its own (`system-list`) and checked to name every new program | Changing the shell's lookup to trust var/packages records: a change to `taaj::signed` and the shell for no gain - the list is already what gives /bin its names |
| Atomic over many files | Files written first, one committed plan, steps that can be done again; finished at the next start | A TaajFS snapshot and `snap rollback`: undoes the user's files too; a directory swap of /bin: the user's own programs live there (J100 leaves them) |
| A replaced program, during the update | Copied to previous/ first, the new one RENAMEd over it: never missing | RENAMEd away, then the new one in: a cut between leaves no program at that name until the next start |
| Downgrades | Refused, the whole update (an index offering an older version is wrong) | Skipped quietly: a rollback attack would look like "nothing to do" |
| Updates while one is kept | Refused | Stacking previous versions: two levels of rollback no one asked for, and J102's "last confirmed" rule |
| New packages | Not taken (save system-list) | Installing them: the updater replaces what is there (MaK-WSL's words) |
| Links | Refused | Taken: the run disks' packages have none, and a link is one more kind of step to keep and undo |

## How I checked it

- **Host:**
  - `cd pkg && cargo test --release`: `system::tests`, 13 new: a record read as pkgtool writes it and back, byte for byte, read strictly; a plan read back and strictly; the plan's replace/add/drop steps; an older, the same, a not-installed and a twice-offered package refused; another package's file, a file of no package's (bin/signed only for system-list), a link, a file over a directory, a directory over a file, a file inside a file and two packages with one path refused; an update put in place then rolled back, and another refused while one is kept; confirmed; **cut off at every one of its steps** (a disk in memory that stops half way through a write, as pkg::switch's tests have it) - after the next start's `at_boot`, all old or all new, all new exactly when the plan was committed, never a mix, and the user's own file never touched; a rollback cut at every step, finished; a confirm cut at every step, the update still in place; a start that never came up undoes the update, one that came up keeps it; a kept plan not understood touches nothing; a commit refused with a new file missing.
  - `cd tools/pkgtool && cargo test --release`: 8 passed; `packed_installed_upgraded_and_refused` now also reads pkgtool's own record with `pkg::system::Record` and gets the same bytes back.
- **Hand mutants** (a script in the scratchpad, each alone, the file compared with a copy after): 17 in pkg::system, all caught: the same version taken, an older one taken, a package not installed taken, another package's file written over, a file of no package's written over, a link taken, a replace keeping no previous copy, a drop removing instead of keeping, a commit without every new file, `apply` not safe to run twice, an undo leaving an added file, a start never rolling back, a start not finishing a cut update, `came_up` marking nothing, a rollback not committed in one step, a record's signer not checked, a path twice in a plan.
- **A mutant in a boot:** `release_trusted` taking the `.pub` keys too (the flag turned): sysupdate64-test's first boot failed, as it must - "the dev and the revoked key's cats were not both refused": the dev key's cat was taken as `signed by the release key`, and only the list's check then stopped it (`bin/cat of cat 0.3.0: not the size the signed list says`, since reworded as `the update's list does not sign ...`). Put back, built, passed.
- **Boots** (each through the shared boot lock, at this branch's code):
  - `sysupdate64-test` (new), eight boots of one release disk: refused, with nothing changed - a cat signed by the dev key the disk trusts directly (`signed by a key not trusted (a system update takes the release key's packages alone)`), one by line2 (certified, then revoked: `[signed] /packages/trusted/line2.cert not taken: its key is revoked`), an index signed by the dev key; `pkg system update /repo1`: cat and ls 0.2.0 in place, cat reads /welcome (its names), `ls /bin` shows the new sizes, var/packages says 0.2.0, no program unsigned; at the next start pkgboot tried it and it came up, `pkg system rollback` put 0.1.0 back, running with its names; updated again, the next boot cut off from QEMU's monitor as pkgboot tried it, and the boot after undid it by itself; updated, confirmed (previous/ emptied), an index offering cat 0.1.5 refused (`older than 0.2.0 installed`); `pkg system update /repo3` cut off from QEMU's monitor as it said the plan was committed - it lands where it lands: at the fourth run half way (no "in place" line), and pkgboot said `a system update cut off was finished: cat 0.2.0 -> 0.3.0, ...` at the next start; at the last run after the update was in place; either way cat and ls both 0.3.0 after; then a cut half way made on the host at a chosen step (0.4.0's plan, two of six steps done, the third's copy cut off), finished by pkgboot, 0.4.0 run with its names, and rolled back by hand to 0.3.0. The host compared the programs' bytes, bin/signed and the records after each boot, and looked for every test key's bytes in the logs. Passed at its fourth run (bugs 1 to 3: the test's own), and again at the branch's last code.
  - `release64-test`, `rundisk64-test`, `quickboot64-test`, and `update64-test` on both CPUs (pkgboot's /system half, now beside the system half): each passed at its first run at the branch's last code.

## Bugs

1. **The test disk had no pkg.** *Evidence:* the first run's boot 1: `unknown command: pkg`. *Cause:* `make-test-disk` puts DISK_PROGRAMS, and pkg is not one (update64-test puts it itself). *Fix:* `make-test-disk,DISK,,pkg` - pkg installed as one of the disk's packages, signed into its list.
2. **The test's check of an empty directory.** *Evidence:* the second run: "var/sysupdate/previous not emptied by the confirm" with nothing in it. *Cause:* `tfstool ls` prints a count line for an empty directory. *Fix:* the check reads `0 files,`.
3. **The test's own `cut` function shadowed cut(1).** *Evidence:* the third run passed every boot, then "build/sysupdate64.log.1 holds root's private key" - the key check's `cut -c1-32` called the test's function and started a QEMU with a log named `-c1-32`. *Fix:* the function is `cut_off`.
4. **A program's sort on TheTaaJ.** *Evidence:* the first build: `fileserver::protocol::Kind: Ord` is not satisfied in pkg's `installed`. *Fix:* sorted by name alone.

## Not done

- A TaajFS snapshot before a system update, as `pkg update` takes one (update-2): a cut is already finished by pkgboot, and the files the update replaced are kept; a snapshot would also undo the user's files.
- The kernel's A/B (MaK-WSL's, J102's kernel part) and libc/services as packages are not this.
- An update that brings a program new to the disk; links in a system package.
- `make run64`'s disk is a development build (build.pub): `pkg system update` there refuses ("no release key is trusted") until the disk is made with `TAAJ_RELEASE_KEY` and `TAAJ_RELEASE_ROOT`.
- AArch64 not booted.
- For MaK-WSL's review: `taaj::signed` gained `release_trusted` (a flag on the private `trusted_and_asked`; `trusted` and `Trust::load` call it as before); the shell's lookup is unchanged.

## Testing note

| Run | You should see |
|---|---|
| `make sysupdate64-test` | eight boots of a release disk (keys made for the test, gone after); the dev key's, the revoked key's, a dev-signed index and an older cat refused; cat and ls 0.2.0 in place and running with their names; rolled back by hand, by pkgboot after a start cut off, and a cut update finished at the next start; "sysupdate64-test passed" |
| `cd pkg && cargo test --release system::` | 13 passed |
| `make release64-test`, `make rundisk64-test`, `make update64-test`, `make quickboot64-test` | passed as before |

On a release disk (made with `TAAJ_RELEASE_KEY` and `TAAJ_RELEASE_ROOT`), as an administrator, a repository made on the host with the release line's key - packages from `pkgtool programs` at a newer version, the list `pkgtool sign-bin` makes packed as `system-list` (`--file bin/signed=LIST:644`), `pkgtool repo` - put on a stick or a server:

```text
pkg system list
pkg system update /mnt/stick/repo      the new versions in place, "committed", then "in place"
cat /var/packages/cat                  version X.Y.Z, the new one
pkg system rollback                    the versions before back
pkg system update /mnt/stick/repo
pkg system confirm                     once it has run
```

Switching off at the first start after an update, before it has run 15 s, puts the versions before back at the start after ("[pkgboot] the start before tried the system update and never came up").
