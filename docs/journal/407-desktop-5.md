# German and French keyboards, dead keys; a media player; the browser's design; two screens measured (desktop-5, K234, K236, K235, K232)

*Journal entry #407 · MaK-WSL/desktop (Track F of the night of 2026-12-09): K234's first step, K236's first application, K235's design, and what two monitors need (K232). Stacked on `desktop-4`.*

## What was missing

- **Two keyboard layouts**, US and Dvorak (K116), ASCII only: no umlauts, no é, no AltGr, no dead keys. K234 asks for "more keyboard layouts than US and Dvorak", and input methods.
- **No media player** (K236): `play FILE` plays a WAV file from the shell (K48), with nothing to see and no pause.
- **No plan for a browser** (K235): which one, in what order, and how it fits the microkernel.
- **One screen** (K232).

## What was done

### K234: German and French, AltGr, dead keys (`input`)

- **The layouts' tables are characters**, not ASCII bytes, and reach scancode 0x56 - the ISO keyboards' extra key beside the left Shift. Each layout has plain and shifted characters, and **an AltGr layer** where it has one: there the right Alt is AltGr, a third layer, not Alt (AltGr+Q is `@`, not ESC q). US and Dvorak are as they were, their right Alt an Alt.
- **German (`de`, QWERTZ):** z and y swapped, ü ö ä ß on their keys, the digits' row with Shift as German keyboards have it (`! " § $ % & / ( ) = ?`), AltGr's `@ € { [ ] } \ ~ | µ ² ³`, dead `´ ` ^`.
- **French (`fr`, AZERTY):** A and Q, Z and W swapped, M beside L; é è ç à on the digits' row and the digits with Shift; ù beside M; AltGr's `# { [ | \ ^ @ ] } €`; dead `^ ¨`, and dead `~` and `` ` `` on AltGr.
- **Dead keys, the first input method:** a dead key's character is a combining mark (U+0300, U+0301, U+0302, U+0303, U+0308); it makes nothing itself and waits. The next character takes it: a letter it combines with becomes one precomposed character (`input::compose`: ^ then e is ê, ´ then E is É, ~ then n is ñ), a space makes the accent alone, anything else comes as it is with the mark dropped. A second dead key replaces the first.
- **Caps Lock** flips only letters whose Shift is their capital: French é stays é (its Shift is 2), German ü becomes Ü.
- **Chosen while running:** `display layout de` or `display layout fr` - the shell lists `Layout::ALL`, the display takes the name, nothing else changed.

### K236: a media player (`player`)

- **`player FILE`**, on the toolkit (K118): the file's name, where the playing is and how long the file is ("1.2 s of 5.0 s, playing"), a Play/Pause button and a Stop button. Space plays or pauses, Escape stops, Tab and Enter as in every toolkit window; the screen reader says "playing", "paused", "stopped" (K127). It starts playing when it opens.
- **The file is read whole** (at most 32 MiB, three minutes of CD-quality stereo), then played a message at a time; between two messages the window's events are looked at without waiting (`Window::event_by(now)`). The card takes a message when it has room, so the window answers within one message's time, under a tenth of a second at 44.1 kHz - no thread needed.
- **Pause** stops the card and keeps the place; Play starts the card there. Played to the end, it drains the card and goes back to the start.
- **WAV's header in one place:** `taaj::wav` (`header`, `Format`, new), moved out of `play`; both use it.
- **Its manifest** gives it its window, the sound card and the files it reads, as `play`'s (read-only).
- **FLAC** (the plan's "WAV/FLAC") is not in this step: a FLAC decoder is its own piece of work (LPC, Rice codes, stereo decorrelation), host-tested against the reference's output - next.

### K235: the browser's design (`docs/browser.md`)

- **Step 1: NetSurf's framebuffer front end, ported** - real HTML and CSS 2.1, about 300k lines of portable C, already drawing into a pixel buffer as TheTaaJ's windows are. Fetching through TheTaaJ's own TLS and TCP (no libcurl), images through the `image` crate (one decoder in the system), fonts through `ttf`, statically linked (no K216).
- **Step 2, later: Servo** (Rust: safe, portable where Rust's std is, a library), after K216 and K230, its JavaScript interpreter-only first so that W^X stays.
- **The microkernel's part:** the browser is started with only its window, a network channel and its own directory - a page that takes over the renderer has nothing else to reach; one process per site later is how every TheTaaJ program is started anyway.

### K232: two screens, measured - not built

- **virtio-gpu can show two monitors** with no change to how the display draws: one resource twice as wide, and scanout 1 shown its right half (SET_SCANOUT takes a rectangle of the resource). The display would see one wide screen.
- **It does not fit:** the GPU's DMA memory is one object of at most `abi::device::DMA_PAGES_MAX` pages, 2 MiB. One 800x600 screen is 1.9 MB; two 640x480 screens are 2.4 MB. Two screens of a useful size need the resource's backing in several pieces (RESOURCE_ATTACH_BACKING takes a list) from several DMA objects - a change to how init grants a driver DMA memory (TheJat-WSL's file) and to the kernel's limit, a decision to ask for, not to take tonight.
- **A scale per screen** follows from two screens; one screen's scale is chosen by its pixels already (K124).

## Bugs

1. **The media player left the test disks too little room.** Evidence: on the whole stack, `deskbench64-test`, `gui64-test`, `screen64-test`, `audio64-test` and `edit64-test` all stopped at once with `FAIL: disk-room: build/gui64.log.disk has 148 blocks free of 3072 (592 KiB) after its files; its tests need 192 at least (TEST_DISK_MIN_FREE)`. Cause: `player` is 487 KB (119 blocks) - like every program that draws text it carries the shaper and Unicode's tables - and it was a `DISK_PROGRAMS` line, so it went on every 12 MiB test disk, which had about 262 blocks free before it (the Makefile's measurement of 2026-12-07 plus what came since). Making the test disks bigger would change what the ahci, nvme, usb and aarch64-pci tests check (they check the 12 MiB). Fix: a new list, `APP_PROGRAMS` (one `+=` line each): the applications go on the two run disks (`make run64`'s and AArch64's) and on the disks of the tests that use them - `make-test-disk`'s third argument, here only `audio64-test`'s - packaged and signed like the others. That one disk, still 148 blocks free with the player on it, is 16 MiB (`BOOT_TEST_DISK_BLOCKS`, as the HTTP disks have their own size); the 12 MiB of the others is unchanged (growing it is sysinfo-1's). Proof: the five tests, rerun on the fix, passed (Testing note).

2. **audio64-test's mixing check read the player's tone.** Evidence: with the player last, `FAIL: the two beeps were not mixed`; the tones file said `mixed: last tone at 6352 ms, 249 ms long; 440 Hz in 0 of 4 windows` - the player's 735 Hz, not the 3 s mix. Cause: `mixed-tones.py` looked at the recording's last tone. Fix: the longest (the 3 s mix) - the same change as sound-3's (K237 put tones after the mix too), so the two merge without a conflict there. Proof: audio64-test passed (Testing note).

## What is left

- **K234:** input methods for Chinese, Japanese, Korean and the Indian scripts (a candidate window in the display, a dictionary per language) - the dead keys are the first, simplest one; more layouts (`gb`, `es`, `it`, Indian scripts' InScript).
- **K232: scatter-gather DMA for the GPU, before two monitors.** The GPU driver's screen is one DMA allocation, and a grant is capped at `abi::device::DMA_PAGES_MAX` (2 MiB): one 800x600 screen at 4 bytes a pixel (1.83 MiB) fits, a second does not, nor one 1024x768 screen (3 MiB). virtio-gpu takes a resource's memory as a list of pieces (RESOURCE_ATTACH_BACKING's entries), so the driver can back each screen with several grants of up to 2 MiB, one entry each; the display then maps them as one framebuffer (or composes per piece). Only after that can a second scanout get its own resource and the per-screen scale (done here) be used on two screens. Touch screens and gestures, with K220's touchpads.
- **K235:** the port itself, in the order `docs/browser.md` gives.
- **K236:** FLAC (above); a seek bar; a list of files; video (codecs; K217's hardware decoding); email, an office suite, an installer window.

## Testing note

- `make audio64-test`: last, `player tone.wav &` - the log's `[player] tone.wav: 250 ms at 22050 Hz, 1 channel(s)`, `playing from 0 ms`, `played to the end, 250 ms`; the driver's sixth stream (44096 bytes); a fifth tone in QEMU's recording, 735 Hz for 250 ms.
- `cd input && cargo test` (83): `every_layout_s_tables_cover_every_key`, `german_is_qwertz_with_umlauts_altgr_and_dead_keys`, `french_is_azerty_with_its_digits_on_shift`, `marks_compose_with_the_letters_they_go_on`, and the US and Dvorak tests unchanged.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (the ones `touched-parts.py` picks for the display, gui and the wm protocol). `audio64-test` passed after bugs 1 and 2: the player's lines (`[player] tone.wav: played to the end, 250 ms`), the driver's six streams, the five tones.
