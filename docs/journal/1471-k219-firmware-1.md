# k219-firmware-1 (K219): Bluetooth radios' vendor firmware - Intel, Realtek and Broadcom - loaded from the disk before btd starts a radio

*Journal entry · TheJat-WSL, 2026-12-25. On main (831046758). TheTaaJ: bluetooth (firmware.rs, firmware_tests.rs and sim_firmware.rs new; lib.rs, sim.rs), user (btd.rs, usbbt.rs). No kernel change. The agreed list's K219 half for TheJat-WSL (MaK-WSL 541): "A2DP and vendor firmware"; A2DP is its own branch (k219-a2dp-1).*

## Where K219 stood

Every Bluetooth branch is merged into main: bt-1 to bt-4, bt-sdp-1, bt-adv-1 (entries 626-639), and bt-smp-1, bt-le-1, bt-att-1, bt-hogp-1, bt-classic-1, bt-sim-1, bt-classic-hid-1, bt-classic-again-1, bt-bond-1-format, bt-keyring-1 (1256-1265), bt-k219-1 and btd-keys-up-1 (1317). Nothing unmerged was found (`git branch -r` for bt-, k219, bluetooth, a2dp: each an ancestor of origin/main). Missing were A2DP and vendor firmware: no code for either anywhere. This branch is the firmware.

## Why

Many USB radios do not work as they should, or at all, on the firmware in their ROM:

- An Intel radio since about 2015 (8260, 3168, 9260, 9560, AX200, AX201, AX210 and the rest) starts in a bootloader. It is no radio at all until the host sends it a signed firmware. These are the radios in most laptops.
- Realtek's ROM works but has bugs; every system patches it at start.
- Broadcom's USB dongles take a RAM patch at start.

Each maker has its own vendor HCI commands (OGF 0x3F) and its own file. The files are the makers' own, shipped as `linux-firmware`; they are not free software, and TheTaaJ does not ship them.

## What changed

- **bluetooth::firmware** (new, no_std, host-tested). `load(transport, usb_vendor, usb_product, disk, space)` runs before `Controller::start`, over the same `Transport`. It decides which maker the radio is from, picks the file, reads it whole, checks it whole, then sends it:
  - **Intel** (USB vendor 8087): Intel Read Version (FC05, parameter FF), read in either form: the fixed answer (platform 0x37, the hardware variant, `fw_variant` 06 bootloader or 23 operational), or the type-length-value records of newer radios (CNVi and CNVr tops, CNVi's BT word, the image type 1 or 3, the secure boot engine, "limited CCE"). Records are read strictly: one past the end, or shorter than its type, refuses the answer. There is no HCI Reset first: a bootloader takes none.
    - In the bootloader: Read Boot Params (FC0D, the fixed form only) gives the device's revision. A bootloader that does not answer every fragment is refused, as Linux refuses it.
    - The file is `intel/ibt-<variant>-<revision>.sfi` for variants 0x0B and 0x0C, `intel/ibt-<variant>-<hw rev>-<fw rev>.sfi` for 0x11 to 0x14, and `intel/ibt-<cnvi>-<cnvr>.sfi` for TLV radios. The CNVi and CNVr parts are (type << 4 | step) with their bytes swapped, as Linux's btintel names them.
    - Its signed header goes with Secure Send (FC09): the CSS header (fragment type 0, 128 bytes), the public key (3) and the signature (2). That is the RSA layout (256 + 256, at 128 and 388), or for variant 0x17 on with `sbe_type` 1 the ECDSA one after it (at 644: 128, 96, 96). For TLV radios the CSS header versions are checked (RSA 0x00010000, ECDSA 0x00020000 at 644 + 8, and byte 644 = 06).
    - Then its commands, as data (type 1). Each fragment is a run of whole commands ending on a 4-byte boundary (the file has NOPs to make it so), cut in pieces of at most 252 bytes. The whole command list is checked first: each command inside the file, and the last ending on a boundary. A file that fails sends nothing. Linux silently drops a tail that does not end on a boundary; this refuses the file.
    - The boot address comes from the file's Write Boot Params command (FC0E).
    - Then it waits up to 5 s for the bootloader's result (vendor event FF 06): non-zero is `Error::Refused`, and nothing is booted. Then Intel Reset (FC01: 00 01 00 01 and the boot address). It does not wait for a Command Complete, which an Intel radio does not send over USB. Then it waits up to 5 s for the boot event (FF 02).
    - Then the device's configuration, `<same name>.ddc`, if it is there. Its records (length, ID, value) are each checked to fit, then each sent with Write DDC (FC8B).
    - A radio running its firmware (variant 23, image type 3) is left as it is.
  - **Realtek** (company 93 in Read Local Version, after an HCI Reset; sold under many USB vendors). The chip is named by its LMP subversion, HCI revision and HCI version: Linux's btrtl table of USB chips, 14 of them (8723A/B/D, 8821A/C, 8761A/BU, 8822B/CU, 8852AU/BU/CU, 8851BU, 8922AU). The file is `rtl_bt/<chip>_fw.bin`, an epatch:
    - "Realtech", the firmware version, a count of patches, then tables of chip IDs, lengths and offsets.
    - At its end, `51 04 FD 77` and, read backwards, instructions. The project ID instruction (opcode 0, length 1) must name a project for this chip's subversion. The backwards walk is Linux's, byte for byte, with every step bounded.
    - The chip's ROM version (vendor FC6D) + 1 picks the patch. The patch must lie inside the file and be at least 4 bytes. Its last 4 bytes are replaced by the firmware's version. `rtl_bt/<chip>_config.bin` follows it if it is there.
    - It goes with Download (FC20), 252 bytes a piece, each with an index: 0, 1, ... 7F, then 1 again, and bit 7 set on the last. The count is Linux's: one more than whole pieces, so a total that is a multiple of 252 ends with an empty last piece, as real radios have always been sent.
    - Then Read Local Version again. A patched chip says another subversion, so it is not patched twice.
    - The 8723A has no epatch: its file is sent as it is (and one that is an epatch is refused). The second epatch format, "RTBTCore" (the 8852 family and later), is refused as not supported yet.
  - **Broadcom** (company 15). `brcm/<chip>-<vid>-<pid>.hcd` (chip by LMP subversion, Linux's USB table of 12), else `brcm/BCM-<vid>-<pid>.hcd`. The IDs are usbbt's. Every record (opcode, length, parameters) is checked to lie in the file and to be a vendor command; a patch has no business sending any other (Write Scan Enable, say). Then Download Minidriver (FC2E), 50 ms, each record as a command, 250 ms, HCI Reset.
  - **A file not on the disk** is `Outcome::Missing`: the radio runs on its ROM, and btd says so with the path. A radio from another maker, or a Realtek chip not in the table (or already patched), is `NotKnown`, and nothing is said.
  - Files come from **/system/firmware/bluetooth/** under the `linux-firmware` names, through a `Disk` trait (btd's file service). They are read into `Space` the caller gives, asked for only once a file is wanted (`FILE_MAX`, 2 MiB). A radio that needs nothing costs no buffer and no file service lookup.
  - Every wait is bounded: 1 s a command (`COMMAND_WAIT`), 5 s for each Intel event. A hardware error event fails the load.
- **usbbt** drives an Intel bootloader as Linux's btusb does (`firmware::IntelBoot`, host-tested): from the first Read Boot Params or Secure Send to an 8087 radio until Intel Reset:
  - Secure Send goes to the bulk OUT endpoint (as a `usb::class` AclOut of the command's bytes);
  - what comes on the bulk IN is events, put together by an `Assembler` of its own and sent to btd as events;
  - Intel Reset gets a Command Complete from usbbt itself, sent to btd.
  Another maker's radio, or an Intel one outside its bootloader, is untouched.
- **btd**: `load_firmware` before each radio's drive. It says the outcome (`[btd] radio N: firmware: ...`) or the failure (`its firmware was not loaded: ...`) and starts the radio either way: a ROM may do. The file service is looked up through btd's names (handle 6, which bt-keyring-1 gave it) only when a file is wanted, and its channel is closed after.
- **The simulated radio** (bluetooth/src/sim_firmware.rs, `sim::Rom`, `Radio::with_rom`): the three makers' ROMs. They answer the vendor commands and check what they are sent as strictly as the loader should send it, and say anything out of order as `Note::Firmware(Firmware::Wrong(..))` with an error status:
  - Realtek: Download indexes in order, short only on the last.
  - Broadcom: vendor commands only after the minidriver; patched at the Reset after Launch RAM.
  - Intel: a bootloader that refuses HCI Reset; header fragments by type, order and length; the CSS versions; data fragments a multiple of 4 bytes, and one shorter than a piece ending where a command ends. The result 20 ms after the last fragment, Intel Reset not completed, the boot 30 ms later.
  Each keeps a digest (FNV-1a) of what it took, so the tests check every byte sent and its order. `Radio::default()` has no ROM: btsim and every other test are as before.

## Bugs

1. **The epatch format and Intel's payload hide two of Linux's quirks, kept on purpose.** Realtek's last Download piece is empty when the patch and its configuration are a multiple of 252 bytes. The backwards walk over the extension skips one byte below each instruction's data. Both are what real radios have always been sent, so both are kept, with tests (`realtek_exact_multiple_ends_with_an_empty_piece`, the extension in `epatch()`). Found by reading btrtl, not by a failure.
2. **A first test expected the wrong fragment count**: a run of 258 + 258 bytes is 516, a multiple of 4, so it is one fragment (three Secure Sends), not part of a longer run. The test's arithmetic was wrong; the loader was right. Fixed in the test.
3. **A mutant survived the TLV reader** (M9: CNVi's 4-byte records allowed shorter). It is equivalent: `le32` of a short value is already None, so the answer is refused anyway. The 1-byte records had no such guard: an image type of length 0 would have panicked had the length check gone. There is now a test for it (M9b, killed).

## Tests

| What | Result |
|---|---|
| bluetooth, `cargo test` and `cargo test --release` | 264 passed, 24 new in firmware_tests.rs |
| bluetooth, `cargo clippy --all-targets` | nothing in the new files (the crate's older warnings as before) |
| bluetooth, `cargo build --features sim` | built |
| user: btd, usbbt, btsim (x86-64, release) | built, no warnings |

The firmware tests (each against the simulated ROM, synthetic files, nothing of a maker's):
- **Realtek**:
  - patch and configuration sent in order, digest checked, and the radio starts after;
  - a 40000-byte patch: 159 pieces, the index past 7F back to 1;
  - the index sequence and the piece count;
  - an exact multiple: its empty last piece (20 FC 01 82);
  - the file missing: the ROM left, nothing sent;
  - refused before sending: a file for another chip, an unknown project, no patch for this ROM version, no extension, no signature; RTBTCore unsupported;
  - a patch pointing outside the file, and a table running past it;
  - every truncation and three flips of every byte of an epatch: no panic, any patch found inside the file;
  - a chip not in the table, and one already patched: nothing loaded;
  - the 8723A's raw patch.
- **Broadcom**:
  - minidriver, records, the pauses (300 ms seen) and Reset, digest checked;
  - the name by USB IDs when the chip is not known, and as the fallback;
  - missing: nothing sent;
  - a non-vendor record, a cut record, a cut header, an empty file: each refused before Download Minidriver.
- **Intel**:
  - legacy bootloader: Controller::start fails before (the bootloader takes no Reset). The load sends every byte the digest expects: 22 fragments, boot address 0x40800, 2 DDC records, the boot noted. The radio starts after.
  - file names: legacy both forms, TLV, a ROM radio and a Blazar refused as unsupported;
  - Read Version read strictly (both forms, short and missing records, an empty image type);
  - TLV: variant 0x14 RSA, and 0x17 with each engine (ECDSA's headers from 644); 0x17 without its ECDSA header refused before any Secure Send;
  - a running firmware left;
  - the result refused: no Reset, not booted;
  - bad files refused before any Secure Send: a tail off the boundary, a cut command, shorter than the header, no commands; a bad DDC said, after a boot that stands;
  - missing file; a failing disk;
  - usbbt's route: another maker's radio, Reset outside the bootloader, Secure Send to bulk, Reset completed and the event's bytes.
- **Any**: the plain simulated radio needs nothing (Reset and Read Local Version only, then it starts); the outcomes' and errors' text.

Hand mutants (a script; each one change, `cargo test --lib firmware`, the file restored from git):

| Mutant | Caught by |
|---|---|
| M1 Realtek index not wrapped past 7F | realtek_index_sequence, ..._wraps_its_index |
| M2 any project ID taken | realtek_refuses_files_for_others |
| M3 patch length not checked against the file | realtek_hostile_files_never_panic, realtek_patch_pointing_outside_the_file_is_refused |
| M4 .sfi tail off the 4-byte boundary taken | intel_bad_files_are_refused_before_sending |
| M5 the bootloader's result ignored | intel_refused_firmware_is_not_booted |
| M6 .hcd records not limited to vendor commands | broadcom_refuses_bad_records_before_sending_any |
| M7 Intel Reset completed by usbbt outside the bootloader | intel_bootloader_route_over_usb |
| M8 boot address not sent with Intel Reset | intel_legacy_bootloader_loads_boots_and_configures |
| M9 TLV 4-byte records allowed short | survived: equivalent (bug 3) |
| M9b TLV 1-byte records allowed empty | intel_version_is_read_strictly (after a new assertion) |
| M10 Realtek pieces counted with div_ceil | realtek_index_sequence, realtek_exact_multiple_... |
| M11 a bad DDC record skipped, not refused | intel_bad_files_are_refused_before_sending |
| M12 the patch sent without the version in its last 4 bytes | realtek_patch_and_config_..., ..._wraps_its_index |
| M13 chip ID = ROM version (no + 1) | 5 Realtek tests |
| M14 Intel fragments cut on 2-byte boundaries | 5 Intel tests |
| M15 ECDSA signature's offset wrong | intel_tlv_rsa_and_ecdsa |

15 of 16 killed, the survivor equivalent.

## Testing note

Not booted: the boot slots stayed taken by other lanes for over 40 minutes and the user wanted the branch handed back. The tree is built (`make iso64 cprogs64 tfstool-rs` passed). The boot steps for MaK-WSL:

1. `make bt-sim64-test`: btsim's radio needs no firmware (company 0xFFFF), so btd must say no `firmware:` line and the test must pass as on main. It shows that the call before each radio's start leaves every other radio as it was.
2. Any boot with `usb` and no radio: nothing changes (usbbt's Intel route only acts on vendor 8087).

No real radio was used: the code is written from the vendors' commands as Linux's btintel, btrtl, btbcm and btusb use them, and tested against the simulated ROMs. To try one, put the file from `linux-firmware` on the disk under /system/firmware/bluetooth/ with its own name (for example `intel/ibt-20-1-3.sfi` and `.ddc`, `rtl_bt/rtl8761bu_fw.bin` and `_config.bin`, `brcm/BCM20702A1-0a5c-21e8.hcd`), plug the radio in, and read btd's `firmware:` line. Things to check on real hardware:
- that btd may read /system/firmware/bluetooth/ through its `files` (it reads /var/bluetooth already);
- an Intel bootloader's bulk endpoints as usbbt now uses them;
- whether Intel radios need the event mask (FC52) or a fixed address set after the boot, as Linux does for some.

**Left** (each said as `not supported yet` when met):
- Intel's ROM radios (7260, 7265: `.bseq` patches);
- Intel's newest: an intermediate loader (variant 0x1E on, `-iml.sfi`) and the hybrid ECDSA and LMS header (variant 0x20 on);
- Realtek's RTBTCore epatch (8852 and later);
- Broadcom's UART chips and board-named files (no UART transport here);
- a boot test that loads a synthetic file through btsim (it would need btsim told to be a maker's radio, and the file put on the test disk);
- a fuzz target for the parsers (the host tests flip and cut every byte of an epatch; the Intel and Broadcom parsers are checked by their refusals).
