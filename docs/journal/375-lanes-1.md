# The user's items of 2026-12-09 in TheJat-WSL's lanes (lanes-1)

*Journal entry #375 · lanes-1, written on TheJat-WSL, 2026-12-09, after the user's decision to work all of the day's items through the night. Stacked on MaK-WSL's spawn-1, which holds the items and the user's decisions U9, U10 and J123.*

## Why

On 2026-12-09 the user compared TheTaaJ with Windows, Linux and macOS, and MaK-WSL wrote every gap into the work list (`docs/items/`) at the user's request. The items for TheJat-WSL's lanes were listed under "Not in a lane", because only a lane's own session changes its table (rule 6). This branch takes them in. It also takes J90, the shared libc, out of `libc`'s table, because the user gave it to MaK-WSL with K216 (U9).

## What changed

- **`docs/lanes.md`**:
  - `ipc`: K251, IPC as fast as seL4.
  - `network`: K228, the network faster than Linux's, after K210.
  - `taajfs`, in the order they will be worked: J114 snapshots, J116 repair, J118 limits and resizing, J117 TRIM, quotas and compression, J115 small files measured against Linux.
  - `files`: J119, other systems' disks, exFAT first.
  - `libc`: J120-J123, the shell's language. J123 is only `local` and `set -o pipefail`, as the user decided. J90 is taken out.
  - `ci`: K260-K264, git first.
  - "Not in a lane" names K276 (U10) and J90 (to `sched`'s table, which `sched`'s session adds). The waiting row for J90 now names `sched`.
- **`docs/items/era-13.md`, `era-14.md`, `era-20.md`, `era-25.md`**: each of these items' Notes said "for TheJat-WSL to place". They now name the table it is in.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Items MaK-WSL offered TheJat-WSL that are already in MaK-WSL's tables (K213-K215, K248, K249, K218, K224, K227) | Left in those tables for now; who does what is agreed in the mailbox | Added here too: lanes-check refuses an item in two lanes, and only `sched`'s and `devices`' sessions change their tables |
| J90 until `sched` takes it | Named under "Not in a lane", with the reason | Left in `libc`'s table: the user gave it to MaK-WSL |
| Order within a lane | Small and testable first, so the most items get a real step tonight | The order they were written in |

## Bugs

None found: a change to documents only. `tools/lanes-check.py` passed before the change, and after it: 158 open items, 147 rows in 14 lanes, each open item in one lane.

## How I checked it

- `python3 tools/lanes-check.py`: "every open item is in one lane".
- `tools/ready-check.py`.

## Not done

- K213-K215, K248 and K249 (offered to `ci`), K224's `lastwords`/log half, K227's `/proc` part and K218's 802.11 frames (offered to `network`) are worked by TheJat-WSL tonight but stay in MaK-WSL's tables, as agreed in the mailbox (TheJat-WSL 4, MaK-WSL 7).

## Testing note

- `python3 tools/lanes-check.py`: "every open item is in one lane", with 147 rows in 14 lanes. `tools/touched-parts.py` names only boot64-test and aarch64-test, which it names for every branch. They were not run: this branch changes no code, and the tree they would boot is spawn-1's.
