# audio-r4-1: gaps in every sound since the 10 ms lead - the player's "fallen behind" test was a segment, not the controller's FIFO

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (52db4d22b), round 4's branch. TheTaaJ only: hda (lib.rs, tests.rs) and the `audio` driver's "playing" line. No kernel change, no script change.*

## Why

Round 4's full test of night-r5-1, and two reruns (the last on a quiet host), failed two tests that passed on main (84c2bdd66, round 3):
- `audio64-test`: "the recording does not have the tones, the quieter one at 70%, the mu-law and float ones, the media player's, or the Opus, Vorbis and MP3 files'".
- `video64-test`: "the recording does not have the film's 440 Hz for 2.4 s".

## Bugs

1. **Every sound played through HD Audio had a short silence about every segment (5.3 ms), and no underrun was counted.**

   *Evidence.*
   - The recordings' `.tones`: every tone was there, but each was about 8% longer and lower than it should be. A 500 ms 440 Hz beep was heard as 537 ms at 410 Hz; 300 ms of 1000 Hz as 328 ms at 916 Hz; 250 ms of 734 Hz as 272 ms at 673 Hz; the film's 440 Hz as 404 Hz. The same number of cycles over a longer time means silence inserted inside the tone, not a wrong rate: the driver's line said 48000 Hz, 16-bit, as on main.
   - The failing `audio64.log.wav`, first 500 ms (a script in the session's scratch counts runs of 6 or more samples within ±60): 53 near-silent runs of 14 to 31 samples, one every 5 to 10 ms, 33 ms in all (6.6%). An older passing recording (TheTaaJ-sched's, 2026-12-17): none.
   - The driver's drain lines: "ahead of the card 5 to 10 ms". 5 ms is a segment (1024 bytes at 48 kHz stereo, 5.3 ms) - never less, because anything less was moved on to a segment.

   *Cause.* k239-lead-1 (M7, merged into round 4 through m7-1) made the lead `hda::LEAD_MS` 10 ms (1920 bytes at 48 kHz stereo; it was 20) and was not booted ("Not booted. These are the boot steps for MaK."). `Player::feed` took the feeding to have fallen behind when the controller was within `AHEAD_OF_CONTROLLER` (a segment, 1024 bytes) of what was written, "or nearly: it may have read ahead", and then wrote the next piece a segment past the controller - after silence. It counted an underrun only if the controller had passed what was fed. With a 20 ms lead the controller was never that close (12 to 20 ms ahead in the old lines). With 10 ms, after each segment's interrupt the controller has read 1024 of the 1920 bytes, so it is 896 bytes behind what was fed: less than a segment. So nearly every piece was moved on, with tens of bytes of silence before it, and no underrun counted - the lead never grew to hide it.

   The real read-ahead is the stream's FIFO (SDnFIFOS, the standard's 3.3.40): what the controller may have fetched past LPIB. QEMU's intel-hda says 256 bytes (the new "playing" line shows it).

   *Fix* (`hda`):
   - `reg::sd::FIFOS` and `Controller::fifo_size`. `Player::start` reads it after the format is set, into `read_ahead`, at most a segment (all ones - a gone card - or more than a segment is taken at a segment, the most the player ever assumed).
   - `feed` takes the feeding to have fallen behind when the controller is within `read_ahead` of what was written (not a segment). What comes next still goes a segment past the controller (`AHEAD_OF_CONTROLLER` is now only the gap an underrun costs).
   - It counts as an underrun (past the start's grace) if the controller may have read all that was fed - within the FIFO of it, not only past it - so the lead grows by `LEAD_STEP_MS` as for any underrun, and the gap is no longer hidden.
   - The driver's "playing" line says the FIFO: `[audio] playing: 48000 Hz, 2 channel(s), 16-bit; the card reads up to 256 bytes ahead`. audio-test.sh's pattern is not anchored at the end, so it still matches.

   *Proof.*
   - New host test `blocks_fed_at_the_cards_pace_are_played_without_gaps`: the driver's pace (960-byte blocks, each fed as room comes within the 10 ms lead, the next after the controller read on). On the old rule it fails (64 bytes of silence before each block); now every byte comes out as fed, no underrun.
   - New `feeding_within_the_fifo_of_the_controller_is_an_underrun` (100 bytes ahead, and exactly the FIFO's 256): one underrun, the lead a step longer, what was fed before played whole, the next piece a segment past the controller.
   - New `the_fifo_is_read_at_start_and_kept_within_a_segment`: FIFOS 0, 64, 1024, 0xFFFF give 0, 64, 1024, 1024; a segment before the first `start`.
   - Seven hand mutations, all caught (below).
   - `audio64-test` and `video64-test` pass on night-r5-1 with the fix (Tests). The drain lines now say "ahead of the card 2 to 10 ms" (3 and 4 in most): below the old segment floor, with 0 underruns.

## Tests

| Check | Result |
|---|---|
| `cd hda && cargo test --release` | 46 passed (3 new) |
| Hand mutations (7): the segment back as the test (round 4's code); counted only past what was fed; `>=` to `>` in either test; no margin at all; FIFOS not kept within a segment; `new` starting at 0 not a segment | all 7 caught |
| `cargo clippy --release` in hda | no warnings (`--all-targets` stops on an older test's `i16::MIN` comparison in mix.rs, not this branch's) |
| `make user64` | built, no warnings |
| `make audio64-test` (KVM), twice | passed both: "every sound heard; ahead of the card on average (ms): 7/8/7/7/7/7/7/7/7/7/7/7/8/7", then "7/7/7/7/8/8/8/7/7/7/7/7/7/8"; every drain line 0 underrun(s), lead 10 ms; the tones at their pitch and length again (440 Hz 500-505 ms, 1002 Hz 300-305 ms, 734 Hz 250 ms, 880 Hz 1000-1005 ms) |
| `make video64-test` (KVM), twice | passed both: the film's 440 Hz for 2801 ms, then 2901 ms (round 4: 404-407 Hz) |

## What is still missing

- Under QEMU a sound's first tone still has one silence of about 5 ms near its start (the `.tones` say "5 ms silent" for some): QEMU's hda-output takes 8 KiB at once when a stream starts, more than the 10 ms lead, inside `START_GRACE_MS`, so the next piece goes a segment past the controller. The tests pass with it; a lead of at least 8 KiB at a stream's start, or starting the stream only once that much is fed, would avoid it. Not done here.
- A real PC's FIFO and numbers: the FIFO is read from the card, so a real controller's own value is used; not booted on one.

## Testing note

Boot `make audio64-test` (or `make run64` with QEMU's `-device intel-hda -device hda-output` and the test disk).

| Type | You should see |
|---|---|
| `beep 440 500` | `[audio] playing: 48000 Hz, 2 channel(s), 16-bit; the card reads up to 256 bytes ahead` (QEMU; a real card says its own FIFO), then `[audio] played 96000 bytes; ahead of the card A to 10 ms, ...; lead 10 ms, 0 underrun(s), at most 10 ms` - A may now be under 5 |
| Listen to `beep 440 3000` | one steady tone, no buzz or roughness (before the fix it had a small gap every 5 ms and sounded lower) |

Automated: `cd hda && cargo test --release`, `make audio64-test`, `make video64-test`.
