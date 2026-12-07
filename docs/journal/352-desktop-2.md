# A voice, and the screen reader (desktop-2, K127)

*Journal entry #352 · MaK-WSL/sched, 2026-12-04, the desktop lane's next item at the user's choice ("Screen reader + small voice"). K127's last part: a screen reader, with a voice of TheTaaJ's own - the first piece of Era 11's voice. Written in the day and built, its host tests run; its boot test runs in the night test, as the user asked (2026-12-04: "do the development only, we will do the testing later on at the night").*

## What was missing

K127 gave the desktop keys for everything, high contrast and a magnifier (entries 229, 239, 240). It left the screen reader, because TheTaaJ had no voice: nothing could turn text into sound. A person who cannot see the screen could not use the desktop at all.

## What was done

### The voice: the `speech` crate (new)

English text in, 16-bit samples out, with no recordings, no dictionary and no model: about 350 rules and a page of numbers. It is the voice of a 1980s talking computer, which is what a screen reader needs: clear, fast and small. It is `no_std`, pure logic, and tested on the host. There are three steps, a file each:

1. **Words** (`text.rs`):
   - numbers are written out, up to 15 digits ("1024" is "one thousand twenty four"), with decimals and a minus;
   - longer runs of digits, and runs with a leading zero, are said digit by digit;
   - a symbol is named where it would otherwise be lost ("/" is "slash", the dot in "main.rs" is "dot");
   - camelCase is split into its words;
   - words in capitals of up to four letters, and words with no vowel, are spelled ("CPU", "rs");
   - punctuation becomes pauses (160 ms in a sentence, 320 ms after one), and a question is marked.

   A single character alone (a key echoed) is said by its name: "." is "dot", not a pause.
2. **Sounds** (`rules.rs`):
   - each word becomes phonemes (ARPAbet) by the letter-to-sound rules of the US Naval Research Laboratory's report 7948 (Elovitz and others, 1976). It is a US government work, so it is in the public domain;
   - before the rules, a list of about 70 words the rules get wrong (UI words among them);
   - letters have their names, for spelling.
3. **Sound** (`synth.rs`, `phoneme.rs`): a formant synthesizer in the manner of Klatt's (1980).
   - **Each phoneme:** its first three formants (after Peterson and Barney for the vowels, Klatt for the consonants), its length, and its noise.
   - **The sources:** a glottal pulse (Rosenberg's shape, a 256-point table) at the voice's pitch, and noise (xorshift).
   - **The filters:** they go through a cascade of resonators for F1-F3, plus a fixed F4; fricatives also go through a parallel resonator.
   - **Moving between phonemes:** the formants glide every 5 ms.
   - **Stops:** a closure, a burst, and 30 ms of breath before a vowel.
   - **Pitch:** it falls over each phrase (1.12 to 0.84 of the voice's 115 Hz) and rises at a question's end. Long vowels are accented.
   - **Loudness:** each utterance is brought to 80% of full scale.
   - **Arithmetic:** the filtering is integer arithmetic only (Q14 coefficients, i64). So it is as fast with AArch64's soft float as on the PC: about 150 times faster than real time on this host. `cos` and `exp` are its own, with no libm.

`cargo run --example wav -- OUT.wav "text"` writes what it says to a WAV file on the host, to listen to.

### Saying it: `taaj::speaker` and `say`

- **`taaj::speaker::Speaker`** (new) is a voice for a program, on a thread of its own:
  - `say(text)` returns at once. The text goes to the thread on a channel, and the thread does the slow parts: the synthesis, and the card, which takes samples only as fast as they are played.
  - **Only the newest text is said:** a new text cuts off the one being said, and of several waiting only the last is said. A screen reader's text goes stale as the user moves on.
  - **The thread** runs at the default priority, below the program's own, so the program's loop never waits for the voice.
  - **The card is found by "audio"** (`Audio::find_in`, new: for a service whose names are a granted channel). It is looked for when there is first something to say, and again no more than every 10 s if there is none.
  - **The stream** is started for each utterance and ends with it: a stream left started keeps the mixer mixing silence.
  - **A card that takes only 44.1 kHz stereo** is given each sample four times.
  - **Its log** gives each utterance's length (`[speaker] said: N ms`, `cut off by newer text`), never its words: the text may be what the user types.
- **`say TEXT...`** (new program, on the disk: `DISK_PROGRAMS += say`, manifest `uses audio`) speaks its words at 22.05 kHz mono, for any program or script. It prints `say: N ms at 22050 Hz, played`.

### The screen reader

**On and off:** Ctrl+Alt+S, `display reader on|off` (new: `abi::display::READER`, 18), or the settings window's new row "Screen reader". Ctrl+Alt+S works at the lock screen too: it is checked before the system's screen takes every key, because that is where it is needed most.

**Where the voice lives:** in the terminal. The display's start-up handles are full: it has eight, the kernel's most (`SPAWN_HANDLES_MAX`, which is also `process_wait`'s limit). So it cannot be given the names channel the voice needs (see Bugs). The terminal has room, and the display already has a terminal-only event (`Event::Launch`). So:
- `term.service` gets `grant names send` and `uses audio`;
- the display decides what is said and sends it to the terminal as `Event::Speak` (new, terminal only; empty means stop);
- the terminal's `Speaker` says it.

The synthesis also stays out of the process that draws the screen.

**What is said:**
- **The window that gets the focus:** "terminal, window".
- **The panel's menu when it opens:** "Menu. 1, terminal. 2, counter. ...". The digit chooses an entry.
- **Moving or resizing by keys:** started and ended. A window minimised is said too.
- **Notifications:** "Notification: ...".
- **The system's screen** (Ctrl+Alt+Delete, the lock): what changed, and its heading when it is a new one. A passphrase being typed is said as "star" for each key and "deleted" for a Backspace, as the screen shows it, never the key itself.
- **When the reader is turned on:** "Screen reader on." and the window with the focus. **Turned off:** "Screen reader off.", said before it goes quiet.

**Every window is told:** `Event::Reader`, as with high contrast, when the reader changes and to a new window while it is on. A window with something to say sends `Request::Say` (at most `SAY_MAX`, 240 bytes; `Window::say`). The display says it **only if that window has the focus**, so a window behind cannot talk over the one being used. What each window says:
- **The terminal:** what it shows, once its output has paused for 150 ms (`gui::spoken::Spoken`):
  - the pieces of one output are said as one, not each cutting off the one before;
  - colour and cursor escape sequences are left out, even when one is cut in two between pieces;
  - a character rubbed out by Backspace goes too;
  - of a long output, the last 240 bytes are said, from a line's start;
  - the keys typed are said as they are echoed, so a passphrase the shell reads with echo off is not said.
- **The editor:** the line moved to ("blank" for an empty one), the character typed, or the character moved over ("end" past the last) - `Editor::spot` and `spoken`. Nothing is said while a dialog or a menu has the keys.
- **The toolkit's applications** (`App::read`): the widget with the focus, with its row's label: "High contrast, on, button", a field's text with "edit", a list's row with "3 of 7" (`Form::spoken`). The settings window also says what a click set; calc says the keys pressed and "equals ..."; the file manager says the row moved to.
- **counter:** the new count.

## How it will be checked (the night test)

- **`speech64-test`** (new, in `make test64`) uses the same card and recording as `audio64-test`:
  - `say hello from the taaj, one two three`, then `say` with no words (its usage);
  - `display reader on`, then the first utterance said whole, then `display reader off`.
  - **The log:** `say`'s line, the reader on and off, its windows told, the terminal told, `[speaker] said: N ms`, and no "no voice", no card failure.
  - **The recording**, measured on the host by `speech-wav.py` (new):
    - it is cut into 40 ms frames, and each loud frame's pitch is found by autocorrelation (70-300 Hz);
    - its utterances, end to end, must be as long as `say`'s and the screen reader's together, within a quarter (QEMU's recording drops the silences between them: bug below), voiced for 1.5 s at least, at a median pitch of 90 to 145 Hz;

    A beep, noise or silence fails: on the host, a 441 Hz square wave measures 220 Hz, and the synthesizer's own sample 117 Hz.
- **Done in the day:**
  - the speech crate's 17 host tests, now in `kernel64-test` (`cd speech && cargo test --release`). Among them, any text (300 random ones, of letters, digits, symbols, control bytes and wide characters) and the voice's extreme settings are said without a panic, in a sound of bounded length;
  - the gui crate's tests, with the new ones: Say and Reader and Speak there and back, the terminal's `Spoken`, the editor's `spoken`, the form's `spoken`;
  - `servicefile`'s check of every service file;
  - `idl-check`, with the new messages described: `idl/window.idl`'s `Say` (8), `Reader` and `Speak`, and `idl/display.idl`'s `Reader` (18). The protocols crate and C headers were written out again, and four lines were added to `idl/abi.lock`: additions, so no version changes;
  - every program built for both CPUs.

## Bugs

1. **The display could not be given the voice's channel.**
   - **Evidence:** `servicefile`'s test of the real service files failed after `grant names send` was added to `display.service`: `display.service: Error { line: 0, what: "more than 8 grants" }`.
   - **Cause:** a process can be started with at most 8 handles (`abi::SPAWN_HANDLES_MAX`), and the display already had 8. The same constant is `process_wait`'s limit, so raising it would have changed a kernel interface for one handle.
   - **Fix:** the voice moved to the terminal (above). `display.service` is as it was.
   - **Proof:** `servicefile`'s tests pass (11), and `term.service` reads with its new grant, before the conditional `screen.text`. The terminal finds its kept text by what it is (memory as big as a grid), at handle 4 or 5, and its names only if handle 4 is a channel.
2. **A lone comma would have been nothing to say.** The test said ","'s phonemes were empty: a comma is a pause. But when "," is echoed as a key, it must be said. A single character alone is now said by its name. The test now checks that punctuation in a run (",,") is still nothing.
3. **"close" in the rules is the verb.** The NRL rules make "CLOSE" "K L OW Z", the verb, which is what a close box does. The rules' test was changed to say so, rather than the word list made to say "K L OW S".
- **`libc/Cargo.lock` did not have the `speech` crate** (the night test of 2026-12-07: ready-check stopped it before test64 - "libc/Cargo.lock is not in step with its Cargo.toml"). The cause: `speech` joined libc's workspace, and the lock file was not written again, so `cargo --locked` refused it. Fixed by `cargo metadata --offline` in `libc`: the lock gained `speech` 0.1.0 and its place among the dependencies, nothing else. Proof: `tools/ready-check.py --full`: ready.
- **`speech64-test` wanted two utterances, and QEMU's recording has one** (the night test of 2026-12-07, try 2: "the recording does not hold the voice"; `speech64.log.voice`: one utterance of 5360 ms, voiced 3600 ms, median pitch 116 Hz). The voice was right: `say` made 1531 ms and the screen reader 2653 and 1122, and 1531 + 2653 + 1122 = 5306. The cause: the speaker starts its stream for each utterance and stops it after (above), and QEMU's wav backend writes only what the card plays, so the silences between them never reach the file. The fix: `speech-test.sh` adds up what `say` and the speaker said they made, and wants the utterances' whole length within a quarter of it, as well as 1.5 s voiced at 90 to 145 Hz. Proof: the night's own recording passes; a recording with no voice, and one with `say`'s alone, fail.
- **AArch64 thread-locals in the wrong place when their template is off its alignment** (the night test of 2026-12-07, try 2 and its retry: `aarch64-ground-test`, "ground: failed: the main thread's thread-locals start as the template says" and three more, 4 of 52). Not this branch's code, but found by it: since K205 (arch-k205, entry 350) an AArch64 program's segments keep their place inside a 4 KiB page, not their alignment, and with this branch's libc ground.c's thread-local template was 64-byte aligned and at 0x440de0, 32 bytes off it. lld puts the block at 16 + (address - 16) mod alignment after the thread pointer - 32 here; the code reads its first variable at TP+0x20 (`llvm-objdump`) - and libc's `area_layout` put it at 16 rounded up to the alignment, 64. They agree whenever the template is on its alignment, or the alignment is 16 or less, which is every program before. The fix: libc counts the AArch64 block's start as lld and musl do, from the template's address. Proof: with 32 bytes added to ground.c's constants (for the test only, not committed) the template was at 0x440e60, 32 off its alignment: the old libc failed the same 4 checks, the fixed one passed all 52; and `aarch64-ground-test`, `aarch64-thread-test` and `aarch64-std-test` (Rust's std, which keeps much in thread-locals) passed with the build as it is. x86_64 is not changed: its programs keep the old link, their templates on their alignment.

## What is left

- **A word typed into the terminal is said as its characters arrive**, grouped when typed faster than 150 ms apart. It is not said whole at the space, as some readers do.
- **The display's own words can be cut off by a window's text that comes right after.** For example, "Screen reader on. terminal, window" is cut off by the terminal's echo of the command's answer, which is said instead. A queue for the display's own words, said before the windows' text, would keep both.
- **Programs not built on `App`** (`view`, the image viewer) say only their title, when they get the focus.
- **The voice's settings** (pitch, speed, volume) are `speech::Voice`'s fields, not yet settings of their own.
- **There is no AArch64 sound card yet** (HDA over PCI only), so no voice there.

## Testing note

- `make speech64-test` writes these logs:
  - `build/speech64.log`: `say: N ms at 22050 Hz, played`, `[display] screen reader on`, `[term] window 1: screen reader on`, `[speaker] said: N ms`;
  - `build/speech64.log.wav`: play it on the host to hear the voice;
  - `build/speech64.log.voice`: `speech-wav.py`'s utterances and median pitch.
- By hand: `make run64 RUN_SOUND=pa` (new: a sound card that plays on the host's speakers, by QEMU's PulseAudio driver, which WSLg has; `alsa` or `pipewire` elsewhere), then Ctrl+Alt+S or `display reader on`, then Alt+Tab, Ctrl+Escape, or type in the terminal. Without `RUN_SOUND` there is no card, as before.
- `say Hello, world.`
- `cd speech && cargo run --example wav -- /tmp/x.wav "any text"` on the host.
