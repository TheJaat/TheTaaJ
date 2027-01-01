# J100, j100-updater-2: programs the release adds, a snapshot first, the development disk's answer, AArch64

*Journal entry · TheJat-WSL, 2026-12-25. From j100-updater-1 (ca76ee5c0, pushed, not changed). TheTaaJ: pkg/src/system.rs and its tests, user/src/bin/pkg.rs, user/src/bin/pkgboot.rs (one message), tools/sysupdate-test.sh, tools/on-aarch64.sh, the Makefile (sysupdate64-test's development disk, aarch64-sysupdate-test), docs/signatures.md, J100's row. TheKernel unchanged. `taaj::signed` unchanged.*

## Step 0: what was there before

j100-updater-1's "Not done", in the order asked:

1. An update could not add a program new to the disk: `plan()` refused every package not installed but `system-list`. Links were refused too.
2. `make run64`'s disk is a development build: `pkg system update` said "no release key is trusted (...)", true but not telling the reader what to do. And pkg is not on the run disk at all (`DISK_PROGRAMS`/`APP_PROGRAMS` do not name it; the test disks that want it put it, `make-test-disk,DISK,,pkg`), so a `make run64` boot runs nothing that asks for the release key: `taaj::signed::release_trusted` has one caller, pkg (`grep -rn release_trusted`).
3. No AArch64 boot of it. `tools/on-aarch64.sh` (K168) runs a kernel64/scripts test unchanged with qemu-boot.sh swapped for `tools/aarch64-as-qemu-boot.sh`; sysupdate-test.sh is in tools/ and takes the scripts' directory as an argument, so the swap only needed on-aarch64.sh to take a script of tools/ too.
4. A snapshot: TaajFS snapshots **are** usable from pkg - `pkg update` takes one before an update since update-2 (`Files::snapshot_take("/", name)`, `snap rollback` undoes it, `pkg confirm` deletes it). (j29-paged-1's holds are something else, in memory only, and not used.) So it was done, not skipped.

## What was done

### A program the release adds

- **Which:** a package the index offers that is not installed is taken when the release's **new** list (`system-list`'s `bin/signed`, opened with the release keys) names a program of its name, no package installed is called that or owns `bin/NAME`, and nothing is at `bin/NAME` (`pkg::system::release_adds`). A file a user or make put at that name is left, and the program not added. So the list - which names every program of the release's /bin, with its size and SHA-256 - is what decides; nothing else.
- **Order:** `pkg system update` now fetches and opens the new list first (it says what is new), then the newer versions and the added packages; `check_list` then checks every program the update puts in /bin, added ones too, against that list's size and SHA-256. An update with newer programs and no new list is refused before anything is fetched (it was refused after, before).
- **What an added package may be** (`plan`, through `adds`): programs alone - each file `bin/NAME`, a name the list has; no file elsewhere (an added package gets no manifest, config or name from anywhere but the list), no directory not there already (a rollback removes files, never directories), no link, at least one program. Refused whole otherwise, before anything is written.
- **The same plan:** each added file and the package's record are `add` steps of the one plan: written under new/ first, committed with the rest, RENAMEd into place; a rollback (by hand, by pkgboot, or a cut one finished) removes them, as it removed added files before. Its names come from the shell's own manifests, given only if `/bin/signed` - the new list - signs it, as for every /bin program.
- **Links: still refused**, now saying why in the code: a step is a file copied to previous/ (a copy follows a link and would keep the target's bytes), written under new/ and RENAMEd; neither pkg's nor pkgboot's `Disk` makes a link or reads one back, and the signed list names files in /bin, so a link there would run with no names anyway. The run disks' and a release's packages have none. Taking them means a link kind in `Disk` (make, read) and in the plan's steps - not worth it without a package that needs one.

### A snapshot before the update

- After the plan is made and before any file is written, the disk is kept as a snapshot `sysupdate-SEQUENCE-SECONDS` if the volume takes one, its name noted in /var/sysupdate/snapshot (one RENAME). A volume that cannot is said and the update goes on: the plan is what makes the update whole; the snapshot is for a release that is wrong in a way the plan cannot see (a new program that damages files), and undoes everything written since (`snap rollback`).
- **Confirm** deletes the snapshot and its note. **A rollback** (by hand, by pkgboot, or a cut one finished) leaves the snapshot - the versions before are back, and only someone who wants the rest undone needs it - says its name, and lets the note go: as `pkg rollback` does for update-2's. An update that fails before its plan is committed deletes the snapshot it took. A note left (by a crash) is said at the next update and replaced.
- pkgboot says the snapshot's name when it rolls an update back (the one change to pkgboot.rs).

### A development disk's answer

- `pkg system update` on a disk with no release certificate in /packages/trusted: "system updates need a release-built disk: this one trusts no release key (no certificate in /packages/trusted - a development build, made without TAAJ_RELEASE_KEY and TAAJ_RELEASE_ROOT, whose programs are signed by the tree's own key). Nothing changed; a development disk is made again by make, not updated". With certificates there and none left (each refused or revoked): "no release key is trusted: each certificate ... was refused or its key revoked (the [signed] lines say why) ...". The trust is the same: `release_trusted` unchanged, nothing loosened.
- `pkg system list` answers on any disk (it needs no key).

### AArch64

- `make aarch64-sysupdate-test`: the same keys, a release test disk and a development disk of AArch64's programs, and sysupdate-test.sh run through `tools/on-aarch64.sh`, which now also takes a script of this tree's own (a path with a '/'), runs it with `sh`, and is given the shim directory where the script takes SCRIPTS. The cuts from QEMU's monitor work there: aarch64-boot.sh opens `LOG.monitor` whenever keys are typed.

## For MaK-WSL's review

- **`taaj::signed`: unchanged.**
- **pkgboot.rs**: in `system_at_boot`'s `Boot::RolledBack` arm, after its line: `system::snapshot` read and, if there, `[pkgboot] the disk from before the system update is still kept as snapshot NAME: snap delete NAME once it is not needed`; then `system::snapshot_forgotten` (the note removed; errors ignored, as the message is all). Nothing else.
- pkg::system (new): `release_adds`, `adds` (inside `plan`), `plan` taking the update's `&Programs`, `SNAPSHOT`/`SNAPSHOT_NEW`, `snapshot_name`, `snapshot`, `snapshot_taken`, `snapshot_forgotten`. `apply`, `undo`, `rollback`, `confirm`, `at_boot`, `came_up` and the plan's format are unchanged: an old pkgboot finishes a new plan, and the other way.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which new programs | The ones the release's new list names that the disk has not, offered by the index | Every package the index has that is not installed: a repository may carry more than the release's /bin; or a command-line `pkg system add NAME`: the list already says what the release's /bin is |
| What an added package may hold | Programs in /bin alone, each named by the list | Anything an updated package may hold: a new package's other files would come with no list to check them, and its new directories would outlive a rollback |
| A file already at bin/NAME | Left, the program not added (said nothing; the update goes on) | Refusing the whole update: a user's own program of that name would stop every system update |
| Links | Still refused, the reason written | A link kind in `Disk` and the plan: no package has one |
| The snapshot on rollback | Left and said, its note let go (pkg update's way) | Deleted: it is the only way back for files written since; kept noted: nothing would ever delete it |
| The development disk | A clear refusal | Taking build.pub for system updates on a development disk: that is loosening the trust MaK-WSL's decision is about |
| AArch64 | sysupdate-test.sh unchanged, through on-aarch64.sh | A second script: two copies of eleven boots' checks |

## How I checked it

- **Host:** `cd pkg && cargo test --release`: 108 passed (103 before; 5 new in `system::tests`): an added program is `add` steps of the plan, shown as `sshd 0.2.0`, read back; refused when the list does not name it, with a file outside /bin or deeper in it, with a new directory, with a link, with no program, with another package's file or a file there; two new programs in one package taken; `release_adds` - named and absent yes, installed (by name, or another package owning bin/NAME), the list's package, not named, a file there no; an add rolled back by hand, by pkgboot, cut at every step (added exactly when the rest is new), kept after a confirm; the snapshot's note read strictly, left by clean and at_boot, let go. `cd tools/pkgtool && cargo test --release`: 8 passed.
- **Hand mutants** (a script in the scratchpad, each alone, the file compared after): 12 in pkg::system, all caught: an added program not in the list taken; a file outside /bin taken; a new directory taken; a package with no program taken; a package not installed never checked as an add; `release_adds` taking an installed package (survived at first - every case had bin/NAME too - caught after a test with an installed package of that name owning no bin/NAME), ignoring a file there, ignoring another package's bin/NAME, taking a name the list does not have; a rollback leaving an added file; the snapshot's note taken whatever it says; the note never let go.
- **Boots** (each through the shared boot lock, at this branch's code):
  - `sysupdate64-test`, extended: boot 0, a development disk (build.pub, no certificate; checked on the host first): `pkg system list` answers, `pkg system update /repo1` says it needs a release-built disk, bin/cat and var/packages unchanged, no plan written, nothing before pkg ran mentions a release key. Boots 1 to 8 as j100-updater-1's, each update now with its snapshot (`sysupdate-1-...` taken at boot 1; boot 2's rollback says it is kept and the note is gone; boot 5's pkgboot rollback says it; boot 5's confirm deletes its own). Boot 9: /repo-addbad's pkgcheck refused (`pkgcheck is new to the disk and has etc/pkgcheck.conf ...`), nothing of it in /bin or etc/; /repo5: `pkgcheck 0.5.0 is new: the release's list names it`, committed and in place as `cat 0.3.0 -> 0.5.0, ls 0.3.0 -> 0.5.0, pkgcheck 0.5.0, system-list 0.3.0 -> 0.5.0`; pkgcheck run with no words said `FAILED: usage` - so it had the file service, its manifest's names (`[registry] shell gave pkgcheck: files=files.look packages swap`) - and var/packages/pkgcheck said 0.5.0; `pkg system list` showed the snapshot; `pkg system rollback`: `unknown command: pkgcheck`, bin/pkgcheck and its record gone (host), cat and the list 0.3.0's. Boot 10: added again, confirmed, `snapshot sysupdate-4-... deleted`, pkgcheck's bytes and the 0.5.0 list on the disk, `snap list` holding boot 9's snapshot alone of sequence 4 (left by its rollback, as said). Passed at its second run (bug 1), and again at the branch's last code.
  - `aarch64-sysupdate-test` (new): the same eleven boots on the virt machine. Its first run stopped at boot 8: `ech[pkgboot] a system update cut off was finished: ...` - the shell was ready and the keys being typed before pkgboot's line came, so the line did not start the serial line (bug 4); everything after it was as it should be. Passed at its second run.
  - `release64-test`, `rundisk64-test` (its boot log: nothing of a release key, a system update or a refused certificate), `quickboot64-test` (1.447 s to the shell), and `update64-test` on both CPUs: each passed at its first run.

## Bugs

1. **The snapshot's note had nowhere to go.** *Evidence:* sysupdate64-test's first run, boot 1: `pkg: the snapshot's note: /var/sysupdate/snapshot.new: no such file or directory`, then `snapshot sysupdate-1-... deleted` (the failure path worked). *Cause:* on a disk's first system update var/sysupdate is made only when the new files are written, after the snapshot. *Fix:* `take_snapshot` makes var/sysupdate first.
2. **A test check that would have matched the update's own words.** *Evidence:* read before the run: boot 9's "the refused pkgcheck put nothing in /bin" grepped "pkgcheck" from "mark addbad" to "mark added", which holds `pkg system update /repo5`'s own "pkgcheck 0.5.0 is new" lines. *Fix:* it looks for `ls /bin`'s line of pkgcheck alone.
3. **The mutant that survived** (above): `release_adds`' check of an installed package's name had no test of its own. *Fix:* the test.
4. **The test's pkgboot lines anchored to a line's start.** *Evidence:* aarch64-sysupdate-test's first run, boot 8: "pkgboot did not finish the update cut half way", the log holding `ech[pkgboot] a system update cut off was finished: cat 0.3.0 -> 0.4.0, ...`. *Cause:* on AArch64 the shell says it is ready before pkgboot's lines, and the typed `echo mark eight` is echoed into the middle of them; the checks wanted `^\[pkgboot\]`. *Fix:* pkgboot's lines are looked for anywhere in a line (the words are pkgboot's alone).

## Not done

- Links in a system package (why above).
- pkg is not on `make run64`'s disk: putting it there is the run disk's choice (an administrator's program, its manifest the disk's whole tree), not this; on a disk that has it, the answer is as above.
- A program dropped by a release (named by the old list, not the new): an update replaces and adds; removing a package is not asked.
- The kernel's A/B (MaK-WSL's, J102's kernel part) and libc/services as packages: not this.

## Testing note

| Run | You should see |
|---|---|
| `make sysupdate64-test` | a development disk's boot - "system updates need a release-built disk", nothing changed - then ten boots of a release disk: j100-updater-1's eight (the dev key's, the revoked key's, a dev-signed index and an older cat refused; rolled back by hand, by pkgboot, a cut update finished), snapshots taken before each update and deleted by each confirm; boot 9: a pkgcheck bringing etc/pkgcheck.conf refused, then /repo5 adds pkgcheck with cat and ls 0.5.0 - it runs with its names - and `pkg system rollback` removes it; boot 10: added again and confirmed; "sysupdate64-test passed" |
| `make aarch64-sysupdate-test` | the same on AArch64; "aarch64-sysupdate-test passed" |
| `cd pkg && cargo test --release system::` | 18 passed |
| `make release64-test`, `make rundisk64-test`, `make update64-test`, `make quickboot64-test` | passed as before |

On a release disk, as an administrator, a repository whose list names a program the disk has not and that carries its package:

```text
pkg system update /mnt/stick/repo      "NAME X.Y.Z is new: the release's list names it", then in place with the rest
NAME                                   runs, with its names
pkg system rollback                    NAME gone; the snapshot's name said (snap delete NAME once not needed)
pkg system update /mnt/stick/repo
pkg system confirm                     "snapshot sysupdate-... deleted"
```

On `make run64`'s disk, with pkg put on it: `pkg system update ANY` says "system updates need a release-built disk" and changes nothing.
