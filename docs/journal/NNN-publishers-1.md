# publishers-1: publishers' keys - a key that signs third-party apps, and nothing else

*Journal entry · MaK-WSL, 2027-01-01 (the user: "do the publishers' key list for the SDK"). On `sdk-1` (4bba02bf4), unmerged. K106 is TheJat-WSL's item; this builds on its code and changes none of its rules for the system's own programs. The design: `docs/design/publishers.md`, reviewed by independent reviewers in seven rounds, all adversarial, the last clean. TheTaaJ:
- `pkg/src/publishers.rs` (new) and its tests: the list, the rules, the names reserved, the mark.
- `user/src/signed.rs`: `publishers`, `system_keys`, `system_name`, `publisher_package`, `published_names`, `Packaged::Published`; `session_user` asks the file service.
- `user/src/bin/packages.rs` (the /system service), `user/src/bin/pkg.rs` (`pkg publisher`, `pkg add`'s rules), `user/src/bin/common/packagefile.rs`, `user/src/bin/shell.rs`, `user/src/start.rs`, `libc/src/spawn.rs`, `user/src/bin/signcheck.rs`, `user/src/bin/display.rs`, `user/src/files.rs`.
- `fileserver` (`protocol::ACCESS_VIEW`), `gui` (`PERMIT_THIRD_PARTY`, the entry cross-check), `pkg/src/signature.rs` (`claimed_id`).
- `idl/window.idl`, `idl/audit.idl` and what they write out; `user/services/packages.service`, `auditd.service`, `signcheck.manifest`.
- `tools/pkgtool` (`publisher`, `show --publisher`), `sdk/taaj-sdk` (`publisher`, `run`, `sign --publisher`), `sdk/make-sdk.py`, `sdk/sdk-test.sh`, the Makefile's `signcheck64-test`.
- `docs/sdk.md` ("Trusting your key"), `docs/items/era-18.md` (K106's row), `docs/who-does-what.md`.

TheKernel: `kernel64/scripts/signcheck-test.sh` (the publishers' boot), `abi/src/lib.rs` (the audit log's comment).*

## Why

A key in `/packages/trusted` signs everything the machine trusts: the packages at `/system`, the list of the system's programs (`/bin/signed`, which gives `mnt` and `keyring.admin`), a repository's index. So the SDK (sdk-1) could trust an app developer's key only on a throwaway copy of its image, and `docs/sdk.md` told people not to trust anyone's key on a machine they cared about. A publisher's key is one an administrator trusts for third-party apps alone.

## What changed

- **The list**, `/packages/publishers`: `TheTaaJ publishers 1`, then `publisher NAME id ID expires DATE|never added-by WHO key KEY` a line - hybrid keys only, the id checked against the key, sorted, no two names overlapping, at most 64; read strictly, a fault trusting no one (`pkg::publishers::List`). Not signed: who may write `/packages` may write `packages/trusted`, which is more.
- **`pkg publisher list|add|remove`**: `add` shows the key's full fingerprint and adds nothing until `--fingerprint ID` is typed back; it refuses a system name, a name whose namespace holds a system package (`rust` would hold `rust-late`), a name overlapping another publisher's, a key the system trusts for more or sharing a half with one, an Ed25519-only key, a past expiry. `remove` says which packages in use go.
- **Signatures**: the system's keys first, then the publishers' taken now, hybrid only - never the two sets together (`packagefile::check_either`); `/bin/signed`, indexes and system updates never see a publisher's key.
- **A publisher's package** (`taaj::signed::publisher_package`, in `pkg add` and the packages service): named as its publisher or `PUBLISHER-...`; files only in `bin/NAME`, `apps/NAME.entry`, `published/NAME/`; no links, no set-id or writable modes; a manifest of `uses` lines only, each in `ALLOWED`, at most 2002 bytes; a menu entry of closed keys that starts its own program and shows no system entry's name; no system name (`RESERVED`, the shell's built-ins, the menu's optional programs, `/`, `/bin`, `var/packages`).
- **Among the packages in use**: the system's laid first, so every clash is the publisher's loss; a system package's need is never met by a publisher's; a system package always replaces a publisher's of its name (`pkg add`, `pkg update` whatever the versions); a publisher's package is replaced only by the same key's, never older.
- **The packages service**: reads the keys and the list every round; a change checks every package again and lays the tree again (from the last list read, if `packages/active` cannot be read then); wakes at the first publisher's key's end, and answers its files "not found" from that moment; marks a publisher's manifest in GRANTS with a first line `published-by NAME`, which older starters refuse; says each publisher trusted or no longer on the audit log (`audit.out`, startup handle 4; `clean-pages` is 5).
- **Whose session**: a publisher's app gets its names in a user's own session; anywhere else only `audio` and `net`, and `windows` only from init's shell through a program door marked `PERMIT_THIRD_PARTY`, whose windows (their dialogs and popups too, door or no door) may not be the input method, change the display's settings or set the desktop's picture. Whose session a channel is, the file service now says (`ACCESS` with `ACCESS_VIEW`, `Files::view_home`): it was guessed from how many homes `/home` listed, and a machine whose one user is its administrator listed one. The shell never starts a publisher's app `with files`, `with programs` or `with readonly`.
- **`pkgtool publisher add|remove|list LIST ...`** and **`pkgtool show PKG --publisher NAME=PUB`**; **`taaj-sdk publisher`** prints the fingerprint and what an administrator types; **`taaj-sdk run`** trusts the developer's key on its copy as publisher NAME (the app's name) through `pkgtool publisher add`, never in `packages/trusted`; **`taaj-sdk sign`** checks the package as a publisher's; `share/reserved` holds `RESERVED`.

## Not done

- A publisher certificate from the release root; `pkg update` from a publisher's repository; key rotation by proof.
- Ending a removed publisher's running programs; a per-app sandbox, data directory and microphone permission.
- A version floor through rollbacks (`pkg rollback`, pkgboot's, `snap rollback`); the revoked list carried by updates.
- The audit log's records tagged by channel; a third party's windows kept across a display restart; a read-only chooser for them.
- The input method in a user's session: any program there may be it, and the display does not keep it to its own session's windows (for the desktop lane).
- `taaj-sdk run` in a user's session; AArch64's signcheck boot.

## Bugs

Found by the design's seven review rounds (each item: the evidence is the reviewer's trace through the code, the fix is in this branch, the proof is the next round's check of it and the tests below).

1. **`session_user` took a whole disk for a user's session** (round 2, blocking). Evidence: it counted the homes `/home` lists; a machine whose only user is its first, an administrator, lists one in the administrator's session - whose `files` is the whole disk. K106's developer programs used the same test. Cause: a guess from what the session sees. Fix: the file service says (`ACCESS_VIEW`: whether it keeps a view with the channel, and its home). Proof: fileserver's view test; the signcheck boot on a disk with one home (`signcheck publishers`: "the machine's shell is no user's session"; acme-cat given `windows` alone).
2. **`Files::view_home` dropped the home's last byte** (round 3). Cause: the payload is `reply[1..=n]`, read as `reply[3..n]`. Fix: `reply[3..=n]`. Would have refused K106's developer programs in every user's session.
3. **`windows` let a publisher's app be the input method** (round 3, blocking), and the door's mark did not follow a window whose program let go of its door, or a dialog asked after (rounds 4 and 5, blocking): it could read and type an administrator's keys. Fix: `windows` outside a user's session only through a marked door; the mark on each window, its dialogs and popups; such windows not kept across a display restart.
4. **Publishers squatting system names and each other's** (round 2): `acme-notes` could publish over acme; `rust` could publish `rust-late` and hold back its update. Fix: no overlapping names; `reserved_within` and the system's packages at `add`; `rust-late` and `notes` reserved, with a test holding `RESERVED` to the Makefile's packages; `update` and the needs checks over the system's packages alone.
5. **`tmp` outside a user's session** (round 2): an administrator's is every user's temporary files. Dropped.
6. **A 2048-byte manifest lost its names** (round 2): the mark pushed it past what GRANTS carries. Capped at 2002.
7. **A change of the keys did not lay the tree again** (rounds 5 and 6): with no package file changed, a renewed publisher's apps stayed "not found" from the old date; with the list unreadable, a removed publisher's stayed shown. Fix: a change of the keys lays the tree again, from the last list read if need be.
8. **`with files` gave a publisher's app the disk** (round 4). Refused, and when /system cannot say whose a program is.
9. **A key taken out of `packages/trusted` left its packages shown** (round 1; before this branch too): the service checked a package again only when its file changed. Fix: a change of the keys checks every package again.

10. **A file service's restart would have emptied /system** (the code review of the diff). Evidence: the key reads take a failure for no key; keys read then differ from the last, so every package was checked again against none, and the new fallback to the last list laid an empty tree. Cause: a change of the keys trusted, and keys not read, looked the same. Fix: the round is skipped unless the file service answers before and after the keys are read - any answer, "not found" too (the second code review: a disk with no `/packages` kept its old tree for good), and the last list is used only while it still answers. Proof: the trace in the review; the boots below restart nothing, so this one is held by reading.
11. **A publisher added hashed every system package again** (the code review): one digest covered both key sets. Fix: two digests - a change of the publishers' alone checks the publishers' packages again and those refused.
12. **The boot's refusals proved nothing** (the code review): every bad package was already refused as unsigned before acme was trusted, and a line anchored at its end never matched the serial log's `\r`. Fix: the refusals looked for as acme's, between acme trusted and the refused step, anywhere in a line (the second review: the service says them while the typer echoes); the line's end allows the `\r`.
13. **`with files` refused a system program whose manifest is too long for GRANTS** (the second code review): the refusal took any failure to read GRANTS for a possible publisher's. A publisher's always fits; no GRANTS at all starts as before.
14. **`pkg publisher remove` named the wrong packages** (the second code review): it matched by the signer checked now, so an expired publisher's packages went unnamed and its refused ones were named as shown. Now by the key id their signatures claim, said as "its packages in use".

15. **The SDK's C sample was named as a system package** (`make sdk-test`): `samples/notes` built the app `notes`, and TheTaaJ has a package `notes` (its menu entry, k275-capi-1); with the system's package names in `share/reserved`, `taaj-sdk build` refused it - as it should: installed, it would have lost every clash. Fix: the sample's app is `jotter` (its directory and `notes.c` unchanged).
16. **servicefile's test held the packages service's clean-pages at handle 4** (`make coverage`): `audit.out` is 4 now, clean-pages 5. The test says so, and that audit.out is granted on no condition (else clean-pages would move).

Smaller ones, fixed: a system package's entry name taken by a publisher's entry (round 2); an app hidden by a root file not coming back when the file went (round 2); a manifest marked twice (round 3); a removed publisher's package counted as the system's in `pkg` (round 3); display settings and the desktop's picture (rounds 6, 7); a list that cannot be read audited each publisher as removed; `pkg add`'s advice for a package kept by an update (`pkg confirm`, not `pkg remove`); the shell said `windows` given when no door could be made (the code review).
17. **A refused package's refusal was said again at every change of keys or policy** (found on 2027-01-02 by mak-hand-1's packages64-test: "broken's refusal was said 2 times"). *Cause:* this branch emptied the packages service's refused list whenever the publisher keys or the policy changed, so every refusal was logged again; packages64-test had not been run on this branch. *Fix* (`user/src/bin/packages.rs`, mak-hand-1's b617dafcd taken here): a refusal is said again only if its reason is new. *Proof:* packages64-test passes on mak-hand-1; it is to run on this branch alone in the batch test.

## Tests

All on MaK-WSL (KVM), each boot alone under the test lock, on this branch's tree:

- **Host**: `pkg` (the list's parser fuzzed as `gui::pack`'s, every rule and refusal, revocation, expiry, overlapping and reserved names - `RESERVED` held to the Makefile's packages), `gui` (the `PERMIT_THIRD_PARTY` door and limits, `entry_program_is_gui_s`), `fileserver` (`ACCESS_VIEW`: a view answers its home, the root none), `servicefile` (handle 4 audit.out, 5 clean-pages). `make coverage`: pkg 99.5% (floor 99), gui 95.8% (95), fileserver 90.9% (88).
- **`make signcheck64-test`**: passed, its third boot new - acme trusted only once its fingerprint was typed back; acme's `ls`, `acme-lib` (`/system/lib`), `acme-mnt` (asks `mnt`), `acme-menu` (an entry starting `mnt`), `zeta-x` (outside its namespace) refused by the packages service as acme's and `ls` by `pkg add`; the expired `old`'s package refused; `acme-cat` from the machine's shell on a disk with one home: `given windows` alone, and it read nothing of the disk; `signcheck publishers` 9 checks passed; `pkg publisher remove acme` named its packages, the service said acme no longer trusted, and `acme-cat` no longer started.
- **`make sdk-test`**: passed - `taaj-sdk run` trusts the developer's key as the publisher `rapp` (and `capp`) on its copy, nothing in `packages/trusted`: `[shell] rapp: /system/bin/rapp, signed by its package, published by rapp; given windows`, and its window opened. It first failed: bug 15.
- **`make boot64-test`**: passed.
- `make idl-check`, `tools/journal-check.py`, `tools/marker-check.py`: pass.

- **`make devkeys64-test`** and **`make users64-test`**: passed (two boot slots: `boot2.sh`) - K106's developer programs still get their names in a user's own session, now that `session_user` asks the file service (ACCESS_VIEW) instead of counting homes.

Not run: AArch64's signcheck, test64.

## Testing note

In the tree: `cd pkg && cargo test` (`publishers::`); `cd gui && cargo test --lib entry_program_is_gui_s`; `cd fileserver && cargo test --lib nodes::`. Then `flock /tmp/taaj-test64.lock flock /tmp/taaj-build.lock make signcheck64-test`: its third boot ends `signcheck (x86_64): ... a publisher's key signs its own apps alone, capped outside a user's session, and removed stops them`.

By hand, with `make run64`: `pkgtool key /tmp/acme` on the host; put `/tmp/acme.pub` and a package signed by `/tmp/acme.seed` (`pkgtool pack ... --name acme-hello`) on the disk. In TheTaaJ's shell: `pkg publisher add acme /acme.pub` shows the fingerprint and adds nothing; `pkg publisher add acme /acme.pub --fingerprint ID` adds it; `pkg add /acme-hello-1.0.0.pkg` says it is published by acme and what it asks for; `acme-hello` starts with `[shell] acme-hello: /system/bin/acme-hello, signed by its package, published by acme; given ...`. `pkg publisher remove acme`: it is gone from `/system`. A package of acme's named `ls`, or asking `mnt`, is refused by `pkg add`.
