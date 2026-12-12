# FAT's names are one name in any case, past ASCII too (fat-case-1)

*Journal entry #NNN · fat-case-1, written on TheJat-WSL, 2026-12-11. From longnames-stores-1's Not done. Based on `mnt-usb-1` (TheTaaJ 03bd4693, TheKernel `fcac0dc`, unchanged here).*

## Why

FAT compared long names without case for ASCII letters only (entry 248's choice). Windows folds case across Unicode, so to Windows `Ä.TXT` and `ä.txt` are one name. TheTaaJ let both exist in one directory, and Windows reports that volume as damaged, or finds one name and hides the other. A name in other letters (`ä.TXT` for `Ä.txt`) was also "not found" here, though Windows and mtools find it.

## What it is

**The rule.** Windows' FAT driver keeps no up-case table on the disk. It compares long names by the simple mapping NTFS writes into every volume it makes, its default `$UpCase`: one UTF-16 unit to one capital unit, never one to two. So `ä` is `Ä`, `α` is `Α`, `я` is `Я`, and `ß` stays `ß` (its capital, "SS", is two units). `straße` and `STRASSE` are two names, as on Windows.

**The table: checked in, compact.** `fat/src/upcase.rs` holds the table as 134 runs of (first, count, delta, step), about a kilobyte of source, in place of the 128 KiB raw table.
- `tools/upcase-table.py` writes it from mkntfs's `$UpCase` (the command is in its header). It checks that the runs give back all 65536 units before it writes anything.
- 973 units change. Runs of step 1 cover blocks like `a-z` and `а-я`; runs of step 2 cover alternating ones like `ā Ā ă Ă`.
- I checked the table in rather than generating it at build time: a build-time step would need Unicode data (or mkntfs) on every build machine, and the table does not change.

**`fat::name`.**
- `upper(unit)`: a unit's capital, by binary search over the runs.
- `fold(name)`: a name in capitals, the key that names which are one name share.
- `same(a, b)`: the names compared unit by unit by `upper`.
- `short_basis` capitalises by `upper` too. No unit past ASCII has an ASCII capital in the table, so short names are made as before: ASCII, everything else `_`.

**What follows from `same`.** Every lookup goes through `Volume::locate`, which uses `same`, so the rest needed no change:
- a write to `ä.txt` writes `Ä.TXT`;
- `make_directory` of a name in other letters is `Exists`;
- a rename onto another file's name in other letters is `Exists`;
- a rename that only changes the case keeps the file under its new letters (rename's "`from` itself, in another case", since entry 248).

**FatStore** keys its stamps by `fold` in place of `to_ascii_lowercase`, so a case-only rename keeps its stamp, and the "is `to` just `from` in other letters" test uses the same rule as the volume.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which mapping | NTFS's default `$UpCase` (mkntfs's), one unit to one | Rust's `to_uppercase` (full mapping: `ß` would be `SS`, two names to Windows would be one here; also a newer Unicode than Windows'); ASCII only (the bug) |
| Where the table comes from | Checked in, written once by `tools/upcase-table.py` from mkntfs's table | Built at build time from Unicode data (another input on every build machine, for a table that does not change) |
| Its form | 134 runs (first, count, delta, step), ~1 KiB | The raw 128 KiB; exFAT's compressed form (runs of unchanged units, every other unit written out: exfatprogs' takes 5836 bytes, and a lookup has to walk it from the start) |
| Sharing with exFAT and NTFS | Not shared: they keep their volumes' own tables | exFAT's default from this one. exfatprogs' table differs from NTFS's in 109 units (two Unicode versions; it maps `ς` to `Σ`), and a volume is compared by the table on it. NTFS reads its volume's `$UpCase` the same way |
| Short names past ASCII | `_`, as before | The capital in code page 437 (`Ä` as 0x8E), as Windows makes them: a change to short names of its own, below |

## Bugs

1. **The old test pinned the bug**: `name::tests::long_names` asserted `!same("Ä", "ä")`. It failed on the first run with the fix, as it should. It now asserts the opposite, with a comment.
2. **In the test, `mdir -b` writes a directory's name with a trailing `/`**, so fat-check's expected listing missed `Ωμέγα/` on its first run. Fixed in the script. Ours was right.

## How I checked it

- `cd fat && cargo test`: 47 passed. New tests:
  - `capitals_as_windows_compares_fat_names`: `ä`/`Ä`, `é`, `ø`, `ÿ`/`Ÿ`, `ā`, `ł`; Greek `α ω ά`; Cyrillic `а я ё ж`. `ß`, `ς`, `中`, `ﬁ` and digits stay themselves. `straße` is not `STRASSE`, and an emoji's two units compare unchanged.
  - `the_table_is_ordered_and_its_runs_apart`: the runs do not overlap, and no capital is a surrogate.
  - `names_are_one_name_in_any_case_as_windows_has_them` (`volume.rs`, every FAT kind): `Ä.TXT` written, then `ä.txt` read and appended to give one file; a directory made twice in other letters is `Exists`; Greek directory, Cyrillic file; `straße` beside `STRASSE`; a case-only rename keeps the file and its contents (also after a remount); a rename of another file onto the name in other letters is `Exists`.
- `cd fileserver && cargo test`: 121 passed. The new test, `names_are_one_name_in_any_case_past_ascii_too`, covers FatStore: one file not two, `Exists`, a case-only rename keeping its stamp, and Cyrillic.
- `make fatcheck`: 55 checks (5 new), mtools and fsck.fat agree. The new step uses fattool on the volume:
  - writes `Ä Umlaut.txt` then `ä umlaut.TXT`, and `Привет` then `ПРИВЕТ`;
  - makes `Ωμέγα` and fails to make `ΩΜΈΓΑ`;
  - writes `straße` and `STRASSE`;
  - renames `Kyrillisch.txt` to `KYRILLISCH.txt`.

  `mdir` then lists exactly six names, and mcopy reads the contents of the last write. Going the other way, a file mcopy made as `Éclair.txt` is read by fattool as `éCLAIR.TXT`. I ran the same script against the old fattool (built from mnt-usb-1): it fails ("a directory made twice, in other capitals").
- exfat-check (in `make fatcheck`): 261 checks, unchanged.
- `tools/coverage.py fat fileserver`: fat 95.5% (floor 93), fileserver 88.3% (floor 88).
- Boot tests from touched-parts, plus mnt64, one at a time under the lock, all passed: boot64 (touched-parts: always), aarch64 (always), and mnt64 (FAT, exFAT, ext4 and NTFS volumes mounted at /mnt). fatcheck, the third touched part, is above.

## Not done

- **Short names past ASCII are `_`.** Windows writes their capitals in the OEM code page (437 here: `ä` → `Ä` → 0x8E), so `äpfel.txt`'s short name is `ÄPFEL.TXT` there and `_PFEL~1.TXT` here. Both are valid, and the long name is what anyone reads, but they differ.
- **exFAT's builder (`exfatmake`)** still writes a Latin-1-only up-case table to the volumes it makes, which is valid (the volume says which table it uses). A full table there would be exfatprogs' or Windows', not this one (see Design decisions).
- **Older Windows tables.** Windows' FAT driver uses its own version's table. This one is mkntfs's, which follows a recent Windows. On an older Windows, a few units Unicode added later may compare differently.

## Testing note

- `cd fat && cargo test`, `cd fileserver && cargo test`.
- `make fatcheck`: the "names in other letters" step needs mtools with UTF-8 names (any recent one).
- To write the table again: the commands in `tools/upcase-table.py`'s header (mkntfs and ntfscat, from ntfs-3g).
