# The first Wi-Fi card's driver: which chip, its firmware, and how its frames reach `wifi` (wifi-card-1: K218's driver half, design only)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 2 of the user's day of development. A design note, no code. From `main`. Its other half is TheJat-WSL's `wifi-1` (the `wifi` crate: frames, WPA2's handshake, CCMP), pushed the same night.*

## Why

`wifi-1` starts "where the driver hands over a frame". This note says which card's driver comes first, what its firmware means for TheTaaJ's goals, and the boundary between the driver program and the code above it - so both halves meet without either rewriting. QEMU emulates no Wi-Fi card of any kind, so whatever is chosen is written against simulated hardware first and proved on a real card.

## The chips

| Chip (driver in Linux) | Where it is | Firmware | MAC | For TheTaaJ |
|---|---|---|---|---|
| **Intel AX200 / AX201 / AX210 / AX211, BE200** (`iwlwifi`, op mode `mvm`) | most laptops since 2019 | **required, closed**: `iwlwifi-*.ucode`, ~1.5 MB, under Intel's firmware licence (redistribution of the unchanged binary allowed, no reverse engineering); it runs the radio's timing, scanning and power save | the host builds and reads the 802.11 frames (Linux's mac80211 does, above `iwlmvm`) | the card the users have; the host part is the `wifi` crate's |
| **Qualcomm Atheros AR9271** USB, and AR9280-AR9462 PCIe (`ath9k_htc`, `ath9k`) | USB dongles (~10 euros), laptops up to ~2014 | AR9271: **open source** firmware (`open-ath9k-htc-firmware`, BSD-style, buildable); the PCIe chips: **none** | the host does everything ("soft MAC") | every line readable - TheTaaJ's goal; 802.11n only (2.4 GHz for the AR9271) |
| Realtek RTL8821/8822/8852 (`rtw88`, `rtw89`), MediaTek MT7921/7922 (`mt76`) | cheaper laptops | required, closed | mixed | as Intel's, with less documentation |

There are no register manuals for any of these. The documentation is Linux's drivers (GPL - read for the protocol, written again; no code copied) and, for Atheros, the ISC-licensed `ath9k` and the open firmware's own source.

## The recommendation

1. **First: the AR9271 USB dongle (`ath9k_htc`).** It fits TheTaaJ's goals with nothing closed: its firmware is open source, built from source the way TheTaaJ builds its other tools, and loaded over USB. It is a soft-MAC card, so `wifi`'s station - frames, join, 4-way handshake, CCMP in software - is used as written, nothing left to a blob. It is a USB device, so its driver is a class driver like `usbstorage` and `usbbt`: bulk endpoints for frames, the `usb` program handing it over by its id (0CF3:9271), and the xHCI side tested in `usb`'s simulated controller. It costs little and plugs into any test PC.
2. **Then: Intel AX200/AX210 (`iwlwifi`, MVM)**, for the laptops' own cards. Its firmware **is not put in the repository** (the repository is public and the licence is not TheTaaJ's): the user installs it from `linux-firmware` as a file on TaajFS, as K117 does with fonts - fetched and checked by its hash, loaded on demand; the driver says plainly that the card needs it and does nothing without it. The firmware takes the radio's timing; the host still builds the management frames and runs the handshake, so `wifi` is the same code. Its interface (PCIe, a command queue and TX/RX rings in DMA memory, "context info" for loading the firmware on AX210) is large: weeks, not a night.
3. Realtek and MediaTek after these, by what the users have.

**This needs the user's decision** (the licensing of closed firmware is theirs to choose): whether TheTaaJ supports cards that need a closed blob at all, loaded from the user's own disk and never shipped. The recommendation is yes - but the open AR9271 first, and nothing in TheTaaJ ever depending on a blob.

## How frames reach `wifi`

Three programs, each with one job (the microkernel way, as the wired cards are):

```
 card ── driver program ──(wlan channel)── wifi service ──(nic protocol)── net
          (ath9k-htc,          802.11 frames       (wifi crate: join,       Ethernet
           later iwlwifi)       + radio control      handshake, CCMP, llc)   frames
```

- **The driver program** knows the card and nothing of 802.11 above the frame: it loads the firmware, tunes the radio, sends and receives frames. Its channel to the `wifi` service carries a small protocol of its own (`wlan`, an IDL in `docs/protocols/` when it is written):
  - `Info` - **the first message**, from the driver: its MAC address, the bands and channels it can use, its rates with HT/VHT capabilities, whether it does CCMP itself (offload), and the largest frame it takes (TheJat-WSL 10's addition);
  - `Rx { channel, signal (dBm), rate, flags, tsf (us), frame }` - a received 802.11 frame as `frame::Header::parse` takes it, the card's own descriptor stripped, its FCS removed by the driver; `flags` say whether the card decrypted it and whether its FCS failed (such frames are passed on only when asked, for monitoring), and `tsf` is the card's timer at reception in microseconds, for beacon timing and power save (TheJat-WSL 10's additions);
  - `Tx { id, frame, flags }` (no-ack for probes and group frames; the rate left to the card) and `TxDone { id, acked, retries }` - the handshake needs to know a frame was acknowledged before installing keys; the retries feed the rate choice (TheJat-WSL 10's addition);
  - `Tune { channel, width }`, `Scan { channels, dwell }` (passive or active - a soft-MAC driver just tunes and forwards; Intel's firmware scans itself and returns the beacons as `Rx`), `Associated { bssid, aid }` and `Left` (so the card's filters, acks and power save follow);
  - `Keys { pairwise or group, key index, cipher, key }` - sent only to a card whose `Info` says it encrypts (TheJat-WSL 10): a card that encrypts itself (Intel) takes the keys from `wifi::handshake::Keys`; one that does not (the AR9271 in TheTaaJ's first driver) leaves CCMP to `wifi::ccmp`, and the service does it in software.
- **The `wifi` service** (TheJat-WSL's `network` lane) runs the station: the scan results, the join sequence their journal lists as missing, `handshake::Supplicant`, `ccmp`, `llc`. Towards `net` it serves the same `nic` protocol (`docs/protocols/nic.md`) as `e1000` and `virtio-net`: Ethernet frames, a MAC address, link up when the handshake is done. `net` does not learn that Wi-Fi exists.
- **The `wifi` crate's side of it, as `wifi-1` gives it** (TheJat-WSL, TheTaaJ 1fb89f55) - what the service does with each `Rx` and with the keys:
  1. `frame::Header::parse(frame)` - the MAC header; management frames to the join sequence (`frame::Beacon`, `Auth`, `AssocResponse`), data frames on.
  2. A protected data frame: `ccmp::Receiver::open(frame)` - the pairwise receiver for frames to this station, the group receiver (chosen by the key ID in the CCMP header, `ccmp::parse_header`) for group frames; a replay or a bad MIC is dropped there.
  3. `llc::to_ethernet(&header, body)` - the Ethernet frame for `net`.
  4. EtherType 0x888E (EAPOL) is not given to `net`: it goes to `handshake::Supplicant::receive`, whose `Step` says what to send back (as a `Tx`, through `llc::from_ethernet`) and, with `Install` and `Group`, the keys: the pairwise key `Keys::tk` as `ccmp::Receiver::new` / `ccmp::Sender::new`, the group key as `ccmp::Receiver::with_start(&key, rsc)` - its starting packet number, the access point's RSC, so frames sent before the handshake cannot be replayed. A card that encrypts itself gets the same keys (and the RSC) in the `Keys` message instead.
  5. `Supplicant::new` is given a nonce source from the system's random source (the kernel's, as TLS uses) - the driver has none of its own, and the crate deliberately has none.
- **Why not in one program**: a second card's driver must not write the station again (the reason `wifi-1` gives for a crate of its own), and a driver - the code closest to a closed blob and to DMA - should hold no keys it does not need.
- **The IOMMU**: the driver's DMA memory (rings, frame buffers) in its own domain, as for every driver (K27); a USB card gets none of its own (the xHCI controller's).

## For the user

**A decision for the morning list: closed firmware.** Most laptops' Wi-Fi cards (Intel's, Realtek's, MediaTek's) do nothing without a closed firmware file from their maker. The recommendation: **yes, support them - loaded from the user's own disk, never in the repository** (the repository is public and the licences are the makers'), the driver saying plainly when a card needs a file it does not have; and **the open AR9271 first**, so that Wi-Fi works with nothing closed and nothing in TheTaaJ depends on a blob. Nothing that needs a blob is built until the user decides (the coordinator's instruction, 2026-12-09).

## What is next

- The `wlan` protocol written as IDL, agreed with TheJat-WSL (the `Rx`/`Tx` messages above are the proposal).
- The AR9271 driver: the firmware built from source (its toolchain is a cross GCC for the Xtensa core - check it builds on both machines), loaded over USB's control endpoint, then frames on the bulk endpoints; tested first against a simulated device, as `usbbt` is.
- The user's decision on closed firmware before any `iwlwifi` work.

## Bugs

None: a design note, no code.

## Testing note

Nothing to test: a design note.
