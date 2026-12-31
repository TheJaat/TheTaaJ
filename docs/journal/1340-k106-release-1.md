# K106, k106-release-1: the release key, and per-developer name sets

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758). TheTaaJ: pkg/src (release.rs and its tests new; developer.rs and its tests), tools/pkgtool (certify, revoke, trusted; its tests), user/src/signed.rs, user/src/bin/devsign.rs, the Makefile (TAAJ_RELEASE_KEY, TAAJ_RELEASE_ROOT, put-trust, release64-test), tools/release-test.sh (new), tools/devkeys-test.sh, docs/signatures.md, docs/design/developer-programs.md, K106's row, docs/lanes.md. TheKernel unchanged.*

## Step 0: what was there before

The user's rule: nothing built twice. So, before any code:

- **K106's row** (docs/items/era-18.md) said `k106-dev-1` and `k106-rest-1` were "built, unmerged", and left: (1) the release key, designed in k106-rest-1 (K107, K250); (2) per-developer name sets; (3) the disks the test scripts make themselves - MaK-WSL's scripts, not mine, and not touched here.
- **The branches.** `origin/k106-1`, `-2`, `-3`, `k106-tests-1`, `k106-imaged-1`, `k106-dev-1` and `k106-rest-1`: every one is an ancestor of origin/main (`git merge-base --is-ancestor`), nothing left in `git log origin/main..origin/B`. The row was out of date: dev-1 is entry 1123, rest-1 entry 1124. `git branch -r | grep -iE 'j99|j100|pkg|package|k106|release'` found nothing else of K106's (pkg-rollback-1, pkgboot-kept-1, pkgfs-hash, pkgsig-pq-1 merged; j99-system-1/2 are J99's, unmerged, and touch `taaj::signed` only to add `package`).
- **The journals** (851, 889, 892, 909, 969, 1123, 1124, and crypto-1's 324): the release key was **written down only** in entry 1124 ("Design only: the release key ... nothing of them is built"); per-developer name sets were one bullet there and "left for later" in docs/design/developer-programs.md. No code anywhere had a certificate, a root, a revoked list, or `USER.names`.
- **So both were wholly undone.** What main had: every tree signs with its own `build/signing` (`SIGNING_KEY ?=`, already a key from outside if given); each disk trusts `packages/trusted/build.pub`; a user's program's names are cut to the fixed `pkg::developer::ALLOWED`.

## Why

Whoever has a work tree can sign for every machine that trusts that tree's key: right for development, wrong for a release (k106-rest-1's design). And an administrator could trust a developer's key, but not say what that developer's programs may ask for: every developer got the same fixed set.

## What was done

### The release key (pkg::release)

As k106-rest-1 designed it, built:

- **A root** that signs only two things: a **certificate** for each release line's **intermediate** key (`TheTaaJ key 1`: the line's name and the key, in hex, then a signature block by the root), and the **revoked list** (`TheTaaJ revoked keys 1`: key ids, sorted, once each, signed by a root). Each a context of its own, so neither is ever another kind's signature.
- **On a disk:** `packages/roots/NAME.pub` (a root), `packages/trusted/NAME.cert` (a certificate), `packages/revoked`.
- **What a machine trusts** (`release::trusted`, which `taaj::signed::trusted` calls - the one function the shell, the packages service and `pkg` all ask): the `.pub` keys in `packages/trusted`, and each certified key whose root is in `packages/roots`, less every key the revoked list names. A root the list names certifies nothing.
- **Fail closed, three ways:**
  - a revoked list there that does not check takes every certificate's trust away (which keys it revokes cannot be told);
  - a disk with a certificate or a revoked list and no key left is "nothing in /bin signed", never `Trust::NoKeys` ("nothing to check"), which would have given every program its names;
  - a certificate there that is too big, not a file, or unreadable counts, refused ("not signed"), so a disk of broken certificates still asks for trust.
- **pkgtool:** `certify` (refuses a root certifying itself), `revoke`, `trusted` (what a disk with those files trusts, `--expect PUB` to insist on one).
- **A release build** (the Makefile): `TAAJ_RELEASE_KEY=/path/NAME` (NAME.seed, NAME.pub, NAME.cert) and `TAAJ_RELEASE_ROOT=/path/root.pub`, as make's variables or the environment's. Then the intermediate takes `SIGNING_KEY`'s place, and `put-trust` (from `sign-run-disk`, so every test disk, run disk and the stick) puts the root and the certificate on the disk and never `build.pub` - after `pkgtool trusted --expect` has checked the certificate certifies the key that signs. One given without the other, or a file missing, stops make at once. Without them nothing changes: a development build, `build.pub`. The build log says "signed by the release key", not the key's path.

### Per-developer name sets

- **`/packages/developers/USER.names`** beside `USER.pub`: a name a line, `#` lines and blank lines ignored, each from `pkg::developer::GRANTABLE` - `ALLOWED` (as before) and `EXTRA`: `keyring`, `bluetooth`, `settings`, which no user's program had and none administers (`keyring.admin`, `bluetooth.admin`, `settings.change` stay out). A name not known or one twice refuses the file whole.
- **What is given:** the program's names in its list, cut (`developer::cut`) to its user's set - `USER.names`, or `ALLOWED` if there is none - by the name the session holds (`files.look` in `files=files.look`), then to the session's names as before. So a set narrows (an empty one: no names) or widens, never past GRANTABLE.
- **A set that cannot be read or is not a set:** that user's programs get no names, saying why. An administrator's limit is never dropped by a failure.
- **devsign** now takes any GRANTABLE name in a manifest, and says which ones the user's set lacks ("not given until it is"); `devsign --check` shows the names after the cut; the shell's log says what it cut.
- `developer::ALLOWED` is unchanged: j99-system's `pkg::system::ALLOWED` is built from it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the root is kept on a disk | `packages/roots`, read only to check certificates | `packages/trusted/release.pub` (k106-rest-1's words): the existing rule trusts every `.pub` there for packages and lists, so the root would sign for machines directly - the one thing the design says it must not |
| A certificate's format | Three lines of text and a signature block, as every other signed thing here | X.509: a parser of untrusted ASN.1 on every start, for one key and one name |
| A revoked list that does not check | No certified key | Ignored: deleting nothing but adding garbage would keep a stolen key trusted |
| How a release build gets its key | Paths in two variables, make's or the environment's; the root's private key never | A key in the tree or in CI (the design: never in a work tree); the root's seed at build time: it signs only on its own machine |
| Wider names for a developer | A fixed EXTRA of names that administer nothing | Any session name: an administrator's typo (`mnt`) would hand a user's program the disks |
| A set naming a name not known | The whole set refused, no names | The known part taken: half of what the administrator wrote is not what they meant |
| A program asking more than its set | Cut, and said | No names at all (j99-system's rule for packages): the developer's list is theirs and the set is the administrator's, so cutting is the administrator's limit doing its work, and the log says what |

## How I checked it

- **Host:**
  - `cd pkg && cargo test --release --features audited`: 92 passed (7 new in `release::tests`: a certificate opens with its root and carries the key, any kind of key; another root's, a changed byte, another context's signature, Ed25519 alone under a hybrid policy, too big: refused; the text read strictly; trusted keys are the direct ones and the certified ones, never a root, each once; a revoked list takes keys, direct keys and roots away; one that does not check leaves no certified key; its text read strictly. 4 new in `developer::tests`: GRANTABLE is ALLOWED and EXTRA and administers nothing; a list may name an extra name; an administrator's set read strictly; names cut by the session's half).
  - `cd tools/pkgtool && cargo test --release`: 7 passed (`a_release_root_certifies_an_intermediate_and_revokes_it` new: certify, a root certifying itself refused, a bad line refused, `trusted` and `--expect`, a package signed by the intermediate installs, revoked, a list by the intermediate takes nothing, an empty list revokes nothing).
- **Hand mutants, each alone, the file restored after** (a script in the scratchpad; `cmp` against copies after): 17 in the host code, 16 caught at once. The one missed, `unhex` taking an odd number of digits, would have read a certificate's key with a digit more as the key: a test of an odd-length key and id was added, and it is caught now. Caught: the line's length bound, the first line not checked, a revoked id twice taken, direct keys not revoked, a revoked root still certifying, a bad revoked list not stopping certificates, a revoked certified key taken, a key taken twice, the revoked list's bound, a name twice in a set, comments taken as names, the cut by the program's half instead of the session's, `uses` taking only ALLOWED, the set's size bound, pkgtool's refusal of a root certifying itself, `--expect` not checked.
- **One mutant in a boot:** `trusted_and_asked` saying a disk with a certificate asks for nothing: `release64-test`'s second boot failed, as it must - "ls was given its names with the release key revoked" (the shell took the disk as one with nothing to check). Put back, built, passed.
- **Boots** (each through the shared boot lock, at this branch's code), all passed:
  - `release64-test` (new): passed at its first run, and again after the fix of bug 2 and after the boot mutant was put back;
  - `devkeys64-test`: passed at its first run with the name-set steps (narrowed, widened, a bad set);
  - `quickboot64-test`, `signcheck64-test`, and - the tests whose packages, indexes and lists are checked through `taaj::signed::trusted`, on both CPUs - `packages64-test`, `repo64-test`, `update64-test` (nine boots a CPU): each passed at its first run.

## Bugs

1. **A revoked release key would have checked nothing.** *Evidence:* reading `Trust::load` before the first boot: `if keys.is_empty() { return Trust::NoKeys; }`, and `signed_manifest` gives every program its compiled-in manifest on NoKeys. *Cause:* "no keys" meant only "a disk with no keys at all" before certificates; revoking a release disk's only intermediate empties the keys too. *Fix:* `trusted_and_asked` tells the two apart; a disk with a certificate or a revoked list and no key left is `NoList`. *Proof:* release64-test's second boot (`ls is not signed (no key is trusted: each certificate was refused or revoked)`), and the boot mutant above.
2. **A broken certificate would have been skipped, not refused.** *Evidence:* review of my first version: certificates over 16 KiB or unreadable were left out of the list before `release::trusted` saw them; a release disk whose only certificate was so would then have had no certificate, no key, and NoKeys again. *Fix:* every `.cert` there counts, its bytes empty if it cannot be read, so it is refused ("not signed") and the disk asks for trust. *Proof:* read again; release64-test passed after it.
3. The odd-length hex of mutant 2 above (found by the mutant, a test added).

## Not done

- From k106-rest-1's design, not code: the root's offline machine or hardware token, the two-person check of a reproducible build, the boot banner saying "development key" (K107's kernel key: MaK-WSL's, boot-4), K107's kernel key as the intermediate or one of its own.
- A certificate's expiry; the revoked list carried by updates (the repository's signed index, J101/J112); a new root signed by the old.
- The test scripts' own disks (MaK-WSL's scripts) and `tools/diskbuild-plan.sh` still put `build.pub`: development builds, and the scripts are not mine.
- devkeys64-test is the PC's only, as before (AArch64's serial typer has no long wait for log-in prompts).

## Testing note

| Run | You should see |
|---|---|
| `make release64-test` | two boots: `ls /packages/trusted` lists `release.cert` (ls given its names through the root's certificate), then with the intermediate revoked `[signed] /packages/trusted/release.cert not taken: its key is revoked` and `ls is not signed (no key is trusted: ...)`; "release64-test passed" |
| `make devkeys64-test` | as before, and bob's set: narrowed to `tmp`, `devsign: mycat: signed - given no names`; widened to `files.look` and `keyring`, `given files from files.look, keyring` and his file read; a set naming `mnt`, `not signed (/packages/developers/bob.names: "mnt" is no name ...)` |
| `make quickboot64-test`, `make signcheck64-test`, `make packages64-test`, `make repo64-test`, `make update64-test` | passed as before (a development build: `build.pub`) |

On TheTaaJ, as an administrator: `echo keyring > /home/ann/n; cp /home/ann/n /packages/developers/bob.names` - bob's signed programs may then be given `keyring`, and no longer `files` unless the set names it.

A release build: `pkgtool key root; pkgtool key 2027.1; pkgtool certify 2027.1.cert --key root.seed --line 2027.1 2027.1.pub` (on the root's machine), then `make TAAJ_RELEASE_KEY=/media/key/2027.1 TAAJ_RELEASE_ROOT=/media/key/root.pub run-disk`: the build says "signed by the release key".
