# A disk that fails under a running machine (disk-gone-1: K215, K214)

*Journal entry #NNN · MaK-WSL, 2026-12-15. On `m2-manual-test-1`. Milestone 2 part A.*

## Why

K215's last fault to compare with Linux was a disk pulled in the middle of a write. No test of TheTaaJ had a disk that fails while the machine goes on: drivers were crashed and hung, the power cut, but every disk answered.

## What was found

`faults64` with a new fault, `gone`: after a random number of files, QEMU takes the disk's image away (`drive_del`); every request fails from then on. Five runs, five failures; Linux, its disk deleted the same way, lost nothing in five.

## Bugs

1. **Files said to be kept were in memory, and lost with the power.**
   - *Evidence:* `[fs] cannot read the disk (the disk reported an error): files in memory only`, then `killcheck: wrote 300 of 300 files`; none of those after the fault was on the disk.
   - *Cause:* a failed commit ends the file service, and init starts it again. The new one could not read the disk and went on as for a machine with none. One error that passes is enough, and from then on every file was hidden, `ls` among them, and every new one was lost at the next start.
   - *Fix:* files live in memory only where there is no disk, nothing in the drive, or something else than TaajFS on it - and never once a volume was mounted since the start (the hold's `served`). Otherwise every request is answered with an error (`fileserver::LostStore`), the disk is tried once a second, and when it answers the service ends for the next one to mount it. Open files are kept in the hold meanwhile.
   - Also so for a volume that is there and damaged: it was hidden behind files in memory too.
2. **A disk that refused writes took away the files it could still read.**
   - *Evidence:* `disk fail N writes`: the service ended at each write, `[init] fs ended (code 3) 5 times in 30 s - giving up on it`, and `ls` had no files.
   - *Cause:* a commit that fails must end the service (its memory is then not what the disk holds), and a log line is written every few seconds.
   - *Fix:* after a refused write the next service only reads for 10 s, and refuses changes at once; then one is tried. Twice as long each time it fails again, a minute at most (the hold's `refused`).

## The tests' own faults

- `fails` passed three times having tested nothing: the writer was done before the fault was typed. 1000 files did not help either: typing it takes a second, and under KVM `diskfail64-test`'s one run missed again. The fault is armed before the writes now, to start at a write the driver counts (`disk fail N at W`), as `disk crash N` is; and a lone run whose fault met no write is not a pass.

## What is new

- `disk fail SECONDS [writes] [at N]`, for every disk driver (`block::FAIL`).
- `make diskfail64-test`, in `make test64`: the three faults, once each. `make faults64 FAULTS_KINDS=gone,fails,worn` for more.
- `make linux-faults` has `gone`.

## Results (2026-12-14, MaK-WSL, KVM)

| | Before | After |
|---|---|---|
| `gone`, TheTaaJ | 0 of 5: acked files lost, `ls` gone | 4 of 4, and 1 in `diskfail64-test` |
| `gone`, Linux (WSL's kernel, ext4) | 5 of 5 | - |
| `fails` (1 to 10 s) | - | 4 of 4, 6 of 6 (seeds 11-16), 1 |
| `worn` (writes, 1 to 10 s) | 0 of 3: init gave up on fs | 4 of 4, 6 of 6, 1 |
| `usb64-test`, `power64-test` (fs with no disk) | | passed |
| host: `fileserver` 183, `abi`'s FAIL | | passed |

## Not done

- **A dead disk replaced while the machine runs.**
- **A program told that its file was not kept after the answer**: cannot happen; each answer waits for the commit.

## Testing note

- Automated: `make diskfail64-test`; `cd fileserver && cargo test lost`, `cargo test resting`.
- By hand: `disk fail 10`, then `cat welcome`: an error. Ten seconds later it is there again.
