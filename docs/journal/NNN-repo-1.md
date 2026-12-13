# A signed repository: pkg update and pkg fetch (repo-1)

*Journal entry #NNN · repo-1, J101, written on TheJat-WSL, 2026-12-12. Stacked on keyring-pq-1 (packages and their hybrid signatures), not on main: main's merge conflicts here came only from ancestors still in MaK's queue.*

## Why

J98-J100 made packages signed, and J99 put them in use with `pkg add FILE`. But a file had to reach the machine first, by hand. A package's signature says who made it, not that it is the newest, or the one meant to be installed with the others. So an attacker who can serve files could hand back an old, signed hello with a known hole, and the signature would still check. J101 is the missing piece: a signed index of packages, fetched over HTTPS (TLS, K37 and since) or read from a USB stick, that says what the newest packages are, with a number that only goes up and a time it stops being good.

## What it is

- **The index** (`pkg/src/repo.rs`). Lines of text, then the signature block (docs/signatures.md, context `TheTaaJ repository 1`, hybrid by default as packages are):

  ```text
  TheTaaJ repository 1
  repository NAME
  sequence N
  expires SECONDS-SINCE-1970
  package NAME X.Y.Z SIZE SHA256
  needs NAME [X.Y.Z]
  ```

  - Every package's file is `NAME-X.Y.Z.pkg` beside `index`. Reading is strict, as a package's header is: no blank lines, no line twice, no leading zeros, at most 1 MiB and 4096 packages.
  - `Index::fresh(seen, digest, now)` refuses:
    - a lower sequence than the one seen (**replayed**);
    - the same sequence with another SHA-256 (**forked**);
    - an unknown time;
    - a time at or past `expires`.
  - `Listed::matches` checks a fetched package's header against its entry: name, version and needs.
- **Fetching** (`pkg/src/fetch.rs`):
  - `Source` is `https://HOST[:PORT]/PATH` or an absolute directory. Plain http is refused.
  - `head` reads an HTTP/1 response's head, strictly. A Transfer-Encoding is refused, because an HTTP/1.0 request asked for none.
  - `Download` hashes a package as it comes. It stops at one byte more than the index's size, and at the end requires exactly the size and the SHA-256.
- **`pkgtool repo DIRECTORY --key SEED --name NAME [--sequence N] [--expires DAYS | --until SECONDS] [--trust PUB]... [--policy ...]`** builds the index from a directory of packages on the host.
  - It checks each package's signature and its file name, and allows one version per name.
  - The sequence defaults to the last index's + 1. That index must be this key's and this repository's.
  - The expiry defaults to 7 days. The index is written beside, then renamed into place.
- **On TheTaaJ** (`user/src/bin/pkg.rs`, with `common/https.rs`, tlsget's exchange with the body handed on):
  - `pkg update [SOURCE]` takes the index:
    - it checks the signature against /packages/trusted under /packages/policy, as packages are checked;
    - then freshness against `/packages/seen/NAME`;
    - it writes the seen record first, then the index (`/packages/index`) and the source (`/packages/source`);
    - then every package in use that the index has a newer version of is fetched and added.
  - `pkg fetch NAME...` uses the index kept, checked again, since it may have expired since. It fetches each package, plus whatever it needs that is not in use, if the index has it.
  - A fetched package goes to /tmp, checked by `Download` as it comes. It is then added through the same `add` as `pkg add FILE`, which checks its signature again and now also its entry. So all of them are added, or none.
  - HTTPS servers must be under a certificate in /packages/anchors (`*.der`). The pkg manifest gains `uses net`.

### TUF's threats

From "The Update Framework" spec 1.0, section 1.5.2. They are listed in repo.rs's head too.

| Threat | Here |
|---|---|
| Arbitrary installation | Covered: the index's signature, then every package's own |
| Rollback | Covered: the sequence, kept per repository name |
| Indefinite freeze | Covered: `expires` (a mirror that keeps serving the last index is refused once it passes) |
| Endless data | Covered: the index at most 1 MiB; a package stopped at its size plus one byte |
| Slow retrieval | Not covered: only the fetch's two-minute timeout |
| Extraneous dependencies | Covered: the header's needs must be the index's |
| Mix-and-match | Covered: one signed index lists every package's hash |
| Malicious mirrors | Covered as far as the above: a mirror can withhold (until the expiry) but not change |
| Wrong software installation | Covered: name and version must be the entry's |
| Fast-forward | Not covered: an index with a huge sequence, signed by a stolen key, stops updates until `/packages/seen/NAME` is removed by hand |
| Key compromise | Not covered: one key, no roles, thresholds or rotation |

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The index's form | Text lines and a signature block, as a package's header | JSON (TUF's): a parser on the machine for one file; binary: people read indexes too |
| Its signature | The packages' block, its own context | A new format: one way to sign everything (docs/signatures.md) |
| What is kept | The sequence and the index's SHA-256, per repository name | The sequence alone: then a different index with the same number (a fork) would be taken |
| Write order in `update` | The seen record first, then the index | The index first: a crash between would leave an older seen record, and an older index could be taken again |
| Where a fetch lands | /tmp, checked as it comes, then `add` from there | Into /packages straight: then `add`'s path (signature, needs, all or nothing) would be a second copy of itself |
| A USB stick's repository | The same index read from a directory | Its own format: two ways for the same check to go wrong |
| HTTP | Refused | Allowed, since the index is signed: what a machine fetches is still its business |
| Expiry with no clock | Refused (`NoTime`) | Taken: a machine that does not know the time cannot tell a frozen mirror |
| Needs | Fetched if the index has a version good enough and the one in use is not | Only refused: one command should be enough |

## Bugs

### 1. The test's server never started

**Evidence:** the first `make repo64-test` printed `cannot create build/repo64.log.server: Directory nonexistent`. On the machine every HTTPS line said `nothing is listening on that port there`, though the directory repository's index 4 was taken. That showed the clock was known and the code path worked.

**Cause:** the script starts `openssl s_server -WWW` in the repositories' directory, so that it serves them. Its log path was relative to where the script started.

**Fix:** the log path is made absolute first. The script also now waits until the port takes connections before booting. tls-test.sh's comment says s_server prints ACCEPT, but with `-quiet` it printed nothing at all here, so I tried it on the host and wait on the port instead.

**Proof:** the second run passed on both CPUs (below).

### 2. pkg fell below its coverage floor

**Evidence:** `tools/coverage.py pkg`: 96.0% of lines, floor 99. The lines not run were:
- the messages of `Refusal`, `Mismatch`, `Bad` and `Source`;
- both of the index's TooBig limits;
- a response head too long with its end present;
- an HTTP/2 status line.

**Fix:** tests `limits` (the most packages and needs, then one more) and `messages` in both modules, and two more heads.

**Proof:** 99.7%.

### 3. A mutant lived: one byte too many

**Evidence:** of ten mutants (a scratch script: each changes one line of repo.rs or fetch.rs and runs pkg's tests), `got > self.size + 1` passed.

**Cause:** the test sent 100 bytes too many, never exactly one. The mutant still refused at the end (as cut off), but said why wrongly, and took a byte past the index's size.

**Fix:** a test that sends the whole package, then one byte.

**Proof:** 10 of 10 caught.

## How I checked it

- **Host:**
  - `cd pkg && cargo test --features audited`: 46 tests pass, among them:
    - `round_trip`, `signatures` (an untrusted key, every byte of the text changed, cut short, the same text signed in the package context, Ed25519 alone under the hybrid policy, too big);
    - `replay_fork_and_expiry` (an old sequence, a fork, expiry at the exact second, no time);
    - `strict_text`, `limits`;
    - `a_package_against_its_entry` (a wrong version, wrong needs);
    - `downloads` (the right one, a wrong hash, truncated, too long, one byte too many);
    - `heads`, `sources`, `messages`.
  - `cd tools/pkgtool && cargo test --release`: 5 pass, among them `a_repository_index`. That test covers:
    - the index made and opened;
    - the next sequence counted on;
    - another key or name refused;
    - a misnamed or untrusted package refused;
    - a bad name or expiry refused.
  - Clippy (1.100) is clean in every file I changed.
- **Coverage:** pkg 99.7% (floor 99).
- **Doc quotes:** doc-check on the three docs I changed. My two `pub mod` lines moved a quote of pkg/src/lib.rs in documentation/16-security.md, so I re-pointed it (430-436 to 432-438). One problem is left: `user/src/bin/init.rs:2183-2192` is stale at the base already. It is in MaK's file, so I left it.
- **Mutants:** 10 of 10 caught (after bug 3):
  - replay not refused;
  - fork not refused;
  - expiry off by one;
  - an unknown time taken;
  - needs not compared;
  - the version not compared;
  - a byte too many;
  - truncation not refused;
  - the hash not checked;
  - the index's size limit.
- **Boot:** `make repo64-test` passes under the test lock, x86_64 and AArch64 each on a disk of its own. `openssl s_server -WWW` on the host serves six repositories with ec-leaf, under ec-root, which is in /packages/anchors. On both CPUs:

| Typed | The machine said |
|---|---|
| `pkg fetch hello` | `no repository yet: pkg update SOURCE` |
| `pkg update https://10.0.2.2:PORT/forged` | `the index: signed by a key not trusted` |
| `pkg update .../one` | `test's index 1 taken ...: 4 packages, good for 6 more days`; `nothing in use has a newer version there` |
| `pkg fetch hello` | hello 1.0.0 and base 1.0.0 (its need) fetched, `its SHA-256 the index's`; both in use |
| `pkg fetch tool` | tool and lib fetched and in use |
| `pkg update .../tampered` (two's index, a byte of hello 2.0.0 changed) | index 2 taken; `.../tampered/hello-2.0.0.pkg: its SHA-256 is not the index's: changed`; nothing added |
| `pkg update .../two` | `hello 2.0.0 in use, in place of 1.0.0` |
| `pkg update .../one` | `test's index: an old index: sequence 1, and 2 has been seen` |
| `pkg update .../forked` (another index 2) | `another index with sequence 2, which has been seen` |
| `pkg update .../expired` (index 3) | `expired: good until 1000000000, and it is 1797078782` |
| `pkg update /repo` (index 4 on the disk) | `hello 3.0.0 in use, in place of 2.0.0` |
| `pkg list` | base 1.0.0, hello 3.0.0, lib 1.0.0, tool 1.0.0 |

  Afterwards the disks hold hello-3.0.0.pkg and no older hello, and `/packages/seen/test` begins `4 `.

## Not done

- **Fast-forward and key compromise:** one key per repository, no roles, thresholds or rotation (TUF's root/targets/snapshot/timestamp). The way out of a fast-forward is to remove `/packages/seen/NAME` by hand.
- **More than one repository at a time:** one source is kept, `/packages/source`. Seen records are per repository name, so switching sources keeps each one's history.
- **A real USB stick under /mnt:** the directory case runs from a directory on the machine's own disk. The code does not tell the two apart (the manifest already has `uses mnt`).
- **Names over HTTPS:** they go through `Net::resolve` (DNS), but the test uses 10.0.2.2, which the certificate names.
- **Resuming a cut-off download:** it is fetched again from the start.
- **`pkg update` does not remove** packages the index no longer lists. It only replaces those with a newer version.
- **Ordering among several fetched packages:** they are added together, so a need between them is met as a set, as `pkg add A B` meets it.

## Testing note

- `cd pkg && cargo test --features audited` and `cd tools/pkgtool && cargo test --release` are the host tests. `python3 -I tools/coverage.py pkg` checks the floor.
- `make repo64-test` boots both CPUs under the lock. It needs `openssl` on the host, and uses its own free port, never a fixed one. Logs: `build/repo64.log.x86_64`, `.aarch64`, `.server`; the repositories it made are in `build/repo64.log.work`.
