# The hibernate key from the keyring, step 1: the image's version 3 (hibernate-key-1: K245)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `pss-2`, the newest branch of the power stack that has `hibernate`. No kernel change.*

## Why

Closing the lid can't hibernate today: `hibernate` seals the image with a passphrase, and nobody is there to type one. The user decided the key comes from the keyring instead. TheJat-WSL agreed the terms in mailbox 106 and their 20:
- K = keyd's HKDF-SHA256 of the ring's master key, with the label `taaj hibernate v1` and the image's salt;
- K is never logged, and never put in any message but keyd's answer;
- resume happens only after the login;
- a keyring image never falls back to a passphrase.

Mailbox 121 asks their yes to one change. The channel goes to a single `hibernate` run that init starts itself, not to power, because `hibernate` is the program that seals the image. The coordinator agreed.

## What changed (step 1: the image)

- **`devices::hibernate`** adds version 3, `VERSION_KEYRING`. Version 2, power-4's passphrase image, is unchanged.
  - `Header.source` says where the key comes from: `Passphrase` or `Keyring`.
  - In a version-3 header, byte 52 is the source (2) and byte 53 is the label's version (`LABEL_VERSION`, 1).
  - The header's tag and the sealed resume words cover the body **and** `LABEL` (`covered`).
  - `peek` reads a version-3 header only when its source byte is 2 and its label version is 1.
  - `opens_with(source)` allows only the image's own source, so there is no downgrade either way.
- **`hibernate`:** `check` and `resume` with a passphrase refuse a keyring image and say it opens only after login. Images it writes say `Passphrase`.

## How I checked it

- **`devices` hibernate tests (5, 1 new): `a_keyring_image_says_so_and_is_never_opened_with_a_passphrase`.**
  - The version and the two bytes are written, and the header and resume words read back.
  - `opens_with` holds in both directions.
  - With the source byte changed, the header is not read as version 3. Rewritten as version 2, its tag fails.
  - An unknown label version is refused, and the label is covered by the tag.
- `cargo check --release --bin hibernate`.
- **Boot tests: for the night** (`hibernate64-test`: the passphrase path, unchanged).

## Bugs

None found in this step.

## What is still missing

- **`hibernate image|resume --keyring`:** asks keyd over the `keyring.hibernate` startup handle, seals and opens with K, and zeroes K in the same function.
- **init:**
  - makes the channel pair;
  - on the lid's HIBERNATE, starts `hibernate` from the system's read-only path, never through PATH, and closes its copy of the handle right after the spawn;
  - on resume, does the same after the login.
- **keyd's op** (`protocols/src/keyring.rs`, keyd.service): on `keyd-hibernate-1`, for TheJat-WSL's same-day review.
- All of these wait for TheJat-WSL's yes to mailbox 121.

## Testing note

`hibernate check PASSPHRASE` on a keyring image says `sealed with the keyring's key, not a passphrase - it opens only after login`. That is expected, not a failure.
