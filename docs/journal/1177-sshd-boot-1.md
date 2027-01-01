# sshd-boot-1 (K185, M4): the machine's sshd off by default, kept on at boot by an administrator

*Journal entry #1177 · MaK-WSL, 2026-12-22. On `users-system-1` (11d9dcd3f; TheKernel 4b6a5ce), unmerged. The user's decision of 2026-12-22: "keep sshd off by default with an admin setting". A development-only day: host tests, builds and dry runs only. The boot tests are prepared for the night.*

*Files: `servicefile/src/enabled.rs` (new), `servicefile/src/lib.rs`; `user/src/bin/init.rs`, `user/src/bin/service.rs`, `user/src/bin/install.rs`; `user/services/sshd.service`, `user/services/init.conf` (comments); TheKernel's `abi/src/lib.rs` (`abi::init::services::{ENABLE, DISABLE}`) and `kernel64/src/programs.rs` (a comment); `idl/init_services.idl` and what `make idl` writes from it (`protocols/src/init_services.rs`, `protocols/include/taaj/init_services.h`, `docs/protocols/init_services.md`, `idl/abi.lock`); `tools/put-enabled.sh` (new), the Makefile (the run disks, `sshusers64-test`, the comments of both SSH tests); `tools/sshusers-test.sh`, `tools/sshkeys-test.sh`; `docs/design/k185-terminal-and-login.md` (section 4.6, U7).*

## Why

sshd-4 made the machine's sshd a `start when-asked` service: init knows it as "stopped" and never starts it at boot. `service start sshd` starts it, but only until the next boot. So a machine that should be reachable over SSH needed someone at its console after every boot. The user decided:

- the machine's sshd stays off on a fresh machine;
- an administrator turns it on with one command, and it stays on: init starts it at every boot until an administrator turns it off;
- the developer and test disks turn it on.

Searched first (`git log --all -S when_asked`, `--grep 'enable'`, `-S 'etc/init'`, the K185 design, sshd-4's and sshd-k7's journals): nothing kept a when-asked service on across boots.

## The design choice: a file init writes, not a setting

Two places could keep "sshd on at boot": a setting in settingsd (K150), or a file under /etc.

**A setting fails the rule "a broken service cannot turn sshd on".** settingsd lets anyone who holds `settings.change` set any name. Today the holders are the shell (an administrator's) and two services: `term` (its zoom and pane directories, term-13) and `display` (reduce motion, the screen-off time). Both read untrusted input all day: escape sequences from any program, window messages. If either were broken, it could set the setting and sshd would listen from the next boot on. Writing settingsd's file needs the root `files`, so a setting would be changeable by those holders **and** by term and display.

**A file only init writes adds no one.** `/etc/init/enabled` is on the root `files`. Its holders - the administrator's shell, logind, keyd, settingsd, logd, auditd, chooser, mnt, swapd - can already rewrite `/etc/users` and every `/etc/ssh/authorized/NAME`. Being able to keep sshd on gives none of them a power it did not have. An ordinary user's session has only a view of their home and `/home`. It has no `/etc`: sshusers64-test's ann already gets "`/etc/users: no such file or directory`".

**The command goes through `init.services`, the right that already starts and stops services.** That gives one command for both halves, "kept on" and "running now". `init.services` is in neither user list:
- `USER_NAMES` (user/src/bin/shell/login.rs), the console's ordinary sessions;
- `REMOTE_NAMES` (user/src/bin/logind.rs), SSH sessions.

The shell hands it only to the programs whose manifest names it (`service`, and `hibernate`), and only in an administrator's session or before the first user exists. An ordinary user's `service enable sshd` says "this program may not ask init about its services". **So the user lacks `init.services`, and also any way to write `/etc`.** `settings.change` plays no part: the user lacks it as well (they get only "settings", to read), but it no longer matters.

So: `service enable NAME` / `service disable NAME`, systemd's words, answered by init on `init.services` (new requests ENABLE 8 and DISABLE 9).

## What changed

### `servicefile::enabled` (new, host-tested)

The file's format and its edits, kept out of init so they can be tested:
- `FILE` `etc/init/enabled`, `NEW_FILE` `etc/init/enabled.new`, `DIRECTORY`, `SIZE_MAX` (2048), `NAME_MAX` (32), `HEADER`.
- `names(text)`: the names listed, one per line. Lines are trimmed; blank lines and `#` comments are skipped, and so is any line that is not a valid name (letters, digits, `.`, `-`, `_`).
- `lists`, `summary`.
- `with(text, name, on)`: the file with one name turned on or off. Every other line is kept (an administrator's comments, other names). The name is added once at the end, or every line of it is taken out. The header goes first if the file has no comment at its top. An invalid name gives None.

### init

- **`Service::kept_on: Option<bool>`**: for a when-asked service, whether the file lists it. It is None until the file has been read or an administrator has asked.
- **ENABLE / DISABLE** in `serve_services`:
  - Refused, saying why, for a service whose file does not say `start when-asked` ("NAME starts at every boot already: ..."), and ENABLE is refused for a service not on this machine.
  - Otherwise init first changes the file (`keep_enabled`): it reads the file, applies `with`, writes `enabled.new` and renames it over `enabled` - whole or not at all, as settingsd's settings. It uses the root `files` it already holds (`files_out`), giving up on each answer after 2 s. If any step fails, the request is REFUSED with the reason, and nothing has been started or stopped.
  - Only then does it act: ENABLE starts the service now if it is not running; DISABLE stops it now if it runs (as `service stop` does).
  - The answer says both what is kept and what happened now, e.g. `sshd on at every boot; started now` or `sshd off at every boot; stopped now`. init logs `[init] sshd on at boot, when asked` and sends an audit record.
  - Both requests get keeper's long patience, as STOP does: a write and a stop can hold init for seconds.
- **At boot** (`read_enabled`, `enabled_text`, `start_kept_on`):
  - The file is read by a thread of init's own, so init's loop goes on supervising.
  - The thread sends one request at a time and waits as long as it takes. A request given up on would stay in the file service's queue, and pile up.
  - It asks again each second while the file service answers `Locked` (an encrypted system disk, K109, until a log-in opens it), every 5 s after two minutes, and a second apart (60 times at most) when the file service ends under it.
  - It sends what it found - the text, "no file", or why not - on a channel the main loop waits on (`WATCHED_OWN` is 10).
  - The thread starts after every service in init.conf has been started, and its answer is acted on in the loop. So a kept-on sshd never starts before its place in init.conf (after keyd, logind and net, whose names it uses). Neither a slow disk nor a locked one holds up the boot.
  - The loop logs `[init] kept on at boot (/etc/init/enabled): sshd` (or `none`) and starts each kept-on when-asked service: `[init] started sshd, kept on at boot`.
  - Names of other services in the file change nothing.
- **`service status` / `list`**: a when-asked service's line ends `, on at boot`, `, off at boot`, or `, at boot: not known yet (/etc/init/enabled not read)`. Other services' lines are unchanged, so no existing test's pattern moves.
- **`start_asked`**: the start that `service start` did, now shared by START, ENABLE and the boot read. It keeps the same log line for `when asked`.
- **init started again (K147):** the new init reads the file too. A kept-on service it adopted (running) is left alone. One that was not running is started, as an init started again does for every ordinary service.

### `service`

`enable NAME` and `disable NAME`, in the usage line and the header, which also says who can run it to any effect.

### The disks

- **`tools/put-enabled.sh DISK NAME...`** (new) puts `/etc/init/enabled` on a TaajFS image with tfstool, with a comment and the names. It does this only if the disk has no such file yet, like put-hosts.sh. A run disk kept from one run to the next therefore keeps what was decided on it: after `service disable sshd` the file is there without sshd, and stays so.
- **The developer's run disk** (`run-disk`, which `make run64` uses) gets `sshd`, and so does the AArch64 run disk. A stick does not: with `RUN_DISK_BOOT=yes`, the stick's own recipe, the disk is meant to boot other machines and be installed from.
- **`sshusers64-test`'s disk** gets `sshd` on the host.
- **`sshkeys64-test`'s disk does not.** It shows the fresh machine and the administrator's commands across three boots (see Tests).
- **`install`** copies every file of the running system, so it would also carry a run disk's `/etc/init/enabled` to the new disk. It now leaves that file out and says so: an installed machine is a fresh one, with sshd off. The test disks `install` runs from (install64-test, the stick tests) are made by `make-test-disk`, which puts no such file. So nothing changes for them.

### Documents and comments

- `sshd.service`: off on a fresh machine; `enable`, `disable`, `start`; who can; which disks have it on.
- init.conf's sshd line.
- `servicefile`'s format description.
- TheKernel's `programs.rs` comment on SSHD.
- The protocol page (from the IDL).
- The K185 design: section 4.6's "Started by", and U7, the decision.

## Bugs

1. **A `service disable` made while the boot read was still on its way would have been undone** (found in review of the first draft, before any build).
   - **Evidence:** the first draft started every when-asked service the file listed when the answer came. On an encrypted disk the answer comes only once someone logs in. An administrator who logged in and typed `service disable sshd` in that window would have had the file changed - and then the old answer, read before the write, start sshd anyway.
   - **Cause:** two sources of truth with no order between them: the answer of a read sent earlier, and what an administrator asked since.
   - **Fix:** `kept_on` is set by ENABLE/DISABLE. The boot read fills in only services still `None`, and starts one only if it has never been started in this init's life (`started_at == 0`) and is stopped. What an administrator asked - start, stop, enable, disable - therefore stands over a late answer.
   - **Proof:** by reading the code paths. The boot tests do not race it.
2. **An installed machine would have started with sshd on** (found while checking "release/install images stay off").
   - **Evidence:** `install` (user/src/bin/install.rs, `walk`) copies every file of the running system. `stick64` builds its volume with the run-disk recipe.
   - **Cause:** the developer's "on" lived in a file that install copies.
   - **Fix:** install leaves `/etc/init/enabled` out and says so. run-disk does not put the file when `RUN_DISK_BOOT=yes` (the stick).
   - **Proof:** `make -n` of run-disk is not safe to run here (see the note under Tests). The Makefile's lines were read instead: the `ifneq ($(RUN_DISK_BOOT),yes)` guard is around the one put-enabled line. install builds. The boot proof is install64-test's, for the night: its disk has no file to leave out, and its result must not change.

## Tests

| Check | Result |
|---|---|
| `cargo test` in `servicefile` | 51 passed (8 new, `enabled::tests`): names read and the rest passed over, hostile text (long names, NUL, tabs, DEL, blank) lists nothing, on is idempotent with the header kept once, off takes every copy and keeps other lines and comments, a doubled name is made one, invalid names are not written, a last line break is added, the summary |
| `cargo clippy` in `servicefile` | no warning in `enabled.rs` |
| `make idl`, then `make idl-check` | Enable 8 and Disable 9 added to `init_services` 1 (additions; no released layout changed); the C headers compile |
| `cargo test` in `protocols` | 49 passed |
| `cargo build --release` of init, service, install, x86_64 and AArch64 | no warnings; clippy on init and service: no warning in the lines changed (those it gives are older) |
| `cargo build --release` of every user program, x86_64 | built (3 min 59 s), no warnings |
| `tools/put-enabled.sh` on a scratch image (tfstool mkfs) | the file put with its comment and `sshd`; run again on an image that already had a file: left as it was |
| `sh -n` on `put-enabled.sh`, `sshusers-test.sh`, `sshkeys-test.sh` | pass |
| `make -n sshusers64-test`, `make -n sshkeys64-test` | put-enabled before sshusers' boot; sshkeys' script unchanged in its call |

**A note on `make -n` (a setup finding):** `make -n run-disk` is not a dry run here. Its prerequisites' recipes run `$(MAKE)` lines, and git64's started `tools/build-git.sh`, which began downloading git's source into `host-tools/`. It was stopped at once. The partial download, its lock, an empty `build/git/x86_64` and a flags file it had made were removed; nothing else was touched. Read the Makefile instead for targets that build the toolchains.

### Prepared for the night (boots)

- **`sshkeys64-test`**, three boots on a disk made without the file. They show (a), (b) and (d) of the item:
  - **first:** the fresh disk. Checked: `[init] kept on at boot (/etc/init/enabled): none`; `service status sshd` gives `sshd stopped, off at boot`; no `[init] started sshd` and no `listening on port 22` before the enable. Then `service enable sshd`: `[init] sshd on at boot, when asked`, and `sshd on at every boot; started now`.
  - **second:** no `service start` is typed. Once ada's log-in opens the disk: `[init] kept on at boot (/etc/init/enabled): sshd`, `[init] started sshd, kept on at boot`, and no "when asked". sshd waits for the locked ring and then listens, as the test already checked. At the end `service disable sshd` gives `[init] sshd off at boot, when asked` and `sshd off at every boot; stopped now`.
  - **third (new):** after ada's log-in, `kept on at boot ... none`; `sshd stopped, off at boot`; no `[init] started sshd` and nothing listening.
- **`sshusers64-test`**: the disk is made with sshd on. It shows (b) from the host side, and (c):
  - nobody types `service start sshd`; `[init] started sshd, kept on at boot` comes after `[init] started: ...`;
  - sshd waits for the ring that `keyring unlock` makes, then listens;
  - bob, an ordinary user over SSH, runs `service enable sshd` and `service disable sshd`: both exit 1, with "may not ask init about its services";
  - bob runs `echo sshd > /etc/init/enabled`: not written;
  - init logs no change;
  - the final `service status sshd` says `running ..., on at boot`.
- **`install64-test`** and the stick install tests: unchanged results (their disks have no file).
- **`boot64-test`** and **`test64`**: init's loop with one more waited handle and a thread. On a test disk without the file the read answers NotFound: `[init] kept on at boot (/etc/init/enabled): none`.

## Not done

- **`ssh.admins` (U2) is a setting**, so term or display, if broken, could let administrators log in over SSH. It has the same weakness this entry avoided for sshd. Moving it into a file of its own (or behind a narrower channel) is a small follow-up item. **Done in `settings-guard-1` (journal `1178-settings-guard-1.md`):** `ssh.` settings are refused on settings.change and changed only on the new `settings.admin`, which only an administrator's session holds.
- **No `service enable` for other services.** Only `start when-asked` services can be kept on, by design: every other one starts at each boot anyway. Keeping an ordinary service *off* at boot would be a separate feature ("masked").
- **`docs/using-taaj.md` has no SSH section** to update. The commands are documented in `sshd.service`, `service`'s usage and the K185 design. A user's guide page for SSH (enable, keys with `sshkey`, the host key line) belongs with M4's manual test.
- **A disk left encrypted and locked** has its kept-on sshd start only after the first log-in opens the disk. This is the same for settingsd and every other reader of /etc.

## The goals

- **Security:**
  - Off by default: a fresh machine and an installed one listen on no port 22.
  - Only an administrator can keep it on: `init.services` is in no ordinary session, and `/etc` is outside an ordinary user's view.
  - A broken service with a settings channel cannot turn it on.
  - The file is read untrusted: only valid names, only `start when-asked` services, at most 2 KiB.
  - Kept first, acted on second: what runs and what the next boot does never disagree.
- **Robustness:** the boot never waits for the file. A slow, locked, restarting or absent file service delays only the kept-on service, and says why if it gives up.
- **M4:** the developer's run disk has sshd at every boot, as the manual test needs, and an installed machine does not.

## Testing note

builds and host checks only (a development-only day):

- `cargo test` in `servicefile`: 51 passed (8 new in `enabled`). `make idl-check` passes; `cargo test` in `protocols`: 49 passed.
- `cargo build --release` of init, service and install for x86_64 and AArch64, and of every user program for x86_64: no warnings.
- `tools/put-enabled.sh` on a scratch TaajFS image: the file put once, an existing one left alone.
- `sh -n` on `put-enabled.sh`, `sshusers-test.sh`, `sshkeys-test.sh`; `make -n sshusers64-test sshkeys64-test`.
- By hand, on `make run64` (its run disk has sshd on): the log has `[init] kept on at boot (/etc/init/enabled): sshd` and `[init] started sshd, kept on at boot` after `[init] started: ...`. Then:
  - `service status sshd` says `sshd running, on at boot` (it listens on port 22 once the system key ring is unlocked - `keyring unlock < FILE` - as sshd-k7 has it);
  - `service disable sshd` says `sshd off at every boot; stopped now`;
  - a reboot has `kept on at boot ...: none` and no sshd;
  - `service enable sshd` says `sshd on at every boot; started now`;
  - `service enable fs` is refused: "fs starts at every boot already".
- Boot tests waiting for the night: `sshkeys64-test` (three boots: off on a fresh disk, enable, kept on, disable, off), `sshusers64-test` (kept on by the disk; bob refused), `install64-test`, `boot64-test`.
