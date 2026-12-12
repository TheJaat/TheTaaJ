# The hibernate key from the keyring: the image's version 3, and the lid's keyring run (hibernate-key-1: K245)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `pss-2`, the newest branch of the power stack that has `hibernate`; step 2 on `keyd-hibernate-1`. Kernel: TheKernel `hibernate-key-1` (9c8492b), one line in the built-in programs.*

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

## What changed (step 2: the lid's keyring run)

TheJat-WSL said yes to mailbox 121 in their 22, with my three conditions and a fourth: `hibernate --keyring` with no handle refuses at once and never asks for a passphrase. keyd's side is `keyd-hibernate-1` (mailbox 135, for their review); this step builds on it.

- **The system's read-only path = the kernel's built-in programs.** `hibernate` joins the x86-64 list in `kernel64/src/programs.rs`, the list init, keyd and power come from (the coordinator's OK). The launcher starts a program by name from the kernel image, never from TaajFS or PATH, so a user can't put a file in its place.
  - The kernel image grows by hibernate's size: **149 984 bytes** (x86-64 release build), about 0.7% of today's 20.5 MB kernel.
  - The disk copy stays, for `hibernate image PASSPHRASE` and the night's `hibernate64-test`.
- **init (`hibernate_by_keyring`):** on the lid's HIBERNATE it starts `hibernate image --keyring` and waits at most 300 s; a run still going then is killed.
  - Its startup handles, in order: the arguments, `keyring.hibernate`, the files, `system.debug`, `init.services`. No registry channel and no screen; its lines go to the kernel's log.
  - The keyring channel is handed over as a duplicate made by `start`, moved into the child at spawn, so init holds no copy of what the run was given. If the spawn fails, `start` closes the duplicate.
  - Image written (code 0): the machine is switched off as `poweroff` would. Anything else (the ring locked, not a test disk, a failed write): it stays on, and the line says why.
  - This replaces suspend-1's "nothing done" line.
- **`hibernate image|resume --keyring` (`keyring_run`):**
  - **The gate is init's:** only init holds the sending end of `keyring.hibernate`. No service file names it and the registry never has it, so a keyring channel in a run can only have come from init.
  - On top of that, a cross-check, not the gate: a run with a registry channel (every run the shell starts has one; init's has none) is refused too. Without the handle the run refuses at once with `hibernate: no keyring handle ...; nothing done`, and never asks for a passphrase.
  - K comes from keyd's Hibernate answer for the header's salt. The answer channel is closed after the reply, the reply's bytes are wiped, and K lives in a `Key` (zeroed on drop) for the one function that seals or opens.
  - The header says `Keyring` (version 3). `open` refuses a passphrase image when asked with the keyring, as it refuses the reverse.
  - `check` takes a passphrase only.
- **The header is written last (`devices::hibernate::Writing`, the coordinator's check).** A cut at any point, by a power cut or by init killing a run at 300 s, leaves no image, never a torn one taken for whole.
  - `begin` first replaces the file with a header of zeros, which `peek` refuses. The old image is gone before anything new is written.
  - Then the records, in order.
  - The real header goes last, over the zeros. Each write is one TaajFS copy-on-write commit, on the disk before fs answers, so when `finish` starts the body is already whole. A header cut short fails its tag or the resume words' seal.
  - Before this, the header was written **first**. A run cut short was still refused, but only by the length check (the file shorter than the header says) and by each record's seal. Now the header itself is the last gate.
  - **Host test `an_image_cut_anywhere_while_written_is_no_image_never_a_torn_one`:**
    - It starts from an older image on the disk and writes a new one through `Writing`.
    - It cuts every call at 0 bytes, 1 byte, halfway and one byte short, and cuts the header's call at every byte.
    - Only the whole new image is ever taken. It fails if the header is written anywhere but last.
    - On its first run it flagged cuts past the header's 144th byte: the rest of that page is the zeros `begin` wrote, so the file is already the whole image there. The test now accepts exactly that case.
- **AArch64:** `hibernate` is not in its built-in list (the snapshot is x86-64 only), so on AArch64 init's start fails, says `could not start hibernate`, and the machine stays on. No AArch64 power service sends HIBERNATE today anyway.
- **Resume after login:** `hibernate resume --keyring` works the same way, given the same handles. What starts it once the login has unlocked the ring is the next step; until then a keyring image just waits on the disk.

## How I checked it

- **`devices` hibernate tests (6, 2 new; the second is the cut test above): `a_keyring_image_says_so_and_is_never_opened_with_a_passphrase`.**
  - The version and the two bytes are written, and the header and resume words read back.
  - `opens_with` holds in both directions.
  - With the source byte changed, the header is not read as version 3. Rewritten as version 2, its tag fails.
  - An unknown label version is refused, and the label is covered by the tag.
- `cargo check --release --bin hibernate --bin init`; `cargo check --release` for kernel64 with hibernate built in; `make idl-check`.
- keyring's test of the key itself is in `keyd-hibernate-1`.
- **Boot tests: for the night** (`hibernate64-test`: the passphrase path, unchanged).

## Bugs

None found in this step.

## What is still missing

- **Resume after login:** what starts `hibernate resume --keyring` once the login has unlocked the ring (init, told by the login).
- A boot test of the lid's run: a test disk, the ring unlocked, HIBERNATE sent, the image's header saying version 3, then a resume.

## Testing note

`hibernate check PASSPHRASE` on a keyring image says `sealed with the keyring's key, not a passphrase - it opens only after login`. That is expected, not a failure.

On the lid, `[init] the lid asks to hibernate: hibernate ended with code 1 - no image, staying on` with `hibernate: no key for the image: the keyring is locked` before it is the right answer while the ring is locked: nobody has logged in.
