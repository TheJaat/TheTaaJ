# Publishers' keys (publishers-1): a key that signs third-party apps, and nothing else

*Design note · MaK-WSL, 2027-01-01, branch `publishers-1` (on `sdk-1`, unmerged). Its first version was written before the code and reviewed; this is it after the reviews (listed at the end). K106 is TheJat-WSL's item; this builds on its code (`taaj::signed`, `pkg::release`, `pkg::developer`, `pkg::packaged`) and changes none of its rules for the system's own programs.*

## Why

K106: a program gets its manifest's names only when a key the machine trusts signed it; an unsigned one gets none. Today a machine trusts keys in one place for packages, `/packages/trusted` (docs/signatures.md), and a key there signs **everything**: the packages shown at `/system`, the list of the system's programs `/bin/signed` (which gives `/bin`'s programs their built-in manifests, `mnt` and `keyring.admin` among them), a repository's index. So the SDK (sdk-1) can only trust an app developer's key on a throwaway copy of its image, and `docs/sdk.md` tells people not to trust anyone's key on a machine they care about.

A **publisher** is someone outside the system - an app developer - whose key an administrator chooses to trust for **third-party apps only**: never a system program, never a system path or package name, never a name a third-party app may not have, never the disk of an administrator who runs the app.

## What is there today

- `taaj::signed::trusted` - the keys the shell (`/bin/signed`), the packages service (`/system`), `pkg add`, `pkg update`'s index and `pkg system` check against: every `.pub` in `packages/trusted`, and every certificate there a root in `packages/roots` signed, less `packages/revoked` (a root-signed list of key ids).
- `pkg::packaged::ALLOWED` - the names **any** package's program may be given: `audio dev files files.look init net packages proc tmp tmp.look windows`, at most `USES_MAX`. A manifest asking for anything else gives the program **no names** (`taaj::signed::package_names`). The SDK copies the list into `share/grants`.
- The packages service (`user/src/bin/packages.rs`) shows the files of every package in `packages/active` that a trusted key signed, as layers **in name order** (`Active::parse` sorts); a path two packages have is a clash, and the later layer is left out - so today a package named `aaa` wins a clash against a system package `zzz`.
- Every file of a layer carries its package's manifest as `taaj:grants` (fileserver `PackageStore::attributes`); the shell, `taaj::start` and libc's `posix_spawn` start a `/system` file with those names cut to the starter's - never a built-in manifest.
- A bare name is looked for in `/`, `/bin`, then `/system/bin` - by the shell, `taaj::start` and libc (`execvp`, `posix_spawn`). `imaged` links shared libraries from `/system/lib` only, by name, into every dynamic program, the system's included; the display reads `/system/apps/*.entry` and `/system/share/wallpapers/`; Bluetooth's firmware is `/system/firmware/bluetooth/`.
- An administrator's session and the machine's shell (no one logged in) hold `files` as **the whole disk, read and written** (K108, docs/design/users.md); a user's session holds a view: their home, the rest read-only.
- K106's developer keys (`packages/developers/USER.pub`, docs/design/developer-programs.md) are for programs a user builds **on TheTaaJ**, in their own `~/bin`, run only in their own session. A publisher's app is a package, for every user of the machine: kept apart.

So what a key in `packages/trusted` can do beyond `ALLOWED` is the danger: sign `/bin/signed`, a repository index, a package named as a system package, a file in `/system/lib`, `/system/share/...` or `/system/firmware/...` (read by privileged parts), a path a system package has (and win the clash by name order); and any package's program with `files` started by an administrator reaches the whole disk.

## The store

**`/packages/publishers`**, one file, beside `packages/trusted`:

```text
TheTaaJ publishers 1
publisher acme id 3f0c...(64 hex) expires 2028-01-01 added-by ann key 9a41...(3968 hex)
publisher zeta id 77be... expires never added-by machine key 0d13...
```

- **Who may change it**: whoever may write `/packages` - an administrator's session, or the machine's shell. K108's users see the system read-only, so a user's `pkg publisher add` fails on the write, as their `pkg add` does. Nothing else needs a new right. A user may read it: it holds nothing secret.
- **Read strictly** (`pkg::publishers::List::parse`), the whole file refused on any fault - and a refused file trusts **no** publisher, never "the entries that did read":
  - the first line exactly `TheTaaJ publishers 1`; every line ended by `\n`, the last too; no `\r`, blank line, comment or trailing space; at most 64 entries, 280 KiB;
  - each other line exactly these 11 words, single spaces: `publisher NAME id ID expires DATE|never added-by WHO key KEY`;
  - `NAME`: 1 to 32 of `a-z 0-9 -`, a letter first;
  - `KEY`: a **hybrid** public key (Ed25519 and ML-DSA-65, 1984 bytes) in lower-case hex - an Ed25519-only key is refused: this trust starts post-quantum;
  - `ID`: the key's id (docs/signatures.md: SHA-256 of `TheTaaJ hybrid key 1`, 0, the key) in lower-case hex, and it must **be** that id - it is the fingerprint people compare;
  - `DATE`: `YYYY-MM-DD`, a real day of 2000-9999 (leap years checked), or `never`;
  - `WHO`: a user's name as K108 allows it (`pkg::developer::valid_user`), `machine` or `taaj-sdk`;
  - sorted by name, each name once, each key once, no two names overlapping (`acme` and `acme-notes`).
- **Not signed**: like `packages/trusted` and `packages/developers`, its protection is who may write `/packages` - who can write it can write `packages/trusted`, which is more. So `added-by` is a **note**, not evidence: whoever writes the file writes it. The record is the audit log (below).
- One file: one RENAME when it changes (`packages/publishers.part`, then in place) - a crash leaves the old list or the new.

## Administration: `pkg publisher`

```text
pkg publisher list
pkg publisher add NAME FILE [--expires YYYY-MM-DD] [--fingerprint ID]
pkg publisher remove NAME
```

- **`add` without `--fingerprint`** reads `FILE`, prints its fingerprint - the full 64-hex id, never shortened - and the line to type once it has been compared with the publisher's own (their site, in person; `taaj-sdk publisher` prints theirs), and **changes nothing** (exit 1, "not added"). With `--fingerprint ID` equal to the file's id it adds the entry, `added-by` the session's `USER` if it is a valid user's name, else `machine`. Refused: a name that is the system's (`system_name`, below - a publisher's packages are named after it); a name whose namespace holds a system package's (`pkg::publishers::reserved_within`: `rust` would hold `rust-late`; and the system's packages installed or in use - its own, left in use when it was removed, excepted); a name that overlaps another publisher's (one is the other and `-` more: `acme` and `acme-notes`); a name or key already there; a key that is, or shares an Ed25519 or ML-DSA half with, any key the system trusts for more (`taaj::signed::system_keys`: `packages/trusted`'s keys and certified keys, the roots, the developers' keys); an Ed25519-only key; an expiry today or earlier; a list that does not read (never written over: mend it by hand).
- **`remove NAME`** takes the entry out and says which packages in use it signed: they are no longer shown (below).
- **`list`** shows each entry - name, fingerprint, expiry, added-by - and whether it is trusted now, or why not.
- **Audited.** The audit log (K113) was written only by init and the registry. The **packages service** - the enforcement point, a system program in `/bin`, signed - is given `audit.out` too (`packages.service`, startup handle 4; `clean-pages` moves to 5), and says each change it sees in the publishers it trusts, whoever made it (`pkg`, or a file copied by hand): `packages: publisher trusted: acme (3f0c...), expires 2028-01-01, added by ann`; `... not trusted: ... - its key expired on ...`; `... no longer trusted: ... - removed`; at its start, each it trusts. Its records begin `packages:`. A record carries no sender tag (the protocol is free text), so the service could write a line that looks like init's: it is one more trusted writer, with the least to gain (it already decides what `/system` shows). Tagging each record with its channel in auditd is Not done. The audit protocol's description (`idl/audit.idl` and what it writes out, abi's comment) says who holds `audit.in` now.

## What a publisher-signed package may be

The packages service and `pkg add` check a package's signature **against the system's keys first**; only if none signed it, against the publishers' keys taken now, with hybrid signatures alone (`packagefile::check_either`). Never the two sets together: a publisher's hybrid key made of a system key's Ed25519 half and its own ML-DSA half would otherwise turn every Ed25519-only system signature into "signed with Ed25519 alone by a key trusted only as hybrid" (and such keys are refused anyway). `packagefile::Trust` and `packagefile::trusted` stay the system's alone, so `pkg update`'s index, `pkg fetch` and `pkg system` never see a publisher's key.

- Signed by a system key: a **system package**, exactly as today.
- Signed by a publisher's key: a **publisher's package**, held to the rules below.

**The rules for package NAME of publisher P**, each refusing the **whole** package (`pkg::publishers`, host-tested; `taaj::signed::publisher_package` for those that need the disk):

1. **Its namespace.** NAME is P, or P and `-` and more (`acme`, `acme-notes`). No two publishers' names overlap (the list refuses it), so a publisher can never name a package as another publisher's; P itself may not be a system name, nor hold one in its namespace. Its paths may be only the directories `bin`, `apps`, `published`, `published/NAME` and below, the file `bin/NAME`, the file `apps/NAME.entry`, and files under `published/NAME/` (its data: a directory no part of the system reads). Never `lib/` (code `imaged` links into other programs), `share/`, `firmware/`, `include/`, `libexec/`, nor another name in `bin/`.
2. **Files and directories only**: no symbolic link. Modes at most `0755`: no set-id or sticky bit, nothing group- or world-writable. (A directory's mode is the first layer's that names it, so `bin` and `apps` keep the system's.)
3. **Its manifest** says only `uses` lines (and `#` and blank lines) - no `swap`, `fullscreen`, `opens`, `carries`, nor what a later manifest learns - at most 2048 bytes less the mark the service puts before it (`pkg::publishers::MANIFEST_MAX`, 2002: `/system`'s GRANTS carries no more than 2048 with the mark), each name in `pkg::packaged::ALLOWED`, at most `USES_MAX`, each once. An empty manifest is allowed (an app that needs no names).
4. **Its menu entry**, if it has one, is read as the display reads it (`gui::apps::parse`; `pkg::publishers::entry_program`, and gui's test `entry_program_is_gui_s` fuzzes the two together: pkg's never takes what gui refuses, and reads the same program and name) but from a **closed set of keys** - `name`, `program`, `icon`, `category`, `terminal` - each once, none empty: a key a later display learns (arguments, a start at log-in) is never one a publisher's entry written today carries, and `open` (a path, not a program) is refused. It must start **its own program** (`program NAME`), and its `name` may not be, case ignored, a system entry's name or program (`gui::apps::BUILTIN`, `OPTIONAL`), nor - the service checks it among the packages in use - the name a system package's entry shows (`pkg::publishers::entry_shown`, every `apps/*.entry` of the system's layers): the menu keeps the first of two entries of one name, and a publisher's "Editor" or "PCOUNTER" must never take the system's place. (The power group's names are refused by the display already.)
5. **Its name is none of the system's** (`taaj::signed::system_name`): `pkg::publishers::RESERVED` (the system's own package names: `libc`, `libc-dev`, `system-list`, `taajui`, ...); a shell built-in (`lineedit::complete::BUILT_IN`); a program the menu's optional entries name (`gui::apps::OPTIONAL`: edit, view, netsurf...); anything in `/` or `/bin`; a system program installed in `/bin` (a record in `var/packages`). A name the disk cannot be asked about is taken as the system's. The service asks this **every round** for the publishers' packages it shows (those places change outside `/packages`, unwatched), and a file an administrator makes in `/` of that name hides the app, said in the log - and it comes back when the file goes (such a refusal is asked again every round, not kept with the package's file).
6. **Its publisher is trusted now**: in the list, not expired, not revoked, no half shared with a system key.

**Among the packages in use** (the service's `tree`, and `pkg add`):

- **The system first.** The service lays the system's packages first, then the publishers' (each group in name order), so a path both have is always a clash the publisher's package **loses**. Two publishers' packages cannot clash: their paths are under their own unique names.
- **A system package's need is never met by a publisher's package.** A publisher's package whose name a system package in use needs is left out (and the system package then waits for its need, as any). `pkg add` and `pkg remove` check the system's packages' needs among the system's alone (`needs_met`, the packages being added counted); `pkg update` and `pkg fetch` choose what to fetch from the list less the publishers' packages (`system_only`). Which packages are a publisher's, `pkg` reads from each package's signature block - the key id it claims, unchecked, against the list (`claimed_publisher`): a package that claims a publisher's key and does not check is shown by no one either way.
- **Continuity** (Android's rule, `pkg add`): a name in use, or kept by an update for `pkg rollback`, is replaced only by a package signed by **the same key**, and for a publisher's never by an **older version**. A publisher's package never replaces a system package nor another publisher's (`pkg remove` first is the explicit way). **A system package always replaces a publisher's of its name**, said by `pkg add`; `pkg update` fetches the index's package for every name a publisher's package holds, whatever the versions: a publisher cannot block a system package or update by taking its name first (namespacing and `reserved_within` make that rare).
- `pkg add` says who published what, and what it asks for: `pkg: acme-notes 1.0.0 is published by acme (3f0c...); it asks for files, windows`.

## Whose session: no disk for a publisher's app outside a user's own

An administrator's session and the machine's shell hold `files` as the whole disk to write: a publisher's app given `files` there could write `packages/trusted` and take the machine. So a publisher's program is **cut by the session it starts in**:

- in a **user's own session** it gets its manifest's names, cut to the session's, as any package's program;
- **anywhere else** - an administrator's session, the machine's shell, init - only `pkg::publishers::OUTSIDE_USER`: `audio`, `net`. Nothing that reaches the disk (`files`, `files.look`, `dev`, `proc`, `packages`), starts programs (`init`), or reaches other users' temporary files: an administrator's `tmp` is the whole tmp service, every user's `home/NAME` in it (K108), so `tmp` and `tmp.look` are not kept either.
- **`windows` outside a user's session only through a door marked a third party's.** The display's input method (K234) sees every key typed to the window with the focus and types into it, an administrator's terminal too; any window could ask to be it. So: init's shell - the one shell that makes a program its own door to the display - gives a publisher's app `windows` through a door with `gui::protocol::PERMIT_THIRD_PARTY`, and the display refuses `InputMethod` to that door's windows. The mark is kept on each window (and its popups and dialogs, door or no door) for its whole life, not only on the door - a program that lets go of its door keeps windows the display once knew as its - and such a window is not kept across a display's restart (K204), so it never comes back unmarked. Outside a user's session, where no such door can be made (another shell, `taaj::start`, `posix_spawn`, the display's table full), no `windows`. (In a user's own session the app gets that session's `windows`, as every program there: see Not done.) A display before the bit refuses the door whole: the app opens no window, never an unmarked one. What `windows` still gives is the user's to hand over: the file chooser (the user picks the file - from the machine's shell, the machine's chooser, which sees the whole disk), a file dropped on it. The display's settings (layout, reader, sticky keys) and the desktop's picture it may not change.
- **`audio`** plays and records (K48): an app kept to `OUTSIDE_USER` can still hear the room when a microphone is there, as any program given `audio` can. A per-app microphone permission is Not done.
- **Never `with files`, `with programs` or `with readonly`**: the shell refuses those grants to a program whose /system GRANTS carries a publisher's mark - they give the disk whole, whatever the manifest says, and an app's own instructions could ask for them. It refuses too when GRANTS cannot be read at all (a publisher's file "not found" after its end) - but not when it is missing, which is a system package's manifest too long to carry (a publisher's always fits).

**Whose session it is, the file service says** (`taaj::signed::session_user`): ACCESS with the number `ACCESS_VIEW`, asked of the starter's own channel, answers whether the file service keeps a user's view with it (K108: a log-in opens it, `open::VIEW`) and that view's home. The session cannot make that answer up. It was guessed before from a listing of `/home` (one home listed: that user's): a whole disk with one user - the first, an administrator - lists one home too, and was taken for that user's session. A file service that does not know the number answers one byte, which is taken for "no view": outside a user's session. K106's developer programs use the same function, and get the same fix.

**How a starter knows**: the packages service puts a first line `published-by P` before a publisher's manifest in `taaj:grants`. `taaj::signed::package_names` reads it as `Packaged::Published(uses, P)`, and the three starters - the shell, `taaj::start`, libc's `posix_spawn` (and its image cache's path, `signed_lookup`) - call `taaj::signed::published_names(files, uses)`. An **older** shell or libc (before this change) does not know the line: `servicefile::manifest` refuses it ("not a line a manifest has"), so it starts the program with **no names** - fail closed. The shell says `[shell] NAME: /system/bin/NAME, signed by its package, published by P; given windows` (from init's shell, with its door).

Every file of a layer carries the manifest, so `/system/published/NAME/x` started by its path runs with the same names as `bin/NAME` - never more; a publisher's data is its own code's to run.

## Revocation, expiry, removal - at install and at start

- **Expiry**: `expires DATE` - the key is refused from 00:00 UTC that day, by the machine's clock (`taaj::realtime_ns`). A clock before 2026-01-01 is one never set: then a key **with** an expiry is not taken; one with `never` is.
- **Revoked**: a publisher's key whose id the root-signed `packages/revoked` names is refused - on every machine that has installed that list: updates do not carry it yet (Not done), and `snap rollback` can bring back an older one; a revoked list that is there and does not check leaves no publisher taken, as it leaves no certified key.
- **At install**: `pkg add` refuses a package no taken key signed, saying why.
- **At start**: the shell starts a `/system` program only from what the service shows, and asks it for the program's grants at every start. The service:
  - reads the system's keys and the publishers' list **every round** - at each change in `/packages` (watched) and every 30 s - and when what it trusts has changed (a digest of the keys and the publishers taken), **checks every package again**, forgets the packages it had refused, and lays the tree again even if no file changed - from the last list read if `packages/active` cannot be read that round. Before this, a package whose file had not changed was not checked again, so a key taken out of `packages/trusted` left its packages shown: fixed with this;
  - wakes at the earliest expiry among the publishers whose packages it shows, and lays the tree again without them;
  - between, answers `stat`, metadata, a read, a link, `taaj:grants` and a hold for a file of a layer whose publisher's key has expired with "not found", so a start in the moment before it wakes is refused too. A directory listing (and a file's change stamp) may show the name until it wakes.
- **A removed publisher's apps** (`pkg publisher remove`, or its entry expired or revoked): at the next round (the watch sees the list's RENAME at once; at most 30 s if a watch event was lost):
  - their packages are no longer shown: they cannot be started (no `/system/bin/NAME`) from the shell, the menu (their entries are gone) or `posix_spawn`, and get no names;
  - a program of theirs **already running keeps the names it was given** until it ends: capabilities handed over are not taken back (Not done: ending them);
  - their package files stay in `/packages` and their lines in `packages/active`: `pkg list` shows them (each publisher's package marked `[published by P]`: its summary is the publisher's own words), the service's log says `NAME VERSION: not used: signed by a key not trusted`; adding the publisher again shows them again; `pkg remove NAME` takes them away for good.

## The SDK

- **`taaj-sdk publisher [--name NAME] [--key SEED]`**: the developer key (made if there is none, as `sign`'s) as a publisher's key: its public file, its fingerprint, and what an administrator types - `pkg publisher add NAME FILE --fingerprint ID`, then `pkg add NAME-VERSION.pkg` - and that apps are named NAME or NAME-....
- **`taaj-sdk run`**: on its copy of the image it no longer writes `packages/trusted/dev-ID.pub`. It adds the developer's key to `packages/publishers` as publisher **NAME, the app's own name** (so the app is in its publisher's namespace), `added-by taaj-sdk`, through `pkgtool publisher add` (the one implementation of the format), puts the package in `packages/active` as before, and boots. The app is then a publisher's package on the copy exactly as on a real machine. The runner's shell is the machine's (init's), so the app gets only `OUTSIDE_USER`'s names there, and `windows` through its own marked door: no `files` (what a real administrator's session would give it too); an app that needs `files` is tried in a user's session (Not done in `run`: an image with a user).
- **`taaj-sdk sign [--publisher NAME]`** reads the package back with `pkgtool show --publisher NAME=PUB` (NAME the app's own by default, as `run` names it): signed by that key alone, hybrid, and within rules 1-4; `package` stages only `bin/NAME` and `apps/NAME.entry`. `share/reserved` also holds `pkg::publishers::RESERVED`.
- **An existing machine trusts a developer** by an administrator's `pkg publisher add NAME FILE --fingerprint ID`, then `pkg add`. An image offline: `pkgtool publisher add LIST NAME PUB [--expires DATE] [--added-by WHO]` on a copy of its `packages/publishers` (tfstool `get`/`put`).
- `docs/sdk.md`'s "Packages, keys and trust" becomes "Trusting your key": the publisher key, the fingerprint, what an administrator types, what the app may ask and where, expiry and removal. Never put a developer's key in `packages/trusted`.

## The threat model

**A malicious publisher** (its key trusted by an administrator, its packages installed):
- signs a `/bin/signed`, a repository index, a system update, a certificate: none is checked against publishers' keys (`trusted`, `release_trusted`, `packagefile::trusted` do not read the list);
- names its package `libc`, `ls`, `edit`, `mnt`, `system-list`, or another publisher's `zeta-photos`: refused (rules 1, 5);
- puts `lib/libc.so`, `lib/libnew.so`, `share/wallpapers/x.png`, `firmware/...`, `bin/ls`, a link, a set-id file: refused (rules 1-2);
- asks for `mnt`, `keyring.admin`, `settings.admin`, `disk`, or `fullscreen`, `carries build-code`: refused (rule 3);
- registers a key that shares a half with the system's (to break its Ed25519 signatures): refused at `add`, and not taken if written by hand;
- ships a file a system package also has, or a name a future system package takes: the system's wins, always;
- ships an entry that starts `mnt`, opens a path, is named "Editor" or "Terminal", or carries a key a later display learns: refused (rule 4);
- waits for an administrator to run its app, to reach the disk: outside a user's session it gets no disk and cannot start programs (above);
- satisfies a system package's need with its own code: refused;
- replaces another publisher's app: refused by continuity at `pkg add`; the service cannot tell who signed a version no longer on the list, so a hand-edited `packages/active` is an administrator's own doing;
- a copy of its program made elsewhere (`cp /system/bin/acme-x /bin`, by someone who may write there) is an unsigned program, started with no names - but a file outside `/bin` and `/system` is started, as on Unix, with the starter's names: an administrator who copies an app out and runs it runs it as themselves;
- entry names that only look alike ("Terrninal"), or two publishers' entries of one name (the first in name order shown): the check is exact, case ignored;
- what remains: its own program, run by a user who chose to, in that user's session, with the names it asked for from `ALLOWED` - `files` (that user's files, the system read-only), `net`, `windows`, `tmp` (that user's own, a view of the tmp service). That is the power of any app the user runs; a per-app sandbox is not in this step.

**A stolen publisher key**: the thief signs new versions of that publisher's apps, within the same rules and ceiling. An administrator removes the entry (`pkg publisher remove`): the machine stops showing its packages at once. The vendor can revoke it wherever its root is trusted (`packages/revoked`). An expiry bounds how long a forgotten key stays trusted; it is **not** a defence against theft - the clock can be set back by whoever sets it, and network time is not authenticated (`timesync`, SNTP: a network attacker can move it) - theft is answered by removal and revocation. The continuity and no-downgrade rules stop a thief of **another** key from replacing the app, and the stolen key from bringing back an older version through `pkg add`.

**A user who is not an administrator**: cannot write `/packages` (K108's view), so cannot add a publisher or a package, nor change `packages/active`; `pkg publisher add` fails on the write.

**Downgrade, replay, mixed versions**:
- **An OS without publishers** does not read `packages/publishers`: a publisher's package there is "signed by a key not trusted" - not shown, no names. No escalation: the file is inert where it is not understood.
- **An older shell or libc with a newer service** (a half-updated machine): the `published-by` mark is a line they refuse - no names.
- **A newer list format** (`TheTaaJ publishers 2`) on this OS: the file is refused whole, no publisher taken.
- **An old app version replayed**: refused by `pkg add`. But **rollbacks** bring back older versions without it: `pkg rollback`, pkgboot's automatic one (a start that never came up, J102) and `snap rollback` restore a set as it was, with its publishers' packages' versions (and `snap rollback` the publishers' list and the root's revoked list of that day - a publisher removed since comes back). Not done: a per-name version floor the service enforces; after a rollback, check `pkg publisher list` and `pkg list`.
- **An old list replayed**: not signed, only an administrator can write it; the snapshot case above.
- **Ed25519 alone**: refused as a publisher's key and as a publisher's signature, whatever `packages/policy` says.

## Compared with others

| | Android | Apple: Developer ID, notarization | Windows: Authenticode, SAC, MSIX | TheTaaJ publishers |
|---|---|---|---|---|
| Who vouches for a key | nobody: self-signed; Play signs for its store | Apple issues the certificate | a public CA (EV for reputation) | the machine's administrator, by the fingerprint |
| A third party's ceiling | normal and runtime permissions; `signature`/`privileged` only for the platform's key | entitlements; restricted ones need Apple's profile | none by signature (WDAC policy can) | `pkg::packaged::ALLOWED`, nothing that administers |
| Run by an administrator | apps are never elevated | not elevated; root needs a helper and consent | UAC: elevation asked, never inherited | never the administrator's disk: `OUTSIDE_USER` only |
| System paths and names | own package name and directories | own bundle; SIP protects the system | MSIX: package identity, its own install directory | its publisher's namespace; the system wins every clash |
| Libraries | APK's own | library validation: same team only | any | `/system/lib` only (imaged), the system's alone |
| Updates | same key (continuity), rotation by proof (v3) | same Team ID | MSIX: same publisher | same key, never older (at `pkg add`) |
| Revocation | Play Protect; no key revocation | certificate and notarization ticket revoked (online) | CRL/OCSP; SAC's cloud verdict | administrator's removal; the root's revoked list |
| Expiry | long-lived, not enforced at run | certificate expiry, signatures timestamped | certificate expiry, signatures timestamped | enforced at install and at each start; no timestamps |
| Per-app data | private storage | container | MSIX's app data | none yet (`published/NAME` is read-only data) |
| Scanning | Play Protect | notarization | SmartScreen, SAC | none |

**Adopted**: an administrator's explicit trust with the full fingerprint compared out of band (SSH's first use, WDAC's publisher rules); a fixed ceiling for third parties with the platform's names out of reach (Android's signature permissions, Apple's restricted entitlements); never elevated by who runs it (Android, Apple, UAC's "not inherited"); a namespace per publisher and per app, the system always first (Android's package names, MSIX's identity); libraries from the system alone (Apple's library validation, by imaged's rule); signature continuity and no downgrade (Android's); revocation both local and by the vendor's root (CRLs); expiry enforced; post-quantum hybrid keys from the start.

**Not adopted, and why**:
- **A certificate authority** (Apple's Developer ID, Authenticode's CAs): TheTaaJ has a root (k106-release-1) but no process to vet publishers. A publisher certificate signed by the root (`TheTaaJ publisher 1`), trusted wherever the root is, is the natural next step.
- **Timestamped signatures**: there is no trusted time service, and an expired key's "old" signature could be made today by a thief. So an expired key's apps stop - stricter; the administrator renews the entry (remove, add with a later date).
- **Notarization and reputation** (Apple's, SmartScreen, SAC): no such service; TheTaaJ asks nothing of the network to start a program.
- **Key rotation by proof** (APK v3): a publisher with a new key is a new entry; its apps move by `pkg remove` and `pkg add`.
- **Runtime permission prompts and a per-app sandbox** (Android's, Apple's containers, MSIX's app data): an app with `files` reaches its user's files. Later: a `files.app` name, the app's own directory in the user's home.

## Where the code goes

- **`pkg::publishers`** (new; host-tested, fuzzed like `gui::pack`): the list (`List::parse`, `text`, `add`, `remove`), `Publisher` (`taken`, `deadline`), dates, `Revoked`, `NotTaken`, `confine` and `in_namespace` (rules 1-2), `manifest_ok` (rule 3's lines), `entry_program`/`entry_ok` (rule 4), `RESERVED`, the GRANTS mark (`MARK`, `published_by`), `OUTSIDE_USER`/`outside_user`, `shares_half`.
- **`taaj::signed`**: `publishers(files, root, now)`, `system_keys`, `system_name` (rule 5), `publisher_package` (rules 1-5), `published_names`; `Packaged::Published`.
- **`common/packagefile.rs`**: `check_either` (system first, then publishers, hybrid), `Signer`, `entry_bytes`; `Trust` stays the system's.
- **`packages.rs`** (the service): keys every round, a change checks again; publishers' packages checked and marked, laid after the system's; a system package's need not met by one; a deadline per layer (`Shown`), the wake; the audit lines.
- **`pkg.rs`**: `pkg publisher list|add|remove`; `add` with `check_either`, `publisher_add` (continuity, no downgrade, needs), what it asks for.
- **The starters**: `shell.rs`, `start.rs`, libc's `spawn.rs` - `Published` cut by `published_names`.
- **The file service** (`fileserver`): `protocol::ACCESS_VIEW`, answered in `Nodes` with the view's home; `Files::view_home` asks it.
- **`tools/pkgtool`**: `publisher add|remove|list`, `show --publisher NAME=PUB`.
- **`sdk/`**: `taaj-sdk publisher`; `run` and `sign` through the publishers' rules; `make-sdk.py` puts `RESERVED` in `share/reserved`.
- **`user/services/packages.service`**: `grant audit.out send` before `clean-pages`.
- **`signcheck`**: `signcheck publishers`.

## Tests

- **Host**: `fileserver`'s view test asks ACCESS_VIEW of a view, of the root and with a name. `cd pkg && cargo test` (coverage floor 99 kept) - the list's round trip and every refusal of `parse`; the fuzz test (random and mutated lists: never a panic, whatever is taken writes back byte for byte, every publisher whole); dates (leap years, every day round 2000 and 2100 read back); `taken` (the clock known and not, expiry exactly at midnight, revoked, the list unreadable); `confine` (every allowed path, each refused kind, the namespace); `manifest_ok`; the mark; `outside_user`; `shares_half`. `gui`'s `entry_program_is_gui_s` fuzzes pkg's entry reading against the display's.
- **Boots** (`signcheck64-test`, a new boot on a copy of its disk, the host putting publishers' packages on it, and one home, `home/ann`, no one is logged in to):
  - `signcheck publishers`: a publisher's key is not among `trusted`'s nor `release_trusted`'s; the mark; the cut outside a user's session; the file service says the machine's shell is no user's view, with one home on the disk;
  - the service refuses, put in `packages/active` by hand (no `pkg` to stop them first): a package of publisher `acme` named `ls`, one with `lib/`, one asking `mnt`, one whose entry starts another program, one named `zeta-x` (another's namespace), and one whose publisher's key expired;
  - `pkg publisher add acme /acme.pub` shows the fingerprint and adds nothing; with `--fingerprint` it adds; `pkg add` of `acme-cat` (cat's bytes, `uses files` and `uses windows`): in use; run from the machine's shell it gets `windows` alone - it cannot read `/welcome`; `pkg add` of acme's `ls`-named package and of one asking `mnt`: refused; `pkg publisher remove acme`: `acme-cat` is no longer there.
  - `make sdk-test`: `run` through the publishers' list, the app started and its window open; `packages/trusted` of the copy unchanged.
  - `boot64-test`: the packages service's new handle and audit lines.
  - The users and login boots: administration goes through the file service's view, which this does not change; the user-session half of the cut (a publisher's app gets `files` in a user's session) is the same `session_user` rule K106's developer programs use, boot-tested by `devkeys64-test`.

## Not done

- A publisher certificate from the release root; `pkg update` from a publisher's own repository.
- Ending an app's running programs when its publisher is removed.
- A per-app sandbox and data directory; per-publisher name sets (as `USER.names` for developers); key rotation by proof.
- A per-name version floor through rollbacks (`pkg rollback`, pkgboot, `snap rollback`); the revoked list carried by updates.
- The audit log's records tagged by the channel they came on.
- A third party's windows kept across a display's restart (they go with it today); a read-only chooser for them.
- The input method in a user's session: any program there, a publisher's app too, may be it (as today for every program a user runs), and the display does not keep it to its own session's windows (`toggle_input_method` takes the focused window, whoever's): for the desktop lane.
- A boot with one administrator logged in (the one-home case is booted as the machine's shell on a disk with one home; the answer is the file service's either way).
- Saying on the audit log, or in `pkg list`, that an automatic rollback (pkgboot, J102) brought back an older version of a publisher's app.
- `taaj-sdk run` in a user's session (an image with a user), so an app's `files` can be tried there.
- AArch64's signcheck boot.

## Review

- **Round 1** (an independent reviewer, the design and the code it builds on; adversarial): 4 blocking, 10 should-fix, 6 nits.
  - Blocking, all taken: (1) **an escalation** - a publisher's app started by an administrator or the machine's shell would get `files` as the whole disk, write `packages/trusted` and take the machine: now cut to `OUTSIDE_USER` outside a user's session, through a GRANTS mark older starters refuse; (2) the plan to give `packagefile::Trust` the publishers' keys would have let a publisher sign a repository index (and freeze updates by its sequence): the system's trust stays its own, publishers checked apart; (3) a publisher's hybrid key sharing the system's Ed25519 half would have broken every Ed25519 system signature when checked in one set: checked apart, and such keys refused; (4) a publisher's entry named "Editor" would have pushed the system's out of the menu: its name held against the system's entries.
  - Should-fix, taken: squatting and impersonation - packages named in their publisher's namespace, the publisher's name held to rule 5; a system package always replaces a publisher's of its name; a system package's need never met by a publisher's; a closed set of entry keys; every file carrying the grants (stated); the expiry checked on every path request, the refused packages forgotten when the keys change, rule 5 asked every round; the audit writer's forgery (stated, tagging Not done); rollbacks (stated, Not done); rule 3 (empty allowed, `uses` only, 2048 bytes); `added-by` a note, and `pkg add` saying what the app asks for.
  - Nits, taken: layers in name order today; network time; `/tmp` shared; a root file hiding an app, said; directory modes; the comparison (UAC and not-elevated apps, MSIX identity, library validation, per-app data).
- **Round 2** (a new independent reviewer, the revised design and the code; adversarial): 1 blocking, 5 should-fix, 7 nits.
  - Blocking, taken: (1) **the same escalation by another way** - "a user's session" was told by counting the homes `/home` lists, and a machine whose one user is its administrator lists one home in the administrator's session: now the file service is asked whose view the channel is (`ACCESS_VIEW`), never guessed; K106's developer programs had the same flaw, fixed with it.
  - Should-fix, taken: (2) two publishers' names overlapping (`acme`, `acme-notes`) - refused in the list and at `add`; (3) a publisher squatting a system package's name (`rust` publishing `rust-late`) to hold back updates and meet a system package's need - `rust-late` reserved and a test holding `RESERVED` to the Makefile's packages, a publisher whose namespace holds a system package refused, `update` fetching over a publisher's package whatever the versions, needs checked among the system's packages alone; (4) `tmp` outside a user's session is every user's temporary files - dropped from `OUTSIDE_USER`; (5) a publisher's entry named as a system package's entry (not only the built-in ones) - left out by the service; (9) a manifest of 2048 bytes pushed past GRANTS by the mark - capped at 2002.
  - Nits, taken: the vendor's revocation reaches only machines with its list (said); `pkg list` marks publishers' packages; automatic rollbacks (Not done, listed); a hidden app not coming back when the root file goes (fixed); `RESERVED`'s comment; `taaj-sdk sign --publisher`; `pkg add`'s needs check counting the packages added with it (done by the system-only check).
- **Round 3** (a new independent reviewer, the code against the design; adversarial): 1 blocking, 1 should-fix, 7 nits.
  - Blocking, taken: (1) `windows` outside a user's session let a publisher's app become the input method and type into an administrator's terminal - `windows` left out of `OUTSIDE_USER`, given only through init's shell's door marked `PERMIT_THIRD_PARTY`, whose windows the display refuses as the input method.
  - Should-fix, taken: (3) `Files::view_home` dropped the home's last byte (the payload is `reply[1..=n]`): `session_user` said `an` for `ann`, and K106's developer programs would have been refused in every user's session.
  - Nits, taken: a manifest marked twice is unsigned; `pkg` counts as the system's only packages whose claimed key is a system key (a removed publisher's package was counted as the system's); `notes` reserved; `MANIFEST_MAX` stated right (2002); a doc comment put back; look-alike entry names and a copied program stated in the threat model.
- **Round 4** (a new independent reviewer; adversarial): 1 blocking, 1 should-fix, 4 nits.
  - Blocking, taken: (1) the third-party mark lived on the door only - a program that let go of its door, or a display restart, left its windows unmarked, free to be the input method: the mark is now the window's own (popups inherit it), and such windows are not kept across a restart.
  - Should-fix, taken: (2) `with files`, `with programs` and `with readonly` gave a publisher's app the disk whole - refused for a program /system marks as a publisher's.
  - Nits: the runner's wording (fixed); the machine's chooser and drops reach the disk by the user's choice (stated); `audio` records (stated, Not done: a microphone permission); the shell asks its look channel whose session it is - the same view as its files in every session (said in the code).
- **Round 5** (a new independent reviewer; adversarial): 1 blocking, 1 should-fix, 4 nits.
  - Blocking, taken: (1) a dialog asked by a marked window after its door was let go came unmarked (the mark was taken from the door alone in `open`): a dialog now takes its parent window's mark.
  - Should-fix, taken: (2) when the keys trusted changed but no package file did, the tree was not laid again (a renewed publisher's apps stayed "not found" from the old date): a change of the keys lays it again.
  - Nits, taken: the shell refuses `with files` too when /system cannot say whose a program is; a listing and a stamp until the wake (stated); dialogs named in the mark's rule; the no-door rule said to be outside a user's session.
- **Round 6** (a new independent reviewer; adversarial): no blocking, 1 should-fix, 3 nits.
  - Should-fix, taken: (1) a change of the keys was lost when `packages/active` could not be read that round (a removed publisher's apps stayed shown until it could): the change is kept until a tree is laid, and the packages are checked again from the last list read.
  - Nits: a third party's window may not change the display's settings (taken); the expiry wake now comes from the tree's own layers (taken); the `with files` check resolves the name itself, and a name appearing in /system between that and the start would be missed - it needs an administrator typing `with files` at that moment (stated here, not changed).
- **Round 7** (a new independent reviewer; adversarial): **clean** - no blocking, no should-fix; 2 nits, both taken: the wake's ticks from `abi::TICKS_PER_SECOND`; a third party's window may not set the desktop's picture.

The code's own review (three rounds of independent code review of the diff, the last clean) is in the journal's Bugs section.
