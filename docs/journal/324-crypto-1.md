# Packages: a signed format, and the test disks made of them

*Journal entry #324 · J98 and J100 of Era 26, in a branch (`crypto-1`) stacked on `net-8`. Written on TheJat-WSL/ci, the night of 2026-12-03 (the user asleep, building the planned items while MaK-WSL's night test ran). The branch's other two items wait: K106 and J99 need the shell to grant an installed program's manifest, and the shell is MaK-WSL's (`shell-1`, the agreement of 2026-12-03).*

## Why

Everything on a TheTaaJ disk was put there by `tfstool put`, a file at a time:

- no record of which file is whose;
- no versions;
- no way to say a program needs another;
- no way to know that what is on the disk is what was built.

Era 26 starts with the format all of that needs (J98), and with the disk made of it (J100). Signing comes first. J98 is also the first thing TheTaaJ signs, so by the agreement with MaK-WSL it writes the key and signature format down, for K106's programs and K107's boot alike.

## What it is

- **The signature format** (`docs/signatures.md`, `pkg/src/signature.rs`):
  - Ed25519 keys; a key's id is the SHA-256 of its public key;
  - a 102-byte block (`TSIG`, version, algorithm, key id, signature) at the end of what it signs;
  - the message signed is a context naming the kind of thing and its format's version, a zero, and the SHA-256 of the bytes. "TheTaaJ package 1" is a package's; "TheTaaJ program 1" and "TheTaaJ boot 1" are reserved for K106 and K107. A signature on one kind of thing is never good for another.
- **A package** (`pkg`, no_std, for the host and for J99's service on TheTaaJ):
  - a header (`package`, `version` X.Y.Z, `summary`, `needs NAME [least version]`);
  - the program's manifest (K105's text);
  - a table of files, directories and links, each with its mode and the SHA-256 of its bytes;
  - the bytes;
  - the signature.
- **Reading is strict.** The signature is checked first, by a trusted key, and nothing else is read before. Then it refuses:
  - every length that does not match what is there, and bytes left over;
  - a header line it does not know, or twice;
  - a path that is absolute, has "." or "..", a name longer than TaajFS's 64 bytes, or a control character;
  - a path twice, or one inside a file or a link of the package;
  - a hash that does not match.
- **`tools/pkgtool`**: `key` (a seed, 0600, never written over, and its public key), `pack`, `programs` (a package per program: `bin/NAME`, mode 0755, its manifest), `show` (only once the signature checks), `install` and `installed`. Installing into a TaajFS image checks:
  - each package's signature;
  - each need, met on the image or in the same install, at its least version;
  - that no file of another package's, nor one no package put there, is written over.

  A package there already is replaced: its files the new version lacks are removed first. Each is recorded in `var/packages/NAME`: its header, the signer's key id, its files, its manifest.
- **The test disks are made of packages** (the Makefile's `make-test-disk-from`): each of `DISK_PROGRAMS` and `C_PROGRAMS` - the recipes the disk was made from - is a package of its own, signed with the tree's key (`build/signing.seed`, made by the first build in a tree and never committed), then all are installed and recorded. A test disk now has 78 packages.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is signed | A context and the SHA-256 of the bytes | The bytes themselves: Ed25519 reads its message twice, so a big package would be held whole twice; and a context keeps a signature on a package from being one on a boot image |
| Signature before reading | Checked first; only signed bytes read | Reading, then checking: every parser bug reachable by anyone who can hand over a file |
| The header | Lines of text, as manifests and service files are | Binary fields: a header is read by people too (`pkgtool show`) |
| Directories in a package | Listed, made if missing, never removed on upgrade | Not listed: what a package makes would be found only by looking at its files' paths; removed: two packages share `bin` |
| Overwriting | Refused unless the file is the same package's | Last one wins: a package could quietly replace another's program |
| The build's key | One per work tree, under build/ | One in the repository: a private key anyone can read signs nothing worth trusting |
| Which disks first | The test disks: the boot tests check every program on them | The run disks too: they are kept from run to run and hold files no package put there, which `install` refuses - J99's update replaces them |

## Bugs

- **A package record's manifest could have been read as its file list**: a manifest line starting with "file " would have been taken for a file the package owns. The record is read up to its `manifest` line, no further. Found reading the reader before the first install.
- **`pkgtool show` first displayed an unchecked package** "for information". Nothing in a package is read before its signature checks, so `show` now needs a key.
- A test's "too long" path was exactly 255 bytes, which is allowed. The path was right; the test was wrong.
- **A review by a second reader found that a package could make itself the owner of another's files.**
  - Nothing stopped a package from having a file under `var/packages`. A record put there by a package - its name inside not its file's - was believed, so the next package it named could write over any file.
  - Now:
    - the format itself refuses anything at or under `var/packages`, and a `var` that is not a directory (`pkg::RECORDS`), so J99's service gets the same rule;
    - `pkgtool` refuses an image whose records are not each under their own name, or that give one file two owners.
- **An install that stopped half way could strand an upgrade.**
  - Old files were removed and new ones written before the record said so. A full disk left files no package owned, and the same install again refused them.
  - Now every clash is looked for before anything is written: a directory where a file is, something inside another package's file. And each record first lists what the package had and will have, so a stopped install is finished by running it again (a test does so).
- A link's target must be text, without a zero byte.

## How I checked it

- **Host:**
  - `pkg`: 11 tests, with ours and the audited libraries (each suite reads what the other made):
    - made and read back;
    - every byte of a package changed in turn, refused;
    - an untrusted key, a truncated block, another context;
    - thirteen headers, fourteen entries and four clashes refused, each for its reason;
    - what `build` will not make; versions and names.

    Coverage 99.6% (floor 99).
  - `pkgtool`: four tests, run as the Makefile runs it:
    - keys, pack, show, install, upgrade;
    - refusals: an unmet need, another package's file, a loose file, an untrusted key, a changed package, a package twice, a key written over;
    - a need met in the same install; programs packed and installed as the disk is;
    - the review's cases: a record a package would write, a record under another name, clashes within a batch, an install finished after it stopped.
- **Boot:** `boot64-test` on a disk of 78 packages (`pkgtool installed` lists them, each record with its manifest), and the whole of `make test64`, every test disk made that way (see the night's report).

## Not done

- **K106** (signed programs: a program gets its manifest's grants only if signed) and **J99** (`pkg install/remove/list` on TheTaaJ, each change one commit): both need the shell - which grants manifests from its built-in table - to take them from installed packages. The shell is MaK-WSL's until `shell-1` is merged.
- **The run disks** (`make run64`'s, kept between runs) and the installer's stick still have their programs put by `tfstool`.
- **Where a machine keeps the keys it trusts** (the key service, K182), and revoking a key.
- **Compression** of a package's bytes.

## Seen in the night test (2026-12-04)

`aarch64-thread-test` failed on crypto-1's run and again on its rerun. The failing check was K98's (MaK-WSL's `sched-contexts-2`): a client on a scheduling context of 5 ms in 50 makes three calls of 10 ms of a server's work, and must take 150 ms or more (about 300) because the server's time is charged to the client. It took 49 ms, then 99 ms.

- **Not crypto-1's.** crypto-1 changes no kernel and no scheduler (the same TheKernel as main, 66fc875). `aarch64-thread-test` alone, three times on main and three times on crypto-1 with main merged in: 249, 299, 300 and 299, 250, 300 ms, all passed.
- **Load.** It failed only inside the whole `test64`, with other parts' QEMUs running beside it. Its first try also spanned the machine's sleep (04:10-14:00 UTC), which failed `boot64-test` and `boot64-uefi-test` too; those passed on the rerun. The rerun was after the sleep, and still took 99 ms.
- **What the times say.** 49 and 99 ms are one and two periods of 50 ms, less a millisecond: once or twice, the client was not held back to its 5 ms. Charged in full, three calls of 10 ms are six budgets, about 300 ms. Under load, part of the server's time seems to go uncharged. The check sees K98's charging come short; it does not look like the check's own timing.
- **For MaK-WSL (sched):** where `threadcheck.rs`'s `client_pays` loses part of the charge under load on AArch64. This cost crypto-1 one test64 run and a rerun: 5 min 5 s for the rerun, measured; the first run's time is lost to the sleep. Rule 17: it should not cost time twice.

## What I learned

Reading a package was the dangerous half, so the format is shaped around it: everything a reader must check comes before anything it must trust. That is why the signature is checked before a single other byte is read. The bug that review found - a manifest line read as a file - came from the one place where the reader skipped that rule and parsed a record's text by looking for a word.

## Testing note

Start: on the host, after a build (`make user64`)

| Type | You should see |
|---|---|
| `tools/pkgtool/target/release/pkgtool installed build/serial64.log.disk` | each program, `0.1.0` |
| `tools/tfstool-rs/target/release/tfstool get build/serial64.log.disk var/packages/ls` | `package ls`, its key id, `file bin/ls`, its manifest |
| `tools/pkgtool/target/release/pkgtool key /tmp/mine` then `pkgtool show A.pkg --trust /tmp/mine.pub` | `signed by a key not trusted` |

Automated: `cargo test --features audited` in `pkg/`, `cargo test` in `tools/pkgtool`; `make boot64-test`.
