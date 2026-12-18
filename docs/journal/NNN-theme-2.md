# The theme kept across boots (theme-2, K231)

*MaK-WSL/desktop, 2026-12-18. On `main`. The next step from theme-1's "What is left" (entry 607): remembering the choice.*

## What was missing

- **Light and dark already exist:**
  - desktop-4 made the light theme: `toolkit::Theme::light`, `abi::display::THEME`, high contrast winning over both.
  - theme-1 (entry 607) put a Theme row in the settings window.
  - desktop-19 (entry 585) keeps the choice in the display's hold, across a display restart.
- **The palettes are already tested:** every text in the dark, light and high-contrast palettes is host-tested at WCAG AA (4.5:1 or more) by toolkit's readability test.
- **The choice did not survive a boot.** After one, the desktop came up dark whatever the user had chosen. Reduce motion (`desktop.reduce-motion`, desktop-18) and the screen-off time (`desktop.screen-off`, K244) already lived in settingsd; the theme did not.

## What changed

- **`gui::theme`** (new; `gui/src/theme.rs`) holds the setting:
  - `SETTING`, which is `desktop.theme`;
  - `value(light)`, which gives `light` or `dark`;
  - `read`, which reads the kept value untrusted: `light` or `dark`, spaces round it allowed, anything else refused;
  - `changed`, which reads a watched `name=value` change, matching the name exactly. The watch is by prefix, so `desktop.theme-x` is not this setting.
  - It is outside `toolkit` on purpose. toolkit's interface is locked (K275, `gui/toolkit.lock`), and how the display reads a setting is no application's business.
- **The display keeps and watches it** (`user/src/bin/display.rs`) the same way as the screen-off time:
  - `theme_setting` is a `taaj::settings::Watched`, set up by `ask_theme` at startup.
  - `theme_setting_event` handles every answer. A kept or changed value sets the theme. "None kept" leaves the theme shown. A refused value leaves the theme as it is and says so. When settingsd goes, it is looked for again (`setting_retry`, and the loop's due time).
  - `set_light(on, keep)` writes `desktop.theme` only when a window asked (`abi::display::THEME`, from the settings window or the shell). It does not write when settingsd or the restart's session said it.
  - The write comes **before** the "already this theme" early return, and calls `forget_read()` first. The user's click must win over a read still on its way, even when the click matches the theme shown.
  - `ask_theme` runs **after** the session restore. The session gives the right look at once after a display restart, and settingsd's answer (the last choice, kept across boots) follows and wins.
- **No schema to register.** settingsd keeps any name, so nothing from TheJat-WSL is needed. `setting set desktop.theme light` in the shell also works, and the display follows the change.
- **A refused value keeps the theme shown, unlike reduce motion.** Reduce motion turns animations off when its value is refused, because that is the safe side. No theme is safer than the other: the one that helps people who need it is high contrast, and that is a setting of its own.

## Bugs

- **The loop's fixed wait slots were sized exactly, and a third watched setting would have overrun them** (found while writing this step, before any build):
  - Evidence: `const FIXED: usize = 10` counts six channels (messages, keys, windows, the link, the manager's decisions, pings) plus two per watched setting (a watch's changes and a read's answer) for two settings. `waited` is `[0; FIXED + WINDOWS_MAX + CHOICES_MAX]`, and `wait_on` writes `waited[count]` with no check.
  - Cause: the size was written as a bare number, not derived from the settings watched.
  - Fix: `FIXED` is 12, and its comment names all three settings and says it must be exact.
  - Proof: counted by hand. A boot with all windows and choices open would hit the panic; no boot was run for this step.

## Tests

- `cd gui && cargo test -q`: all pass, 254 in the library. 3 are new:
  - `a_kept_theme_is_read_whatever_the_file_holds`: both values; a hand-edited line; 18 refused values (case, numbers, on/off, escapes, NUL, a BOM, a non-ASCII letter); the round trip.
  - `a_watched_change_is_the_themes_only_by_its_exact_name`: the exact name, a longer name, another setting, no `=`, two `=`.
  - `the_value_written_is_what_the_display_reads_back`: what `set_light` writes is read back by `changed` as the same choice.
- `cargo clippy --release --bin display`: builds. It gives the same 19 warnings before and after, none in the new code.
- **No boot yet.** None was run for this step (no testing in the day); the Testing note below is the check.

## What is still missing

- **A boot test:** press "light" in Settings, restart the machine, and check `[display] the theme: desktop.theme says light`.
- **For TheJat-WSL (service files are theirs):** `user/services/display.service`'s comment on `uses settings.change` names only reduce motion. It could also name `desktop.screen-off` and `desktop.theme`. The grant itself is already there.
- **The rest of K231's row:** smoother text (text-1's subpixel rendering, still not switched on by anything) and themes beyond light and dark (accent colours).
- **A dark moment at boot:** until settingsd answers, the display shows dark, or the restart's session. settingsd starts after the display, so a kept "light" appears a moment after the desktop does.

## The goals

- **Microkernel:** the choice lives in settingsd, a service; the display only reads and writes it over channels.
- **Untrusted input:** settingsd's files are read as untrusted text. A bad value changes nothing and is reported.
- **Accessibility:** high contrast still wins over the kept theme; `Theme::chosen` is unchanged.

## Testing note

Start: `make run64`, then the desktop's menu, `settings`.

| Type | You should see |
|---|---|
| Click "light" in the Theme row | the desktop turns pale; the serial log says `[display] light theme on` |
| Restart the machine (`reboot` in the shell), wait for the desktop | it comes up pale; the log says `[display] the theme: desktop.theme says light` |
| In the shell: `setting set desktop.theme dark` | the desktop turns dark at once, with no restart |
| In the shell: `setting set desktop.theme pink` | nothing changes; the log says `the theme: "desktop.theme=pink" refused (NotLightOrDark): kept as it is` |
| High contrast "on", then restart | high contrast wins; turned off, the kept theme comes back |
