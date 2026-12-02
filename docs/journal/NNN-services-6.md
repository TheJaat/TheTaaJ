# The machine's settings, and an audit log

*Journal entry #NNN · K150 and K113, in one branch (`services-6`), stacked on `services-5`. Written on TheJat-WSL/ci. The `services` lane's last wave, but for K204 and the rest of E3. The two items share lines in init, the Makefile and `servicefile`, so they are one commit.*

## Why

- **K150.** Settings had no home. The keyboard layout and the screen's zoom lived in the display, set by `display layout` or the settings window, and forgotten at a reboot. The time zone was an environment variable. Nothing could ask "what is the time zone?", or hear that it changed.
- **K113.** What was done with power - a service stopped, the machine switched off, a program given the network - went to the debug log among everything else, if anywhere. The item asked for a log of it, kept by a service, readable only with a handle for it. The assistant era's "undo" and activity log will build on it.

## What it is

### K150: settingsd

- **The store.** Settings are `name=value` lines in `/etc/settings`, read at start, written at each change (`servicefile::settings`: names of letters, digits, `.`, `-` and `_`; values one line).
- **Two channels:**
  - "settings", to read (GET, LIST by prefix) and to watch (WATCH a prefix: each change, as it is made, on a channel of the watcher's);
  - "settings.change", to change them too (SET).
- **Watched by init** like the other services (abi::PING).
- **`setting`:** `list [PREFIX]`, `get NAME`, `set NAME VALUE`, `watch PREFIX [COUNT]`. Its manifest gives it "settings.change" under the name "settings".

```
setting set time.zone utc
[settings] time.zone=utc
setting get time.zone
utc
```

What reads which setting - the display its layout and zoom, libc the time zone - is the desktop lane's settings application (Era 19) and each user's own. This gives them one place to read from and to hear changes on.

### K113: auditd

- **Who writes:** only init and the registry hold "audit.in". They say:
  - **init:** a service stopped or started when asked (K144); init asked to start again (K147) and what the new one adopted; switching off or resetting; a service its watchdog stopped; a service it gave up on;
  - **the registry:** every set of names it gives a program (`shell gave ls: files=files.look tmp=tmp.look dev proc`).
- **What auditd does with it:** numbers each record, keeps the newest 512 in memory, and appends each to `/var/log/audit` with the time of day (`servicefile::audit`).
- **Reading:** "audit" alone reads it, and only the `audit` program is given that.
- **A full log is a lost record, never a stuck init:** records are sent and not waited for.

```
audit
0 977 registry: shell gave write: files tmp dev proc
...
N TICKS init: stopped dev, when asked
```

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where settings are kept | A file, `name=value` lines | A database, or a file per setting: a few dozen short values |
| Who may change them | Whoever holds "settings.change" (by manifest) | Anyone with "settings": every program would be able to change the time zone |
| Telling | A watcher's own channel, per prefix | Polling: every reader would ask again and again |
| What is audited | What init and the registry do with power | Every spawn: the shell's every `ls` would bury the rest. Grants say what each program could do, which is what matters |
| Who writes the log | Only init and the registry hold its writing channel | Any service: a log anyone can write proves nothing |
| A full log | The record lost | Waiting: the supervisor must never hang on a log |

## Bugs met

- None in the branch's own tests: every one passed on the first run.
- **`install64-test` failed once, after main's entry 290 was merged in:** `installed: kernels did not find kernel A good`.
  - **Evidence:** the log had the line, as `e[kernels] kernel A: good`.
  - **Cause:** the `e` was the first key of the test's `echo == files ==`. `kernels` runs on its own after the shell is ready, and with `settings` started first it now prints later, after typing has begun. The race was there before this branch; the extra service made it likelier.
  - **Fix (TheKernel):** the installed boot types nothing until it sees `kernel A: good` (`see~~:`).

## How I checked it

- **Host:** servicefile, 11 tests: settings read, set, listed and written back; names and values checked; the audit log numbered, cleaned and cut to its newest. Coverage 100% of lines.
- **Boot tests, all passed:**
  - boot64 and aarch64 set `time.zone`, get it, list it, and read the audit log (init's stop of `dev`, the registry's grant to `setting`);
  - power64, handles64, log64, ab64.
- **unsafe-check:** passed.

## Not done

- **The settings' readers:** the display (layout, zoom, contrast), libc's time zone, the network's names. The desktop lane's settings application, and each reader, take them up.
- **Spawns, kills by programs, and the kernel's own decisions** are not in the audit log: only init and the registry write to it.
- **K204**, the display's windows across its restart, and the rest of E3 - a hung init, and the shell - are what is left of the `services` lane.

## What I learned

Both items were a service, a protocol, a program, and a manifest line or two. After K143 and K105 each new service took a file of its own and two lines elsewhere, where it once took edits across init's tables and the shell's lists.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `setting set time.zone utc`, then `setting get time.zone` | `setting: time.zone=utc`, then `utc` |
| `setting list` | every setting, `name=value` |
| `service stop dev`, `service start dev`, then `audit` | numbered records: the names programs were given, and `init: stopped dev, when asked` |

Automated: `make boot64-test`, `cargo test` in `servicefile/`, `make test64`.
