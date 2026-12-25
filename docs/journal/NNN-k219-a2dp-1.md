# k219-a2dp-1 (M7, K219): a Bluetooth headset plays - A2DP's source, SBC, and the headset as a sound card

*Journal entry · TheJat-WSL, 2026-12-25. On main (831046758); TheKernel k219-a2dp-1 on main's (e5ffca9). TheTaaJ: bluetooth (new sbc.rs, avdtp.rs, a2dp.rs and their tests; sim_classic.rs, sim.rs, sim_tests.rs; lib.rs), btd (and the new common/btd_audio.rs), bt, btsim, init, taaj's audio.rs, btd.service, shell.service, bt.manifest, servicefile's tests, the Makefile's EXPECT_NAMES. TheKernel: kernel64/scripts/bt-sim-test.sh. No kernel change. The vendor firmware half of what K219 has left is k219-firmware-1, its own entry.*

## Step 0: what was there (no rework)

Before writing anything, K219's row, its journals and every Bluetooth branch were read, to build on what exists and not again.

- **K219's row** (docs/items/era-15.md, docs/lanes.md) said, at its 2026-12-23 audit: "Left: pairing (LE SC), bonds, HOGP, classic HID, A2DP, vendor firmware". Pairing, bonds, HOGP and classic HID have been done since (entries 1256-1265, 1317).
- **Every Bluetooth branch is merged into main:** bt-1, bt-2, bt-3, bt-4, bt-adv-1, bt-att-1, bt-bond-1-format, bt-classic-1, bt-classic-again-1, bt-classic-hid-1, bt-hogp-1, bt-k219-1, bt-keyring-1, bt-le-1, bt-sdp-1, bt-sim-1, bt-smp-1 and btd-keys-up-1. No branch was waiting, and no stack was unmerged.
- **A2DP, AVDTP, SBC and vendor firmware were in no branch:**
  - The only trace was `l2cap::PSM_AVDTP`, a constant nobody used.
  - Entries 723 (sound-3) and 724 (usb-iso-1) name A2DP as not done.
  - The audio stack (K237-K242) has no SBC.
- **So both halves are new:** A2DP here, and vendor firmware in k219-firmware-1. The audio stack is MaK-WSL's, and it is not restructured: the headset is added as one more card driver, with the same requests as usbaudio's. Choosing and switching between cards ("BT audio", K240) stays MaK's.

## Why

M7's laptop has a Bluetooth headset as often as a keyboard, and a headset plays only over A2DP. A2DP means three things:
- AVDTP's signalling on L2CAP, to agree a stream with the headset;
- SBC, the one codec every headset must take;
- the sound itself, as RTP packets at the clock's pace.

The pairing, encryption and L2CAP that A2DP runs on were there (bt-classic-1, bt-classic-hid-1).

## What changed

### bluetooth/src/sbc.rs (new): SBC, both ways

SBC is written from the A2DP 1.3 specification (appendix B): its encoder and its decoder, no_std, with no floating point in the bitstream code.
- **The filter banks:** the polyphase analysis and synthesis of 4 or 8 subbands, with the specification's prototype filters and cosine matrices.
- **The rest of the bitstream:** scale factors, joint stereo (middle and side per band where that scales smaller, and never the last band, as the specification says), bit allocation (loudness or SNR, with the per-rate loudness offsets), quantization, and the frame's CRC-8 (polynomial 0x1D, starting at 0x0F).
- **Every mode:** mono, dual channel, stereo and joint stereo, at 16, 32, 44.1 and 48 kHz, with 4, 8, 12 or 16 blocks and 4 or 8 subbands.
- **`Config::high_quality`:** 48 kHz (or 44.1), joint stereo, 16 blocks, 8 subbands, loudness, bitpool 53. This is what other hosts send ("high quality", 345 kb/s).
- **The decoder** refuses a bad sync, a short frame, a bitpool over its mode's most, or a bad CRC (`Bad`). Nothing panics.
- **The tables' signs** were settled by a perfect-reconstruction run of the filter banks, then checked against an independent decoder (see Tests).

### bluetooth/src/avdtp.rs (new): AVDTP

- **Signalling:** single-packet headers (transaction label, message type, signal), the SEP lists, the capabilities (media transport, SBC's media codec element, delay reporting), and the error codes.
  - `Capabilities::parse` is strict: a length that does not add up is a `BadCapability`, not a guess.
  - `Sbc::choose` picks the best configuration a sink takes: 48 kHz before 44.1, joint stereo first, 16 blocks, 8 subbands, loudness, bitpool 53 within the sink's range.
- **`Acceptor`:** a sink's side, one SBC sink SEP and its stream's states. It answers DISCOVER, GET_(ALL_)CAPABILITIES, SET_CONFIGURATION, OPEN, START, SUSPEND, CLOSE and ABORT, and rejects what its state or its SBC does not allow, with the specification's errors. The simulated headset is built on it, and tests check the source against it.
- **`media`:** the RTP header (version 2, payload type 96, sequence, timestamp in samples, SSRC) and SBC's payload header (frames, 15 at most). It reads CSRCs, an extension and padding, and refuses fragmented SBC.

### bluetooth/src/a2dp.rs (new): A2DP's source, as a state machine

- **`Source`** works like hidp::Client: no I/O. Its caller hands it channel and data events and does what it says (`Connect`, `Send`, `Disconnect`, `Ready`, `Started`, `Suspended`, `Closed`, `Failed`).
  1. It opens AVDTP's signalling channel and DISCOVERs.
  2. It asks each audio sink SEP's capabilities until one takes SBC (a sink refusing GET_CAPABILITIES means the next one is asked).
  3. It configures the stream (`Sbc::choose`), OPENs it, opens the stream channel, and is `Ready` with the configuration and the channel's MTU.
  4. `play`, `pause` and `stop` are START, SUSPEND and CLOSE.
- **What the headset does by itself:** its own commands are answered (its START and SUSPEND taken; anything else NOT_SUPPORTED or a general reject). A headset that opens the signalling channel itself is taken.
- **What ends it:** one command is outstanding at a time. A command unanswered for 3 s, any other reject, no sink, no SBC, a malformed answer, or a channel closed under it ends the source with its reason (`Why`).
- **`Streamer`** packs as many frames per packet as the MTU holds, 15 at most (5 of 119 bytes at MTU 672). It paces them by the clock: the frames due by now plus a 60 ms lead.
  - `pump` takes the PCM from a closure, so the stream is not tied to one producer.
  - `pump` asks a `room` closure before encoding each packet. Without room nothing is encoded, and the frames stay due.
  - Running dry restarts the clock, so a pause in the sound is not followed by a burst.
- **`is_audio_class`:** the class of device's major class is audio (4).

### The simulation

The simulated radio gains a headset (sim_classic.rs).
- **CLASSIC_HEADSET**, 00:54:61:61:4A:05, "TaaJ headset". Its class is audio (0x240404), it pairs with Just Works (NoInputNoOutput), and it has no SDP record.
- **An A2DP sink:** an `avdtp::Acceptor` on its signalling channel, and an SBC `Decoder` on its stream channel. It notes what it is told (`Note::Audio`), and what it heard at the first frame and every 375 frames after (`Note::Heard`: frames, packets lost by sequence, frames not read, and the level as an RMS).
- **AVDTP is granted only to an audio device on an encrypted link** (else SECURITY_BLOCK), and the headset refuses HID. The keyboards refuse AVDTP.
- **sim_tests's host** drives the headset's link with a real `Source` and `Streamer`, as btd does, and plays a tone.

### btd: headsets (common/btd_audio.rs, `Speakers`)

- **Which device is a headset:** a classic device whose class a search found to be audio is a headset (`a2dp::is_audio_class`).
  - Paired or secured with its bond, it gets an A2DP `Source` instead of a keyboard's client.
  - Just Works is enough for a headset: AVDTP's channels need encryption (the L2CAP policy now serves PSM_AVDTP at Encrypted), and a headset has no keys to type a passkey on.
  - Its Just Works bond is kept, not forgotten as a keyboard's is.
  - The keyboards' path is unchanged.
- **What btd says:**
  - "{peer} is an audio device: A2DP, its stream being agreed";
  - "the headset {peer} is ready (A2DP, SBC 48000 Hz, joint stereo, 16 blocks, 8 subbands, bitpool 53, MTU 672): bluetooth.audio plays on it";
  - "the headset plays", "the headset suspended";
  - "A2DP failed (...): closed".
  - When a headset goes, it says the packets and frames sent and how often the stream ran dry.
- **The sound card "bluetooth.audio"** (startup handle 7). It takes abi::audio's requests, as usbaudio does:
  - **INFO** names the headset and its stream, or "no headset connected".
  - **START** with no headset ready is DEVICE. Otherwise the stream is made the headset's rate (`hda::mix`'s resampler) and START asks the headset to start (AVDTP START).
  - **SAMPLES** is answered `[OK, pending]` once what is queued is within 100 ms. **DRAIN** is answered once everything has been sent.
  - **STOP** ends the sound. **RECORD** is NO_INPUT.
  - The headset is suspended 2 s after a sound ends with nothing new, as other hosts do.
  - With no radio, the card still answers (START is DEVICE).
- **The sound is sent** as 16-bit PCM, dithered as a 16-bit card's, encoded by the headset's `Streamer` at its pace. ACL's queue is never overrun: a packet is encoded only when all of its ACL pieces fit in the queue's room. The loop wakes each tick while a headset plays.
- **The interface for K240:** whatever holds the name "bluetooth.audio" plays on the headset with the same requests as any card. K240's switching (MaK's) can hand the mixer this card, or point "audio" at it, without anything in btd changing.
- **A bond is kept at the turn after its pairing.** Before this, a bond made by `bt pair` was written only at the next admin request (see Bugs).

### The wiring

- **init** pairs "bluetooth.audio.in" (its named-channel table, 199 to 201).
- **btd.service:** `grant bluetooth.audio.in receive` (handle 7) and `serves bluetooth.audio bluetooth.audio.out send`.
- **The shell and bt:** shell.service may give bluetooth.audio, and bt.manifest gives it to `bt`.
- **The Makefile:** EXPECT_NAMES lists it.
- **servicefile's tests:** a new check that btd serves bluetooth.audio from its 8th grant.
- **taaj's `Audio::named(name)`:** a card by its own name, the driver's channel itself.
- **`bt play [SECONDS]`:** a 440 Hz tone, 48 kHz stereo, on "bluetooth.audio" (2 s by default; 1 to 30).
- **btsim** says the headset's notes:
  - `[btsim] headset ADDRESS: AVDTP Configured(...)`, Opened, Started, Suspended;
  - `heard N SBC frames (L packets lost, B not read), level V`.

## Bugs

- **SBC's tables:** the first filter-bank tables copied had their signs as one library stores them, folded into its fixed-point code. Used directly they gave back noise (the perfect-reconstruction test was under 10 dB). The signs were undone, and the result checked by the filter bank's round trip (over 60 dB at the 73-sample delay) and against FFmpeg's decoder.
- **SBC's largest frame:** first taken as joint stereo's, it was too small. Dual channel at 8 subbands and bitpool 250 is larger: 524 bytes. The encoder's bound assert caught it in the round-trip tests.
- **Known allocation values:** the first ones were worked out by hand, and were wrong. They were replaced with the values FFmpeg's `ff_sbc_calculate_bits` gives for the same scale factors.
- **The pacing test's "never behind" check** failed once the tone ran out. It now looks only at the middle of the sound.
- **btd: a new bond was kept late (since bt-keyring-1).** `keep_bonds` ran when an admin request came in: for `bt pair`, before its pairing had finished. A bond was therefore written only at the next admin request, or when the radio went. A machine turned off after pairing lost the bond. Now a pairing done (LE's or classic's `Paired`) keeps the bonds at the next turn. bt-sim64-test's headset step found it: "bonds kept ...: 1 LE, 2 classic" never came.
- **bt-sim-test.sh's check that the classic Just Works keyboard's bond is gone** looked for any line starting with its address and "classic". `bt scan`'s listing is such a line. The check now looks for the bond's form ("ADDRESS classic, ...").

## Tests

- **The bluetooth crate's tests:** 276 pass (`cargo test --lib`), with the earlier ones unchanged.
  - **sbc:**
    - the filter bank's perfect reconstruction (4 and 8 subbands);
    - round trips in every mode, rate, block count and allocation;
    - more bitpool sounding better; silence and full scale;
    - frame lengths (the specification's examples: 119, 83, 115, 70, 44 bytes, and every configuration);
    - the allocation spending the bitpool, and known allocations (FFmpeg's values);
    - bad frames refused, including 20000 random frames;
    - the CRC as FFmpeg's (over whole bytes, part of a byte, a header);
    - joint stereo never joining the last band;
    - **an independent decoder:** FFmpeg's SBC decoder (libavcodec's sbcdec.c, sbcdsp.c, sbc.c, built on the host) decoded this encoder's frames, and 35 of its samples are pinned. Ours decodes the same frames to within 4 counts. Across 9 configurations (16-48 kHz; mono, dual, stereo, joint; SNR and loudness; 4 and 8 subbands; 4, 12 and 16 blocks) the two decoders agreed within 4.
  - **avdtp:** headers, SEP lists, capabilities (with a fuzz loop), the configuration chosen and the bitpool range allowed, the acceptor's states, its refusals, and media packets (CSRCs, extension, padding).
  - **a2dp (13 tests):**
    - a stream agreed, opened, started and closed;
    - the sink that takes SBC chosen; no sink and no SBC;
    - a command timing out; answers not awaited dropped;
    - a rejected configuration; the headset's own commands answered;
    - a channel closed under the stream; a headset opening signalling itself;
    - sound sent paced and heard: 5 frames a packet at MTU 672, sequence and timestamps, a decoded 440 Hz tone over 25 dB;
    - running dry restarting the pace; without room nothing encoded;
    - 15 frames a packet at most.
  - **sim:** the headset pairs with Just Works and hears a tone (48000 Hz, bitpool 53, MTU 672; 750 frames heard, none lost or bad, its level 5400-5900; pause, then stop and the link closed). A headset not known as audio is taken for a keyboard and closed. The keyboards refuse AVDTP and the headset refuses HID.
- **Hand mutants:** 16 made, 16 killed. Each was one change, with the crate's tests run and the file restored:

  | # | Mutant | Killed by |
  |---|---|---|
  | 1 | CRC-8 starting at 0 | the_crc_is_ffmpegs |
  | 2 | CRC-8's polynomial 0x1C | the_crc_is_ffmpegs |
  | 3 | bitpool's most 255 | bad_frames_are_refused, the_configuration_chosen |
  | 4 | join bits not counted in the frame's length | the a2dp pacing tests |
  | 5 | loudness offsets the wrong way | known_allocations, an_independent_decoder_hears_the_same |
  | 6 | the last band joined too | joint_stereo_never_joins_the_last_band |
  | 7 | OPEN taken in any state | the_acceptor_goes_through_its_states |
  | 8 | the bitpool's least not checked | the_configuration_chosen |
  | 9 | RTP's CSRCs not skipped | media_packets_round_trip |
  | 10 | audio's major class wrong | sim's the_radio_starts_as_a_controller_and_finds_its_keyboards |
  | 11 | timestamps in frames, not samples | sound_is_sent_paced_and_heard |
  | 12 | a sink refusing GET_CAPABILITIES ending it all | the_sink_that_takes_sbc_is_chosen |
  | 13 | commands never timing out | an_unanswered_command_times_out |
  | 14 | the pace running ahead | sound_is_sent_paced_and_heard and two more |
  | 15 | 16 frames a packet | fifteen_frames_a_packet_at_most |
  | 16 | the headset taking AVDTP unencrypted | the_keyboards_refuse_avdtp_and_the_headset_hid |

  Mutants 1, 2, 6, 8 and 15 survived the first run. Tests were added for them (the CRC's values, the last band, the bitpool's range, 15 frames), and the second run killed all 16.
- **servicefile:** `cargo test --release` passes, with the new bluetooth.audio check.
- **bt-sim64-test** passes, with a new last step for the headset:
  - `bt scan 3` finds the headset (`(headset)`);
  - `bt pair 00:54:61:61:4A:05 classic` pairs with Just Works, and btd takes it as audio;
  - the stream is configured (48000 Hz joint stereo, bitpool 53) and opened;
  - `bt play 2` finds the card, the headset starts, and it hears 1, 375 and 750 SBC frames, none lost or bad, at level 5653 (the tone's RMS is 5657);
  - btd says it played 384000 bytes, bt finishes, and the headset is suspended 2 s later;
  - the headset's bond is kept, and the bonds file on the disk is one LE and two classic bonds, sealed (152 bytes).

  Every earlier step and check of the test still passes.
- **quickboot64-test** passes (btd's new handle and init's new pair do not disturb a plain boot).

## Not done

- **A real headset.** The radio here is the simulation. Over a real radio, the next things to watch are:
  - a headset's own timing (some want START only after the stream channel has settled);
  - its delay reports (DELAY_REPORT is answered NOT_SUPPORTED);
  - its bitpool range: some take less than 53, and `choose` then takes their most.
- **A bonded headset after btd restarts.** btd decides "audio" from the class a search found. A headset known only by its bond, never searched since btd started, is taken for a keyboard and closed. `bt scan` first works around it. Keeping the class with the bond, or reading it from the connection request when the headset pages the host, would fix this. Both need the bond file's format (bt-bond-1-format) to grow, or the page's class to be plumbed through classic.rs.
- **The headset paging the host.** A headset that connects by itself, with its bond, works only if it was searched first (as above).
- **AVRCP** (the headset's play, pause and volume buttons), **HFP/HSP** (its microphone) and the **other codecs** (AAC, aptX, LDAC) are not done. SBC is A2DP's one mandatory codec.
- **K240's switching** to the headset, and the mixer playing on it, are MaK's. This branch gives the card ("bluetooth.audio") and nothing else.
- btsim's generic classic lines still call the headset "classic keyboard" (connected, paired, channels). Its A2DP lines call it a headset.

## The goals

A Bluetooth headset pairs with one command and plays any sound through an ordinary sound card's requests. That card is ready for the audio service to switch to.

## Testing note

Boot steps for MaK (x86_64): `make bt-sim64-test`. Its last step is the headset. In its log, look for:
- `[btd] link 0x..: the headset 00:54:61:61:4A:05 is ready (A2DP, SBC 48000 Hz, joint stereo, 16 blocks, 8 subbands, bitpool 53, MTU 672)`;
- `[btsim] headset 00:54:61:61:4A:05: heard 750 SBC frames (0 packets lost, 0 not read), level 5...`;
- `bt: played a 440 Hz tone for 2 s`.

Host: `cd bluetooth && cargo test --lib` (276 tests). Also `make quickboot64-test`.
