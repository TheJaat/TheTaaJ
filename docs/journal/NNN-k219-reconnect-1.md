# k219-reconnect-1 (M7, K219): a bonded headset back after btd starts again is a headset - its class of device kept with its bond

*Journal entry · TheJat-WSL, 2026-12-25. On k219-a2dp-1 (7ffcf3b19); TheKernel k219-reconnect-1 on k219-a2dp-1's (c69ea1d). TheTaaJ: bluetooth (bonds.rs, classic.rs, sim.rs, sim_classic.rs and their tests: bonds_tests.rs, classic_tests.rs, keep_tests.rs, sim_tests.rs), btd, btsim, fuzz's bt_bonds target. TheKernel: kernel64/scripts/bt-sim-test.sh. No kernel change, no service file or manifest change.*

## Step 0: what was there (no rework)

- **k219-a2dp-1's "Not done"** named this bug: btd decided "audio or keyboard" from the class of device a search had found. A headset known only by its bond - btd started again, or the machine rebooted, and no `bt scan` since - was taken for a keyboard: closed, and its Just Works bond forgotten.
- **The bond file** (bluetooth/src/bonds.rs, bond format 2 since bt-keyring-1) kept a classic bond's address, its flags and its key: no class.
- **A device paging the host** (classic.rs, bt-classic-again-1): its Connection Request carries its class of device, but only a peripheral's (major class 5) was taken. A headset that pages its host when it is turned on was refused.
- No branch had started on it.

## Why

M7's headset must work the way people use one: paired once, then turned on and heard, after any reboot, without searching for it again.

## What changed

### bluetooth/src/classic.rs: the class of device, kept with the bond

- **`Bond::class`:** the device's class of device (24 bits), 0 if not known.
- **Where it comes from:**
  - `Pairer::connect_with_class(peer, class, ...)`: the class a search found, given by the caller (btd). `connect` is the same with 0.
  - A bonded device's own Connection Request: its class.
  - A bond's link with neither: the class kept with the bond.
- **`Do::Paired` and `Do::Secured` say it** (`class`).
- **A pairing keeps it** with the new bond.
- **A bond's class is updated** only when its link is secure with the bond's key (so the device is the one bonded), and only by a class known: a connection that knew none leaves it as it was. So an old bond learns its class the first time its device pages the host.
- **A bonded audio device's page is taken** (major class 4, `MAJOR_AUDIO`), as a peripheral's was. Anything else (a phone's, major class 2) is still left to `policy`, which rejects it.

### bluetooth/src/bonds.rs: bond format 3

- **Version 3** ("TBB" 0x03): each classic entry grows from 24 bytes to 28.
  - Bytes 24..27 are its class of device (little endian), and byte 27 is zero.
  - The table's largest size goes from 648 bytes to 680.
- **Version 2 is still read** (bt-keyring-1's, which every btd until now wrote), just as strictly: 24-byte classic entries, and each class 0 (not known).
  - btd then does what it did before for such a bond: a keyboard, unless a search says audio, or until the device pages the host and its bond learns its class.
- **Only version 3 is written.** A version 2 file is written again as version 3 at btd's next store, because the keeper sees the bytes differ.
- Version 1, and anything other than 2 or 3, is still `Refused::Version` (and set aside, as before).
- **The fuzz target** (fuzz/src/bin/bt_bonds.rs) checks the new rule: a version 3 table encodes back to the very same bytes. A version 2 table encodes as version 3, 4 bytes longer per classic entry, every class 0, and reads back as the same table.

### btd

- **`bt pair ADDRESS classic`** gives the pairer the class a search found (`connect_with_class`).
- **The headset test:** `act_classic` decides from `Do::Paired`'s or `Do::Secured`'s class. For a class 0 (a version 2 bond) it uses a search's class, as before.
- **The bonds are kept** after a bond's link is secured too, not only after a pairing, so a class learnt from a page is written.
- **A headset back** lets go of `Keyboards::back`, which only a keyboard's own channels use.
- **`bt bonds`** ends an audio device's line with ", audio".

### The simulation and btsim

- **The headset pages its host after a reset:** a bonded headset whose link the controller's reset took (btd started again) pages the host `CLASSIC_PAGE_MS` later, with its class (`ClassicKeyboard::reset`).
  - Back, it opens no channel itself: its own-channels timer is a keyboard's only, and the host's A2DP source opens AVDTP's.
- **btsim's classic lines** say "headset ADDRESS" for the headset, not "classic keyboard ADDRESS" (connected, paired, channels, pages, back). The A2DP lines are unchanged ("[btsim] headset ADDRESS: AVDTP ...", "heard ...").

## Bugs

- **The bug this fixes** (since k219-a2dp-1): a bonded headset after btd started again, or after a reboot, was taken for a keyboard (closed, its Just Works bond forgotten) unless `bt scan` ran first.
- **Its other half (since bt-classic-again-1):** a bonded headset paging the host was not taken at all. Only a peripheral's class was, so a headset turned on could never come back by itself.
- **Found while writing the tests:**
  - The bit-flip test of an LE-only table: flipping the version's low bit makes 3 into 2, and an LE-only version 2 table is a good one. It now expects that one to be written back as version 3.
  - keep's set-aside test used version 3 as its "unknown version"; it is 4 now.
  - bt-sim-test's first run of the new steps typed `bt play 2` while the LE keyboard, back after btd's restart, was typing its own line: the shell got "bt pelcahyo  2". The step now waits for the keyboard's line to run first, as the earlier restart step does.

## Tests

- **The bluetooth crate's tests:** 284 pass (`cargo test --release`). There are 10 new ones, and the earlier ones changed only for the new format, its version number and the new field:
  - **bonds:**
    - `a_version_2_table_is_read_its_classes_not_known`: a version 2 table built byte by byte as its documentation says (empty, LE only, classic only, both) is read with every class 0, and written back as version 3;
    - `each_version_is_read_with_its_own_entries_only`: version 2's magic on 28-byte entries, and version 3's on 24-byte ones, are refused; version 2's flags and padding are as strict as before; a class past 24 bits is refused;
    - the classic entry's layout, with its class bytes, and a class not known written as zeros.
  - **keep:** `a_version_2_file_is_read_and_written_again_as_version_3`:
    - a sealed version 2 file is loaded;
    - storing the same bonds writes it again as version 3 (160 bytes sealed for one LE and one classic bond);
    - a class learnt is written and read back.
  - **classic:**
    - a pairing keeps the class given (cut to 24 bits) and says it;
    - a bond's link says the class kept with it and keeps it when no class is given, and a class given replaces it;
    - a bonded headset's page is taken, and its class is kept once its link is secure;
    - a page from a device without the bond's key changes nothing;
    - a phone's page is still not taken.
  - **sim** (btd's way, on the simulated radio, the bonds through bonds.rs's encode and decode as btd's file gives them):
    - `a_bonded_headset_paging_a_restarted_host_is_a_headset_with_no_search`: paired, then the host is started again with no search. The headset pages it, is taken and secured with its bond (no passkey, nobody asked), A2DP's stream is ready, and a tone is heard whole. Its bond still has its class, and it opened no channel itself.
    - `a_bonded_headset_connected_to_by_a_restarted_host_is_a_headset_with_no_search`: `bt pair` at once after the restart: `Secured` says the bond's class (audio), and the tone is heard.
    - `a_headsets_bond_of_format_2_is_learnt_audio_from_its_page`: a bond read from a version 2 table (class 0). The headset's page makes it a headset, the tone is heard, and the bond learns its class.
- **Hand mutants:** 12 made, 12 killed on the first run. Each was one change in a copy of the crate, with the crate's tests run:

  | # | Mutant | Killed by |
  |---|---|---|
  | 1 | version 2 not read | a_version_2_table_is_read..., the keep and sim format-2 tests |
  | 2 | version 2's entries read as 28 bytes | the same, and each_version_is_read_with_its_own_entries_only |
  | 3 | the class's top byte not checked | each_version_..., what_decode_refuses_of_classic_bonds |
  | 4 | the class not written | the layout, round-trip, keep and sim tests (9) |
  | 5 | an audio device's page not taken | the classic headset-back tests, both sim paging tests |
  | 6 | any device's page taken | a_page_does_not_change..., connection_requests_not_from_a_bonded_peripheral... |
  | 7 | a bond's class never learnt | a_bonded_headset_back..., a_bonds_link_says..., the sim format-2 test |
  | 8 | a bond's class not said on its link | a_bonds_link_says..., the sim connected-to test |
  | 9 | a bond's class cleared by a link that knew none | a_bonds_link_says_the_class_kept_with_it |
  | 10 | a pairing keeps no class | a_pairing_keeps..., two sim tests |
  | 11 | the class given not cut to 24 bits | a_pairing_keeps_the_class_given_and_says_it |
  | 12 | the headset does not page after a reset | both sim paging tests |

- **fuzz:** `cargo check` of the bt_bonds target with its new version 2 rule; it was not run under libFuzzer here.
- **bt-sim64-test** passes, with new last steps after the headset's first play:
  - `service restart btd`: the new btd reads the bonds back ("1 LE, 2 classic"), and the LE keyboard comes back and types;
  - the headset pages it (`[btsim] headset 00:54:61:61:4A:05: pages the host`), is taken ("classic is back"), and is secured with its bond (Just Works). btd takes it for an audio device, and its stream is ready again (48000 Hz, bitpool 53, MTU 672);
  - `bt bonds` lists it as "..., audio";
  - `bt play 2`: all 750 SBC frames are heard again, none lost or bad, at level 5653, and the headset is suspended after;
  - `bt scan` ran once in the whole test, and the headset was never taken for a keyboard;
  - the bonds file is 160 bytes: one LE and two classic bonds in bond format 3, sealed.

  Every earlier step and check still passes.
- **quickboot64-test** passes (the shell in 1.6 s).

## Not done

- **A real headset.** Over a real radio the page's class is the headset's own, so this should hold. But some headsets page only the last host they were connected to, and some only for a few seconds after power-on: one that gives up before btd has read its bonds (and page scans) needs `bt pair ADDRESS classic`, which now also knows it as a headset from its bond.
- **A version 2 bond connected out with no search** (`bt pair` before the headset ever pages): its class is not known, so it is taken for a keyboard as before. The first page from the headset teaches its bond the class. `bt scan` before it also works, as before.
- **AVRCP, HFP/HSP and the other codecs:** as k219-a2dp-1 left them.

## The goals

A headset paired once comes back as a headset by itself: after btd starts again or the machine reboots, with no search and no command.

## Testing note

Boot steps for MaK (x86_64): `make bt-sim64-test`. Its new last steps restart btd after the headset has played, then play again. In its log, look for:
- `[btd] bonds loaded from /var/bluetooth/bonds: 1 LE, 2 classic`;
- `[btsim] headset 00:54:61:61:4A:05: pages the host`, then `[btd] link 0x..: 00:54:61:61:4A:05 classic is back (it connected to this host)`;
- a second `the headset 00:54:61:61:4A:05 is ready (A2DP, SBC 48000 Hz, ...)`, and a second `heard 750 SBC frames (0 packets lost, 0 not read)`;
- `bt bonds`: `00:54:61:61:4A:05 classic, Just Works: not protected against a man in the middle, audio`.

Host: `cd bluetooth && cargo test --release` (284 tests). Also `make quickboot64-test`.
