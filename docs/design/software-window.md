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

One window, on the toolkit (`gui::widgets`: `Form`, `List`, `TextField`, `Button`, `Dialog`), with the look-2 theme's colours. Views, each a list and a row of buttons:

- **Browse**: the categories (the menu's own words: Accessories, Office, Graphics, Sound and video, Internet, Games and demos, Development, System, Other), each with how many programs it has; Enter opens the category's programs.
- **Search**: a field at the top of every list view; typing narrows what is listed (name, then summary and description, case ignored).
- **A program's page**, top to bottom: its name, version and download size; where it comes from; **"What it may use"** - the permission lines (below), drawn under a heading of the window's own, above and apart from anything the repository wrote; **what comes with it** - each package it needs that is not installed, each with its own permission lines; then the summary and description. Buttons: Install, or Remove and (when newer) Update; and Back.
- **Updates**: what is installed and has a newer version in the index, each row saying what it **gains** ("now also: Can use the network") when the new version asks for names the installed one does not. "Update all" opens a confirmation listing every package it will fetch and every name gained. When an update's previous set is kept (J102): "Keep this update" (`pkg confirm`) and "Go back" (`pkg rollback`), with what Go back really does (below).
- **Installed**: every package in use (from `/packages/active`), whether or not the repository lists it - offline too.
- A status line at the bottom: the catalogue's state ("The list of programs, good until 2027-01-31"; "out of date: Refresh"; "none taken yet"), a change's progress, the last error.

The first row of every view: Browse, Updates (N), Installed, Refresh, and the search field. F5 is Refresh.

**Confirmations**: Remove, Go back, and an update that gains names each ask first (`Dialog`, the focus on Cancel), saying what will happen; Install does not - the page it is pressed on already says everything.

**Accessibility**: fully keyboard-driven (Tab and Shift+Tab between widgets, Up/Down/Page keys in lists, Enter to open or press, Escape back one view or closes at the top); the screen reader says what has the focus (`Form::spoken`) and, through `App::say`, the permission lines when a page opens, a change's start, its progress every 25% and its end; the theme's colours (dark, light, high contrast, the accent); sized from the font's cell, as Settings is.

## What a program may use, in plain words

What a package's programs are given is its manifest's names (`servicefile::manifest`), each checked against `pkg::packaged::ALLOWED` (`pkg::packaged::uses`): a manifest asking for any name outside ALLOWED gives its programs **no names at all**. What a name means is the registry's side of its `uses` line (`uses files from files.look` is the files, to read only). So what is shown is `pkg::grants::given`: the registry's names of the checked `uses`, **sorted and each once** (`uses files from files.look` and `uses files.look` are one), or nothing if the manifest is refused - the rule `taaj::signed::package_names` follows. Two things the starters add are not shown as names of their own, and the words say so: `init` brings `imaged` with it (program images, needed to start programs), and every package's program with names is given `swap` (its memory may be paged out) - neither gives more than the words say.

`pkg::grants::WORDS` gives every ALLOWED name its words:

| Name | Words |
|---|---|
| audio | Can play sound and record from a microphone |
| dev | Can use devices attached to the computer |
| files | Can read and change your files - every file on this computer when an administrator runs it |
| files.look | Can read your files - every file on this computer when an administrator runs it |
| init | Can start other programs |
| net | Can use the network and the internet |
| packages | Can read the files of installed programs |
| proc | Can see the running programs and their use of the computer |
| tmp | Can keep temporary files - everyone's when an administrator runs it |
| tmp.look | Can read temporary files - everyone's when an administrator runs it |
| windows | Can open windows |

(An administrator's session holds the whole disk and the whole temporary file service, K108: the words say so, whoever reads them.) A const assertion and a host test hold `WORDS` to ALLOWED, in its order, one each: a name added to ALLOWED without words stops the build. A manifest with no names: **"Asks for nothing: it runs with no access to your files, the network or windows"**. A manifest refused: **"Asks for something no program from a package may have, so it will run with nothing"**. The heading is "What it may use": a program gets each name only if the session starting it has it - never more.

## Where a program comes from

- **From the repository**: the index and its `details` are signed by one key the system trusts for its own packages (`packages/trusted`, or the release line's certificate; publishers-1 keeps publishers' keys out of this trust). The page says **"From the repository NAME, signed by a key this computer trusts for its own programs (3f0c...)"** - the key's full id on the page, never a claim that the key is TheTaaJ's release key unless it is one (`taaj::signed::release_trusted`, then "TheTaaJ's release key").
- **Installed**: when its page opens, the window checks the package file in `/packages` itself (`packagefile::check`, against the system's keys: every byte hashed, its signature checked) and shows the manifest and signer that check gives - never the file's unchecked bytes. A package that does not check against the system's keys is shown as **"Not signed by a key this computer trusts for its own programs"**, with no permission lines. This is what the window says, never what it decides: the packages service decides what runs.
- **publishers-1**: a publisher's package does not check against the system's keys, so until that branch merges it reads as above. After it merges, the window checks with its `packagefile::check_either` and says **"Published by NAME (fingerprint ...)"** from the check's answer - not from the publishers' list's text alone (Not done here: that function is not on this base). No second reader of the publishers' list is written here.

## Who may change what: the `softwared` service

**The window holds no install rights.** Its manifest: `uses windows`, `uses files from files.look` (it reads `/packages`, fonts and the icon theme, and can write nothing), and `uses software.admin`. It asks for every change on **"software.admin"**, served by a new service, **`softwared`**, which makes the change with the code `pkg` has and checks every request itself.

- **"software.admin" is an administrator's**: added to `taaj::session::ADMIN_ONLY`, so the const assertions keep it out of the console's `USER_NAMES` and SSH's `REMOTE_NAMES` (both allow-lists). A user's session does not have it; the window started there gets no channel and says **"Only an administrator can install, update or remove programs"**, with no Install, Remove, Update or Refresh. Browsing the catalogue the administrator last refreshed and the installed list still work. As settings-net-1's Network page with "net.admin": the window deciding is only manners - without the channel nothing can be asked. No package's program can be given it (not in ALLOWED).
- **Why a service of its own, not the packages service.** The packages service is the enforcement point for `/system`; it holds the disk read-only on purpose and parses no network data. Giving it the disk to write, the network, TLS and the repository's parser would put all of that in the process every program start trusts. `softwared` holds what `pkg` holds when an administrator runs it - `files` (the whole disk), `tmp`, and `net` if the machine has it - and nothing else; the packages service is unchanged, and still checks every package again before it shows one. **A risk stated**: `softwared` is always running with the whole disk, and parses TLS and the repository's files - where before that happened only while an administrator ran `pkg`. It listens on nothing: it fetches only when asked on "software.admin", from the one kept source. Fetching in a child process with `net` and no `files`, handing the bytes over to be checked, is Not done.
- **The service checks, not the window**, on every request: the names well formed (`pkg::valid_name`), at most 64; each request names the versions and the index the window showed, and the service refuses if the kept index is not that one ("The list of programs changed: look again") - so what is installed is what the page showed, even if someone refreshed meanwhile; each package in the kept index, checked again as `pkg fetch` checks it (signature, sequence, expiry); for **every** package an install or update fetches - those asked for and each one fetched because it is needed - **its description in `details` present, `details` signed by the index's own key and bound to that index, and the fetched package's manifest giving exactly the names described** - checked on the package's bytes in their final place (below) before anything is put in use; a removal only of what is in use, and not of what another package in use needs. Nothing it is sent is a path or a source.
- **The source**: the kept `/packages/source` (set by `pkg update SOURCE` at the shell, or by an installer). A directory source (a USB stick) needs no network; `net` is asked for only by an HTTPS source. Choosing one from the window is Not done.
- **One change at a time, with `pkg` too.** Every change - the service's, and `pkg`'s own (`add`, `remove`, `update`, `fetch`, `rollback`, `confirm`) - holds an exclusive lock on `/packages/lock` (the file service's flock, locks-1: let go when its holder's channel closes, so a crash never leaves it held) from before it reads `/packages/active` until after `switch::collect`. `pkg` waits for it, saying "waiting for another change to the packages"; the service waits too. So no change reads the set while another is between its read and its RENAME, and no `collect` removes another's package before its switch. (pkgboot runs before any session, at boot: it takes the lock as well.)
- **Progress without being held up**: the service is one thread; it answers on the request's own answer channel as it goes (as btd's Pair does), and a PROGRESS answer that does not fit (a window not reading) is dropped, never waited for; only the last answer is waited for, a little. The window waits on that channel with its window's events (`App::next_or`).
- **Started at boot**, after `packages`, `unless recovery`; a crash restarts it as any service.

### The protocol (`idl/software.idl`, version 1)

Requests, each with an answer channel:

| Request | What |
|---|---|
| `Refresh` (1) | The kept source's index taken, as `pkg update SOURCE` takes it (checked, `/packages/seen` moved on, kept), and the repository's `details` with it (below). Nothing is installed or updated. |
| `Install` (2) `index: text8`, `names: text` | Each package, and what it needs that is not in use, fetched from the kept index and put in use as one change (`pkg fetch`). |
| `Remove` (3) `names: text` | No longer in use, as one change (`pkg remove`). |
| `Update` (4) `index: text8`, `names: text` | Those packages' newer versions, with what they need, fetched and put in use as one change, the set before kept (`pkg update`'s second half, without taking a new index). |
| `Confirm` (5) | The set an update kept let go (`pkg confirm`). |
| `Rollback` (6) | That set back in use (`pkg rollback`). |

`index` is the SHA-256, in hex, of the index the window showed; `names` is `NAME X.Y.Z` pairs (the version shown: for Install and Update the index's, for Remove the one in use), separated by single spaces. The reply, `Answer`: `status` (u8), `done` and `total` (u64), `text`:

| Status | Meaning |
|---|---|
| 0 OK | Done; the text says what (a line a package). Last. |
| 1 PROGRESS | More follow: `text` the step ("fetching hello 2.0.0"), `done` of `total` bytes of it. |
| 2 FAILED | Not done, nothing changed: the text says why (needs, a disk error). Last. |
| 3 UNREACHABLE | The repository could not be reached: nothing changed. Last. |
| 4 REFUSED | Something did not check - a signature, a hash, an index's sequence or expiry, a description, a package asking for other names than described - or the index changed since it was shown. Nothing changed. Last. |
| 5 BAD | Not a request of this protocol, or a name or version not well formed. Last. |

## The repository's descriptions: `details`

The index stays as it is (an older `pkg` refuses any line it does not know, so new lines in it would break every machine before this). The words go in a **second file beside it, `details`**, signed by **the index's own key** with a context of its own, **`TheTaaJ details 1`**, and bound to one index:

```text
TheTaaJ details 1
repository NAME                  the index's
index SHA256                     the SHA-256 of the index file it describes (all of it, signature block too)
package NAME X.Y.Z               a package the index lists, at that version
category WORD                    at most once: one of the menu's categories' words; another word reads as "other"
summary TEXT                     once
description TEXT                 at most 16 lines, each a paragraph
uses NAME                        each registry name its programs are given, sorted, once; none: it asks for nothing
signature block                  docs/signatures.md, context "TheTaaJ details 1"
```

- **Read strictly** (`pkg::details::Details::parse`, host-tested and fuzzed): the first line exactly as above; every line ended by LF; no blank line, no line it does not know, a package's lines in that order, nothing twice but description and uses; each package once; `uses` names in `ALLOWED`, sorted, at most `USES_MAX`; `summary` at most 200 bytes, a `description` line at most 1000, all of a package's text at most 8 KiB, the file at most 1 MiB; text with **no control character (C0, C1, DEL), no bidirectional mark, embedding, override or isolate (U+061C, U+200E-U+200F, U+202A-U+202E, U+2066-U+2069), no zero-width or other invisible character (U+200B-U+200D, U+2060-U+206F, U+FEFF), no line or paragraph separator**, and no space at either end: they could make one name look like another or move words on the page. A file that does not read is refused whole.
- **Signed by the index's key**: `details` is checked against the system's keys, and then its signer must be the very key that signed the kept index (`repo::open` and `details::open` each give the key that checked): another trusted key cannot put its words on this repository's packages.
- **Bound to the index**: its `index` line is the SHA-256 of the index file taken, and its `repository` the index's; each package it describes is one the index lists at that version. A `details` of another index - older, newer, another repository's - is refused. So a mirror cannot pair an old description with a new index; it can only withhold `details` (then nothing can be installed from the window - stated).
- **Kept** beside the index, `/packages/details`, put in place after the index by the service's Refresh (`.part`, then RENAME), and checked again by whoever reads it. A Refresh whose index is taken but whose `details` is missing or refused removes the old `/packages/details` (it described another index), keeps the index, and says so. A `pkg update` at the shell takes a new index and leaves `details` alone: the window then finds it bound to another index and says "The descriptions are of an older list: Refresh".
- **Without a description** a listed package is shown with its name, version, size and summary (its header's, unchecked: "the repository has not described it") and **cannot be installed from the window** ("Install it with pkg fetch at the shell"); an update of an installed package without one likewise. This is a policy the window and service hold and `pkg` does not: `pkg fetch` and `pkg update` at the shell show nothing to hold a package to, and stay as they are - so a repository whose `details` is broken does not stop an administrator's security update at the shell.
- **Made by `pkgtool details`**: `pkgtool details DIR --key SEED [--about FILE]` reads the repository's `index` (checking it against the key), each package it lists from DIR (its hash against the index, its signature against the key), takes each package's **summary** from its header and its **uses** from its manifest (`servicefile::manifest`, then `pkg::grants::given` - the starters' rule), and its category and description from FILE (`NAME category WORD` and `NAME description TEXT` lines); a package FILE says nothing of gets no category (other) and no description. So `uses` is never typed by hand. `pkgtool repo DIR ... --details FILE` makes both in one step.
- **Versioned**: a later format is a new file (`details-2`) with a new context, served beside this one for as long as older machines are. `pkg` and the packages service never read `details`.
- **Icons**: not in this step. A page shows its category's icon from the icon theme (look-2) where the theme has one; a package's own icon is Not done.

## Where packages are fetched to

`pkg fetch` and `pkg update` fetched into `/tmp` and then copied into `/packages` - checked through one open file, copied by the path again. An administrator's `tmp` is the whole temporary file service, which any program given `tmp` there can write: the file could be changed between its check and its copy. Now (`pkgops`, for `pkg` and the service alike) a package is **fetched straight into `/packages/NAME-X.Y.Z.pkg.part`** - which only a holder of the disk to write can touch - checked there (the index's size and SHA-256 as it comes; then its signature, header and, for the service, its manifest against `details`, through one open file), and **renamed** to its name: the bytes checked are the bytes put in use. A `.part` left by a crash is removed by the next change's `switch::collect`, under the lock.

## Offline and failure

- **No repository reachable**: Refresh's fetch fails before anything is checked - a name not looked up, no connection, no answer in time, a directory source not there: UNREACHABLE, and the window says **"Could not reach the repository (WHY). The programs installed are listed below; the list of programs available is from before"** (or "none has been taken yet"). The kept index and details are untouched; Installed is read from `/packages/active` and the package files, never the network.
- **An out-of-date index** (past its expiry): the window still lists it, marked **"out of date: Refresh"**; Install and Update are answered REFUSED with `pkg`'s words ("expired") - never taken anyway.
- **An install cut off** (the window closed, the service ended, the power): the service makes the change whether or not the window is there. What is left is `pkg`'s case: a package not yet switched in is a `.part` file, removed by the next change; the set in use is the old one or the new (one RENAME). An update's record and snapshot are put in place before it fetches; if the service ends before the switch, they stay - so at its start, and at each update's start (under the lock), a record with no kept set is tidied: its snapshot forgotten, the record removed. The window, opened again, reads what is.
- **A bad signature, a changed package, a replayed or expired index, a description that does not match, another key's description**: REFUSED; the window says what did not check in `pkg`'s words ("hello-2.0.0.pkg: its SHA-256 is not the index's: changed"), and **there is no "install anyway"**: the protocol has no request for it, and the service no code for it.
- **Not enough room, a need missing, a removal another package needs**: FAILED, with `pkg`'s words ("tool needs lib, which is not in use").
- **A slow link**: `pkg`'s HTTPS fetch gives up after two minutes a file (common/https.rs) - the progress shows how far it got; a longer patience is Not done.

## Updates

The Updates view lists each package in use with a newer version in the kept index, by the one rule `pkg update` uses (`pkg::repo::newer`, moved out of `pkg.rs` so both call it). "Update all" is `pkg update` without taking a new index: Refresh first, then Update all. Like `pkg update`, it keeps the set before and a snapshot until confirmed: the view then shows **"The programs as they were before this update are kept until you keep it"**, with "Keep this update" (Confirm) and "Go back" (Rollback). Go back's confirmation says what it does: **"Every program goes back to how it was before the update - anything installed or removed since is undone too"** (`switch::rollback` puts back the whole set kept). While a set is kept, Install and Remove say under their button: "An update is not yet kept: Go back would undo this too". pkgboot's automatic rollback at a start that never comes up (J102) is unchanged; a change from the window is one like `pkg`'s, so a start that fails after it is rolled back the same way.

## Threat model

**The index and the details come from the network, and are hostile until checked.** Each is read only after its signature checks against the system's keys, `details` only if by the index's own key; then strictly, with every length bounded. The window re-checks the kept files it reads (they could have been changed on the disk by an administrator, or be left from another index).

**Can the window be made to install something unsigned?** The window sends names, versions and the index's digest; the service fetches into `/packages`, checks and adds exactly as `pkg fetch` does - the index's hash and size, the package's own signature by a key trusted (and, after publishers-1, `pkg add`'s rules, which `add` holds). No path or file in any request, no "install anyway".

**Can it hide what a package may do?**
- The words come from the signed `details`; the service refuses any fetched package - asked for or needed - whose manifest gives other names than described, checked on the bytes put in use.
- The page shows the permissions of every package that comes with the one chosen; an update shows what each package gains, and asks first when it gains anything.
- What is shown is what the person pressed on: the request names the versions and the index; a Refresh in between refuses it.
- Every name ALLOWED has words; no other name can be given to a package's program; a `details` naming any other is refused whole.
- Text that reorders or disguises is refused; lengths are bounded; the permission lines are drawn above, under the window's own heading, apart from the repository's words - a description saying "What it may use: nothing" is plainly the description.
- An installed package's page shows the manifest and signer its own check gives.

**Can a user install?** Only with "software.admin", which no user's session is given; their `files` is read-only at `/packages` anyway.

**Can an administrator be tricked?** A program in an administrator's session whose signed manifest asks for "software.admin" gets it, as one asking for `files` gets the whole disk there; no package's program may have it. A program with `windows` in an administrator's session could type into the window (synthetic input, an input method - publishers-1 keeps publishers' apps from being the input method outside a user's session): the worst it can make the window do is install what the system's key signed and described, or remove, update or go back - so Remove, Go back and an update gaining names ask first, the focus on Cancel.

**Denial of service**: a huge index or details is refused at their limits; the service makes one change at a time, and never waits on a window that does not read its answers; each request is at most 64 names.

**What remains**: the repository's key holder decides what is offered and what it is described as - but not what it may use, which the service holds to the package; a package's program, once run, has what its manifest asked for within ALLOWED - the window's purpose is that the person saw it first.

## Compared with others

GNOME Software and KDE Discover (over PackageKit) show a program's page from AppStream metadata and ask polkit for the install, made by a privileged daemon; Flatpak's pages show the sandbox's permissions in words ("Full file system access", "Network access"), and an update that widens them asks first. Android shows permissions before the install; Apple's App Store shows "privacy labels" the developer writes. **Adopted**: a privileged daemon asked by an unprivileged window (PackageKit's split); the permissions in words (Flatpak's, Android's), here held to the package itself at install - unlike AppStream and Apple's labels, which are what the publisher wrote; an update that gains permissions asks (Flatpak's). **Not adopted**: a password prompt (polkit's): TheTaaJ's session decides - an administrator's session is already an administrator's; ratings, reviews, screenshots.

## Merging with publishers-1

Both change `pkg.rs`: this moves its repository and change code into `common/pkgops.rs`; publishers-1 changes `add`, `needs_met`, `update` and `fetch` (the system's packages' needs among the system's alone, continuity, no downgrade, a system package over a publisher's name). **publishers-1 should merge first**; then this branch takes main, and its `pkgops` takes publishers-1's changes in their new place - `pkg::repo::newer` taking its `system_only` rule, so the Updates view and `pkg update` still agree - and the window's installed pages use `check_either`. The journal's merge notes say so.

## Where the code goes

- `pkg/src/details.rs` (new): the format - `Details::parse`, `text`, `open`, `build`, `describes`, `text_ok`; host tests and a fuzz test.
- `pkg/src/grants.rs` (new): `WORDS`, `words`, `given`, `lines`.
- `pkg/src/catalog.rs` (new): the view model - a `Catalog` of the index, its details, the packages in use: categories and counts, search, the Updates list with what each gains, what an install brings, the Installed list, a page's lines; host-tested.
- `pkg/src/repo.rs`: `with_needs` and `newer` (moved from `pkg.rs`, unchanged); `open_signed` (the index and the key that checked it).
- `user/src/bin/common/pkgops.rs` (new): `pkg.rs`'s repository and change code moved, with what it says going to a `Report` (printed by `pkg`, answered as PROGRESS by the service); the lock; fetching into `/packages`; the record tidied; `update` in two halves (take, apply); one implementation for both.
- `user/src/bin/pkg.rs`: uses it; the same words on the screen.
- `user/src/bin/pkgboot.rs`: the lock.
- `user/src/bin/softwared.rs` (new), `user/services/softwared.service`, `user/services/list.rs`, `init.conf`; TheKernel's `programs.rs` embeds it.
- `user/src/bin/software.rs` (new), `user/manifests/software.manifest`, `gui/apps/optional/software.entry`; `APP_PROGRAMS += software`.
- `user/src/session.rs`: "software.admin" in ADMIN_ONLY.
- `idl/software.idl` and what `make idl` writes.
- `tools/pkgtool`: `details`, `repo --details`.
- `docs/signatures.md`: the context `TheTaaJ details 1`; `docs/app-guide.md`: how a repository describes its programs.

## Tests

- **Host**: `pkg`'s `details::tests` (round trip, the signature and context, the binding, every refusal, the limits, hidden characters, a fuzz test of mutated files: never a panic, whatever reads writes back byte for byte), `grants::tests` (every ALLOWED name has words, none other; `given` on refused, deduplicated and `from` manifests), `catalog::tests` (categories, search, updates and what they gain, needs brought with their permissions, installed offline, an out-of-date index, pages' lines, a refused or stale details), `repo`'s `newer` and `with_needs`. pkg's coverage floor kept. pkgtool's `details`.
- **Boot, `appstore64-test`** (new; a test disk with `software`; a repository in `/repo` made by the host with pkgtool and the tree's key - an app that opens a window, an app already installed at 1.0.0 with 1.1.0 in the repository asking for one name more, a package that needs another, a tampered package, a package whose description hides a name - and `/packages/source` first an HTTPS repository nothing answers at), from the keyboard only, the machine's shell first:
  - Refresh with nothing answering: the message, and Installed still lists what is in use;
  - at the shell, `pkg update /repo` (the source kept); Refresh;
  - Browse, a category; Search; a program's page, its permission words and what comes with it;
  - Install, with progress; the program started from the panel's menu (its window opens);
  - Updates: the 1.0.0 app listed with the name it gains; Update all, its confirmation; Keep this update;
  - Remove, its confirmation;
  - the tampered package refused; the hiding package refused; nothing changed (`pkg list`);
  - a user logged in: the window read-only, no Install;
  - screenshots of a page and of Updates (`!screendump`) for the journal.
- `gui64-test`, `boot64-test`, `users64-test`, `repo64-test`, `update64-test`, `packages64-test` (`pkg`'s code moved, the lock, fetching into `/packages`).

## Not done

- Installing for one user only (no per-user packages: a package is the machine's).
- A repository chosen or added from the window; several repositories at once.
- Packages' own icons and screenshots; ratings.
- Cancelling a change once sent; a longer HTTPS patience for big packages.
- The fetch in a child process without the disk.
- After publishers-1 merges: `check_either` on installed pages ("Published by NAME"), what a publisher's app gets outside a user's session (its `OUTSIDE_USER`), a publisher's own repository (its Not done).
- `pkg system update` (the system's own programs in `/bin`, J100) from the window.

## Review

*(filled in as the rounds go)*
