# user-settings-1 (K108): ordinary users change the ordinary settings

*Journal entry #1179 · MaK-WSL, 2026-12-22. On `settings-guard-1` (fc173549f; TheKernel 810b4e4), unmerged. The user's decision of 2026-12-22: "let ordinary users change their settings". A development-only day: builds only; the boot test is for the test night.*

## Why

An ordinary user at the console could change no setting at all:

- the `setting` program's manifest asks for `settings.change` (as its "settings");
- the `settings` app and `volume` ask for it too;
- a user's session had only the read-only `settings`, and the shell gives a program only names its session has (users-3).

So power (lid, button, low battery), volume and time zone were an administrator's alone.

On Windows and Linux desktops, the person at the machine changes these. The user decided TheTaaJ does the same, and turned down guarding `power.*` for that reason (settings-guard-1's "Not done").

## What changed

- **`user/src/bin/shell/login.rs`:** `USER_NAMES`, the console's user sessions, gains `settings.change`, with a comment giving the decision and its limits.
- **Not over SSH:** logind's `REMOTE_NAMES` is unchanged. Someone away from the PC does not change how it behaves for whoever is at it, as with windows, sound and the sticks (U3).
- **Never the guarded settings:** `ssh.` is refused on `settings.change` by settingsd (settings-guard-1), and `settings.admin` is in `ADMIN_ONLY`, so the const assertions still hold.
- **`docs/design/users.md`:** `settings.change` moves out of the refused row into a row of its own: given at the console, not over SSH.
- **`users-test.sh`** (TheKernel): bob, an ordinary user, runs `setting set power.lid nothing`, which must be kept (`[settings] power.lid=nothing`). Then he runs `setting set ssh.admins yes`, which must be refused with "can be changed only in an administrator's session", and never appear in settingsd's log.

## Bugs

- **An ordinary user could change no setting.** Evidence: `setting.manifest` asks `settings from settings.change`; `USER_NAMES` had only `settings`. The shell drops a manifest's name the session lacks (shell.rs, "In a user's session (K108, users-3) a program is given what it asks for that the session has"). Fix and proof above; the boot test shows it.

## Not done

- **Settings are the machine's, not each user's.** settingsd keeps one table, so bob's `power.lid` is ann's too, as power plans are machine-wide on Windows. Per-user settings, such as a terminal zoom of one's own, would need a table per user. They are a design of their own, not made here.

## The goals

- **Security:** no new way in. The guarded settings stay an administrator's, and remote sessions are unchanged.
- **The user's control:** the person at the machine decides how it behaves.

## Testing note

builds and host checks only (a development-only day):

- `cargo build --release --bin shell`, for x86_64 and AArch64: no warnings. The const assertion that `USER_NAMES` holds nothing admin-only still compiles.
- `sh -n` on `users-test.sh`.
- Boot test waiting for the night: `users64-test`.
