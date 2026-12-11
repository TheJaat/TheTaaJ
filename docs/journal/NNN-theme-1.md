# The theme in the settings window (theme-1, K231)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-10. Asked for by Track F, the desktop's. Built on `desktop-4` and `sysinfo-1` together: `desktop-4` made the light theme (`abi::display::THEME`, 21) and `sysinfo-1` gave the settings window its About page. Neither is in `main` yet, so this branch merges them (TheTaaJ 56467214, TheKernel f65c300), with one conflict: MaK-WSL's desktop row in `who-does-what.md`, taken from `desktop-4`, with `sysinfo-1`'s rows kept after it.*

## What was missing

`desktop-4` gave the display a light theme. The display redraws its frames, panel and desktop and tells every window, and high contrast still wins over it. But only a program sending `Request::Setting` could switch it. The settings window, where a user looks for it, had no way to.

## What was done

- **A "Theme" row in `settings`**, under High contrast, with two buttons, "dark" and "light". Each sends `abi::display::THEME` with 0 or 1, the same way the other rows send theirs, and Tab and Enter work it from the keyboard.
- **The window follows the theme like any other.** On `Event::Light` it is drawn again (`AppEvent::Theme`), whichever window asked.
- **The window is 380 pixels high** (was 340), so that six rows are as tall as five were.
- The desktop chapter (15) says where the theme is chosen.

## How it was checked

- `settings` builds, and the merged tree builds.
- **Boot tests: for the night** (the user's rule for the day):
  - `edit64-test`, which opens Settings and presses its first button (Pointer speed 0): unchanged by a row added after High contrast;
  - the desktop's test list in `desktop-4`'s journal, since this branch carries `desktop-4`;
  - `sysinfo64-test` (the About page).
- **Not yet tested by a boot:** a press of "light". Nothing tests by clicks the rows after the first.

## Bugs

None found: the boot tests run tonight.

## What is left

- **Remembering the choice.** It lasts until the display restarts. `settingsd` keeps the settings that survive a boot, and the theme could join them.
- **A boot test that presses "light"** and checks `[display] light theme on` and `[app] light theme on`.

## Testing note

Start: `make run64`, then the desktop's menu, `settings`.

| Type | You should see |
|---|---|
| Click "light" in the Theme row | the frames, the panel and the desktop turn pale; the settings window too; its status line says `Theme: light` |
| Click "dark" | back to the dark theme |
| High contrast "on", then "off" | high contrast wins while on; off, the theme chosen before comes back |
