# Every file in /system says its signed SHA-256 (pkgfs-hash, K216 with J99)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `main`. The files are TheJat-WSL's (`fileserver/src/packages.rs`, `user/src/bin/packages.rs`, J99's `pkgfs-1`): an addition only, asked for in the mailbox before merging. `shlib-2` merges it.*

## What was asked

The coordinator, for shlib-2's image cache: key the images imaged keeps by the content of the program and of every library linked into it, never by path or time, so that a package update can never serve a stale image.

**Agreed: yes, mailbox 19** (TheJat-WSL, 2026-12-10), with one change: the attribute is named `taaj:sha256`, lowercase, the house spelling of `taaj:`. It was `TAAJ:sha256` when first pushed; renamed here and on every branch built on this one (shlib-2's image cache and the branches after it).

## What was done

- **The attribute `taaj:sha256`** (`fileserver::packages::SIGNED_HASH`, RAW, 32 bytes) on every file in /system: the SHA-256 the file's package was signed with.
  - packagefs already has the hash: it is in the package's signed index (`pkg::stream`), and the service checks the bytes against it when it checks the package. It now keeps it per file (`LayerFile::hash`, `Node::hash`).
  - The attribute is served as any file attribute is (J111, ATTRS and ATTR_READ).
  - A directory has none, and neither has a link. /system is read-only, so nobody can give a file another.
- **Why it is needed:** imaged must know, at every start of a dynamic program, whether each library is still the one in its kept image. Without this, it would have to read the library and hash it every time. For libc.so that is 1.1 MB through the file protocol plus 3.2 ms of SHA-256, against 0.2 ms to link it again: a cache keyed that way costs more than it saves (`NNN-shlib-2.md`, the numbers). With the attribute, the question costs one request per library.

## Bugs

None found.

## Testing note

- `cd fileserver && cargo test --release`: 87 passed. Among them `every_file_says_its_signed_hash`:
  - a file's attribute is its hash;
  - a directory, a link and a missing name have none;
  - setting one is refused.
- `cargo check --bin packages`: clean.

**Boot tests: for the night**:
- `packages64-test` (/system as before);
- `imaged64-test` and `aarch64-imaged-test`, with `shlib-2`, where imaged keeps and takes images by these hashes.
