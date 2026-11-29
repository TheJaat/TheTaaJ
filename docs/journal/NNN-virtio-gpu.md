# A virtio GPU for a screen

*Journal entry #NNN · a step, MaK-WSL/desktop's group E of 2026-11-29: K123 (virtio-gpu: 2D, scanout and pacing; the compositor using it where it is there), written on MaK-WSL.*

## Why

The screen TheTaaJ drew on was always the firmware's: a VESA mode the BIOS loader set, or the UEFI GOP's linear framebuffer. A machine with neither - QEMU with only `virtio-gpu-pci`, many cloud machines; OVMF's virtio GPU driver gives a GOP that is "blit only", no framebuffer - had no screen at all, and its terminal was the serial port.

## How it works

**The commands** (`virtio::gpu`, tested on the host): the control queue's commands as the virtio 1.2 specification lays them out - GET_DISPLAY_INFO, RESOURCE_CREATE_2D, RESOURCE_ATTACH_BACKING, SET_SCANOUT, TRANSFER_TO_HOST_2D, RESOURCE_FLUSH (fenced: answered only when done) - and the answers; and `mode`, the screen's size: the display's own if its pixels fit in the driver's memory, else the biggest of the usual sizes that fits and is no bigger.

**The driver** (`gpu`): a modern virtio PCI device (K81's), started by init with the device, its DMA memory and its description. The framebuffer is the DMA memory's start, the control queue and a command page its last pages. It asks the display's size, makes a 2D resource of the size that fits (B8G8R8X8: the PC's framebuffers' own order), attaches the memory as its backing, shows it on scanout 0, and gives init a framebuffer's description and the memory - what the kernel gives init for a firmware's screen. From then on it waits for the display's flushes: every one already waiting joined into one rectangle, copied to the host's resource and shown, fenced, and waited for - one in flight at a time, so the screen is shown as fast as the host shows it and no faster: what a vertical blank does for a real screen.

**init**: a virtio GPU is one more device it knows; where the firmware gave no framebuffer, it starts the GPU's driver before it decides where the terminal goes, and waits (five seconds at most) for its screen. The display's eight startup handles are the most a program is started with, so the channel to the driver comes with the screen's INFO message, as an attached handle.

**The display**: where there is such a channel, it notes what it changed on the screen - its compositions, the arrow, the magnifier's view - and after each frame sends the driver one rectangle that holds them.

## Bugs

**1. A ninth startup handle.** The first way gave the display the flushes' channel as a ninth grant: a kernel starts a program with eight handles at most (`abi::SPAWN_HANDLES_MAX`), and without a GPU that grant was a handle 0, which cannot be copied - the display would not have started on any machine. Found before it ran: the channel now comes attached to INFO, and only when there is a GPU.

**2. init could not start the driver.** The first boot with only a virtio GPU said "the GPU's driver would not start": init starts drivers from the programs built into the kernel's image (`kernel64/src/programs.rs`), and `gpu` was not one. It is now, on the PC, beside `usb`.

**3. The driver could not hand the screen over.** Next it made its 800x600 screen and ended, code 6, saying nothing: it gives init a copy of its DMA memory, and init had given it that memory without the rights to copy it and pass the copy on (DUPLICATE, TRANSFER) - and init, which copies it again for the display, needs the same in the copy it gets. init gives both now - to this driver's memory alone - the driver passes them on, and a refusal is said (the first try gave DUPLICATE alone: still refused, `AccessDenied`).

## How I checked it

- **Host**: `virtio` (each command's bytes where the specification puts them; the display info answer; the mode: the display's own, the biggest that fits, none).
- **`screen64-test`'s third boot**: QEMU with `-vga none -device virtio-gpu-pci`: no VESA mode, no framebuffer from the loader; the GPU's driver makes an 800x600 screen (the display says 1280x800; 2 MiB holds 800x600), the display paints it, its first flush is shown, a typed line runs - and QEMU's picture of the GPU's scanout has the band's amber where it should be.
- `make test64`: passed but `aarch64-bigmem-test` - blk not answering for 2 s while the test starts its 60 threads, the known K?-blk-stall, nothing of this step; `make test64-again`: passed. Then main brought K163 (entry 232), which changed `virtio` and `blk`: merged in, `make test64` again - passed but `aarch64-bigmem-test` once more, and again at the second go. I took it for K163's: main alone failed it twice, main before K163 passed it twice. Wrong: K163's changes are all byte-order conversions, nothing on a little-endian CPU, and run in turn with the machine quiet, main and main before K163 each passed twice. The flake fails under load, and those runs came straight after full tests. With the machine quiet, `make test64-again`: passed.

## What is still missing

- **Bigger screens**: a device gets at most 2 MiB of DMA memory (`abi::device::DMA_PAGES_MAX`), which holds 800x600 at 32 bits; more is the kernel's and the `memory` lane's to allow - for the user to say.
- **A watched driver**: init does not restart `gpu` if it crashes; the screen would stay as it was.
- **AArch64**: its virt machine's PCIe (K167) comes first; **3D** (virgl), the cursor queue (a hardware pointer), several scanouts.

## Testing note

```
make screen64-test
```

| Look for | You should see |
|---|---|
| `build/screen64.log.gpu` | `[gpu] virtio GPU at 00:..: a 800x600 screen`, `[display] painted the 800x600 screen from ring 3`, `[gpu] the display's first flush shown` |

By hand: `qemu-system-x86_64 -cdrom build/image64.iso -vga none -device virtio-gpu-pci -serial stdio`.

Automated: `make screen64-test`, `make test64`
