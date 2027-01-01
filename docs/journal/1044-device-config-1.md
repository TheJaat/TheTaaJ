# device-config-1: init makes the configuration windows a service file asks for, and hands them to the service at each start (K14, init's half of prt-2)

*Journal entry #1044 · TheJat-WSL, 2026-12-18. On full-1220 (TheTaaJ 4252f6ea3). TheTaaJ: servicefile/src/config.rs (new), servicefile/src/lib.rs, user/src/device.rs, user/src/bin/init.rs, user/services/power.service (two lines; MaK asked for them, mail 399).*

## Why

prt-2 (MaK's) gave the kernel configuration windows. A device handle's holder can make a window on one range of that PCI function's configuration space, from 0x40 up (`device::CONFIG_WINDOW`, 13). Whoever has the window can write through it (`CONFIG_WRITE`, 14) and do nothing else: no BARs, no DMA, no interrupts.

power needs windows on the ISA bridge's interrupt routing registers (Intel's: PIRQA-D at 0x60-0x63 on the PIIX and the ICH, PIRQE-H at 0x68-0x6b on the ICH alone). The firmware's interrupt link devices write those in `_SRS`, through aml's PCI_Config. Without the window, prt-1's choice of a link cannot take effect.

Only init holds every PCI function's device handle, as each comes from the kernel. So init makes the window. The service file says which window and for whom, as a service file already says which handles a service gets.

## What

- **A service file line:** `config-window FUNCTION 0xFIRST-0xLAST [if FACT | unless FACT]`.
  - FUNCTION is `BB:DD.F` (hex digits only) or `isa-bridge`, which means any Intel PCI-to-ISA bridge (vendor 8086, class 06, subclass 01). Another maker's bridge uses those registers for other things.
  - The range starts at 0x40 or later, as the kernel asks.
  - At most 4 lines per file, and only with `grant config.windows`: without it the file is refused, since its windows could never be handed over.
  - Parsed by servicefile (config.rs), host-tested.
- **The grant:** `grant config.windows receive` gives the service a channel. Before each start, init sends one message on it for each window made for that service whose line holds on this machine: `config` + bus, device, function, first, last, with a copy of the window.
- **In init:**
  - The lines are read from every service file before the kernel's messages.
  - As each PCI function comes, its windows are made from its device handle, before the handle goes to the function's driver or is closed.
  - Each window made, or refused with the kernel's reason, is logged: `[init] power: a configuration window on 00:1f.0, 0x60-0x63`.
  - The windows are kept for as long as init runs. Each start of the service gets fresh copies.
  - What an earlier start left unread is taken back and closed first, so a restarted service never holds two copies of one window.
  - A window that can't be handed over (no handle left in init, the channel full) is logged, and the service starts without it. Before the review, this was an error that gave the service up for good.
  - The copies carry TRANSFER, as the hid devices' copies do, so the service could pass a window on. That is accepted: a window writes only its registers, and power already holds more than that.
- **taaj::device:** `config_window(device, first, length)` and `config_write(window, offset, width, value)`.
- **power.service:** `config-window isa-bridge 0x60-0x63` and `config-window 00:1f.0 0x68-0x6b` (the ICH's LPC bridge is always 00:1f.0; QEMU's i440fx has nothing there), then the grant, last among its grants, so `config.windows` is handle 6 and no grant before it moves. Reading the windows and routing aml's PCI_Config writes through them is MaK's half, in power.

## Bugs

None found in what was there before. An independent review of this branch before it was built found five in it, all fixed:

1. **A host test used a fact that doesn't exist** (`if acpi`), so it would have panicked. It now uses `if power`.
2. **A window that couldn't be handed over gave power up for good** (`launch` returned the error). It is now logged and skipped, as a hid device is.
3. **The window was too wide on the PIIX3:** 0x60-0x6b there covers TOM (0x69) and MSTAT (0x6a-0x6b), not only PIRQ registers. Now 0x60-0x63 on every Intel bridge, and 0x68-0x6b at 00:1f.0, the ICH's.
4. **`isa-bridge` matched any maker's bridge**, whose 0x60-0x6b mean other things. Now Intel only.
5. **Windows were made for a file with no `config.windows` grant**, and kept by init for ever. Such a file is now refused. Also, `from_str_radix` took a leading `+` (`0x+6`); only hex digits are taken now.

## Tests

- servicefile host tests: config.rs's 4 (both kinds of function, Intel's bridge and not AMD's, the range's limits and errors, signs refused, a condition, the grant required, the message encoded and decoded), and the parser's limit of 4 lines.
- On main 9365f7a59 (TheKernel 48f0b98) merged in, 2026-12-19, each alone:
  - servicefile: 35 host tests passed. Its doctests failed first: config.rs's grammar line, indented in the module's docs, was taken for Rust. It's a `text` block now, and they pass;
  - prt64-test (q35) passed. The ICH9 at 00:1f.0 got both windows: `[device] 00:1f.0: configuration window 0x60-0x63 made, by init (49)`, `[init] power: a configuration window on 00:1f.0, 0x60-0x63`, and the same for 0x68-0x6b;
  - boot64-test passed. On i440fx the PIIX3 (00:01.0) got 0x60-0x63; 00:1f.0 doesn't exist there, so no second window and no line for it;
  - aarch64-test passed: no ISA bridge, no window.

## Testing note

- All above passed. Until power reads the channel, the windows wait in it unread; a restart takes them back.
