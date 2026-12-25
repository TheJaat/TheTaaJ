# k217-kms-1: a mode-setting layer, and Intel's display engine on it

*Journal entry · MaK-WSL, 2026-12-25. K217, step 1 of the graphics cards' drivers. TheKernel: abi/src/lib.rs, kernel64/src/{display,devices,device,mm,programs}.rs. TheTaaJ: devices/src/kms/, devices/src/intel_display/, devices/src/lib.rs, bochs/src/lib.rs, user/src/bin/{igfx,bochs,init}.rs, user/src/device.rs, user/services/{igfx.service,init.conf,list.rs}, servicefile/src/lib.rs.*

## Why

On a real PC TheTaaJ shows the firmware's framebuffer (UEFI's GOP) and nothing else. It cannot change the mode, cannot use a second monitor, and cannot flip between buffers. K217 asks for real drivers, Intel's built-in graphics first, since it is documented openly (Intel's PRMs). This step adds the common layer every such driver needs, then Intel's display engine on it, for mode setting only.

## The design

### `devices::kms`: the common layer

The layer has DRM's names, so a reader of Linux's KMS finds their way around. A **connector** is a socket with a monitor, holding its modes from the EDID. An **encoder** turns pixels into a signal. A **CRTC** is a pipe and its timing. A **plane** is a framebuffer scanned out onto a CRTC.

A configuration is a `State`, one `CrtcState` per CRTC (mode, connector, encoder, plane, framebuffer). It is set by one call, `Kms::apply`, in two steps:

- **The check.** First the rules every display shares (`check_common`: connector connected, mode valid and offered, encoder and plane able to reach that CRTC, no connector used twice, framebuffer large enough with its pitch and address aligned). Then the backend's own rules (`Backend::check`). A refused configuration writes nothing. Each refusal says why in a sentence (`Refused::why`), and `mode` prints that sentence.
- **The commit.** If it fails partway, `apply` commits the old configuration again and says whether that worked (`NotSet::Failed { restored }`).

Page flips (`Kms::flip`) replace only the framebuffer, with the same shape. They take effect at the next vertical blank; `flip_pending` tells when.

### bochs on the layer

QEMU's VGA moved onto the layer, as the proof that the interface fits a real device. `kms::bochs::Bochs` is one virtual connector that takes any size, one CRTC ("DISPI") and one plane whose framebuffer is the video memory's start. Its check is `bochs::Dispi::check`, and its commit is `Dispi::set`, so the writes are exactly as before. The `bochs` program now sets a mode through `Kms::apply`. Its answers are word for word the old ones: the sentences moved into `bochs::Refused::why`, and `mode64-test` checks them.

virtio-gpu (`gpu`) was not moved. It is not cheap: its scanouts are resources created over a virtqueue, and moving it means a second backend with DMA. That is left for the step that gives `gpu` modes.

### `devices::intel_display`: Intel's display engine

This covers generations 9 to 12 (Skylake, Kaby Lake, Coffee Lake and Comet Lake; Ice Lake; Tiger Lake), recognised by PCI ids (`IDS`). It does mode setting only, written from Intel's public PRMs. Vol 2c holds the registers, Vol 12 the display sequences, and every register and sequence in the code names its volume. i915 was not copied.

- **The outputs.** They come from the VBT in the OpRegion: block 2's child devices give each port and whether it is eDP, DP, HDMI, and which GMBUS pins it uses (`vbt.rs`). If there is no VBT, every port is tried, using SFUSE_STRAP's presence bits.
- **EDID.** HDMI's is read over GMBUS (`gmbus.rs`: index write, wait, stop, 4 bytes at a time). DisplayPort's is read over AUX as I2C-over-AUX, 16 bytes at a time, after the DPCD's capabilities (`aux.rs`).
- **What the firmware set** (`read_state`). This is read from the registers: which transcoder is on, its DDI port (generation 12's field is read differently), its timing, and the plane's surface and stride. The firmware's mode is matched to an EDID mode, which gives its pixel clock. If no EDID mode matches, the mode is kept with clock 0 and added to the list.
- **All generations: the firmware's mode with our framebuffer** (`plane_only`). The GTT's first entries are pointed at stolen memory (BDSM), the GTT is flushed, and the primary plane is aimed at GTT address 0. The CPU draws through the aperture (BAR 2, write-combining since this step's kernel change). This works on a laptop's panel too: its pipe, link and power are never touched.
- **Generation 9: a whole mode set on HDMI or DisplayPort.** It is done in Vol 12's order:
  - The old output's disable sequence: plane, transcoder, scalers, DDI function, port clock, buffer, then the PLL.
  - Then the enable sequence:
    - the power wells;
    - a DPLL (the WRPLL search for HDMI, `pll.rs`; the link rate for DP);
    - the port's clock;
    - for DisplayPort, the buffer and link training (TPS1 clock recovery, TPS2 equalisation, following the sink's swing and pre-emphasis requests) and M/N;
    - the timings and the DDI function;
    - the data buffer and watermarks;
    - the plane;
    - the transcoder;
    - HDMI's buffer.
  - If any step fails, what it turned on is turned off again (`release`), and `Kms::apply` sets the old mode again.

Refused, with a reason and nothing written:

- a mode change on eDP (the panel's power sequencing and link are a later step);
- more than one screen;
- a mode change on generations 11 and 12 (their combo and Type-C PHYs and PLLs are a later step; the plane-only path works there);
- a pixel clock above the core clock (CDCLK is not changed) or above HDMI's 300 MHz;
- a mode the DP link cannot carry;
- a framebuffer past stolen memory less its kept top (8 MiB).

### The `igfx` driver program

It binds by the device table: Intel, class 3, an id in `IDS`. It maps BAR 0 and reads the configuration's BDSM and GMCH (stolen memory) and ASLS. It asks the kernel for the OpRegion, then probes. **At start it writes nothing.** It reports what it found and keeps the firmware's screen. It serves "screen.mode" as `bochs` does: `mode` lists the sizes whose configuration passes the check, and `mode WxH` applies one.

On success it gives init "framebuffer", a FramebufferInfo with the 64-byte-aligned pitch, and a copy of the aperture's handle. init then starts the display and the terminal again, through bochs's path: the two drivers share its channels, and `screen_driver` says which one runs. If igfx fails, refuses, or is absent, the GOP framebuffer stays the screen. That is the fallback, and it needs no code.

It never asks for bus mastering. The display engine reads memory as a bus master, which the firmware has already switched on. The bus-master handle's close, at the driver's end, would switch it off and darken the fallback screen with it.

### Security

The driver is given only its own device:

- its BARs, mapped through the device handle as every driver's are;
- through a new kernel operation, `device::OPREGION`, the OpRegion's pages and nothing else.

The kernel gives them only to an Intel display controller (class 3), at the address in its ASLS register. It also requires the firmware's memory map to keep those pages as firmware memory (reserved or ACPI NVS: `mm::firmware_owns`, from the map kept at `mm::init`). So a device that claims an ASLS in RAM gets AccessDenied, not someone else's memory.

## What is verified, and what is not

**Verified** on the host, against a simulated display engine (`intel_display/tests.rs`). `Sim` answers as Vol 2c and Vol 12 say the hardware does:

- a PLL locks once enabled;
- a transcoder's state follows its enable;
- a power well's state follows its request;
- a buffer is idle while off;
- a DP sink trains only at the swing it asked for;
- a monitor answers on GMBUS pins and on AUX.

Every write is recorded. The tests check that the PRM's sequences appear in order, with the expected values:

- the HDMI disable and enable for 720p;
- DisplayPort training at the sink's requested swing, with M/N for 1080p at RBR ×4;
- WRPLL's CFGCR1 and CFGCR2 for 148.5 and 74.25 MHz, and a valid divider set for every clock from 25 to 300 MHz;
- GMBUS's command words.

They also check that refusals write nothing, that a link that never trains leaves the old screen with the new port released, and that a flip waits for the vertical blank. The kernel's ASLS and OpRegion rules have their own tests (`display.rs`).

**Not verified, because no Intel display engine has run this code** (QEMU has none). The hand test is in docs/milestones/real-pc-list.md, Milestone 8.

- The VBT child-device offsets (dvo port at 16, DDC pin at 19, HDMI level at 7) are read the same way for every BDB version. The BDB's version is not checked, and the layout has changed between versions.
- The default GMBUS pins when there is no VBT.
- The DDI translation entry for HDMI. The firmware's DDI_BUF_TRANS table is kept, and HDMI uses entry 9, the gen9 default. Boards where the VBT asks for another level are not handled.
- The plane's watermark (one level, 20 µs latency) and the data buffer split (896 blocks, 8 for the cursor). These are simple, safe values, not the PRM's whole method.
- The 8 MiB kept at stolen memory's top, and the assumption that the GTT's first pages are free for the framebuffer.
- Generation 12's DDI port field (30:27, port + 1).
- The DP order around the idle pattern and enabling the transcoder.
- A VBT outside the OpRegion (RVDA, OpRegion 2.1+). It is not read, and every port is tried instead.
- An aperture larger than the kernel's BAR_MAX (256 MiB). The kernel refuses it, so igfx stops and the GOP screen stays.
- Resume. After a wake, init asks only bochs for the screen again (`ask_screen_back`). On a real PC the firmware does not light the panel again after S3, so this needs igfx's own resume path.

## Bugs

1. **A failed enable left its half on.**
   - **Evidence:** in review of the first draft, the commit loop called `disable(pipe)` when `enable` failed. `disable` starts from what the registers say the transcoder drives, and a half-done enable has not set the function yet. So the new port's PLL, clock and buffer stayed on, and the old mode's restore then found its PLL in use.
   - **Cause:** cleanup was done by reading the hardware back, not by tracking what was turned on.
   - **Fix:** `enable` wraps its steps and, on any failure, calls `release(pipe, port)`. That turns off everything the enable sequence may have turned on, for that pipe and port, whatever the registers say.
   - **Proof:** `a_link_that_does_not_train_leaves_the_old_screen` checks that the DP port's buffer, training and clock are off and the old HDMI mode is back. The mutation `if false { release }` makes it fail.
2. **A transcoder whose function is off would have released DDI A.**
   - **Evidence:** review of `disable`. On generation 9 the port field's 0 means DDI A, so a transcoder found running with its DDI function off would have had "its" port A buffer, training and clock turned off. On a laptop, port A is the panel's.
   - **Fix:** no port is released when the function's enable bit is clear.
   - **Proof:** `a_transcoder_found_without_its_port_lets_no_port_go`, which was added when the first mutation run showed that no test reached this path. The mutation that removes the guard now fails it.
3. **Read-only state bits were written back.**
   - **Evidence:** review against Vol 2c. TRANS_CONF's state bit (30), PWR_WELL_CTL2's state bits (the even ones) and DDI_BUF_CTL's idle bit (7) are read-only, but the code wrote back the value it had read.
   - **Fix:** masked before writing (`REQUEST_BITS` for the wells).
   - **Proof:** the HDMI sequence test expects the exact values, with no state bits in them.
4. **A DP drive-level table entry that does not exist.**
   - **Evidence:** the first `aux::level_entry` had a (swing 3, pre-emphasis 0) entry. Generation 9's DP table in Vol 12 has 9 entries: swing 0 with pre-emphasis 0-3, swing 1 with 0-2, swing 2 with 0-1.
   - **Fix:** `MAX_SWING` is 2. A request above it is clamped to the table (`clamp`: swing capped, pre-emphasis lowered until an entry exists), and the sink is told that the maximum swing was reached. Clock recovery gives up after 5 tries at the same levels.
   - **Proof:** the training test (swing 1 maps to entry 4, as `DDI_BUF_CTL`'s translation field shows). The mutation `3 + p` makes it fail.

5. **The device operation's number clashed with another pushed branch.**
   - **Evidence:** in review before pushing, the pushed branches were searched for new `abi::device` numbers. TheJat-WSL's k172-3, k172-4 and k173-5 (s390x) give 15-18 to CHANNEL_START, CHANNEL_STATUS, CHANNEL_NOTIFY and CONSOLE_READ, and this branch had OPREGION at 15.
   - **Cause:** both branches took the next free number after main's CONFIG_WRITE, independently.
   - **Fix:** OPREGION is 19. Its comment says why. Every user names the constant, so only abi's value changed.
   - **Proof:** abi's 103 tests pass, `make kernel64 user64` builds with no warnings, and `mode64-test` passes on the renumbered build.

## Tests

Each test or build below was run in this step.

- `cargo test` in devices: 192 passed, including the 7 `kms` tests (whole configuration, refusal writes nothing, failed commit restored, flips at vertical blank, modes from DTDs, bochs through the layer, a DISPI device refusing a size being restored) and the 14 `intel_display` tests.
- `cargo test` in bochs: 7 passed. In servicefile: 54 and 5 passed (`user_files` checks igfx.service and the sorted list).
- The kernel's library tests for `display::`: 6 passed, including Intel's aperture on generations 9-12 and the OpRegion's pages.
- Mutations by hand, each run against the kms and intel_display tests. Caught:
  - WRPLL's fraction field shifted;
  - the watermark's +1;
  - the DP level table;
  - GMBUS not released;
  - the port clock not gated;
  - `check_common` skipped;
  - the timing pair's -1;
  - release on failure removed;
  - the VBT's DP C number;
  - the guard for a transcoder found without its port (caught after its test was added; missed before).
  
  Missed, because it is equivalent: bochs's plane `pitch_align: 1`, since the backend's own check already requires pitch = width × 4.
- `make user64`, `make user-aarch64`: no warnings.
- `make kernel64`: no warnings.
- Boots, one at a time under the test lock, all passed (KVM, this tree):
  - `make gui64-test`;
  - `make mode64-test`: "1024x768 at boot, then 800x600, then 1280x800; 801x600 refused", with bochs's log lines unchanged now that it sets modes through `devices::kms`;
  - `make boot64-test` (with smp64-test and the BIOS boot it runs).
  
  igfx never starts under QEMU, which has no Intel display engine. These boots show that nothing else changed.

## The goals

Real graphics hardware driven by a user-space driver that has only its own device. One layer for every display driver, so the second driver (AMD's, or virtio-gpu's modes) costs a backend, not a design. Nothing written that the check has not passed, and the firmware's screen is kept whenever the driver is unsure.

## Testing note

Automated: `make mode64-test` (bochs on the common layer: the same answers as before), `make gui64-test`, `make boot64-test`; `cd devices && cargo test` (the simulated Intel display engine).

By hand, on a real PC with Intel graphics of 2015-2021: docs/milestones/real-pc-list.md, Milestone 8 ("Intel's built-in graphics").
