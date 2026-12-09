# The SD card reader: SDHCI, and an SD card as a disk (devices-sd-1: K220's first part)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development: Track E's second branch. K220 ("a laptop's own devices") is one of the items added that day (docs/items/era-15.md, on `lanes-1`).*

## Why

- **A laptop's card reader was dead.** Most laptops have an SD slot, wired to an SD host controller on PCI (Intel's, Ricoh's, O2 Micro's, BayHub's - class 08.05). TheTaaJ had no driver: a card in it was not there. USB card readers already worked (they are USB sticks, K78); the built-in ones are not on USB.
- **One standard covers them all:** the SD Association's SD Host Controller Specification. One driver, as for AHCI and NVMe.

## What changed

**The `sdhci` crate** (new, host-tested): everything that is not a system call, written against `Host` (8-, 16- and 32-bit registers - SDHCI's are each of one width, and some controllers misbehave when one is written as part of another - and a way to wait).
- **The card's start** as the physical layer specification gives it: reset, 3.3 V, a clock of 400 kHz or under, GO_IDLE, SEND_IF_COND (an SD 2.0 card answers; an older one's silence is no error), ACMD41 repeated until ready (with HCS to a 2.0 card; its CCS answer says high capacity - addressed in blocks - or standard - in bytes), ALL_SEND_CID, SEND_RELATIVE_ADDR, SEND_CSD (the size, from either CSD version), SELECT_CARD, four data lines (ACMD6), SET_BLOCKLEN for a standard card, then 25 MHz or under.
- **The data:** ADMA2 when the controller has it and the memory is below 4 GiB - a table of descriptors (64 KiB each) the controller walks by itself, a 128 KiB request two descriptors; otherwise PIO through the buffer data port. SDMA is not used (it stops at each boundary for the driver to restart it). Several blocks go as READ/WRITE_MULTIPLE_BLOCK with auto CMD12; one block as the single-block commands.
- **Errors:** an error interrupt resets the command and data lines, so the next command works; the card's own status (R1) is checked where it means something - not on APP_CMD, whose status reports the command *before* it (CMD8 to a 1.x card, illegal).
- **`flush`:** SD has no cache to empty (SD 6.0's is off unless switched on); a write is on the card when the card stops holding the data line busy. `flush` waits for that, then asks SEND_STATUS.

**The `sdhci` program** (new, `user/src/bin/sdhci.rs`): the controller's first slot (BAR 0), MSI-X or MSI if it has them, else polled; served with `block_service::serve` - one command at a time, SD has no queue (the A2 cards' command queue is not asked for). fs cannot tell it from any other disk. The log says the card, its version, size, clock, lines and how the data moves:
`[sdhci] SD host controller 2.00 at 00:04.0: card QEMU! (maker 0xaa), SD 2.0+, 32768 sectors (16 MiB), 13000 kHz, 4 lines, ADMA2`.

**Wired in like every disk driver:** a row in the device table (`devices`: class 08, subclass 05, any interface; 33 pages of DMA memory - a page for the ADMA2 table and 128 KiB), init's choice of disk driver, the kernel's program lists (both architectures), `kernel64-test`, the big-endian list and the coverage list.

## How I checked it

- **Host tests** (`sdhci`, 12): a simulated controller and card - the registers as the specification describes them (status bits cleared by writing 1, the command sent by its register's write) and a card that answers as the physical layer does (CMD8 only from a 2.0 card, ACMD41 busy three times, bytes or blocks by capacity, a CSD of either version). The start's sequence command by command; a 1.x card through PIO; 128 KiB written and read through the ADMA2 table and the table's two descriptors checked; memory above 4 GiB falling back to PIO; a failed read said and the next one working, through both paths; the card's out-of-range status; `flush` waiting for a busy card; the write-protect switch; an empty slot, a card that never gets ready, a controller without a base clock; clock divisors never faster than asked (version 2's powers of two, version 3's ten bits); an ADMA2 descriptor's bytes. `devices` (5): QEMU's sdhci-pci and a Ricoh reader without DMA go to `sdhci`; its 33 pages.
- **`sdhci64-test`** (new, `scripts/sdhci-test.sh`): QEMU's PC with `sdhci-pci` and a 16 MiB `sd-card` - a standard-capacity SD 2.0 card, so the byte addressing a host test could get wrong is shown on QEMU's own card model - as the system's disk: its size from the CSD, `disk check`, files read and written, `wc` loaded from the card; the host reads back what was written. Passed on its first run.

## Bugs

None found in the boot test. In the host tests, three of my own, before anything ran on QEMU:
1. **A version-2 clock divisor of 255.** Evidence: the test of the divisors failed: `208000000 / 255 for 400000`. Cause: version 2's divisor is a power of two up to 128 (base / 256), not any byte; 255 would have been read by a real controller as a mix of bits. Fix: the limit is 128 before version 3 (a version-2 base clock is at most 63 MHz, so 400 kHz is always reachable), 1023 since. Proof: the test passes, and checks every case is no faster than asked.
2. **A 2 GiB standard card's size in the test was wrong, not the code.** Evidence: `left: Ok(2097152), right: Ok(4194304)`. Cause: C_SIZE is 12 bits; with 512-byte READ_BL_LEN (QEMU's encoding) a standard card is at most 1 GiB - 2 GiB cards use READ_BL_LEN 10. Fix: the test builds a 1 GiB card QEMU's way and a 2 GiB one with READ_BL_LEN 10; `csd_blocks` gets both right.
3. **The simulated controller raised "buffer ready" for a block with a bad CRC.** Evidence: the failed-read test panicked in the simulator (`the buffer port read with no read in flight`). Cause: the simulation's, not the driver's: a controller checks the CRC as the block arrives and raises the data CRC error *instead of* "buffer read ready" - the simulator did it on the first word read. Fixed in the simulator.

## What is still missing

- **Faster cards:** UHS-I (1.8 V signalling and tuning: up to 104 MB/s against 12.5 now) and high speed (50 MHz, CMD6). The clock is 25 MHz or under (QEMU's: 13 MHz from its 52 MHz base).
- **More than the first slot,** eMMC (a different start, CMD1 - the soldered-on storage of cheap laptops), SDIO cards, a card put in or taken out while running (the driver sees the card it started with; a restart sees a new one).
- **64-bit ADMA2** (the descriptors differ between versions 3 and 4): memory above 4 GiB goes by PIO.
- **Interrupts:** QEMU's controller and many laptops' have only the pin interrupt, which drivers do not get: the driver polls, as `ahci` does without MSI.
- **The rest of K220:** I2C-HID touchpads, UVC webcams, the function keys and backlight.
- **Real hardware:** only QEMU's controller and card model so far.

## Testing note

`sdhci64-test`: one BIOS PC with `-device sdhci-pci -device sd-card`, a 4096-block (16 MiB) test disk - QEMU refuses a card whose size is not a power of two.
