# device-config-1: init makes the configuration windows a service file asks for, and hands them to the service at each start (K14, init's half of prt-2)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1220 (TheTaaJ 4252f6ea3). TheTaaJ: servicefile/src/config.rs (new), servicefile/src/lib.rs, user/src/device.rs, user/src/bin/init.rs, user/services/power.service (two lines; MaK asked for them, mail 399).*

## Why

prt-2 (MaK's) gave the kernel configuration windows. A device handle's holder can make a window on one range of that PCI function's configuration space, from 0x40 up (`device::CONFIG_WINDOW`, 13). Whoever has the window can write through it (`CONFIG_WRITE`, 14) and do nothing else: no BARs, no DMA, no interrupts.

power needs one on the ISA bridge's interrupt routing registers (Intel's LPC bridge: PIRQA-D at 0x60-0x63, PIRQE-H at 0x68-0x6b). The firmware's interrupt link devices write those in `_SRS`, through aml's PCI_Config. Without the window, prt-1's choice of a link cannot take effect.

Only init holds every PCI function's device handle, as each comes from the kernel. So init makes the window. The service file says which window and for whom, as a service file already says which handles a service gets.

## What

- **A service file line:** `config-window FUNCTION 0xFIRST-0xLAST [if FACT | unless FACT]`.
  - FUNCTION is `BB:DD.F` (hex) or `isa-bridge`, which means any PCI-to-ISA bridge (class 06, subclass 01).
  - The range starts at 0x40 or later, as the kernel asks.
  - At most 4 lines per file.
  - Parsed by servicefile (config.rs), host-tested.
- **The grant:** `grant config.windows receive` gives the service a channel. Before each start, init sends one message on it for each window made for that service whose line holds on this machine: `config` + bus, device, function, first, last, with a copy of the window.
- **In init:**
  - The lines are read from every service file before the kernel's messages.
  - As each PCI function comes, its windows are made from its device handle, before the handle goes to the function's driver or is closed.
  - Each window made, or refused with the kernel's reason, is logged: `[init] power: a configuration window on 00:1f.0, 0x60-0x6b`.
  - The windows are kept for as long as init runs. Each start of the service gets fresh copies.
  - What an earlier start left unread is taken back and closed first, so a restarted service never holds two copies of one window.
- **taaj::device:** `config_window(device, first, length)` and `config_write(window, offset, width, value)`.
- **power.service:** the two lines, last among its grants, so `config.windows` is handle 6 and no grant before it moves. Reading the windows and routing aml's PCI_Config writes through them is MaK's half, in power.

## Bugs

None found in what was there before.

## Tests

- servicefile host tests: config.rs's 4 (both kinds of function, the range's limits and errors, a condition, the message encoded and decoded), and the parser's limit of 4 lines.
- To come, after full-1220's run (nothing may be compiled during it):
  - the host tests;
  - prt64-test (q35): init's line `[init] power: a configuration window on 00:1f.0, 0x60-0x6b`, and the kernel's;
  - boot64: on QEMU's i440fx the PIIX3 is an ISA bridge too (its PIRQ registers are at 0x60-0x63 as well), so the window is made there as well and logged;
  - aarch64: no ISA bridge, so no window and no change.

## Testing note

- To come (above). Until power reads the channel, the windows wait in it unread; a restart takes them back.
