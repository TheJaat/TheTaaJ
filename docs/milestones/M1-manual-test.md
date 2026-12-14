# M1, "a day on the real PC": your test by hand, simulated half

*For the user. About 15 minutes. The PC is simulated: UEFI, an empty internal disk of 8 GB, two USB controllers, and a hub with four sticks in it (FAT32, exFAT, NTFS, ext4). The real PC's list is `real-pc-list.md`. `make handtest64-test` types these steps on the same PC.*

In a tree that a session gives you (not `~/projects/TheTaaJ`, whose disk holds your files):

```
make pc64
make run64-pc
```

The first builds TheTaaJ's stick and the PC's disks, new each time. The second starts the PC from the stick, in a window. It builds nothing, so what you write stays.

For each step write down: worked, or what you saw instead.

## 1. From the stick

| Type | You should see |
|---|---|
| (nothing) | The desktop, and the prompt `taaj:/>` |
| `install --list` | `install: disk 1: 8192 MiB` |
| `netinfo` | `address  10.0.2.15/24`, and more about the card |
| `write keep hello`, then `cat keep` | `hello` |

## 2. Other people's sticks

| Type | You should see |
|---|---|
| `ls /mnt` | `usb`, `usb.2`, `usb.3`, `usb.4` |
| `cat /mnt/usb/hello.txt` | `hello from the fat32 stick` |
| `cat /mnt/usb.4/hello.txt` | `hello from the ext4 stick` |
| `write /mnt/usb/mine one`, `cat /mnt/usb/mine` | `one` (FAT32 is written) |
| `write /mnt/usb.2/mine two`, `cat /mnt/usb.2/mine` | `two` (exFAT is written) |
| `ls /mnt/usb.3` | `empty`, and no error (NTFS is only read) |

## 3. Install

| Do | You should see |
|---|---|
| `install --disk 1` | What it would do, and `nothing written` |
| `install --disk 1 --erase-target` | `install: done - the machine can boot TheTaaJ from disk 1` |
| `poweroff` | The window closes |
| In the WSL terminal: `make run64-pc PC_STICK=no` (the stick pulled out) | The desktop, from the internal disk |
| `df` | One line for `/`: 8354796 KiB, 1% used |
| `cat keep` | `hello`: the stick's files came along |

Now go on with `M2-manual-test.md` in the same window, or press the power button: in the window's menu, Machine, then Power Down. TheTaaJ stops its services and the window closes.

## The answer

- All worked: say "M1's simulated half is done".
- Something did not: say which step and what you saw. Only that step is done again.
