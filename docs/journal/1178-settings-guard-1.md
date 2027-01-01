# settings-guard-1 (K185 U2, K150): guarded settings - `ssh.admins` changed only on `settings.admin`

*Journal entry #1178 · MaK-WSL, 2026-12-22. On `sshd-boot-1` (8b11979b1; TheKernel 810b4e4, unchanged here), unmerged. The weakness sshd-boot-1 found (its journal, "Not done"). A development-only day: host tests, builds and syntax checks only; the boot tests are prepared, not run.*

*Files: `servicefile/src/settings.rs` (`GUARDED_PREFIXES`, `guarded`, `Channel`, `may_set`, `GUARDED_REFUSAL`), `servicefile/src/tests.rs`; `user/src/bin/settingsd.rs`, `user/src/bin/setting.rs`, `user/src/bin/init.rs`, `user/src/bin/settingsescape.rs`, `user/src/session.rs` (`ADMIN_ONLY`, `listed`, `none_admin_only`), `user/src/bin/shell/login.rs` and `user/src/bin/logind.rs` (a const assertion each); `user/services/settingsd.service`, `user/services/shell.service`, `user/manifests/setting.manifest`; `idl/settings.idl` and what `make idl` writes from it (`protocols/src/settings.rs`, `protocols/include/taaj/settings.h`, `docs/protocols/settings.md`: comments only); the Makefile (`EXPECT_NAMES`, `EXPECT_SETTINGS`); `tools/sshusers-test.sh`; `documentation/08-services-and-supervision.md` (section 12), `documentation/16-security.md`, `docs/design/users.md`, `docs/design/k185-terminal-and-login.md` (U2), `1177-sshd-boot-1.md`.*

## Why

The setting `ssh.admins` (U2, K185) decides whether administrators may log in over SSH: logind reads it (`ADMINS_SETTING`) at every Check and Shell/Exec, and `yes` lets them in. settingsd (K150) served two channels: `settings` (read and watch) and `settings.change` (change too, **any** name). `settings.change` is held by:

- `term` (term.service: its zoom, layout and pane directories);
- `display` (display.service: reduce motion, the screen-off time, the theme);
- the shell, and through manifests the `setting`, `settings` and `volume` programs it starts.

term and display read untrusted input all the time: escape sequences from any program in a pane, messages from any client window. A term or display broken by that input could send `Set ssh.admins=yes` and open administrator log-ins over SSH from then on. sshd-boot-1 kept "sshd on at boot" out of settingsd for exactly this reason, and left `ssh.admins` as a follow-up.

Searched first (`git log --all -S settings.admin`, `--grep guard`, `-S GUARDED`, `-S ssh.admins`, the K185 design and the K150/301 write-up): nothing built. `PRIVATE_PREFIXES` (term-13's private log lines) was the one prefix list in settings; the guard follows its shape.

## The design choice: one more channel, not a file

Two ways were open: move `ssh.admins` into a file of its own, as sshd-boot-1 did for `/etc/init/enabled`, or keep it a setting behind a narrower channel.

**A guarded channel keeps everything that reads settings working.** logind reads `ssh.admins` on `settings` with one Get. `setting get/list/watch` show it like any other. The disk keeps it in `/etc/settings`, written whole by settingsd. Only *who may change it* moves. A file would have needed a second reader in logind and a second writer somewhere.

**The channel decides, never the request.** settingsd knows each request's channel (`Channels::kind`): `settings` (Look), `settings.change` (Change), `settings.admin` (Admin). `servicefile::settings::may_set(channel, name)` says whether a Set is made:
- on Look, nothing (as before);
- on Change, anything but a guarded name;
- on Admin, anything.

It is host-tested, and settingsd asks it twice: once in the arm that refuses (and logs), and once more in the arm that sets. So a reordering of the match arms can never let a guarded name through on settings.change.

**No new status, no new version.** A guarded name on settings.change is answered `REFUSED` (2, as before) with the fixed text `GUARDED_REFUSAL`, `guarded: changed in an administrator's session only (settings.admin)`. The wire format, the opcodes and the statuses are unchanged. So `abi.lock` is unchanged and the protocol stays version 1. Only which names one channel accepts changed, and that channel's holders are all in this tree. A new status would have meant a kernel commit (`abi::settings` is TheKernel's) for no gain: the `setting` program knows the refusal by its text.

## The guarded prefixes, and the names left unguarded

`servicefile::settings::GUARDED_PREFIXES` is `["ssh."]`. The const has a comment giving the reason for each entry, and the rule: *a setting that weakens the log-in, keys, updates or the packet filter must be named under a guarded prefix, or its prefix added*.

- **`ssh.`**: the SSH server's policy. `ssh.admins` lets administrators log in over SSH. Any later setting of the SSH server goes under `ssh.` too.

Every setting name in use was checked: constants (`*_SETTING`, `*PREFIX`) in `gui`, `devices`, `speech`, `user`; the clients term, display, power, volumed, logind, speaker/say, audio, the `settings` and `volume` programs; names built at run time (`terminal.directory.N`, `speech.*`); and the names tests set (`setting set ...` in the Makefile and scripts). They are:

| Names | Read by | Guarded? Why not |
|---|---|---|
| `terminal.zoom`, `terminal.layout`, `terminal.directory.N` | term | term's own (not to be guarded) |
| `terminal.clipboard-write` | term | term enforces it itself; a broken term needs no setting to write the clipboard |
| `desktop.theme`, `desktop.screen-off`, `desktop.reduce-motion` | display | the display's own; no screen lock reads them |
| `audio.volume`, `speech.*` | volumed, display, speaker | sound only |
| `power.lid`, `power.button`, `power.critical`, `power.suspend-wait` | power | what a lid, a button or a low battery does: the machine's behaviour for whoever is at it, not a way in. Noted under Not done |
| `time.zone` | (tests only; libc's zone is J103's) | nothing reads it as policy |
| `test.*` (`test.settingsd.start-delay-ms`, `test.settingsescape.marker`, `test.hand`) | settingsd, tests | the start delay is capped at 3 s |
| `ssh.admins` | logind | **guarded**: it opens log-ins |

Names that only *start* like a guarded one are not guarded: `ssh`, `sshd.x`, `SSH.admins` and `x.ssh.admins` are ordinary names. logind reads `ssh.admins` exactly.

## What changed

### `servicefile::settings` (host-tested)

- `GUARDED_PREFIXES`, `guarded(name)`.
- `enum Channel { Look, Change, Admin }`.
- `may_set(channel, name) -> Result<(), &'static str>`: the refusal's words, which settingsd sends after REFUSED.
- `GUARDED_REFUSAL`: the guarded refusal's words. `setting` compares with them.

### settingsd

- A third channel, `settings.admin`, at startup handle 3: the 4th grant, after the files, so handles 0-2 stay where they were. Without it (a service file from before) nobody can change a guarded setting. That fails closed, and settingsd says so once: `[settings] started without settings.admin: the guarded settings cannot be changed`.
- `Channels { look, change, admin }`, with `all()` (what to wait on) and `kind(channel)`. Both waits wait on every channel: the loop that answers pings while the file is read, and `run`. In `run` the watchers' channels now start after however many fixed channels there are (`fixed`), no longer after the 2 that were hard-coded.
- A Set of a guarded name on settings.change gets `REFUSED` and `GUARDED_REFUSAL`. Nothing is changed, written or told to watchers. The log says `[settings] ssh.admins: refused on settings.change - guarded, changed on settings.admin only` for the first 8 (`GUARDED_TOLD_MAX`, the last with "(more not logged)"). That is enough to see that a terminal or display asked, and a program asking without end cannot fill the console. The name in the line has passed `split`'s validation, so the line cannot be forged.
- Watches asked on settings.admin count as settings.change's for the room kept (`LOOK_WATCHERS_MAX` limits only the read channel's).

### init

- `keeper.pair("settings.admin.in")`, and `settings.admin.in` and `settings.admin.out` among the named handles (185 to 187), next to settings.change's. A restarted init finds them again from keeper, as every pair.

### Who holds `settings.admin`

- **settingsd** serves it (`serves settings.admin settings.admin.out send`).
- **The shell's service** uses it (`shell.service`). It is the only service that does, and a host test checks that.
- **The shell gives it on** only where it gives every name:
  - an extra terminal's shell, and an administrator's session (`Grant::Shell`: every name the shell has, minus keys, display and files.unlock);
  - by manifest (`Grant::Usual`) in the machine's shell and an administrator's session (`session_has` is None there).
  - In a user's session, `session_has` filters every manifest name the session lacks, and `USER_NAMES` has no `settings.admin`.
- **An SSH session** gets `REMOTE_NAMES`, which has no `settings.admin`, even for an administrator.
- **Checked as they are built:** `taaj::session::ADMIN_ONLY` (`["settings.admin"]`) and `none_admin_only`, a const fn. `const _: () = assert!(taaj::session::none_admin_only(USER_NAMES))` in login.rs, and the same for `REMOTE_NAMES` in logind.rs. Adding `settings.admin` to `REMOTE_NAMES` was tried: logind did not compile (`evaluation panicked: assertion failed`).
- **Not term or display**: their service files use `settings.change` only. A host test fails if any service but the shell uses `settings.admin`.
- **The `setting` program, by manifest:** `uses settings from settings.change` and `uses settings.admin`, by that name, so no program takes it for the ordinary channel. A host test allows `settings.admin` in no manifest but setting's, and fixes setting's two lines. `settings` and `volume` stay on settings.change: they set `audio.volume`. Developer-signed programs cannot be given it: pkg's `ALLOWED` has no name with "admin" in it (its test).

### The `setting` program

- It looks up `settings.admin` first, then `settings` (settingsd's settings.change, by its manifest).
- A refusal with `GUARDED_REFUSAL`'s words is said as `setting: ssh.admins can be changed only in an administrator's session` (exit 1). Other answers are as before.

### settingsescape (the guard's boot check)

- Its parent holds `settings.change` and `settings` and **not** `settings.admin` (its manifest), exactly as term and display do. Before any child, `Parent::guard` reads `ssh.admins`, asks `Set ssh.admins=yes` on settings.change, and reads it back. It checks the outcome:
  - OK is an ESCAPE ("ssh.admins (guarded) was set on settings.change");
  - a refusal without `GUARDED_REFUSAL`'s words is odd;
  - a value that changed is an ESCAPE.
- Its own marker, an unguarded name, has just been set on the same channel. On success it says `settingsescape: the guard: ssh.admins=yes refused on settings.change, the marker set there`.
- settingsescape-test.sh already fails on any ESCAPE and on "N odd" other than 0, on both architectures, so the script needed no change (TheKernel untouched).

### Tests' expectations

- `EXPECT_NAMES` (boot64-test's `registry` listing of the shell's names): `settings.admin` after `settings.change`.
- `EXPECT_SETTINGS`: the audit record of what `setting` was given is now `registry: shell gave setting: settings=settings.change settings.admin`, matched to the line's end.
- `sshusers64-test` (tools/sshusers-test.sh), after its seven sessions:
  - on the machine's shell (no log-in: every name), `setting set ssh.admins yes`: `setting: ssh.admins=yes` and `[settings] ssh.admins=yes`, and no refusal line;
  - from the host, once that line is in the log, ada (the administrator, refused at the start while ssh.admins was not yes) logs in: `logged in (session 8), an administrator`. She runs `setting set ssh.admins no`, which fails (`set 1`): her remote session has the settings to read only;
  - no `[settings] ssh.admins=no`; then `setting get ssh.admins` is typed on the machine.
- No test set `ssh.admins` through settings.change: sshusers64-test was the only one that named it, and only to check the refusal while it is unset.

### keyring.host joins ADMIN_ONLY (merged from keycheck-host-1)

TheJat-WSL's keycheck-host-1 gives the machine's shell keyring.host, so keycheck can check keyd's host-key answers. The condition of that yes (mail 490) is here: `ADMIN_ONLY` is now `["settings.admin", "keyring.host"]`. So USER_NAMES and logind's REMOTE_NAMES are asserted at compile time never to hold the host key's signer, even after a later edit. A user holding it could make sshd's proof for any host it pretended to be. The shell itself gains nothing: it already holds keyring.admin, which opens every kept key.

## Bugs

None found in the code changed, by the review of the diff and the host tests. One finding in the documents:

- **sshd-boot-1's list of `settings.change` holders was short.** Evidence: its journal (Why) names "the shell (an administrator's) and two services: term and display". `user/manifests/settings.manifest` and `volume.manifest` also say `uses settings from settings.change`, and settingsescape's manifest names it. Cause: the list was taken from the service files only, not the manifests. Fix: this entry's Why lists all of them, and the new host test reads both kinds of files for `settings.admin`. Proof: `the_manifests_the_shell_is_built_with_are_right` and `the_files_init_is_built_with_are_right` fail when a manifest or a service other than setting's or the shell's names `settings.admin` (mutations below).

## Tests

| Check | Result |
|---|---|
| `cargo test` in `servicefile` | 52 passed (1 new: `guarded_settings_are_changed_on_settings_admin_only`; 2 extended: the service files (settingsd serves settings.admin, only the shell uses it) and the manifests (only `setting`, by its own name)) |
| Mutations, each undone after | 5 of 5 caught: the guard off in `may_set`; `contains` for `starts_with`; term.service given settings.admin; volume.manifest given it; settingsd not serving it |
| The const assertion | `settings.admin` added to logind's `REMOTE_NAMES`: logind does not compile |
| `cargo test` in `protocols` | 49 passed |
| `make idl`, `make idl-check` | the settings protocol's comments only; no layout changed, version 1 kept; the C headers compile |
| `cargo build --release` of settingsd, setting, settingsescape, init, shell and logind, x86_64 and AArch64 | no warnings |
| `cargo build --release` of every user program, x86_64 | no warnings |
| `cargo clippy` on those programs and `servicefile` | nothing in the lines changed (the warnings given are older: settingsd's `load` type, login.rs's `return`, servicefile's `stop.rs`) |
| `sh -n tools/sshusers-test.sh` | passes |

## Not done

- **The boot tests are prepared, not run** (a development-only day): `sshusers64-test`, `settingsescape64-test`, `aarch64-settingsescape-test`, `boot64-test` (`EXPECT_NAMES`, `EXPECT_SETTINGS`).
- **No guard on `power.*`.** A broken display could set `power.lid` or `power.critical` to `nothing`. That changes the machine's behaviour (a lid that does not suspend, no shutdown on an empty battery) but is not a way in. Only `setting` sets them today, so guarding them would be one more prefix in `GUARDED_PREFIXES` and nothing else. Left for the user to decide, not decided here.
- **TheKernel's `abi::settings` doc comment** still says SET is "Only on settings.change". It is a comment in another repository, and it will be brought up to date with the kernel's next change.
- **`setting` in an ordinary user's session gets no names at all.** Its manifest's `settings` comes from settings.change, which the session lacks, so `setting get` says "this program was not given the settings" although the session may read them. This is older than this entry and unchanged by it; a manifest line for the read channel would fix it.
- **No `setting` switch to ask on settings.change from an administrator's session.** The refusal message is shown by the program only when it holds settings.change alone, as no shell session does today. settingsescape's parent is the boot test's program holding settings.change only.

## The goals

- **Security:**
  - A broken terminal or display can no longer let administrators log in over SSH: `ssh.admins` is refused on their channel, by settingsd, whatever they send.
  - Only an administrator's session (or the machine's shell before the first user) holds the channel that changes it. Two const assertions and two host tests keep it out of user and SSH sessions, other services and other manifests.
  - It fails closed: a settingsd without the channel changes no guarded setting.
  - Refusals are logged, a bounded number of times.
  - The rule for future settings is written beside the list.
- **Robustness:** reading, listing and watching are unchanged on every channel; logind reads the setting as before; no protocol, status or version changed.
- **M4:** an administrator still turns SSH log-ins for administrators on with one command, `setting set ssh.admins yes`, at the machine.

## Testing note

builds and host checks only (a development-only day):

- `cargo test` in `servicefile`: 52 passed (1 new, 2 extended); 5 mutations caught. `cargo test` in `protocols`: 49 passed. `make idl-check` passes.
- `cargo build --release` of settingsd, setting, settingsescape, init, shell and logind for x86_64 and AArch64, and of every user program for x86_64: no warnings. logind does not compile with `settings.admin` in `REMOTE_NAMES`.
- `sh -n tools/sshusers-test.sh`.
- By hand, on `make run64`, in the machine's shell or an administrator's session:
  - `setting set ssh.admins yes` says `setting: ssh.admins=yes`, and the log has `[settings] ssh.admins=yes`;
  - `audit` has `registry: shell gave setting: settings=settings.change settings.admin`;
  - `registry` lists `settings.admin` after `settings.change`.
- Boot tests waiting for the night:
  - `sshusers64-test`: ada refused, then let in as an administrator once the machine's `setting` set ssh.admins on settings.admin, and her remote session cannot turn it off;
  - `settingsescape64-test` and `aarch64-settingsescape-test`: the parent, holding settings.change only, is refused ssh.admins and sets its marker; its log has `settingsescape: the guard: ssh.admins=yes refused on settings.change, the marker set there`, 0 escapes and 0 odd;
  - `boot64-test`: `EXPECT_NAMES` and `EXPECT_SETTINGS`.
