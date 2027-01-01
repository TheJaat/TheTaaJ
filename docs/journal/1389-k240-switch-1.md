# k240-switch-1 (M7, K240): the sound card chosen, and what plays moved between cards - `sound`, `audio.output`, a speaker unplugged mid-tone

*Journal entry · MaK-WSL, 2026-12-25. On origin/main (831046758); TheKernel k240-switch-1 on TheKernel's main (e5ffca9). TheTaaJ: hda (new src/cards.rs, lib.rs), the audio service (`mixer`), `usbaudio`, `volumed`, init, taaj's audio.rs, the new `sound` program and its manifest, usbaudio.service's comment, servicefile (settings.rs's comment, a test's list), the Makefile (DISK_PROGRAMS, the new `audioswitch64-test`, TEST64_PARTS), a new fuzz target (`audio_cards`) and its seeds in tools/fuzz.sh, K240's rows (docs/items/era-15.md, docs/lanes.md) and MaK-WSL's Now table. TheKernel: abi (`audio::PRESENT`, `CARDS`, `CHOOSE`, the CARD message, `Cards`, `card_name_ok`, `KEPT_OUTPUT` and its parse, their tests) and the new kernel64/scripts/audio-switch-test.sh. No kernel code change; no idl/ change (the audio protocol is abi's, not idl/'s).*

## Step 0: what was there (no rework)

- K240's row (docs/items/era-15.md, its audit of 2026-12-23) left: UAC2, feedback, a USB microphone, choosing and switching devices, HDMI and Bluetooth audio. UAC2 and feedback are done since (entries 1281, 1282).
- `git log --all -i --grep=K240`: usb-iso-1, k240-uac2-1, k240-feedback-1 - all merged. No branch chose or switched cards.
- The mixer had one card: init gave it the HD Audio driver's channel, or usbaudio's when there was no HD Audio card ("choosing between cards is K240's next step", init's comment).
- TheJat-WSL's **k219-a2dp-1** (unmerged, K219) makes btd serve a Bluetooth headset as the sound card `bluetooth.audio`, with abi::audio's requests (INFO, START, SAMPLES, DRAIN, STOP; RECORD answered NO_INPUT), on a named channel `bluetooth.audio.out` in init's table. Its journal leaves "K240's switching (MaK's)" to hand the mixer this card. btd is not touched here; the design takes any card by name and by those requests, so the headset is used once both branches are in (below).
- k242-voice-1 (unmerged) adds RECORD's flags byte to abi::audio; no request number is shared with this branch (13-15 are free on every branch of TheKernel).
- **The USB microphone: not built anywhere.** usb/src/audio.rs says "Not built here: recording (an isochronous IN endpoint of samples)"; usbaudio answers RECORD with NO_INPUT. See "What is still missing".

## Why

A machine has more than one sound card more and more often: the built-in one, a USB headset or speaker, a Bluetooth headset. Before this branch the sound went to one card, fixed at boot, and a USB speaker beside an HD Audio card was never used. K240 asks for choosing the device and switching when one is plugged in.

## Design

**Cards, by name.** init offers the mixer its cards on a channel of their own (the mixer's startup handle 0, which was the one card's requests): one message a card, `[kind, NAME]` with the card's requests as its handle (abi::audio's CARD message).
- `hda` (or `virtio-sound` on AArch64's and RISC-V's `virt`): built in, offered first.
- `usbaudio`: removable, whenever there is a USB controller.
- `bluetooth.audio`: removable, offered when init's table has `bluetooth.audio.out` - that is, once k219-a2dp-1 is merged. Nothing in this branch names btd's channel otherwise, so either branch works without the other.
init keeps the channel's sending end (in keeper), so more cards can come later.

**Which card: `hda::cards::Outputs`** (no I/O, tested on the host). The rules:
- The sound goes to the chosen card while it is there; else to the first card there, in init's order (the built-in one first). No choice (`auto`): the first card there.
- A card that goes (unplugged, or refusing the sound) gives the sound to the chosen card if it is still there, else to the first card there.
- A card that comes takes the sound only if it is the chosen one, or `follow` is set, or nothing played anywhere. So a speaker plugged in does not take the sound from the card being listened to, unless asked.
- A card that refused is not used again until it is chosen again, or seen gone and back (plugged in again). The built-in card is the last resort even so, as before K240 (the one card was always asked again).
- A card whose driver does not answer PRESENT (btd as k219-a2dp-1 has it: BAD_REQUEST) is `Unknown`: listed, and used only when chosen, since nothing says when it comes.

**Presence: PRESENT** (abi::audio 13), asked once a second of each removable card, the answer on a channel of its own that the mixer waits on with the rest - a driver not started yet (usbaudio before usb hands it the bus) leaves it unanswered and the mixer never waits for it. usbaudio answers 1 when a speaker is set up with its sound buffer. Built-in cards are not asked: a request wakes an idle HD Audio card from D3hot (K83).

**Moving what plays** (`Card::switch`, `follow_cards`). When `Outputs` says another card:
1. the old card's block in flight is waited for, and the old card is STOPped (what was in its lead, about 10 ms, is not heard: the gap);
2. the next `pump` STARTs the new card at the mixer's 48 kHz stereo (24 bits in 32 if it takes them, else 16) and sends the next block there.
Each stream's queue, resampler, volume and drain are the mixer's and stay as they were: a program notices nothing but the gap. Each card's driver makes the mixer's 48 kHz its own rate, as before (usbaudio and btd resample). `sent` goes on counting, so a draining stream's end is still found.

A card that refuses the sound (a SAMPLES or START answered DEVICE, its channel closed) - a speaker unplugged mid-tone, which usbaudio answers DEVICE - is marked `failed` and the block goes to the next card. With no other card, every stream ends with DEVICE as before.

**The choice: CHOOSE** (abi::audio 15): `[CHOOSE, follow, NAME]`, NAME empty for automatic. **CARDS** (14) lists the choice and every card with its flags (there, playing, removable): `abi::audio::Cards`, read untrusted. Both are the mixer's alone.

**Kept: `audio.output`** in settingsd, `auto` or a card's name, then ` follow` or nothing (`abi::audio::parse_kept_output`, read untrusted as `audio.volume` is). `volumed` watches it beside `audio.volume` and puts it on the mixer at the start, at each change, and again if the mixer comes back. The mixer never waits on settingsd (volumed's reason).

**`sound`**, a disk program (`uses audio`, `uses settings from settings.change`):
- `sound` lists the cards and the choice;
- `sound use NAME` moves the sound at once and keeps the choice (a name that is not a card is refused);
- `sound auto`, `sound follow on|off`.
There was no `audio` or `mixer` command: `audio` and `mixer` are the driver's and the service's program names.

**Recording** goes to the card the sound goes to if it has a way in, else to the first card there that has (RECORD answered NO_INPUT moves on to the next); TAKE and RECORD_STOP follow RECORD. A USB headset's microphone would so be used with its speaker - once usbaudio records (below).

## Bugs

1. **The first `Outputs` never asked a refused built-in card again** (found reviewing the diff, before any boot).
   - *Evidence.* The first version's `pick` took only usable cards, and a refused card stays refused until chosen again. With the HD Audio card alone, one DEVICE (a sound the controller would not start) left `current` None for good: every later START answered DEVICE until `sound use hda`. The first host test even asserted that (`only.failed(0)` then `current() == None`).
   - *Cause.* The rule for a speaker that refused (keep away from it until it is plugged in again) was applied to a card that cannot be plugged in again. Before K240 the one card was asked again by the next sound.
   - *Fix.* `pick` takes, as a last resort, the first built-in card even if it refused. The mixer's `refused` ends what was playing when the card it refused on is the one it would move to (as before K240), and START's retry stops there instead of asking the same card eight times.
   - *Proof.* `with_no_card_there_nothing_plays_until_one_comes` now asserts the last resort, that a card plugged in does not take over from it, that a second refusal with another card there moves to the other, and that a removable card is never a last resort; the mutants "no last resort" and "removable last resort" are caught.
2. **Three hand mutations survived the first tests.** Applying `follow` to a built-in card given later, using an `Unknown` card that was not chosen as a fallback, and `pick` taking the first card there before the chosen one: no test told them apart. Three tests added (`follow_is_for_cards_plugged_in_not_built_in_ones_given_later`, `a_card_that_does_not_say_is_not_a_fallback`, `when_the_card_playing_goes_the_chosen_one_comes_before_the_first`); all 17 mutations are now caught.
3. **A queued boot could have been built from a mutant** (this session's own process, not the code). The mutation script edits hda/src/cards.rs in place and runs `cargo test`; `make audioswitch64-test` was waiting for the test lock meanwhile, and once it got it, make would have rebuilt the mixer from whatever cards.rs held at that moment. Found while the first run was still waiting: the queued boot was stopped, the mutations run, the file checked back (its tests pass, its content restored by the script), and the boot started again. The image built and booted holds the real cards.rs.

## Tests

| Check | Result |
|---|---|
| `cd hda && cargo test --release` | 59 passed (13 new in `cards`: the built-in card plays and a new one does not take over; `follow`; a chosen card that goes and comes back; a chosen card not there yet; back to automatic; a refusing card, its refusal kept and forgotten on a re-plug; no card there; a card that does not answer PRESENT; names once and at most 8; three for the surviving mutants) |
| Hand mutations of `hda::cards` (17; script in the session's scratch) | all 17 caught, after the three tests added for the three that survived the first run (Bugs, 2) |
| `cd kernel/abi && cargo test --release` | 108 passed (5 new: `Cards` written and read back, every refusal - short, a cut name, follow 2, an unknown flag, two playing, bad names, nine cards -, card names, `audio.output` written and read back, what is not one) |
| `cd servicefile && cargo test --release` | 54 + 5 passed (`audio.output` among the unguarded names; the new manifest listed) |
| `cargo clippy --release` in hda | no warnings |
| `tools/fuzz.sh run 180 audio_cards` (new target: `Cards::decode` and `parse_kept_output`, each written back) | 180 s, cov 249, corpus 142, 0 crashes |
| `make user64`, `make user-aarch64` | built, no warnings |
| `make idl-check` | passes (nothing of idl/ changed) |
| `tools/journal-check.py`, `tools/lanes-check.py` | pass |
| `make audioswitch64-test` (KVM, new) | passed, first run: `hda: 280 ms at 883 Hz, 1700 ms at 440 Hz, 3300 ms at 1000 Hz; usb: 2240 ms at 440 Hz, 650 ms at 1000 Hz; usb2: 300 ms at 663 Hz; 440 Hz: 1700 + 2240 = 3940 ms of 4000; 1000 Hz: 650 + 3300 = 3950 ms of 4000` - each move cost 50-60 ms of the tone |
| `make audio64-test` (KVM) | passed: "every sound heard; ahead of the card on average (ms): 7/7/8/8/7/7/7/7/8/8/7/7/8/7" |
| `make usbaudio64-test` (KVM) | passed: "every sound heard; ahead of the speaker on average (ms): 19/19/19; underruns: 0/0/0; batches missed: 0/0/0" - the speaker the only card (`[mixer] card 0: usbaudio (removable)`), taken when it came because nothing played |
| `make video64-test` (KVM) | passed: "30 frames shown, 0 passed over; the film's sound recorded" |
| `make volumekept64-test` (KVM; volumed changed) | passed, all three boots: "the volume kept in settingsd, read untrusted, watched, put on the mixer across a boot, and changed by the volume keys" |
| `make aarch64-sound-test` (TCG) | passed: "two tones played through vsound" - `[mixer] card 0: virtio-sound`, `the sound goes to virtio-sound (was no card)` |

## What is still missing

- **The USB microphone.** Not built: it needs the isochronous IN data path in xHCI (today an IN endpoint is only a speaker's 4-byte feedback, `queue_feedback`), a capture AudioStreaming setting found and set up by `usb` (an IN endpoint, the terminal a microphone's), a message carrying each packet's length (an IN packet's length varies: 44 or 45 frames at 44.1 kHz), and RECORD/TAKE/RECORD_STOP in usbaudio with a ring as the HD Audio driver's. QEMU's `usb-audio` has no microphone (hw/usb/dev-audio.c: one output terminal, one OUT endpoint - the descriptors in usb/src/audio.rs's tests), so none of it could be booted here. The mixer's half is done: RECORD goes to the first card that has a way in.
- **A quick re-plug.** A speaker that refused (unplugged mid-sound) is used again once a PRESENT answer has seen it gone and then back. Unplugged and plugged in again within the same second, it may not be seen gone, and stays refused until chosen again (`sound use usbaudio`).
- **btd's PRESENT.** As k219-a2dp-1 has it, btd answers PRESENT with BAD_REQUEST, so a headset is used only when chosen. If btd answered PRESENT (1 when a headset is ready), a headset would take the sound when it connects as a USB speaker does (when chosen, or with `follow`). Told to TheJat-WSL through the coordinator; btd is theirs.
- **HDMI/DisplayPort audio** (K240's other part): a card of its own to the mixer once the HD Audio driver drives a digital pin; not this branch.
- **A machine with only a Bluetooth headset**: the mixer is started only when there is a built-in card or a USB controller (`audio_runs`), as before.

## Testing note

Start: `make audioswitch64-test` boots it all. By hand: `make run64` with QEMU's `-audiodev wav,id=a,path=/tmp/hda.wav -audiodev wav,id=b,path=/tmp/usb.wav -device intel-hda -device hda-output,audiodev=a -device qemu-xhci,id=xhci -device usb-audio,audiodev=b,bus=xhci.0,id=spk` and the test disk (`beep`, `sound`); on a real PC, a USB speaker or headset beside the built-in card.

| Type | You should see |
|---|---|
| (at the start) | `[mixer] card 0: hda`, `[mixer] card 1: usbaudio (removable)`, `[mixer] the sound goes to hda (was no card): 0 stream(s) moved`; once the speaker is set up, `[mixer] usbaudio is there` |
| `sound` | `hda: there, playing`, `usbaudio: there (removable)`, `chosen: auto (the first card there); a card plugged in does not take over` |
| `beep 880 300` | heard on the built-in card (hda.wav), not the speaker: plugging it in did not take the sound |
| `beep 440 4000 &` then, while it plays, `sound use usbaudio` | `[mixer] the card chosen: usbaudio`, `[mixer] the sound goes to usbaudio (was hda): 1 stream(s) moved`, then `[volumed] the sound goes to usbaudio (kept)` (volumed puts the kept setting on the mixer again: the second `the card chosen` line moves nothing); the tone goes on from the speaker with a gap of about 50 ms; `beep: 440 Hz for 4000 ms, played` |
| `setting get audio.output` | `usbaudio` |
| `beep 1000 4000 &`, then pull the speaker out (QEMU's monitor: `device_del spk`) | `[usbaudio] port N: the speaker was unplugged`, `[mixer] usbaudio did not take the sound`, `[mixer] the sound goes to hda (was usbaudio): 1 stream(s) moved`, `[mixer] usbaudio is not there`; the tone goes on from the built-in card |
| `sound` | `hda: there, playing`, `usbaudio: not there (removable)`, `chosen: usbaudio; ...` - still chosen |
| plug a speaker in again (`device_add usb-audio,audiodev=c,bus=xhci.0,id=spk2`) | `[mixer] usbaudio is there`, `[mixer] the sound goes to usbaudio (was hda): 0 stream(s) moved`: the chosen card takes the sound back; `beep 660 300` is heard from it |
| `sound auto`, `sound follow on` | the choice said; with follow on, a card plugged in takes the sound |
| `sound use nothere` | `sound: there is no card nothere (`sound` lists them)` |
| reboot with `audio.output` kept | `[volumed] the sound goes to usbaudio (kept)` early; the sound on the speaker once it is there |

Automated: `cd hda && cargo test --release cards`, `cd kernel/abi && cargo test --release cards_tests`, `tools/fuzz.sh run 180 audio_cards`, `make audioswitch64-test`, and `audio64-test`, `usbaudio64-test`, `video64-test`, `volumekept64-test`, `aarch64-sound-test` as before.
