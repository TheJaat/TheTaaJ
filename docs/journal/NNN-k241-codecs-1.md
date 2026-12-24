# k241-codecs-1 (M7, K241): HD Audio quirks for real PCs - Realtek's and Conexant's codecs, EAPD and GPIO amplifier enables, entries per machine by subsystem id

*Journal entry · TheJat-WSL, 2026-12-24. On k240-feedback-1 (8b8c7c323); TheKernel k241-codecs-1 is TheKernel's k239-lead-1 (216d002), unchanged. TheTaaJ: hda (lib.rs, quirks.rs, tests.rs), the `audio` driver's description line. No .service or .manifest change.*

## Why

K241: sound on real PCs. Their codecs need fixes that QEMU's do not: pin configurations, EAPD, and GPIO amplifier enables for common Realtek and Conexant codecs, kept as a table. sound-4 (entry 725) built the table with QEMU's codecs only. It could replace a pin's configuration and keep a codec at 16 bits, keyed by the codec id alone.

The fault that hits real laptops first is silence from the internal speaker. The speaker's amplifier is powered by its pin's EAPD line, or on some machines by a codec GPIO line, and nothing turns it on. The driver set EAPD only on the one pin it plays to, and never touched GPIO.

## What changed

**The table** (`hda::quirks`):
- New fields on an entry:
  - `subsystem`: the machine it is for. This is the audio function group's subsystem id, which the maker's BIOS writes; 0 means every machine with this codec.
  - `eapd`: the pins whose EAPD is turned on.
  - `eapd_all`: EAPD on every pin of the group.
  - `gpio`: mask, direction and data for the group's GPIO lines.
- `find(table, id, subsystem)` takes the machine's entry first, then the codec's. A subsystem of 0 never matches a machine's entry.
- `NONE` and the `realtek`, `conexant` and `emulated` helpers keep entries one line each.

**The entries**, per codec, for every machine with it:
- Realtek, laptop codecs: ALC236, ALC245, ALC255, ALC256, ALC257, ALC269, ALC282, ALC283, ALC285, ALC287, ALC289, ALC293, ALC295, ALC298 (10ec:0236 ... 10ec:0298).
- Realtek, desktop codecs: ALC662, ALC887, ALC888, ALC892, ALC897, ALC1150 (10ec:0900), ALC1220 (10ec:1220).
- What a Realtek entry does: EAPD is tried at nodes 0x0f, 0x10, 0x14, 0x15 and 0x17, and set on each that is a pin with an EAPD.
- Conexant: CX20561 (14f1:5051), CX20585 (5069), CX20590 (506e), CX20751/2 (510f), CX11970 (1f72), CX8070 (1f86). What a Conexant entry does: EAPD on every pin of the group whose capabilities include one.

**The driver** (`Controller`):
- `ids(codec)` reads the codec's vendor id and its audio function group's subsystem id (GET_SUBSYSTEM_ID, verb 0xF20), once each; they are cached. `quirk` looks up with both.
- `open` now ends with `amplifiers`:
  1. EAPD (SET_EAPD, verb 0x70C, bit 1) on the entry's pins. Each is checked first: it must be a pin (WIDGET_CAPS type 4) and its PIN_CAPS must have bit 16, EAPD. Nothing is sent to other widgets.
  2. Then the entry's GPIO on the function group, in order: SET_GPIO_MASK (0x716), SET_GPIO_DIRECTION (0x717), SET_GPIO_DATA (0x715).
- With no entry, it does what it did before: EAPD on the path's own pin.

**The `audio` driver's line**:
- It now says the subsystem id when the codec gives one: `codec 0 (10ec:0256, Realtek ALC256, subsystem 1028:0a2b), DAC ...`. That is the key a machine's entry is added under.
- QEMU's codecs give none, so their line is unchanged, and audio64-test's pattern holds. Its `[^)]*` would also take a subsystem id.

## Sources

Every value is from a public source, described here in my own words; no code was taken.
- **The verbs and bits**: Intel's *High Definition Audio Specification* revision 1.0a, section 7.3:
  - the EAPD/BTL enable verb 0x70C/0xF0C, bit 1 EAPD;
  - the GPIO data, enable mask and direction verbs 0x715/0x716/0x717;
  - the subsystem id verb 0xF20;
  - pin capabilities bit 16, EAPD capable;
  - widget type 4, pin complex.
- **The Realtek codec ids and names**: the codec preset list at the end of Linux's `sound/pci/hda/patch_realtek.c` (`HDA_CODEC_ENTRY(0x10ec0256, "ALC256", ...)` and the like), which lists each id beside its name.
- **The Realtek EAPD pins**: the same file's `alc_auto_setup_eapd`, which goes through the nodes 0x0f, 0x10, 0x14, 0x15 and 0x17 and turns EAPD on at each that is a pin with the capability (its `set_eapd` checks the widget type and the pin's EAPD capability). Linux does this for every Realtek codec, whatever the machine. The table does the same for the codecs listed.
- **The Conexant codec ids and names**: the codec preset list in Linux's `sound/pci/hda/patch_conexant.c`.
- **The Conexant EAPD rule**: the same file's `cx_auto_parse_eapd`, which gathers the pins of the function group whose capabilities include EAPD and turns them on (and off at suspend). That is `eapd_all` here.

**What is not in the table, and why**: Linux's per-machine fixups (pin configurations, GPIO amplifier lines, mute LEDs) are keyed by PCI subsystem ids of particular laptops. I did not copy those numbers from memory: an entry with a wrong subsystem id or pin value is worse than none. The mechanism is built and tested: `subsystem`, `pins` and `gpio`. The driver now prints the key. Machine entries are to be added from real machines' boot logs, each citing the line of Linux's fixup table it follows.

## How I checked it

| Check | Result |
|---|---|
| `cd hda && cargo test --release` (memory-capped) | 43 passed, including four new tests (below) |
| `make user64`, `make user-aarch64` | built, no warnings |
| `cargo clippy --release` in hda | no warnings |
| Mutants (15, by hand, each under a 3 GB memory cap and a 600 s timeout) | 13 caught, 2 equivalent |

The new tests:
- an_entrys_amplifiers_are_turned_on:
  - EAPD on the named pin that has one, not on the pin without, not on a mixer that claims one;
  - a machine's entry by subsystem id, with its GPIO set in order on the group;
  - `eapd_all`;
  - with no entry, the path's pin only.
- a_codecs_ids_are_asked_once;
- a_machines_entry_is_taken_before_its_codecs;
- every_entry_is_once_and_findable, which now also checks the vendors, the EAPD lists, and that ALC269 and CX20590 are found.

The two equivalent mutants:
- Dropping the "not the path's pin" skip only sends that pin's EAPD a second time.
- Letting a subsystem of 0 match in the first pass finds only the codec's own entry, which the second pass finds anyway.

No fuzz target: this branch parses no new untrusted bytes. The codec's answers are read as single bits, as before.

## Bugs

1. **The first mutants run had two survivors that were not equivalent.**
   - The ids not cached: every quirk lookup re-read them, four commands more for each pin looked at. a_codecs_ids_are_asked_once now catches it.
   - The `eapd_all` mutant did not build as first written, so it tested nothing. It was rewritten so that it builds, and is caught.

## What is still missing

- Machine entries: pin configurations and GPIO amplifier lines for particular laptops, as explained under Sources.
- Only one output path is opened: the first connected output pin, usually the speaker (0x14) on a laptop and the rear line out on a desktop. The headphone jack is not switched to on plug-in. Jack detection and a second pin are the next K241 step.
- Amplifiers outside the codec are not driven. Some recent laptops (Lenovo Legion and some Asus and HP models with ALC287 or ALC245) have amplifiers on I2C or SPI, Cirrus Logic CS35L41 or TI TAS2781, needing their own drivers and firmware.
- Intel SOF/DSP-only machines (no HD Audio codec on the link) are K241's SOF write-up, not built.

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| `make audio64-test` | as before: QEMU's codecs give no subsystem id, and their line is unchanged |
| On a real PC with a Realtek or Conexant codec: boot, and look at the log | `[audio] Intel HD Audio 1.0: codec 0 (10ec:XXXX, Realtek ALCxxx, subsystem ssss:dddd), DAC ...`. Please send that line: it is what a machine's entry is added under |
| `play tone.wav` on a laptop | the tone from the internal speaker. If silent, send the line above and `lsdev`'s codec lines, for a machine entry |
| `soundlag` after it | the lead and underruns, as k239-lead-1 |

Automated: `cd hda && cargo test --release`, `make audio64-test`.
