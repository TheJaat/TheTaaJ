# The real PC list

*For the user. Everything that needs real hardware, gathered from every milestone while there is none to test on (the user's decision, 2026-12-14). Each milestone's other half is built and tested in the simulated PC first, and tagged `mN-built` on `main`. When the PC comes, go down this page from the top. When a milestone's part passes, that version is tagged `mN-tested`.*

**Nothing on this page has been done on a real PC yet.** The steps marked *(tried)* were done in the simulated PC on 2026-12-14, with the same commands.

## Before you start

- **The PC:** tell a session its exact model first. It checks the network, sound, Wi-Fi and disk chips against the drivers there are.
- **Its disk:** step 3 erases the whole internal disk. Take everything off it first, or stop after step 2: steps 1 and 2 write nothing to it.
- **Two USB sticks:** one of 4 GB or more for TheTaaJ (everything on it is lost), and an ordinary one, FAT32 or exFAT, to carry the logs away.
- **A phone,** to photograph the screen.
- **Secure Boot off** in the PC's firmware settings, and starting from USB allowed.

## If something goes wrong, at any step

1. Photograph the whole screen before you touch anything. The last lines matter most.
2. Write down the step, what you typed and what you saw.
3. If the prompt still answers, put in the ordinary stick and save the log:
   ```
   ls /mnt
   cp /var/log/system.log /mnt/usb/system.log
   ls /var/log/crashes
   ```
   `ls /mnt` shows the stick's name there. `poweroff` before pulling it out.
4. If it does not answer, hold the power button until the PC is off, and start again. The log of the start before is `/var/log/system.log.1` if the newest has been put aside, else in the same file.
5. Give the photographs and the files to a session.

## Milestone 1: a day on the real PC

### 1. Make the stick

In the WSL terminal, in a tree of its own (ask a session: never in `~/projects/TheTaaJ`):

```
make stick64
cp build/stick64.img /mnt/c/Users/<you>/Downloads/
```

Then in Windows write `stick64.img` to the stick with Rufus or balenaEtcher (in Rufus choose "DD image" if it asks).

### 2. Start from the stick

| Do | You should see | If not |
|---|---|---|
| Start the PC from the stick (its boot menu is often F12, F11, F9 or Esc) | TheTaaJ's lines, then the desktop and the prompt | Photograph the last lines. Try another USB port |
| Type `help` | The list of commands | Try another USB port: four USB controllers are driven, a fifth is not (`devices/drivers.table`, `kind usb 4`) |
| Move the mouse or touchpad | The pointer moves | A touchpad inside the laptop is driven by I2C-HID (`i2chid`, entry 1278; its GPIO interrupt, entries 1516-1517), never yet on a real one: if it does not move, use a USB mouse and save the log |
| `sysinfo` | The processor, memory and maker, right for this PC | Photograph it |
| `install --list` *(tried)* | Every internal disk, with its size | Photograph it, and save the log |
| `netinfo` | The network card with an address, a cable plugged in | Save the log: it names the card |
| `write keep hello`, `reboot`, start from the stick again, `cat keep` | `hello` | Save the log |

Save `/var/log/system.log` here even if all went well: it lists every device in the PC.

### 3. Install on the internal disk

**This erases the internal disk.**

| Do | You should see |
|---|---|
| `install --disk 1` (the number from `install --list`) *(tried)* | What it would do, and `nothing written` |
| `install --disk 1 --erase-target` *(tried)* | `install: done - the machine can boot TheTaaJ from disk 1` |
| `poweroff`, pull the stick out, start the PC *(tried)* | The desktop, from the internal disk |
| `df` *(tried)* | The size of the whole disk |
| Start from the stick again, beside the installed disk *(tried)* | The stick's own files, not the internal disk's |
| There, `ls /mnt`, then `ls /mnt/disk` (`disk.2` for disk 2) *(tried)* | The installed disk's files; changing one is refused |

### 4. Devices

| Do | You should see |
|---|---|
| An ordinary USB stick: FAT32, then exFAT, NTFS and ext4 if you have them | Its files under `/mnt/usb`; FAT32 and exFAT can be written |
| A stick and a keyboard through a USB hub | Both work |
| Every USB port, one after another, with the keyboard | Each works; write down those that do not |
| `poweroff`; then start again and press the power button once | Both switch the PC off, after the services stop |
| `beep`, then `play` a music file | Sound (many laptops since 2019 have none yet: Milestone 7) |
| `clock` | A window with the right time (in UTC) |
| A USB microphone or USB headset (usb-mic-1; never tried: QEMU has no USB microphone). Plug it in, then `log -a` | `[usb] port N: a microphone (VVVV:PPPP, full speed): 1 channel(s), 16-bit, 48000 Hz, packets of ... - to usbaudio` (a headset: a speaker line too) |
| `sound use usbaudio` (if the PC has its own sound card), then `record /tmp/m.wav 5000` while speaking, then `play /tmp/m.wav` | Your voice back, at its pitch, for 5 seconds (recorded at 22.05 kHz mono: the microphone's 48 kHz resampled); `log -a` ends with `[usbaudio] recorded N bytes, 0 lost; P packet(s) not heard` - write down N and P (P should be 0 or a few) |
| A USB headset (audio-rest-1): `sound use usbaudio`, then `beep 440 4000 &` and at once `record /tmp/t.wav 3000`; again `beep 440 4000 &` and `record -e /tmp/q.wav 3000` (hold the headset's microphone near its ear cup, or turn the volume up) | `log -a` shows `[usbaudio] recording: ..., echo cancelled` for the second; played back, the beep in q.wav is much quieter than in t.wav after the first half second (the filter learning) |
| HDMI/DisplayPort sound (audio-rest-1, K240): a PC whose only sound is a display codec (or with the analog codec turned off in firmware), a monitor or TV with speakers plugged in before boot; `log -a`, then `beep 440 1000` | the `[audio] Intel HD Audio ...` line ends `, to a display (HDMI "NAME", N channels)` with the monitor's name; the beep heard from the display; on a 5.1/7.1 TV, a 6-channel film's centre (speech) from the centre speaker |

### 5. A day

Use it for a day. Write down everything that annoys you or goes wrong, with the time, so that a session can find it in the log.

## Later milestones

Filled in as each milestone's simulated half is finished. Known already:

| Milestone | Needs real hardware |
|---|---|
| 2, reliable | The log's `[watchdog]` line: which hardware watchdog was found, or why none (`log -a`) |
| 6, speed | Every comparison with Linux, on the same PC; the time from the power button to the desktop |
| 7, laptop | Battery, lid, sleep and wake, temperature, touchpad, Wi-Fi, Bluetooth, the laptop's own sound |
| 8, desktop | The graphics card's driver; two real monitors. **Intel's built-in graphics (k217-kms-1), on a PC of 2015-2021 (Skylake to Tiger Lake), never run on one yet:** (1) start, then `log -a \| grep igfx`: the card's line (generation, stolen memory, aperture), one line per output with its monitor (or "gave no EDID"), and "the firmware's WxH on ... kept" - the screen unchanged. (2) `mode`: a list of sizes, the screen's own first. (3) `mode` with the screen's own size: the same picture, redrawn (the plane now on igfx's framebuffer), on a laptop's panel too. (4) On a desktop of generation 9 (Skylake to Comet Lake) with an HDMI monitor: `mode 1280x720`, then back to its own size; then the same on DisplayPort. Expect a short black screen each time. If the screen stays black or garbled: wait 10 s, then the power button - and send the log (`[igfx]` lines; the next start shows the firmware's screen again, which is the fallback). Unverified until then: the VBT's child-device offsets, the DDI translation entry for HDMI (9), the watermark and buffer values, stolen memory's kept top (8 MiB), the DisplayPort training order, generation 12's port field. **And k217-kms-2's:** (5) on any of these PCs, `suspend`, then wake it (the power button or a key): the screen must come back at the mode it had - `log -a \| grep -E 'igfx\|after the wake'` shows "the display core was off (after a sleep): started", init's "asked of igfx again" and "the screen is now WxH"; on a laptop (generation 9) the panel lit with its backlight; a desktop of generation 11 or 12 is expected to stay dark after the wake ("its combo PHYs' calibration is not written") - say so. (6) On a desktop of generation 11 (Ice Lake) or 12 (Tiger Lake) with a monitor on HDMI or DisplayPort on the board's own sockets: `mode 1280x720`, then back; a Type-C/Thunderbolt socket's monitor is refused by design. Unverified for these: the core start's sequence and the power controller's handshake, the panel's default delays and 200 Hz PWM, DDI A's four lanes after a sleep, the combo PLLs' dividers and DPCLKA_CFGCR0's bits, the combo PHY's lanes register, training at the PHY's own swing |
| 9, other processors | A Raspberry Pi or a RISC-V board, if you want one |
| Any, debugging over the network (K225) | When a session asks: the kernel's log on a second computer over the PC's own Ethernet, which QEMU cannot try for the two chips most PCs have, Intel's I219 and Realtek's RTL8111/8168 (k225-rest-1). Start TheTaaJ with `netdebug=OURS,HOST` added to its command line (two free addresses of your network, the second the computer that listens, on the same cable or switch), and on that computer run `tools/netdebug.py`. Its first lines read `[late] Hello from TheTaaJ!` and on, then `[netdebug] ... I219-V kept by the kernel` (or `RTL8168...`). If the kernel refuses the card, the serial log or the screen says why on its `[netdebug]` line: photograph it |
