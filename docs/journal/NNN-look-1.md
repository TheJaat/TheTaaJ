# look-1: the desktop's look - an accent colour, shadows and corners

*Journal entry · MaK-WSL, 2026-12-31 (the user's theming and animations lane, TheJat-WSL's mail 690). On `stack-batch-2` (dfdda9651; TheKernel 2bf13166). The design for all of the lane: `docs/design/look.md`. TheTaaJ:
- `docs/design/look.md` (new): the six features, their protocol, caches, budgets, accessibility and security rules; reviewed independently.
- `gui/src/accent.rs` (new): the palette, the kept value read untrusted, WCAG's ratio in integers, the text and shades for any accent.
- `gui/src/toolkit.rs`: `Theme::accented`, `Theme::chosen_accented`, the field `selection_unfocused` (and `Role::SelectionUnfocused` from it); `gui/src/widgets.rs`: lists and grids draw an unfocused selection in it; `gui/tests/toolkit_api.rs`: the two constructors outside the lock, as `chosen` is.
- `gui/src/protocol.rs`: window event 30, `Event::Accent`. `idl/window.idl`, `idl/display.idl` (request `Accent` 36) and what `make idl` makes from them; `protocols/src/tests_display_window.rs`.
- `gui/src/ui` (libtaajui): `RawEvent::Accent`, each window's accent, `theme_rgb_accented` behind `taaj_ui_theme_color`.
- `libc/src/window.rs`, `libc/include/taaj/window.h`: `TAAJ_WINDOW_ACCENT` (20), `u.rgb`.
- `user/src/app.rs`: `taaj::app` programs follow the accent. `user/src/bin/edit.rs`: follows it too. `user/src/bin/{counter,ime}.rs`: the new event ignored. `user/src/bin/fileman.rs`: an icon's backing on an unfocused selection in `selection_unfocused`.
- `gui/src/look.rs`, `gui/src/widgets.rs`, `gui/src/ui/{mod,textview}.rs`: rings, carets, edges and marks in the new `focus` field.
- `documentation/15-graphics-desktop-and-input.md`: the accent.
- `user/src/bin/display.rs`: `set_accent`, `ask_accent`, `accent_setting_event`; the accented theme beside the plain one; new and kept windows told.
- `user/src/bin/settings.rs`: the Appearance page. `user/src/bin/shell.rs`: `display accent`. `user/src/bin/search.rs`: "accent NAME".

Step 2, shadows and corners: `gfx/src/lib.rs` (`Surface::darken`), `gui/src/shadow.rs` (new: the shadow's pieces), `gui/src/compose.rs` (the darkness a parameter, focused or not), `gui/src/look.rs` (radius 8, anti-aliased by masks made when built; `draw_frame`'s radius; `frame_radius`), `gui/src/desktop.rs` (`give_focus` draws both frames and shadows again), `user/src/bin/display.rs` (the pieces kept, darkness by focus on the CPU and the GPU), `ports/mesa/glspin-check.py` (both shadows known).

TheKernel: `abi::display::ACCENT` (36); `kernel64/scripts/gui-test.sh`: the accent's picture check, then look-1's shadow and corner check (`kernel64/scripts/look-check.py`, new); `kernel64/scripts/compose-bench.sh`: `COMPOSE_WINDOWS`.*

## Why

The user asked for the rest of a modern desktop's look - an accent colour, shadows and rounded corners, more animations, transparency and blur, theme packs - and stressed that everything must be fast (TheJat-WSL's mail 690). The title bar, the focus ring, selections and the start button were one fixed amber. This entry is the lane's first feature: the accent colour.

## What changed

- **Any accent, always readable.** `gui::accent::shades` works out, for any colour, the text on it (the theme's navy, else white, else black: one of black and white is always at least 4.58:1), a lighter top for the title bar's gradient (only with dark text, which lightening moves away from), and a darker edge and pressed face (darkened only as far as dark text stays AA). WCAG's ratio is worked out in integers from gfx's sRGB table, with a little room; the host tests check every pair with the formula itself, over the palette and a sweep of the colour cube.
- **The palette:** amber (as before), blue, teal, green, purple, pink, red, graphite - the seven new ones all take white text at 4.8:1 or more.
- **Where it shows:** the focused window's title bar and edge, its buttons' faces, the start button, the focused task's mark, the menu's lit-row mark, the power question; in every toolkit program the focus ring, caret, field edges, check boxes and selection (`Role::Accent`, `Focus`, `Selection`); in libtaajui programs the same roles. High contrast ignores it. The notices, the date and the drag's label keep the plain theme: `draw_notice_box` fills with the title's ink, which an accent may make white.
- **Rings that are seen.** A ring or a caret is a line, which WCAG 1.4.11 wants at 3:1 against what it is on; the dark accents are about 2.4:1 on the dark theme's window colour. The theme's new `focus` field is the accent moved towards white (dark themes) or black (light ones) just until it is 3:1 against everything its marks lie on - the window, a button, the panel and its focused task, the menu and its lit row (`accent::seen`); every line and mark is drawn in it, fills with text stay the accent.
- **The selection without the focus** had white text on a light grey with a white-text accent: `Theme.selection_unfocused` is darkened (or lightened) just enough, so `Role::SelectionText` on `Role::SelectionUnfocused` stays AA (the design review's first blocking point).
- **The system's screens keep the amber.** The display keeps the plain theme for `compose_trusted` (the lock, Ctrl+Alt+Delete, and later the greeter) and draws the rest from `accented`: the user's choice never changes a trusted screen, and that code is not touched.
- **Chosen and kept:** Settings' new Appearance page (Desktop, "Appearance"): the eight colours and a custom `#rrggbb`; `display accent blue` or `#rrggbb` in the shell; "accent blue" in `search`. The display keeps it in settingsd (`desktop.accent`), reads it untrusted and watches it - Settings' custom colour is written there and reaches the display by the watch.

- **Step 2: the focused window's shadow is darker.** 96 of 255 at its darkest as before; a window without the focus 64 (`compose::SHADOW_UNFOCUSED`); a popup as the focused one. The CPU and the GPU's shades take the same darkness from the same focus. A focus change now draws both windows' frames and shadows again (it drew only the title bars, so a frame's edge colour, which also changes with the focus, could stay as it was).
- **Shadows from pieces.** `gui::shadow::Tiles` keeps, for each darkness drawn (at most 6, about 100 bytes each), the shadow's three corner pieces and its fade across and down. A shadow is then lookups for the corners and the right band, and eight rows of the bottom band each darkened by one alpha - `Surface::darken`, through `mix_row`'s SIMD (SSE2, AVX2, NEON) against a row of black. Bit for bit what `shade` with `shadow_alpha` drew: the host test compares every pixel, for every frame size up to 13 x 13 (the small ones drawn the old way), cut by each edge of the surface, in two formats, at six darknesses.
- **Rounder corners, smooth.** The title bar's corners are rounded by 8 (was 4) and anti-aliased: each corner pixel's share inside the circle (16 points a pixel) and inside the edge's circle one pixel in, from masks a `const fn` works out when the display is built, for every radius up to 8. Square when maximised or snapped, and in high contrast. Bottom corners stay square (the design's §2: the program's content is composed in three places).

## Not done

- Shadows and corners, animations, transparency and blur, theme packs: the next features of this lane (`docs/design/look.md`).
- `counter`, `ime` and `term` draw their own colours and stay amber; Qt's QPA ignores the event (it ignores Light and Contrast too).
- The amber itself is unchanged: on the light theme its focus ring is 1.8:1 against the window, older than look-1 (changing it changes the default look).
- The shadow's strength and the corners' radius as settings (`abi::display::SHAPE`): with the theme packs, which set them (design §2, §5).
- Read in the code review, not tried: a maximised or snapped window then dragged by `Desktop::move_window` keeps `maximised` set, so it would keep square corners until restored (as its maximise box keeps its look). To look at by hand.
- The display's accent has a settings watch of its own (two waits); moving it onto the `desktop.` prefix watch is a later tidy-up (the design's §1).

## Bugs

Found by the reviews (design rounds 2-3, code review 1), before any boot:
- **The focus ring was under 3:1 with every dark accent** on the dark theme (blue 2.43:1 … graphite 2.21:1): fixed by `focus` (above), held by the host test `an_accent_s_focus_ring_is_seen`; the design's fourth round found it first checked against the window, panel and menu only, while a button's focus underline, the focused task's foot and the lit menu row's mark lie on other colours (a blue made 3:1 on the window was about 2.1:1 on the dark button): all six now.
- **Notices would have been white boxes** with a white-ink accent (`draw_notice_box` fills with `title_text`): they keep the plain theme.
- **The power question's focused button** drew the menu's lit text on the accent - navy on blue at about 2.6:1, and cream on amber at 1.9:1 even before look-1: its label is now the accent's ink, and the readability test checks that pair.
- **`search`'s table** was declared 49 long with 57 entries (a build error), **fileman** backed a selected icon in the old colour, **Settings' Custom** field took 7 characters (a palette name like "graphite" is 8) and did not update the page's first line, **`display accentblue`** was taken as `display accent blue`; all fixed.
- **The test's own check was wrong at first:** `said` reads an extended regular expression, so `(blue)` was a group and never matched the display's `(blue)`: the first gui64-test failed there, with the accent working (the log line and the picture were right). Escaped as the other checks do.
- **The first accent palette** had a blue (0x3484D8) that takes navy text at 4.3:1 - too light to darken: the palette was moved to darker colours that all take white at 4.8:1 or more.

## Tests

- **Host:** `gui`'s tests, 495, all pass. New: `accent`'s (reading and writing the kept value, the ratio against the formula in floating point, `towards`, the palette, a sweep of the colour cube and of the greys where black and white are closest, the old too-light blue), `toolkit`'s `an_accent_colours_the_focused_parts_and_high_contrast_wins`, `an_accent_s_focus_ring_is_seen`, the readability and role tests over every theme with every palette colour and some custom ones (`every_theme`), the power question's focused button among the pairs; `protocol`'s round trip of `Accent`; libtaajui's theme signal once per real change with the accent. `protocols`' tests, 54, pass (the wire against the IDL's encoder); `make idl-check` passes.
- **Coverage:** `gfx` 100.0% (floor 100), `gui` 95.6% (floor 95).
- **Bench:** not run for this feature. The accent changes colour values only, worked out once per change (`Theme::accented`), and nothing on the per-frame path; `bench/run.py` measures boots and system calls and needs the host free of other QEMUs, which it was not (other sessions' boots). The composition benches come with shadows and blur.
- **Boots:** `gui64-test`: the accent's new step - `display accent blue`, a picture, `display accent amber` - checked by the display's lines and the picture: 11691 pixels exactly `2b6cb0` (the start button, the focused title bar), none before. The first run failed only at the new check's regular expression (below); with it fixed, **gui64-test passed** (x86_64, KVM), **aarch64-gui-test passed** (emulated: the same 11691 blue pixels, none before) and **monitors64-test passed**. The picture was looked at too: the start button and the focused title bar blue with white text, the focused task's mark the lighter `focus`, the unfocused counter's frame unchanged.

## Testing note

By hand: Settings, Desktop's "Appearance": click "blue" - the focused window's title bar, its edge and the start button turn blue with white text, the selection in a toolkit window (Settings' own buttons' focus ring) too; type `#7a55c8` in Custom and press Enter. In the shell: `display accent green`, `display accent #c0392b`, `display accent amber`. In `search`: "accent pink". `display contrast on` shows yellow whatever the accent; Ctrl+Alt+Delete's screen stays amber. After a reboot the chosen accent comes back (`setting get desktop.accent`).
