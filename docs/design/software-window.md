# Software: a window for finding, installing, updating and removing programs (appstore-1)

*Design note · MaK-WSL, 2027-01-01, branch `appstore-1` (on `look-2`, 637b8a2e9). K236's last part, "a window for installing programs (with J101's repository)"; the OS audit (`os-audit-1`, `docs/audit/full-os-audit.md`: "App store / package window: missing ... `pkg` is command-line only"). Written before the code and reviewed; the reviews are listed at the end.*

## Why

Everything about packages is `pkg`'s, at the shell: `pkg update`, `pkg fetch`, `pkg remove`, `pkg list`. A desktop system has a window for it - one that says plainly what a program is, who made it and what it may do before anyone installs it. That last part matters most: TheTaaJ's packages carry a manifest (K105's `uses` lines) that decides what their programs are given, and today nobody sees it before installing.

## What is there

- **`pkg`** (`user/src/bin/pkg.rs`, J99/J101/J102): `pkg update [SOURCE]` takes a repository's signed index (`pkg::repo`: name, version, size and SHA-256 of each package, needs; a sequence against replays; an expiry against freezes), keeps it at `/packages/index` and its source at `/packages/source`, and fetches the newer versions of what is in use; `pkg fetch NAME` fetches from the kept index with what it needs; `pkg add`/`remove`; `pkg rollback`/`confirm`. Every change to what is in use is one new list renamed over `/packages/active` (`pkg::switch`): a crash leaves the old set or the new. An update keeps the set it replaced, and a TaajFS snapshot, until `pkg confirm`.
- **Who may**: `pkg` does its work through its `files`. An administrator's session and the machine's shell hold the whole disk to write; a user's session a view with the system read-only (K108), so a user's `pkg fetch` fails on the write. There is no request to ask anyone for an install: the privilege is the file service's.
- **The packages service** (`user/src/bin/packages.rs`, J99) shows the packages in use at `/system`, read-only, each checked against the keys trusted. It holds `files.look` - it reads the disk and changes nothing - and parses no network data.
- **The index has no words for people**: no category, description or what a package may use. A package's header has a one-line `summary`; its manifest says what it may use, but only once it has been fetched.
- **publishers-1** (unmerged, `docs/design/publishers.md` there): third parties' keys, trusted for their own apps only. It keeps `pkg update`, `pkg fetch` and the repository index to the **system's** keys alone ("`pkg update` from a publisher's own repository" is its Not done); a publisher's package reaches a machine by `pkg add FILE`. It adds `/packages/publishers`, a text file anyone may read, of `publisher NAME id ID ...` lines.

## The window: `software` ("Software" in the menu)

One window, on the toolkit (`gui::widgets`: `Form`, `List`, `TextField`, `Button`), with the look-2 theme's colours. Views, each a list and a row of buttons:

- **Browse**: the categories (the menu's own words: Accessories, Office, Graphics, Sound and video, Internet, Games and demos, Development, System, Other), each with how many programs it has; Enter opens the category's programs.
- **Search**: a field at the top of every list view; typing narrows what is listed (name, summary and description; the launcher's ranking, `gui::launcher::ranked`).
- **A program's page**: its name, summary, description, version, download size, where it comes from, and **what it may use, in plain words** (below). Buttons: Install, or Remove and Update when installed and a newer version is listed; and Back.
- **Updates**: what is installed and has a newer version in the index, with "Update all". When an update's previous set is kept (J102), "Keep this update" (`pkg confirm`) and "Go back" (`pkg rollback`).
- **Installed**: every package in use (from `/packages/active`), whether or not the repository lists it - offline too.
- A status line at the bottom: the catalogue's age ("The list of programs is from 2027-01-01; Refresh"), a change's progress, the last error.

The first row of every view: Browse, Updates (N), Installed, Refresh, and the search field. F5 is Refresh.

The window is fully keyboard-driven (Tab and Shift+Tab between widgets, Up/Down/Page keys in lists, Enter to open or press, Escape back one view or closes at the top), says what has the focus through the screen reader (`Form::spoken`, and `App::say` for a change's start, progress every 25%, and end), draws with the theme's colours (dark, light, high contrast, the accent), and sizes itself from the font's cell (HiDPI: the toolkit's scale), as Settings does.

## What a program may use, in plain words

What a package's programs are given is its manifest's names (`servicefile::manifest`), each checked against `pkg::packaged::ALLOWED` (`pkg::packaged::uses`): a manifest asking for any name outside ALLOWED gives its programs **no names at all**. So the words shown are exactly what `taaj::signed::package_names` would give: the registry side of each `uses` line (`uses files from files.look` means the files to read only), or nothing if the manifest is refused.

`pkg::grants::WORDS` gives every ALLOWED name its words:

| Name | Words |
|---|---|
| audio | Can play sound and record from a microphone |
| dev | Can use devices attached to the computer |
| files | Can read and change your files |
| files.look | Can read your files |
| init | Can start other programs |
| net | Can use the network and the internet |
| packages | Can read the files of installed programs |
| proc | Can see the running programs and their use of the computer |
| tmp | Can keep temporary files |
| tmp.look | Can read temporary files |
| windows | Can open windows |

A const assertion and a host test hold the two lists together: a name added to ALLOWED without words fails the build's tests. A manifest with no names says **"Asks for nothing: it runs with no access to your files, the network or windows"**. A manifest refused says **"Asks for something no program from a package may have; it will run with nothing"**. The words say "may" in their heading ("What it may use"): the program gets each name only if the session that starts it has it (a user's session has no `dev`, say) - never more.

## Where a program comes from

- **From the repository**: every package the index lists is signed by a key the system trusts for everything (`packages/trusted`, the release line's certificate): the page says **"From TheTaaJ's repository NAME"**. publishers-1 keeps publishers' keys out of the index's trust, so a listed package is never a third party's.
- **Installed**: the key that signed it is named in its signature block (its id), and the packages service shows a package only when that key's signature checked. The window reads the id (`pkg::signature::block_key_id`, display only) and says:
  - **"TheTaaJ"** when the id is one of the system's keys (`packagefile::trusted`);
  - **"Published by NAME (fingerprint 3f0c...)"** when `/packages/publishers` exists (publishers-1) and a line there has that id - read by `pkg::grants::publisher_of`, a small strict reader of the one word it needs, the full 64-hex fingerprint shown;
  - **"Signed by a key this computer does not trust: not in use"** otherwise (the service does not show it).
  
  This is what the window says, never what it decides: the service decides what runs. After publishers-1 merges, `publisher_of` gives way to `pkg::publishers::List::parse` (Not done here: that module is not on this base).

## Who may change what: the `softwared` service

**The window holds no install rights.** Its manifest: `uses windows`, `uses files from files.look` (it reads `/packages`, fonts and the icon theme, and can write nothing), and `uses software.admin`. It asks for every change on **"software.admin"**, served by a new service, **`softwared`**, which does the change with the transaction code `pkg` has and checks every request itself.

- **"software.admin" is an administrator's**: added to `taaj::session::ADMIN_ONLY`, so the const assertions keep it out of the console's `USER_NAMES` and SSH's `REMOTE_NAMES`. A user's session does not have it; the window, started there, gets no channel and says **"Only an administrator can install, update or remove programs"**, with no Install, Remove, Update or Refresh buttons. Browsing the catalogue the administrator last refreshed, and the installed list, still work. The same as settings-net-1's Network page with "net.admin": the window deciding is only manners - without the channel nothing can be asked, and a program that is not the window gets the name only if its manifest asks for it and its session has it.
- **Why a service of its own, not the packages service.** The packages service is the enforcement point for `/system`; it holds the disk read-only on purpose and parses no network data. Giving it the disk to write, the network, TLS and the repository's parser would put all of that in the process every program start trusts. `softwared` holds what `pkg` holds when an administrator runs it - `files` (the whole disk), `tmp` and `net` - and nothing else; the packages service is unchanged, and still checks every package again before it shows one.
- **The service checks, not the window**, on every request: the names well formed (`pkg::valid_name`) and at most 64; each in the kept index, checked again as `pkg fetch` checks it (signature, sequence, expiry); for an install or update, **the repository's description of it present and bound to that exact index** (below) and **the package's manifest giving exactly the names the description showed** - checked on the fetched package, its signature checked, before anything is put in use; a removal only of what is in use, and not of what another package in use needs. Nothing it is sent is a path or a source: the source is the kept `/packages/source` (set by `pkg update SOURCE` at the shell, or by an installer; not settable from the window - Not done).
- **One change at a time.** The service is one thread: a request is done before the next is read; another window's request waits. It answers as it goes on the request's own answer channel (as btd's Pair does), so a window sees the progress while the service is busy; the window's own loop waits on that channel with its window's events (`App::next_or`).
- **Started at boot**, after `net`, `unless recovery`; a crash restarts it as any service. A change cut off by a crash or a power cut is `pkg`'s case: the package files are written under `.part` names first, the set is switched by one RENAME, a failed fetch switches nothing; an update's kept set and snapshot are put in place first, and taken away again if nothing was switched. So the window never sees a half-installed program: the next look at `/packages/active` is the old set or the new.

### The protocol (`idl/software.idl`, version 1)

Requests, each with an answer channel:

| Request | What |
|---|---|
| `Refresh` (1) | The kept source's index taken, as `pkg update SOURCE` takes it (checked, `/packages/seen` moved on, kept), and the repository's `details` with it (below). Nothing is installed or updated. |
| `Install` (2) `names: text` | Each name, and what it needs that is not in use, fetched from the kept index and put in use as one change (`pkg fetch`). |
| `Remove` (3) `names: text` | No longer in use, as one change (`pkg remove`). |
| `Update` (4) `names: text` | Empty: every package in use with a newer version in the kept index (`pkg update`, without taking a new index); else only those. The set before is kept. |
| `Confirm` (5) | The set an update kept let go (`pkg confirm`). |
| `Rollback` (6) | That set back in use (`pkg rollback`). |

`names` are separated by single spaces. The reply, `Answer`: `status` (u8), `done` and `total` (u64), `text`:

| Status | Meaning |
|---|---|
| 0 OK | Done; the text says what (one line a package). Last. |
| 1 PROGRESS | More follow: `text` the step ("fetching hello 2.0.0"), `done` of `total` bytes of it. |
| 2 FAILED | Not done, nothing changed: the text says why (needs, a disk error). Last. |
| 3 UNREACHABLE | The repository could not be reached: nothing changed. Last. |
| 4 REFUSED | Something did not check - a signature, a hash, an index's sequence or expiry, a description, a package asking for other names than described. Nothing changed. Last. |
| 5 BAD | Not a request of this protocol, or a name not well formed. Last. |

## The repository's descriptions: `details`

The index stays as it is (an older `pkg` refuses any line it does not know, so new lines in it would break every machine before this). The words go in a **second file beside it, `details`**, signed by the same key with a context of its own, **`TheTaaJ details 1`**, and bound to one index:

```text
TheTaaJ details 1
repository NAME                  the index's
index SHA256                     the SHA-256 of the index file it describes (all of it, signature block too)
package NAME X.Y.Z               a package the index lists, at that version
category WORD                    at most once: one of the menu's categories' words; another word reads as "other"
summary TEXT                     once
description TEXT                 at most 16 lines, each a paragraph
uses NAME                        each name its programs are given, sorted, once; none: it asks for nothing
signature block                  docs/signatures.md, context "TheTaaJ details 1"
```

- **Read strictly** (`pkg::details::Details::parse`, host-tested and fuzzed): the first line exactly as above; every line ended by LF; no blank line, no line it does not know, nothing twice; packages in the index's order not needed but each once, and each one the index lists at that version; `uses` names in `ALLOWED`, sorted, at most `USES_MAX`; `summary` at most 200 bytes, a `description` line at most 1000, all of a package's text at most 8 KiB, the file at most `DETAILS_MAX` (1 MiB); text UTF-8 with **no control characters and no bidirectional overrides or isolates** (U+202A-U+202E, U+2066-U+2069) and no U+FEFF: they could make one name look like another or reorder what the page says. A file that does not read is refused whole: the window then shows the index's packages with only their names, versions and sizes, **and none can be installed from the window** (below).
- **Bound to the index**: its `index` line is the SHA-256 of the index file taken, and its `repository` the index's. A `details` of another index - older, newer, another repository's - is refused. So a mirror cannot pair an old description with a new index.
- **Kept** beside the index, `/packages/details`, put in place after the index by the service's Refresh (`.part`, then RENAME), and checked again by whoever reads it. A Refresh whose index is taken but whose `details` is missing or refused keeps the index, removes the old `/packages/details`, and says so: the old one described another index.
- **Made by `pkgtool details`**: `pkgtool details DIR --key SEED [--about FILE]` reads the repository's `index` (checking it against the key), each package it lists from DIR (checking its hash against the index and its signature against the key), takes each package's **summary** from its header and its **uses** from its manifest (`servicefile::manifest`, then `pkg::packaged::uses` - the same rule the starters follow), and its category and description from FILE (`NAME category WORD` and `NAME description TEXT` lines); a package FILE says nothing of gets "other" and no description. So `uses` is never typed by hand. `pkgtool repo DIR ... --details FILE` makes both in one step.
- **The install's check**: the service puts a package in use from the window only if `details` describes it (name, version, bound to the kept index) and the fetched package's manifest gives exactly the `uses` the description lists. The page shows what the description says; the service makes sure the package is that. A repository that says "can use the network" of a package whose manifest asks for the files is refused: **"hello 2.0.0 asks for other access than the repository described: refused"**. `pkg fetch` at the shell is unchanged (it shows no description to hold a package to).
- **Versioned**: a later format is a new file (`details-2`) with a new context, served beside this one for as long as older machines are served. `pkg` and the packages service never read `details`.
- **Icons**: not in this step. Each program's page shows its category's icon from the icon theme (look-2) where the theme has one; a package's own icon in `details` is Not done.

## Offline and failure

- **No repository reachable**: Refresh's fetch fails before anything is checked - a name not looked up, no connection, no answer in time, a directory source not there: UNREACHABLE, and the window says **"Could not reach the repository (WHY). The programs installed are listed; the list of programs available is from DATE"** (or "none has been taken yet"). The kept index and details are untouched; the Installed view is read from `/packages/active` and the package files, never the network.
- **An install cut off** (the window closed, the service ended, the power): the service does the change whether or not the window is there to see it. `pkg`'s transaction code decides what is left: a fetched package not yet switched in is a file in `/tmp` (removed) or `/packages/NAME-X.Y.Z.pkg.part` (removed by the next `switch::collect`); the set in use is the old one or the new. The window, opened again, reads what is.
- **A bad signature, a changed package, a replayed or expired index, a description that does not match**: REFUSED, the window says what did not check in `pkg`'s words ("hello-2.0.0.pkg: its SHA-256 is not the index's: changed"), and **there is no "install anyway"**: the protocol has no request for it, and the service has no code for it.
- **Not enough room, a need missing, a removal another package needs**: FAILED, with `pkg`'s words ("tool needs lib, which is not in use").

## Updates

The Updates view lists each package in use with a newer version in the kept index; a package another needs at a newer version is fetched with it (`with_needs`). "Update all" is `pkg update` without taking a new index - so Refresh first, then Update all, as a person reads the two buttons. Like `pkg update`, it keeps the set before and a snapshot until confirmed: the view then shows **"The versions before this update are kept until you keep this update"**, with "Keep this update" (Confirm) and "Go back" (Rollback); pkgboot's automatic rollback at a start that never comes up (J102) is unchanged.

## Threat model

**The index and the details come from the network, and are hostile until checked.** Both are read only after their signature checks against the system's keys, and then strictly, with every length bounded; the window re-checks the kept files it reads (they could have been changed on the disk by an administrator, or be left from another index).

**Can the window be made to install something unsigned?** The window sends only names; the service fetches, checks and adds exactly as `pkg fetch` does - the index's hash and size, the package's own signature by a key trusted (and, after publishers-1, `pkg add`'s publisher rules, which `add` holds). There is no path or file in any request, no "install anyway".

**Can it hide what a package may do?**
- The words come from the signed `details`, and the service refuses a package whose manifest gives other names than those. A repository key holder who signs a misleading description gets a refused install, not a hidden grant.
- Every name ALLOWED has words; no other name can be given to a package's program; a `details` naming any other is refused whole.
- Text that reorders or disguises (bidi controls, control characters) is refused; lengths are bounded so nothing is pushed off the page. Names are `pkg::valid_name`'s (a-z, 0-9, `-`).
- An installed package's page reads its manifest from its own file (its front, as `pkg list` reads the summary), which the packages service checked before showing it: what it shows for what is installed is the package, not the repository.

**Can a user install?** Only with "software.admin", which no user's session is given (ADMIN_ONLY, USER_NAMES, REMOTE_NAMES); their `files` is read-only at `/packages` anyway. A program a user runs that asks for "software.admin" in its manifest does not get it: the session does not have it.

**Can an administrator be tricked?** A program in an administrator's session whose manifest asks for "software.admin" gets it - as one asking for `files` gets the whole disk there. Only a signed program's manifest gives names (K106), and no package's program may be given "software.admin" (not in ALLOWED). The window asks for no confirmation beyond the button; what it installs is what the system's own key signed and described.

**Denial of service**: a huge index or details is refused at `INDEX_MAX`/`DETAILS_MAX`; the service does one change at a time, so a flood of requests from the one window that may send them waits in its channel; each request's names are at most 64.

**What remains**: the repository's key holder decides what is offered and what it is described as; a package's program, once run, has what its manifest asked for within ALLOWED - the window's purpose is that the person saw it first.

## Compared with others

GNOME Software and KDE Discover (over PackageKit) show a program's page from AppStream metadata and ask polkit for the install, run by a privileged daemon; Flatpak's pages show the sandbox's permissions in words ("Full file system access", "Network access"). Android's Play shows the permissions before the install; Apple's App Store shows "privacy labels" that the developer writes. **Adopted**: a privileged daemon asked by an unprivileged window (PackageKit's split); the permissions in words on the page (Flatpak's, Play's), here checked against the package itself at install - unlike AppStream and Apple's labels, which are what the publisher wrote. **Not adopted**: a password prompt (polkit's): TheTaaJ's session decides - an administrator's session is already an administrator's; ratings and reviews; screenshots.

## Where the code goes

- `pkg/src/details.rs` (new): the format - `Details::parse`, `text`, `open`, `build`, `describes`; host tests and a fuzz test.
- `pkg/src/grants.rs` (new): `WORDS`, `words(name)`, `given(uses)` (the registry names a manifest's checked `uses` give), `publisher_of` (the one-word reader of `/packages/publishers`).
- `pkg/src/catalog.rs` (new): the view model - a `Catalog` made of the index, its details, the packages in use and their headers and manifests: categories and counts, search, the Updates and Installed lists, a program's page as lines; host-tested.
- `pkg/src/signature.rs`: `block_key_id` (the id a block names, not checked).
- `user/src/bin/common/pkgops.rs` (new): `pkg.rs`'s repository and change code moved, unchanged in what it does, with what it says going to a `Report` (printed by `pkg`, answered as PROGRESS by the service) - one implementation for both.
- `user/src/bin/pkg.rs`: uses it; the same words on the screen.
- `user/src/bin/softwared.rs` (new), `user/services/softwared.service`, `user/services/list.rs`, `init.conf`; TheKernel's `programs.rs` embeds it (x86-64 and AArch64/RISC-V).
- `user/src/bin/software.rs` (new), `user/manifests/software.manifest`, `gui/apps/optional/software.entry`; `APP_PROGRAMS += software`.
- `user/src/session.rs`: "software.admin" in ADMIN_ONLY.
- `idl/software.idl` and what `make idl` writes.
- `tools/pkgtool`: `details`, `repo --details`.
- `docs/signatures.md`: the context `TheTaaJ details 1`; `docs/app-guide.md`: how a repository describes its programs.

## Tests

- **Host**: `pkg`'s `details::tests` (round trip, the signature and context, the binding to an index, every refusal, the limits, bidi and control characters, a fuzz test of random and mutated files: never a panic, whatever reads writes back byte for byte), `grants::tests` (every ALLOWED name has words, none other; `given` on refused and `from` manifests; `publisher_of`), `catalog::tests` (categories, search, updates with needs, installed offline, pages' lines for an installed, a listed and an updatable program, a refused details). pkg's coverage floor kept. `cargo test` of pkgtool's `details`.
- **Boot, `appstore64-test`** (new; a test disk with `software`, a repository in `/repo` made by the host with pkgtool - an app that opens a window, an app already installed at 1.0.0 and 1.1.0 in the repository, a tampered package, a package whose description hides a grant - and `/packages/source` first a repository nothing answers at): from the keyboard only, the machine's shell first:
  - Refresh with nothing answering: the message, and Installed still lists what is in use;
  - at the shell, `pkg update /repo` (the source kept);
  - Refresh; Browse, a category; Search; a program's page, the permission words checked;
  - Install, with progress; the program started from the panel's menu (its window opens);
  - Updates: the 1.0.0 app listed, Update all, Keep this update;
  - Remove;
  - the tampered package refused, the hiding package refused, nothing changed;
  - a user logged in: the window read-only, no Install;
  - screenshots of the page and the progress (`!screendump`) for the journal.
- `gui64-test`, `boot64-test`, `users64-test` (the new service, the menu's entry, ADMIN_ONLY).

## Not done

- Installing for one user only (no per-user packages: a package is the machine's).
- A repository chosen or added from the window; several repositories at once.
- Packages' own icons and screenshots in `details`; ratings.
- Cancelling a change once sent.
- A publisher's own repository (publishers-1's Not done), and `pkg::publishers::List::parse` in place of `publisher_of` once publishers-1 merges; the words for what a publisher's app gets outside a user's session (publishers-1's `OUTSIDE_USER`).
- `pkg system update` (the system's own programs in `/bin`, J100) from the window.

## Review

*(filled in as the rounds go)*
