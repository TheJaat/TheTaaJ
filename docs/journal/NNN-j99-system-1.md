# j99-system-1 (J99): the shell's view of /system - a package's programs started by name from /system/bin

*Journal entry · MaK-WSL, 2026-12-24. On `k275-menu-1` (acac9c174; TheKernel at its pointer, with `packages-test.sh` and `gui-test.sh` changed). TheTaaJ: `lineedit::complete` (`COMMAND_DIRECTORIES`, `command_file`), `pkg::system` (new), `fileserver::packages` (`GRANTS`), `user/src/bin/packages.rs`, `taaj::signed::package`, `user/src/bin/shell.rs`, the `Makefile` (`put-menu-package`, packages64-test's arguments), `docs/app-guide.md`, J99's row.*

## Why

J99's last open part (entries 357, 966, and k275-menu-1's "Not done"): packagefs shows the packages in use at `/system`, but the shell started a bare name only from `/` or `/bin`. A program a package carried in `/system/bin` could not be started by its name, and so the menu's entries from packages (K275, `/system/apps`) could only name programs the system already had. The user's decision of 2026-12-22 gave ordinary users `/system` read-only (users-system-1), so the shell of every session can see it.

## What was there

- **The shell's lookup** (`program_path`): a name with a '/' is a path from here; a bare name is the root's file of that name (anything there), else `/bin/NAME` (a file), else the root's name for the message. Tab listed `COMMAND_DIRECTORIES`, `["", "bin"]` (lineedit), and `type`/`command -v` ask `find_program`, which uses `program_path`.
- **What a program is given** (`signed_manifest`): with a key trusted, a program in a home's `bin` by its user's list (`developer`), else `Trust::check`: `bin/NAME` against `/bin/signed`, and `system/...` taken as signed with no check at all ("the packages service checked it"). A signed program then got `manifest(name)`: the manifest **compiled into the shell** for that bare name.
- **Packages:** a package has one manifest (K105's text) in its signed front, and every file's SHA-256 in its signed table. packagefs checks the signature, and says each file's hash as `taaj:sha256` (pkgfs-hash, entry 755). It did not show the manifest anywhere.
- **init** never reads a program's file: the shell reads it into a sealed memory object and sends it with its names (`abi::init::IMAGE`); init's own services come from the kernel image. **The terminal's LAUNCH** (the menu) passes a name to the shell, which runs it as a typed `name &`. So the shell's lookup and its grant are the one path for all three.

Had `/system/bin` simply been added to the lookup, two holes would have opened at once: a package's `greet` (or any name the shell has a built-in manifest for, but which is not in this disk's `/bin`) would have been given **the system's manifest of that name**, and its bytes were never compared with anything signed.

## Design

**The order: `/`, `/bin`, `/system/bin`** (`COMMAND_DIRECTORIES`, and `lineedit::complete::command_file`, a pure function the shell's `program_path` calls). The system's programs come first, so a package can add a command but never take one the system has: a package carrying `bin/ls` or `bin/pkg` is passed over for `/bin`'s. The root stays first, as it was (LLVM's tools go there). In the root anything of the name counts, as before; in `/bin` and `/system/bin` only a file. "." and ".." are never looked for (`..` must not become `/bin/..`). Tab, `type` and `command -v` follow it: Tab lists `COMMAND_DIRECTORIES`, and `find_program` calls `program_path`. The colour watch on the three directories leaves out one that cannot be watched, as before.

**What /system says of a file: `taaj:grants`** (`fileserver::packages::GRANTS`): the file's SHA-256 as its package signed it, then the package's manifest. One attribute, not the manifest beside `taaj:sha256`: two requests could straddle a `pkg add`, pairing one version's hash with another's manifest; one answer comes from one store, one set of packages. The packages service keeps each layer's manifest (`Layer::manifest`, from `pkg::stream::Index`, which it already had); the store gives GRANTS on every regular file. A manifest longer than `GRANTS_MANIFEST_MAX` (2 KiB; every manifest TheTaaJ has is a few lines) gives no GRANTS: the attribute must stay small enough for `cp` to copy it with the file (a TaajFS file holds under 4 KiB of attributes in all).

**The check: `taaj::signed::package`**, asked first in `signed_manifest`, before the developer and `/bin/signed` checks, **whatever the keys** (with no key trusted, packagefs shows nothing). For a path in `/system`:

1. GRANTS read; none, or not readable: no names, and why.
2. The image sealed (nothing, the file service included, can change it after) and hashed over the file's size; not the signed hash: no names ("its bytes are not the ones its package signed").
3. The manifest parsed (`servicefile::manifest`), and every name, on both sides of `uses A from B`, one a package's program may have (`pkg::system::uses`); else no names at all, saying which it asked for.
4. "swap" added unless the manifest says `swap no` (swap-default-1), as for any program.

Never `manifest(name)`: a package's `greet` is not the system's. `Trust::check`'s `system/` answer stays (signcheck tests it), now commented that its names never come from there.

**What a package's program may be given: `pkg::system::ALLOWED`** - a user's own program's names (`developer::ALLOWED`: audio, dev, files, files.look, init, net, proc, tmp, tmp.look, windows) and `packages`, its own files in /system. A package is signed by a key an administrator trusts, but it is not the system: nothing that administers - `mnt`, disks, `keyring.admin`, `net.admin`, settings, `files.unlock`, `windows.sessions` - is given by a package's manifest. A manifest asking for more gets nothing, not the allowed part of it: a program that half-works with some of its names is worse to find than one that says why it has none. The shell then cuts the names to the session's, as for every program.

The log says `[shell] NAME: /system/bin/NAME, signed by its package` at each start of one, and a refusal as any unsigned program's: `[shell] NAME is not signed (WHY): started with no names from its manifest`, and on the screen.

## Security

- **The bytes that run are the bytes signed.** The packages service checks the package's signature when it puts it in use, and reads its files' bytes from the package file at each read, trusting the table then. The shell now hashes the sealed image itself and compares it with the hash in the signed table: a package file changed on the disk after the service checked it (its size and stamp kept), or a service that served wrong bytes, gives a program with no names.
- **Hash and manifest are of one set**: one attribute, one answer.
- **No shadowing**: `/system/bin` is looked in last. A package cannot replace a system command, nor get a system command's manifest.
- **No administering names**, whatever the manifest says; and a session cuts what is left to what it has.
- **The menu adds nothing**: an entry names a program by the rule LAUNCH carries (letters, digits, '-'), and the shell resolves and checks it as a typed name.
- What this does not stop: a package signed by a trusted key is trusted to be the program it says - the same trust as `/bin`'s list. Writing `/packages/trusted` is the administrator's.

## Bugs

1. **packages64-test's first run: "cannot make the packages".** *Evidence:* `build/packages64.log.work/make.log`: `pkgtool: user/target/x86_64-unknown-none-hardfloat/release/cat: No such file or directory`. *Cause:* the script makes the packages in a `cd "$WORK"` subshell, and the Makefile passed cat's path relative to the tree. *Fix:* `$(CURDIR)/` in front of both cats. *Proof:* the next run made the packages (below).
2. **gui64-test's first run: pcounter never started from the menu.** *Evidence:* `FAIL: the shell did not start pcounter from /system/bin, signed by its package`; `build/gui64.log` had `[display] menu: start pcounter, asked of the terminal's shell`, `[term] asked to start pcounter: passed to the shell` and `[shell] the panel asked for pcounter: "pcounter &"`, then nothing - and qemu-boot's `never saw "[counter] window" after the last key`. The end-of-test dump showed the shell blocked, the packages service idle. *Cause:* the test, not the code: the step was put last, after the wallpaper steps, which run `view /www/look/tile.png` in the foreground and leave it open. The shell runs a panel's request as a typed line, so it waits until its foreground job is done - as it would for anything typed. *Fix:* the step moved up, after the menu's calc and before view; the Alt+Tab comment of the wallpaper steps says the highest window is now pcounter's (from it, Alt+Tab still goes round to counter, 6, then the terminal, 7). *Proof:* the next run (below).

## Tests

**Host:**

- `cd lineedit && cargo test --release`: 76 + 68 passed; new: `a_command_is_looked_for_in_the_root_then_bin_then_system_bin`, `the_root_takes_anything_the_others_only_files`, `asked_in_order_and_no_more`, `dots_and_paths_are_not_looked_for`, and `COMMAND_DIRECTORIES` held at `["", "bin", "system/bin"]`.
- `cd pkg && cargo test --release --features audited system`: 6 passed (`pkg::system`: ALLOWED sorted, a user's and packages; nothing that administers, on either side of `from`; uses checked, a name twice, one refused refuses all; GRANTS read; what is in /system).
- `cd fileserver && cargo test --release`: 247 + 7 + 3 passed; new `every_file_says_its_grants_with_its_hash` (a file's GRANTS is its own hash then its package's manifest; none on a directory or link; not settable; a manifest of exactly the most carried, one byte more not, and `taaj:sha256` kept; the name and layout the same as `pkg::system` reads).

**Mutations made by hand**, each caught, then put back:

1. `COMMAND_DIRECTORIES` as `["", "system/bin", "bin"]`: three lineedit tests failed (ls was the package's).
2. The root's "anything" given to every directory: `the_root_takes_anything_the_others_only_files`.
3. The "." / ".." guard taken out: `dots_and_paths_are_not_looked_for`.
4. `mnt` in `pkg::system::ALLOWED` (in place of `net`): `allowed_is_sorted_and_a_user_s_and_packages`, `nothing_that_administers`.
5. A name twice not refused: `uses_are_checked`.
6. GRANTS split at 31: `grants_are_a_hash_then_a_manifest`.
7. `in_system` taking `system/` alone: `what_is_in_system`.
8. The `from` side not checked (`uses files from mnt` given as files): `nothing_that_administers`.
9. GRANTS without the hash: `every_file_says_its_signed_hash`, `every_file_says_its_grants_with_its_hash`.
10. `<=` to `<` on `GRANTS_MANIFEST_MAX`: `every_file_says_its_grants_with_its_hash`.
11. Every file given the first layer's manifest: `every_file_says_its_signed_hash` (libc's file carried ls's manifest).

The shell's half (`taaj::signed::package`, the shell's call) needs a running system: the boot tests below.

**Built:** `make user64` and `make user-aarch64`, no warnings.

**Booted** (each `flock /tmp/taaj-test64.lock nice -n 19 make TARGET`, one at a time):

- `make packages64-test`: **passed** at its second run (the first: bug 1). On both CPUs: `[shell] pcat: /system/bin/pcat, signed by its package` twice (typed, and by `pca` + Tab, which completed it to `pcat /system/share/pcat/says`), `pcat read its own file` twice, `pcat is /system/bin/pcat`; with pshadow in use (`[packages] in use at /system: base 1.0.0, classic 1.0.0, pcat 1.0.0, pshadow 1.0.0`) `pkg list` still /bin's (`pshadow 1.0.0  a cat by the name pkg`) and `pkg is /bin/pkg`; `pbad: not signed (the manifest of its package asks for "mnt", which no program from a package is given): started with no names`, and pbad, a cat with no names, ended with code 2.
- `make gui64-test`: **passed** at its second run (the first: bug 2). `[display] menu: 6 entries, 1 from /system/apps`; the search `"": terminal, counter, calc, fileman, settings, Package counter`; `"pack": Package counter - chosen Package counter`; `[shell] pcounter: /system/bin/pcounter, signed by its package`, `[registry] shell gave pcounter: windows swap`, `[counter] window 9 open, 240x110`. The wallpaper's Alt+Tabs after it went round as before.
- `make aarch64-gui-test`: **passed** at its first run, the same lines.
- Both gui runs printed one `never saw "[counter] window" after the last key` from the key script (a wait that timed out; the test's checks passed). On AArch64 it comes before the steps at `gui-test.sh` line 280, so it is one of the two earlier counter steps (the panel's click, `counter attention 2 &`), not this one; on x86_64 it is the only such line and its step cannot be told from the output. Left as found.

## Testing note

- `make packages64-test` (x86_64 and AArch64): after packagefs's own steps, `pkg add /pcat.pkg`, `pcat /system/share/pcat/says` (a cat from /system/bin reads its package's file: `pcat read its own file`), the same by `pca` and Tab, `type pcat` (`pcat is /system/bin/pcat`), `pkg add /pshadow.pkg` (a package with `bin/pkg`), `pkg list` (still /bin's pkg), `type pkg` (`pkg is /bin/pkg`), and `pbad` (manifest asks for mnt: `not signed (the manifest of its package asks for "mnt", ...)`). The log has `[shell] pcat: /system/bin/pcat, signed by its package` twice, and never `[shell] pkg: /system/bin/pkg`.
- `make gui64-test` / `make aarch64-gui-test`: the disk has the package `pcounter` (`put-menu-package`: `bin/pcounter`, a counter, `apps/pcounter.entry` "Package counter", manifest `uses windows`). The menu has six entries (`[display] menu: 6 entries, 1 from /system/apps`); at the end Ctrl+Escape, `pack`, Enter: `[shell] pcounter: /system/bin/pcounter, signed by its package`, and a counter window opens.
- On TheTaaJ: `pkg add FILE.pkg`, then the package's `bin/NAME` by its name; `type NAME`.

## Not done

- **libc's exec** (`posix_spawn`, `execvp` without a PATH) looks in `/` and `/bin` only: a program that starts another by a bare name does not find a package's. The shell, the terminal and the menu do.
- **The hash-mismatch path at boot**: packagefs refuses a package whose bytes do not check, so a boot test cannot easily hand the shell a /system file whose bytes differ from its signed hash; it is one comparison, read in review.
- A package with more than one program has one manifest for all of them (the format's: one manifest a package).

**Merge note (stack-night-1, 2026-12-26):** j100-updater-1 (TheJat-WSL's)
added its own `pkg/src/system.rs`, the system updates, as `pkg::system`.
The two met in the night stack as an add/add conflict; this module is
now `pkg::packaged` (`pkg/src/packaged.rs`, the same code), and
`taaj::signed::package` and fileserver's test use that name. Where this
entry says `pkg::system`, read `pkg::packaged`.
