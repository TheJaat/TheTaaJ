# m8-small-1 (M8, K238, K231, K271, K127): HE-AAC, subpixel text, a pane's keyboard and links through a crash, sticky keys' latches and mouse keys' speed

*Journal entry · TheJat-WSL, 2026-12-25. Branch `m8-small-1` in TheTaaJ and TheKernel, from main 831046758 (TheKernel e5ffca9). Four M8 items agreed with MaK-WSL (mail 552), one commit or more each. TheTaaJ: the `aac` crate (SBR and PS, new), `play`, `ttf`, `gui` (subpixel, protocol, terminal, desktop), `console`, `input` (access, mousekeys, access_kept), the display, `term`, `settings`, `search`, the shell, the Makefile, fuzz targets, tools, docs/terminal.md, docs/using-taaj.md, chapters 11 and 15. TheKernel: `abi::display::SUBPIXEL` (32) and `MOUSE_KEYS_SPEED` (33), gui-test.sh, audio-test.sh.*

## Before building: what was there (no rework)

Every item's row, its journals and its branches were read first (`git branch -r`, `merge-base --is-ancestor`):

- **K238** (row left: "HE-AAC, SBR and PS"): k238-1, k238-2, k238-3 and k238-fmp4-1 are merged (AAC-LC, MP4, fragmented MP4). No HE-AAC work existed on any branch. The unmerged k242-voice-1 and voice-1-wip are MaK's K242 echo canceller and do not touch AAC. tools/aac-books.py, which aac/src/tables.rs cites, is not in the tree (the tables are there; only the generator is missing).
- **K231** (left: "subpixel text and its setting"): nothing on any branch. `ttf::Render` already had an LCD filter (RGB only), with no setting and nothing using it.
- **K271** (left: "links' addresses through a crash; a pane's half-typed line and raw mode (asked again, as the first pane's)"): k271-notice-1 (entry 1298) and k271-crash-1 (entry 1319) are merged. k271-crash-1 kept the other panes' text and shells. Its journal names this as what was left. term-taaj-1 (K269, unmerged) does not touch the kept memory. The line discipline (input/src/discipline.rs) is MaK's claim (K45/K253): only its public API is used here, and the file is not changed.
- **K127** (left: "voice settings, indicators and spoken latches, mouse keys' acceleration setting"): k127-settings-1 (entry 1309) is merged; it added `desktop.access` and the Keyboard access page. voice-1 (entry 552) is merged. It already reads, clamps and watches `speech.rate`, `speech.pitch` and `speech.volume` in the speaker. So "voice settings" here is only their place in the settings window. Nothing showed or said sticky keys' latches, and mouse keys had X's acceleration fixed.
- Message numbers: a scan of all 736 remote TheKernel branches found no other `abi::display` constant at 32 or 33. `gui::protocol` event 22 was free then; the stack plan later found MaK-WSL's window-frames-1 (stacked earlier) using 22 for SHOWN, so SUBPIXEL is event 23, free across origin/main, window-frames-1 and MaK's other unmerged branches (their `gui/src/protocol.rs` and `idl/window.idl`); display messages 32 and 33 were checked again on every TheKernel branch and kept.

## K238: HE-AAC - SBR and PS

**What it is.** HE-AAC (AAC+) codes only the lower half of the spectrum with AAC-LC at half the sample rate. The upper half is rebuilt from it by *spectral band replication* (SBR): a few bits a frame describe the high bands' envelope and noise. HE-AAC v2 adds *parametric stereo* (PS): one channel is coded, plus a few parameters (level and phase differences, correlation) from which the decoder makes two. Most internet radio and many podcasts are HE-AAC. Before this branch the `aac` crate refused them ("SBR signalled as its own core").

**What changed:**
- `aac::sbr` (ISO/IEC 14496-3 4.6.18):
  - the header, time/frequency grid, delta-coded envelopes and noise floors (Huffman books);
  - the master and derived frequency tables;
  - 32-band QMF analysis and 64-band synthesis;
  - inverse filtering, HF generation, envelope adjustment with limiter and boost, smoothing, noise and sinusoids.
- `aac::sbr::ps`: hybrid filter banks, decorrelation with transient ducking, mixing with IPD/OPD.
- SBR payloads are found in fill elements (extension types 13 and 14). Both signallings settle it: *implicit* (an SBR payload in the first frame) and *explicit* (object types 5 and 29, sync extensions 0x2B7/0x548 in the AudioSpecificConfig). `Stream::rate()` is the output rate (twice the core's), and frames are 2048 samples.
- The tables (aac/src/sbr/tables.rs) are written by tools/sbr-tables.py from faad2's copy and checked complete. The frequency tables are tested against FFmpeg's algorithm, reimplemented independently.
- `play` says "HE-AAC" or "HE-AAC v2" for ADTS and MP4. The MP4 path starts the card at the first sample that decodes (the core rate and twice it are both prepared). Damaged samples before the first good one are counted, not played. A damaged ADTS frame's silence is 2048 frames with SBR.
- fuzz: the aac target expects 2048 samples with SBR, and tools/fuzz.sh seeds it with the HE-AAC files.
- audio-test.sh (TheKernel) plays the PS vector on TheTaaJ: `play tone.aac` must say `44100 Hz, 2 channel(s), HE-AAC v2`.

**Checked against reference decoders.** tools/he-aac-vectors.sh makes six files with fdk-aac's encoder (from tools/he-aac-signal.py's chords and sweeps) and decodes them with fdk-aac's and faad2's decoders. The files and the references are in aac/testdata/he; the tests compare our output to them as a signal-to-noise ratio:

| File | What | Reference | SNR (dB) | Threshold |
|---|---|---|---|---|
| mono | SBR, 44.1 kHz | fdk-aac | 80.0 | 75 |
| mono32 | SBR, 32 kHz | fdk-aac | 76.7 | 72 |
| ps | SBR + PS | fdk-aac | 79.2 / 76.2 | 72 |
| stereo | SBR, channel pair | faad2 | 93.0 / 84.6 | 80 |
| stereo48 | SBR, 48 kHz pair | faad2 | 89.2 / 59.6 | 55 |
| coupled | SBR, coupled pair | faad2 | 82.6 / 82.6 | 78 |

## K231: subpixel text and its setting

**What it is.** An LCD pixel is three stripes, red, green and blue, side by side. Text drawn at the stripes' resolution (with a filter against colour fringes) is sharper than grey anti-aliasing. Most panels are RGB from the left; some are BGR, and on those RGB subpixel text looks worse than grey.

**What changed:**
- `ttf::Render.bgr`: after the LCD filter, red and blue are swapped in each pixel. The filter is symmetric, so this is exactly BGR rendering.
- `gui::subpixel` (new): the setting `desktop.text`, `grey`, `rgb` or `bgr`, read untrusted (`gray` accepted, surrounding spaces trimmed, anything else refused).
- The display reads and watches it (`taaj::settings::Watched`), as the theme. `abi::display::SUBPIXEL` (32) sets it from the shell (`display text grey|rgb|bgr`), the settings window's new "Text" row, or the search ("text bgr"). The display's own glyphs (notices) use it. Every window is told (`gui::protocol::Event::Subpixel`, event 23): a new window if not grey, a window taken back after a display restart always.
- `taaj::app::App` keeps it and sets it on its glyphs before each draw. The terminal, the editor and the IME draw with it; the counter ignores it (bitmap font).
- gui-test (TheKernel) turns it to BGR and back, and checks that the display and the terminal were told.

## K271: links' addresses and each pane's line discipline through a crash

**Links.** The first pane's grid is init's kept memory itself, so its links (OSC 8, `console::Grid`'s link table) already survived. The other panes are written down as text with escape sequences (`Grid::kept_text`, term-28). A link became plain text there. Now each link is written as OSC 8 around its cells (`\x1b]8;;ADDR\x1b\\` ... `\x1b]8;;\x1b\\`), each line opening and closing its own. `kept_link` gives a cell's look without the underline that `look()` adds for links, unless the cell had it. A link whose address was altered (`LINK_ALTERED`: cut, characters taken out) or no longer used is written as text in its look. It never comes back as a link that looks whole but points elsewhere.

**The line discipline.** Before, a restarted terminal started every pane in the discipline's default mode with nothing typed, the first pane's too. A program in raw mode (an editor, `less`) got cooked keys until it asked again. The shell at its prompt reads raw keys (SIGNALS|PASTE, 0xc) for its own line editor, so it was also left cooked. A half-typed canonical line (`read` in a script, `cat`) was lost.
- `gui::terminal::write_typed` / `read_typed` (host-tested): `[WRITTEN|mode][length u16 LE][line]`. `read_typed` refuses:
  - no WRITTEN mark (all-zero memory: see Bug 3);
  - mode bits it does not know;
  - a line longer than LINE_MAX, or cut short;
  - a line that is not UTF-8 or holds a control character;
  - any line in a raw mode.
- term: a typed area after the kept header, one slot per pane (KEPT_TYPED, rounded to 64; KEPT_MAGIC "TPN4", so an older header is not read). `save()` writes every pane's mode and line. `discipline_back` builds the discipline through its own API (`Discipline::new`, `set_mode`, `key` for each character, output discarded): the discipline file is not touched. The first pane uses it when restarted, and so does each pane whose shell was taken back (`kept_shells_back`). The log says `[term] the first pane's line discipline was kept: mode 0x.., N bytes typed` and `[term] window W: pane P's line discipline was kept: ...`.
- boot64-test's TERMINAL_KEYS types `echo sam` in tab two before the crash and `e shell` after it. EXPECT_TERMINAL wants `echo same shell` (k271-crash-1's line, now typed across the crash) and the two new log lines.

## K127: sticky keys' latches shown and said, mouse keys' speed, the voice's page

**Latches.** With sticky keys on, a modifier let go alone is *latched* (it applies to the next key), and let go twice it is *locked*. Nothing showed which, so the user had to remember, and someone who cannot see had no way to know.
- `input::access::latches()` gives each group (Shift, Control, Alt, Super; left and right together, AltGr as Alt) as Off, Latched or Locked. A modifier held down shows what it was before the press. `latches_said` puts a change in words ("Shift latched", "Control locked, Shift off").
- The display: `latches_now` after every key and every change of sticky keys. While sticky keys is on, the panel has a 64-pixel indicator (`gui::desktop::latches`, room made like the power indicator's, between the task bar and the power indicator). It shows S, C, A and W for a latched group, with a bar under a locked one. Each change is logged (`[display] sticky keys: Shift latched`) and said with the screen reader on.

**Mouse keys' speed.** `input::mousekeys::SPEEDS`, five levels of the acceleration curve:

| Level | Moves to full speed | Pixels a move at full speed | |
|---|---|---|---|
| 0 | 60 | 10 | slowest |
| 1 | 45 | 20 | slow |
| 2 | 30 | 30 | X's defaults (`MouseKeysAccel`) |
| 3 | 20 | 45 | fast |
| 4 | 10 | 60 | fastest |

- Each level keeps X's 160 ms delay and 40 ms interval. `MouseKeys::set_speed` moves a move under way to as far along the new curve as it was along the old one.
- `abi::display::MOUSE_KEYS_SPEED` (33) sets it from the shell (`display mousekeys speed N`), the search ("mouse keys fastest"), or a new "Mouse speed" row on the Keyboard access page.
- It is kept in `desktop.access` as `mousespeed-N` after the other items. It is written only when it is not 2, so each state has exactly one value, and it is kept while mouse keys is off too. Read untrusted like the rest: one digit, 0 to 4, not 2, in its place.

**The voice.** settings has a "Voice" page beside "Volume and mute", with speed (slow 90, normal 130, fast 200, fastest 300), pitch (low 85, normal 115, high 160) and loudness (quiet 40, normal 80, loud 100). Each button writes `speech.rate`, `speech.pitch` or `speech.volume` on settings.change (unguarded, so no manifest change). The speaker already watches those (voice-1): the next words are in the new voice, and it is the voice at the next start. The page shows what is kept, read through `speech::Voice::take` as the speaker reads it. A compile-time check keeps every button inside the speaker's ranges, with the middle ones the defaults.

## Bugs

1. **K238: fdk-aac's decoder is not a reference for SBR channel pairs.**
   - Evidence: for the stereo files our output and fdk-aac's agreed in the low band (the LC core, about 84 dB) but only at 20-30 dB above it. faad2 (built from source) and ours agreed at 60-93 dB on the same files. fdk-aac's output also starts 962 samples later than ours and faad2's.
   - Cause: not found in fdk-aac. Two decoders written independently (faad2 and ours) agree closely, and fdk-aac's mono and PS output agree with ours at 76-80 dB. So the difference is in fdk-aac's handling of SBR channel pairs, not in our pairs.
   - Fix: the pairs' references are faad2's (tools/he-aac-vectors.sh).
   - Proof: the table above. The LC core matching fdk-aac at 84 dB (at most 1 LSB) is the first time the LC decoder was checked against fdk-aac.
2. **K238 and K231: tests that a wrong change passed.**
   - Evidence: hand mutants survived. In K238, a smoothing window with its weights reversed, and the CRC bits of an SBR payload not skipped. In K231, BGR rendered as RGB (the swap test compared two renders of the same mode).
   - Fix: tests for the smoothing window and a CRC payload, and in ttf an RGB left-edge check: at a row's first inked pixel, red is at most blue for RGB.
   - Proof: the same mutants are now killed.
3. **K271: all-zero memory read as "raw mode, nothing typed".**
   - Evidence: the first typed format was `[mode][length][line]`. A pane slot never written (fresh kept memory, or a pane opened after the last save) is all zero, and mode 0 is a valid mode: every keyboard flag off, which is raw mode. A terminal restarted after such a save would have put a canonical shell pane into raw mode.
   - Fix: the WRITTEN bit (0x80) in the first byte. `read_typed` refuses a slot without it, and the pane keeps the default mode.
   - Proof: the test `what_a_crash_left_is_read_untrusted` (all-zero slot refused); the mutant without the mark is killed.
4. **K127: a slower speed set during a move jumped to a crawl.**
   - Evidence: the first `set_speed` clamped the move's step count to the new curve's `time_to_max`. At full speed under X's curve (count 30), level 0 (60 moves to full) continued at step 30 of 60, which is 4 pixels, not its full speed of 10. The test `a_slower_speed_takes_a_move_under_way_down_to_its_top` failed.
   - Fix: the count is scaled by the ratio of the two curves' lengths.
   - Proof: that test, and a mutant that keeps the count unchanged is killed.

## Tests

- **K238:** 15 new host tests in aac/src/sbr/tests.rs:
  - the six files against their references;
  - the Huffman books;
  - the QMF window and noise tables, and analysis and synthesis against their formulas; the two banks together double the rate, amplitude within 40 of 8000;
  - the frequency tables against FFmpeg's algorithm;
  - every header gives sound tables or is refused;
  - made-up payloads, and changed or cut frames: no panic;
  - explicit and sync-extension configs;
  - the PS matrices; maths; the smoothing window; a CRC payload;
  - speed (ignored by default): 211 times real time.

  The config test now expects HE-AAC configs to be read, not refused. Fuzz: 300 s, coverage 3508, corpus 976, no crash. 12 hand mutants, all killed. Clippy clean.
- **K231:** ttf `bgr_subpixels_are_rgbs_mirrored_in_each_pixel` (with the RGB edge check); gui `subpixel` (3 tests), protocol round trip and broken events, glyphs `bgr_subpixels_draw_rgbs_red_as_blue`. gui 311 tests pass. 9 hand mutants, all killed.
- **K271:** console `a_grid_kept_as_text_keeps_its_links` (101 pass); gui `terminal::typed` (2 tests). 8 hand mutants, all killed:
  - typed: the written mark left out; control characters taken; a line in a raw mode taken; a full line refused; unknown mode bits taken;
  - links: an altered address kept as a link; a link left open at a line's end; two links side by side run together.
- **K127:** input `latches_are_shown_and_said_per_group`, `latches_are_said_as_they_change`, `its_speed_is_a_level_and_changes_the_curve`, `a_slower_speed_takes_a_move_under_way_down_to_its_top`, and access_kept extended (every state with five speeds written and read back, eight new refused values). gui `the_sticky_keys_indicator_has_room_beside_the_power_indicator`. input 229 and gui 314 pass. 14 hand mutants, all killed:
  - latches: a latched modifier pressed again shown off; the right key of a group hiding the left's; AltGr shown as Super;
  - said: unchanged groups said; the wrong word for off;
  - speed: fastest made fast; a level past the end taken as the top; a move keeping its count;
  - kept: the default read, or written; the speed's place shared with mousekeys; `with_mouse_speed` keeping the default;
  - desktop: the power indicator over the latches; the clock moved.
- `cargo check` of display, settings, shell, search, term, play, edit, ime, counter: clean.

**Boots** (x86_64 under KVM on a loaded shared machine, each run alone in this worktree):
- `make boot64-test` passed (K271). The log has `[term] the first pane's line discipline was kept: mode 0xc, 0 bytes typed` and `[term] window 2: pane 1's line discipline was kept: mode 0xc, 0 bytes typed`. The shell at its prompt holds its half line in its own line editor (raw mode 0xc), so the discipline had nothing typed. `echo sam`, typed before the crash, and `e shell`, typed after it, ran as `echo same shell` in the same shell process.
- `make gui64-test` passed twice (K231, K127):
  - `[display] subpixel text bgr - told to 2 windows` and `[term] window 1: subpixel text bgr`, and back to grey;
  - `[display] sticky keys: Shift latched`, `... Shift locked`, `... Shift off`;
  - `[settings] desktop.access=mousespeed-4`, then `off` again.

  In one run a screen picture taken with Shift locked showed the panel's indicator: an S with a bar under it, left of the clock.
- `make audio64-test` passed (K238): `play: tone.aac: 1207 ms at 44100 Hz, 2 channel(s), HE-AAC v2, played`. The driver played its 231832 bytes, it said its lead, and the recording has its second of sound.
  - Two earlier runs failed on the two beeps mixed (577920 and 576960 bytes, not 576000: 10 and 5 ms of mixer padding while every boot slot of the machine was busy). That is the mixer's timing under load (K240's area), not this branch. On those runs' logs every other check passed (run offline).
- `make quickboot64-test` passed (the boot for use reached the shell in 1.54 s). `make aarch64-test` passed (all its boots).

## What is still missing

- **Real hardware:**
  - subpixel text needs a real LCD to judge, RGB and BGR (QEMU's screen is a picture);
  - HE-AAC on a real card was not heard, only checked numerically and through QEMU's HDA.
- K238: no SBR *encoder* (nothing records HE-AAC). Low-power SBR and the downsampled mode (HE-AAC decoded at the core rate) are not done. Neither is needed to play the files people have.
- K231: vertical (V-RGB) panels are not handled. Gamma is not changed for LCD text.
- K271: a pane whose line discipline is refused starts in the default mode, as before. The first pane's half line is put back into the discipline, but its echo (already on the screen in the kept grid) is not drawn again.
- K127: the latch indicator shows letters, not icons, and a reader user hears changes, not the current state on demand.
- tools/aac-books.py, cited by aac/src/tables.rs, is still not in the tree (found in step 0; not this branch's).

## The goals

- Play the HE-AAC files people have (radio, podcasts) as well as reference decoders do.
- Draw text as sharp as the panel allows.
- Keep what a pane was doing at its keyboard through a crash of the terminal.
- Let someone who cannot see the panel know what sticky keys holds, and set the voice and mouse keys to suit them.

## Testing note

Booted here: boot64-test, gui64-test, audio64-test, quickboot64-test and aarch64-test (see Tests). Boot tests that cover the branch:
- `make audio64-test`: `play tone.aac` (HE-AAC v2), its bytes, lead and sound (TheKernel's audio-test.sh).
- `make gui64-test`: `display text bgr` and back; sticky keys' latches said; mouse keys' speed kept.
- `make boot64-test`, `boot64-uefi-test`, `intremap64-test`: TERMINAL_KEYS types half a line in tab two before the terminal's crash and the rest after it; EXPECT_TERMINAL wants the line disciplines kept.
- `make aarch64-keys-test`: no TERMINAL_KEYS; unchanged.

Do not run two `make *-test` at once in one tree. Each make bumps the bootloader's revision and writes build/image64.iso again, while the other's QEMU reads it lazily. The first gui64-test here booted a half-written image: the shell died with an instruction fetch fault at a page boundary, over and over.

By hand, in `make gui64`:

| Do | You should see |
|---|---|
| `play` an HE-AAC or HE-AAC v2 file (radio, a podcast; `.aac` or `.m4a`) | it plays at full bandwidth; the line says `HE-AAC` or `HE-AAC v2` |
| settings, Text: LCD rgb, then LCD bgr (or `display text bgr`) | the terminal's and the editor's text drawn with coloured fringes; on a real BGR panel, bgr sharper than rgb; grey again with grey |
| In a second tab type `echo hal`, then `display crash terminal` in the first, then Ctrl+Page Down and `f` Enter | `half`: the half line was kept, and so were the shell and its raw mode |
| `printf '\033]8;;https://example.org\033\\link\033]8;;\033\\\n'` in a second tab, then crash the terminal | after it comes back, the link still opens its address |
| `display sticky on`, then Shift pressed and let go, twice, then a third time | an S in the panel, then a bar under it, then nothing; with the screen reader on (Ctrl+Alt+S): "Shift latched", "Shift locked", "Shift off" |
| settings, Keyboard access, Mouse speed 0 to 4, with mouse keys on | the keypad moves the pointer slower or faster; kept after a reboot (`setting get desktop.access`) |
| settings, Sound, Voice: speed fast, pitch high (screen reader on) | the next words in the new voice; `setting get speech.rate` says 200 |
