# High contrast inside the windows

*Journal entry #240 · a step, MaK-WSL/desktop of 2026-11-30: K127 (programs' own content in high contrast), written on MaK-WSL.*

## Why

`display contrast on` (entry 229) turned the frames, the panel, the menu and the desktop black, white and yellow. Inside the windows nothing changed: every program kept drawing in its own colours, amber text on a dark blue-grey, because no program knew contrast had been turned on. For someone who needs high contrast, the part of the screen they read most stayed as it was.

## How it works

**The display tells the windows** (`gui::protocol::Event::Contrast(bool)`, kind 14):
- When contrast is turned on or off, every window's program is sent the event, and the display logs how many it told.
- A window that opens while contrast is on gets `Contrast(true)` right after `Opened`, so it never draws in the usual colours first.

**The programs draw in it:**
- **The toolkit's applications** (`calc`, `fileman`, `settings`, `view`): `taaj::app::App` swaps its `theme` for `Theme::high_contrast` (or back) and hands the application `AppEvent::Theme`. Each application draws everything again; `view` draws round its picture.
- **`edit`** swaps its theme, fills the window with the new panel colour (the edges no row covers), and draws everything again: the bar, the rows and the status line.
- **`counter`** swaps its theme and draws again.
- **The terminal:** its background turns black. Its text stays 0xE0E8F0, a pale grey-blue. Next to black that is about as strong as white, and the boot tests find the terminal's text by that colour; a terminal in white would make every test that counts text lines depend on contrast being off. When the display is replaced, the terminal goes back to its usual background, because a new display starts with contrast off.

## Bugs

**1. The applications' log line went where no test reads it.**
- **Cause:** the first way, `App` said "high contrast on" with `println!`. An application's standard output is the terminal window it was started from, not the kernel's log that tests read, so the line would never have been seen.
- **Fix:** it is written with `debug_write`, as `edit` and `fileman` write theirs.
- **Proof:** found before the first run; `edit64-test` waits for `[app] high contrast on`, and finds it.

**2. `view` would have said it was "fitted again" on a theme change.**
- **Cause:** `view` drew again only when its view changed, and logged which way it changed. Drawing again for the theme went through the same code, so it would have logged a change that did not happen.
- **Fix:** the log lines are written only when the view really changed.
- **Proof:** found in writing the change, before it ran.

## How I checked it

- **Host tests:** `gui`'s protocol test: `Contrast(true)` and `Contrast(false)` go there and back; a value other than 0 or 1, and a message cut short, are refused.
- **`gui64-test`, `aarch64-gui-test`:** with the terminal and a counter open, `display contrast on`. The picture waits until both have drawn in it, then checks the counter's panel and the terminal's pad: both black. After `off`, a second picture finds both back: 0x283044 and 0x101830.
- **`edit64-test`, `aarch64-edit-test`:** `calc` opened while contrast is on: told at once (`[app] high contrast on`), and its panel black in the picture. Then contrast is turned off again.
- `make test64`: everything passed but three parts, none of them the desktop's, and those three passed when run again:
  - **`http64-test` and `kill64-test`:** both failed the same way. A 1 MiB download from TheTaaJ's web server was cut short (`curl: (18) end of response with 834769 bytes missing`; `host: FAIL: /big.bin is the 1 MiB, exactly`).
  - **`aarch64-keys-test`:** said "running programs left processes, threads or channels behind". It counts them before and after: 38 channels before, 36 after - fewer, not more, so nothing leaked; something ended in between.
  - **The rerun:** the three again, alone (`make aarch64-keys-test http64-test kill64-test`): all passed, in 208 s. During the full run the load average was about 5 (`uptime`: 5.47 over five minutes); during the rerun, 0.7.
  - **Why it is not this branch:** the branch changes only the window protocol and the programs with windows. None of the three opens a window: `aarch64-keys-test` types at a serial port, and the others are the network and the disk drivers.
  - **Still open:** the download cut short under load is new to the testing notes. It is the network lane's to look into (TheJat-VM), and is written here so it can be found.
  - **Corrected later (the fix-kill64 entry):** the cut downloads were not caused by load. The disks with the web site on them were full: they started with 37 blocks free, and the crash reports and logs the test writes filled them, so fs ended in the middle of the download. Entry 239 tipped them over by about 6 blocks; the reruns passed only because that time there was a little more room. TheJat-WSL bisected it to entry 239, and the fix gives those disks 4096 blocks. The aarch64-keys-test failure is not explained by this: its log was overwritten by the passing rerun.

## What is still missing

- **`edit` in a boot test:** its contrast code is the same few lines as `counter`'s, but no boot test opens it with contrast on.
- From K127: the screen reader (Era 11's voice). With that, K127 is complete.
- Programs other than these draw their own colours as before; a C program's window has no theme to follow yet.

## Testing note

```
make gui64-test edit64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] high contrast told to 2 windows`, `[counter] high contrast on`, `[term] window 1: high contrast on`, and `off` for each after it |
| `build/gui64.log.contrast.ppm` | The counter and the terminal black inside, not only their frames |
| `build/edit64.log.calc.ppm` | `calc` in black, white and yellow |

By hand: `display contrast on`, then open `calc` or `edit note`.

Automated: `make gui64-test`, `make edit64-test`, `make test64`.
