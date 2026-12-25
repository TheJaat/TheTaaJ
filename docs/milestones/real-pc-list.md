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
| Type `help` | The list of commands | Try another USB port: two USB controllers are driven, a third is not |
| Move the mouse or touchpad | The pointer moves | A touchpad has no driver yet (Milestone 7): use a USB mouse |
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

### 5. A day

Use it for a day. Write down everything that annoys you or goes wrong, with the time, so that a session can find it in the log.

## Later milestones

Filled in as each milestone's simulated half is finished. Known already:

| Milestone | Needs real hardware |
|---|---|
| 2, reliable | The log's `[watchdog]` line: which hardware watchdog was found, or why none (`log -a`) |
| 6, speed | Every comparison with Linux, on the same PC; the time from the power button to the desktop |
| 7, laptop | Battery, lid, sleep and wake, temperature, touchpad, Wi-Fi, Bluetooth, the laptop's own sound |
| 8, desktop | The graphics card's driver; two real monitors |
| 9, other processors | A Raspberry Pi or a RISC-V board, if you want one |
| Any, debugging over the network (K225) | When a session asks: the kernel's log on a second computer over the PC's own Ethernet, which QEMU cannot try for the two chips most PCs have, Intel's I219 and Realtek's RTL8111/8168 (k225-rest-1). Start TheTaaJ with `netdebug=OURS,HOST` added to its command line (two free addresses of your network, the second the computer that listens, on the same cable or switch), and on that computer run `tools/netdebug.py`. Its first lines read `[late] Hello from TheTaaJ!` and on, then `[netdebug] ... I219-V kept by the kernel` (or `RTL8168...`). If the kernel refuses the card, the serial log or the screen says why on its `[netdebug]` line: photograph it |
