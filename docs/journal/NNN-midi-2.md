# MIDI: a song ends at a minute's silence, reading costs what it says, running status across meta events (midi-2: K242)

## Why

TheJat-WSL reviewed midi-1 (mail 302). No bugs, but three notes, each decided and built here:

1. > "A 40-byte file can hold `play` for the full hour, in silence (division 1, tempo 0xFFFFFF, one event at delta 216; or two events about 2^28 ticks apart)."
2. > "Peak memory is about 12-16 MiB, not 4 (the journal's figure): the file buffer's growth can double it (`reserve_exact` would stop that), events can reach 2^18 x 16 B, and the stable sort's scratch can be as big again."
3. > "Running status is cancelled by every meta event (smf.rs:259). Strictly the specification, but files exist with a text or marker meta mid-run, and most players carry on."

## What changed

- **A song ends at a silence of more than a minute** (`midi/src/synth.rs`, `SILENCE_MOST_SECONDS` = 60).
  - *Silent* means every voice is off. These all count as sounding:
    - a note held;
    - a release tail;
    - a drum dying away;
    - a key let go under the pedal (it stays in its sustain).
  - The silence counts from the frame the last voice went quiet (`quiet_since`, set in `mix`), or from the start of the song. It does not count from the moment `render` looks, which can be up to a block later.
  - The gap is to the **next note on**. Controllers, program changes and tempo changes are not sound. With no note left, the gap is to the song's last event, as midi-1 played it.
  - The gap is reckoned through the tempo changes before that note, the same way `render` will reckon them.
  - If it is more than 60 s, the song ends there, and `Player::ended_at_silence` says so.
  - The next note's index and frame are kept while they are still ahead, so the events are looked through once in all, not once per block.
  - The hour cap stays.
  - `play` adds `, ended at a 60 s silence` before `, played`, as MP3's damaged frames do. Every other line is unchanged:
    `play: NAME: N ms at 48000 Hz, 2 channel(s), MIDI (T track(s), V voice(s) at most), ended at a 60 s silence, played`.
- **Reading allocates at most `smf::READ_BYTES_MOST` = 4 MiB** (2^18 events x 16 bytes), measured by a test:
  - **The event list is reserved once, exactly:** the smaller of `EVENTS_MOST` and half the file's bytes. A kept event takes at least two bytes: a delta and, with running status, one data byte (a program change). The list never grows, so `Vec`'s doubling never makes it bigger.
  - **No sort, so no scratch.** Each track's events are already in time order, because a track's delta times only add up. Each track is one run, merged in place with the runs before it:
    - The merge is stable and uses rotations (`merge`, after the idea of libstdc++'s merge without a buffer; no code taken). At one tick, an earlier track's events stay first, as midi-1's stable sort kept them.
    - A stack of run lengths, each more than twice the next, merges runs of similar sizes. The stack holds at most 19 runs (room is kept for 32, on the stack, not allocated). The work is O(n log² n) moves, not the O(tracks x n) of merging each track into everything before it.
  - **`play`** (`user/src/bin/play.rs`):
    - It asks the file's size first and reserves the buffer at exactly that size.
    - If the size is unknown, or the file changes while it is read, the buffer grows with `reserve_exact` to twice its size at most, never past `MIDI_MOST` (`midi_room`).
    - The file's bytes are freed once the reader has its events, before the song plays.
  - **So the most a MIDI file costs `play` is 8 MiB** (a 4 MiB file + 4 MiB of events while reading), then 4 MiB while playing, plus the small sample buffers. midi-1's journal said 4 MiB, which counted only the events. It now points here.
- **Running status carries on across a meta event** (`midi/src/smf.rs`). SysEx (F0/F7) still ends it, as the specification says.
  - **FluidSynth** (`fluid_midi.c`, `fluid_midi_file_read_event`, read 2026-12-19): only a channel message sets `running_status`. Neither the SysEx branch nor the meta branch touches it, so FluidSynth carries running status across both. The source comment reads "remember current status (not applicable to SYSEX and META events!)".
  - **TiMidity**: its source was not read here. My recollection is that it also keeps its last status across both, but I have not checked.
  - **Decision:** meta events carry running status, as the players do. SysEx follows the specification, as the brief decided.
  - No file that follows the specification plays differently either way: after a meta event or a SysEx, such a file has a status byte anyway. The change only lets files that break the rule play, where they were refused before ("a data byte with no status before it").
  - Carrying across SysEx too would be a one-line change, if wanted.
  - A meta event before any status byte still leaves no status to run on.

## Bugs

1. **A rest of 61 s was kept** (found by the new test, before any boot).
   - *Evidence:* `a_rest_of_59_seconds_is_kept_and_61_is_not` failed on "silence" for the 61 s rest.
   - *Cause:* the gap was measured from the frame where `render` next looked. The run between two events is cut into blocks of the caller's buffer (1024 frames, a second at the test's 1000 Hz), so the last voice had gone quiet up to a block earlier, and the gap seen was 59.95 s.
   - *Fix:* `quiet_since`, the frame the last voice went quiet (set in `mix`, cleared by a note on). The gap is counted from there.
   - *Proof:* the test passes. Mutation 4 below (the gap counted from `render`'s look) fails it.
2. **The memory test counted its own file** (a test bug).
   - *Evidence:* the small-file case measured 938 bytes for a 140-byte file.
   - *Cause:* the file was built inside the measured closure.
   - *Fix:* it is built before.

## Tests

- **`cd midi && cargo test --release`: 26 pass** (19 from midi-1 + 7 new). They pass in debug too, with overflow checks.
  - `the_reviews_40_byte_hour_of_silence_ends_at_once`: the review's file (division 1, tempo 0xFFFFFF, a note at tick 216; 40 bytes). It plays 0 frames and ends at the silence. Before, it played the hour.
  - `two_notes_2_to_the_28_ticks_apart_end_after_the_first`: the half-second note, its release, then the end.
  - `a_rest_of_59_seconds_is_kept_and_61_is_not`:
    - a 59 s rest is played through;
    - a 61 s rest ends the song;
    - a 30 s rest is played and a later 90 s rest ends the song (the gap is to the next note, not to the last event).
  - `the_silence_is_reckoned_through_tempo_changes_and_held_notes_are_not_silence`:
    - tempo events every 30 s in a 150 s rest are not sound, so the song ends;
    - a tempo change that shortens a rest to 52.5 s keeps it;
    - an organ note held for 2 minutes is played to its note off;
    - so is a key let go under the pedal.
  - `running_status_carries_on_across_a_meta_event`:
    - a marker and a text mid-run;
    - a tempo mid-run;
    - a meta event before any status is still refused.
    - `running_status_does_not_survive_a_sysex` (midi-1) still passes.
  - `reading_costs_no_more_than_read_bytes_most`: a counting allocator, per thread (the tests run side by side). A realloc counts old and new at once.
    - The densest file (2^18 two-byte program changes) reads within 4 MiB.
    - So do two tracks of 2^17 events each, merged.
    - A small file reserves for its own size only.
    - The test also asserts that an `Event` is 16 bytes and `READ_BYTES_MOST` is 4 MiB.
  - `the_merge_keeps_the_order_a_stable_sort_gives`: 60 rounds of up to 40 tracks, with random lengths and small random deltas (many equal ticks). The merged list is compared with the same events sorted by std's stable sort.
- **Mutations, each seen failing a test, then put back:**
  1. midi-1's `sort_by_key` instead of the merge fails the memory test (its scratch).
  2. The list not reserved (grown by `push`) fails the memory test.
  3. The merge's cut taking equal ticks from the second run (unstable) fails the merge test.
  4. The gap counted from `render`'s look fails the 59/61 test.
  5. No cut at all fails four silence tests.
  6. The gap to the last event instead of the next note fails the 59/61 test.
  7. The tempo ignored in the look ahead fails the tempo test.
  8. A meta event cancelling running status fails the meta test.
- **Fuzzing:** `tools/fuzz.sh run 60 midi`: 0 crashes.
  - With no seed it reached coverage 8 only: libFuzzer never found "MThd" (midi-1 noted that there is no seed case).
  - With four seed files written by hand into `build/fuzz/corpus/midi/` (two tracks with a meta event mid-run, the 40-byte silence, the 2^28 gap, SMPTE), a second 60 s run reached coverage 502 and a corpus of 685, still with 0 crashes.
  - The seeds are not committed: `build/` is not, and the seed list in `tools/fuzz.sh` is TheJat-WSL's.
- **Builds:**
  - `cargo +1.100.0 clippy --release --all-targets` on the crate: no warnings;
  - `RUSTC_BOOTSTRAP=1 cargo clippy --release --bin play` in `user/`: nothing in play.rs or midi;
  - `cargo check --release --target aarch64-unknown-none --bin play`;
  - `cargo check --bin midi` in `fuzz/`.
- No boot (the brief: none).

## What is still missing

- **A boot:** `play` of a .mid file has still not run on TheTaaJ. See the testing note.
- **A seed case for midi in `tools/fuzz.sh`:** without one the fuzzer stays at the header. That script is TheJat-WSL's, and the four seeds above are a proposal.
- **One more call for every file:** `play` now asks the size of every file it plays, not only MIDI files, because it cannot know the format before the read. A WAV, FLAC or other file costs one stat more and is otherwise untouched.
- **The look for silence runs once per block:** a song that ends at a silence has played up to one block (about 21 ms at 48 kHz in `play`) of it first.
- Still not read: the pitch-bend range (RPN 0), CC1, aftertouch, reverb and chorus, format 2, SoundFonts.

## The goals

- **Every input untrusted:**
  - A file can no longer buy an hour of `play`'s time with a long rest. It gets a minute.
  - The memory a file costs is a stated constant that a test holds.
- **Compatible:** files with text or markers mid-run play, as in other players.
- **The same everywhere:** still integer arithmetic. The merge is deterministic and gives exactly the order of a stable sort.

## Testing note

- **Test:** `audio64` (and the host tests).

- **Host:** `cd midi && cargo test --release` (part of the host tests). Any failure there is this branch's.
- **Boot:** `audio64-test` must still pass unchanged. For WAV/FLAC/Opus/Vorbis/MP3, the only new thing is the size asked before the read.
- **Proposed for TheJat-WSL's `audio-test.sh`** (a proposal, not edited here), on top of midi-1's proposal of a short .mid file:
  1. Play the review's 40-byte file (MThd 0/1/division 1; a tempo FF 51 03 FF FF FF; a note on at delta 216). Expect `play: NAME: 0 ms at 48000 Hz, 2 channel(s), MIDI (1 track(s), 0 voice(s) at most), ended at a 60 s silence, played`, within seconds, not an hour.
  2. Play a short song with a marker meta event mid-run (for example `90 3C 64`, `FF 06 01 41`, then `3E 64` by running status). Expect it played with `MIDI (1 track(s), 2 voice(s) at most), played`, not "a data byte with no status before it".
