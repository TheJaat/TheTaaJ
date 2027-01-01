# Theming and animations (look-1): the design

*Design note · MaK-WSL, 2026-12-31, branch `look-1` (on `stack-batch-2`, unmerged). Reviewed by an independent reviewer: round 1 found 5 blocking and 12 should-fix points, round 2 2 blocking and 8 should-fix, round 3 1 blocking and 5 should-fix, round 4 none blocking and 1 should-fix, all taken in below. The user's list and acceptance rules: TheJat-WSL's mail 690. The numbers below are **provisional**: the next free in each registry on 2026-12-31 across origin's branches (`dupscan.py` and `git grep` over them), to be checked again at merge.*

## Why

The desktop has a dark and a light theme, high contrast, a wallpaper, translucent windows and three animations (open, minimise, restore). The user asked for the rest of a modern desktop's look - an accent colour, shadows and rounded corners, more animations, transparency and blur, theme packs - and stressed that **everything must be fast**. Each feature below says what it costs per frame, what it caches and how that cache is bounded.

## What exists (step 0)

- `gui::toolkit::Theme` (`new`, `light`, `high_contrast`; WCAG AA host-tested), chosen by `Theme::chosen(format, contrast, light)`; `Looks { contrast, light }` is what a program was told. The theme's colours and `Looks` are in the toolkit's locked interface (`gui/toolkit.lock`, K275).
- The title bar, the focus ring, selections, the start button and the focused task's underline all use **one** colour, `title_focused` (amber `E8A838`), through `Theme::role(Accent | Focus | Selection)` for programs (and libtaajui's `taaj_ui_theme_color`).
- `abi::display::THEME` (21) and `Event::Light` (window event 17): the pattern every theme choice follows - the display keeps it in settingsd (`gui::theme`, read untrusted, watched), keeps it in its hold (`desktop::Session`), and tells every window, a new one right after `Opened`.
- The theme's raw colours (`Theme`'s fields) and its constructors but `of` are the window server's, outside the lock (`toolkit_api.rs`'s `Except`); what a program may rely on is `Role` and `Metric`. So look-1's new fields and constructors need no version change; the roles' meanings stay (Accent, Focus and Selection now follow the accent).
- Shadows (desktop-10, K231): right and below the frame, `desktop::SHADOW` (8 px), the core moved 3 px, worked out per pixel by `compose::shadow_alpha` - shared with the GPU's shades (k229-blend-1) - and drawn with `Surface::shade`. None in high contrast.
- Corners: the frame's two top corners rounded by 4 (`look::FRAME_RADIUS`, `frame_corner`), the bottom square.
- Animations (desktop-18): `gui::animation` - open, minimise, restore; 150 ms, ease-out, timed by `monotonic_ns`, frames skipped; drawing only; off with reduce motion (`abi::display::REDUCE_MOTION`, `desktop.reduce-motion`) or high contrast; the longest and the total frame cost logged.
- Translucency (desktop-17): window request 15 (Opacity), the content mixed in 16 steps down to 135 with `Surface::blend` (SSE2/AVX2/NEON through `gfx`'s `Way`).
- The desk's pixels are kept (gui-fast-1) and given back on the kernel's memory pressure signal (batch2-gui-fix-1, `let_desk_go`): the pattern every cache here follows.

## The rules for every feature

- **Only drawing.** No effect changes where a window is, what takes a click, or when input is delivered. Hit-testing stays on the real rectangles.
- **No cost when idle.** Nothing is drawn unless something is damaged or an animation runs; an animation ends by its clock, and no timer runs for an effect that is not moving.
- **High contrast** turns off shadows, transparency, blur and animations, makes corners square, and overrides the accent with its own yellow. **Reduce motion** turns off every animation (and smooth scrolling, when a later step adds it: §3).
- **Trusted screens** (the lock, the greeter, Ctrl+Alt+Delete; `compose_trusted`) are drawn by the display alone, before and instead of everything else, and **no effect applies to them in look-1**: no accent, no blur, no fade, no animation. Their look is fixed, so a program can't learn from the user's choices what to imitate, and nothing a program sends changes them. (The blurred lock background is designed below, but wired by the owner of those screens: they are in TheJat-WSL's `login-screen-1` and `login-followups-1`, which look-1 keeps out of.)
- **Caches** are bounded, counted in bytes, and all dropped together on the memory pressure signal, as the desk's pixels are (`Looks cache` below). A cache is never needed for correctness: each is a copy of something that can be worked out again, and without it the frame is drawn the slow way.
- **SIMD** only through `gfx`'s `Way`, every new path with a forced-way host test (`tests::narrowed`), so `tools/coverage.py gfx` stays at 100%.

## 1. The accent colour

**What the user sees.** The title bar of the window with the keys, its frame's edge and buttons, the start button, the focused task's mark, the menu's lit-row mark, the desk's chosen icon's outline, the power question's band and focused button (its label in the accent's ink - it was the menu's lit text, cream on amber at 1.9:1, fixed with it), the animations' outlines; in every toolkit window the focus ring, the caret, focused fields' edges, tabs' and the menu bar's marks, check boxes and selections. **Not** the notices, the date and the drag's label: `draw_notice_box` fills with the title's ink, which an accent may make white, so they keep the plain theme's amber on navy. Settings has an Appearance page with eight swatches and a custom colour (`#RRGGBB`); `display accent NAME|#RRGGBB` and `search`'s "accent ..." do the same.

**The palette** (`gui::accent::PALETTE`, names are the setting's values): amber `E8A838` (today's, the default; navy text), blue `2B6CB0`, teal `1F7F78`, green `2E7D32`, purple `7A55C8`, pink `C2407F`, red `C0392B`, graphite `5A6478` (white text, each at least 4.8:1).

**Derived colours** (`Theme::accented(self, format, rgb) -> Theme`, a constructor of the window server's outside the lock, so no toolkit version change; `Looks` is not changed either, as adding a field to a struct with public fields would break programs that build one):

| Theme field | From the accent |
|---|---|
| `title_focused`, `start` | the accent |
| `focus` (new field) | the accent made 3:1 against the window, a button, the panel, its focused task, the menu and its lit row (`accent::seen`, below) |
| `title_text`, `start_text` | `accent::ink`: the theme's navy `101830` if it is at least 4.5:1 on the accent, else white if that is, else pure black |
| `title_focused_top` | with a dark ink, the accent 25% towards white; with white ink, the accent itself |
| `frame_focused`, `title_button`, `start_pressed` | the accent up to 18% towards black - less where a dark ink would lose AA on it |
| `selection_unfocused` (a new field, the window server's: `Theme.fields` are outside the lock) | `title_unfocused` in every theme; with an accent whose ink is not the theme's navy, moved away from the ink until the ink is AA on it (`accent::under`). `Role::SelectionUnfocused` and the toolkit's lists and grids use it, so the promise "`SelectionText` on `SelectionUnfocused` is AA" holds for every accent (design review, blocking 1) |

A custom colour may be any of 2^24. `ink` always finds a text colour that is AA (4.5:1) on the accent: for any colour, black or white is at least 4.58:1 against it, so if white fails black passes. The title bar's gradient runs from `title_focused_top` to the accent, and the top is chosen so the text's contrast holds there too: lightening only moves away from a dark ink, and with white ink the top is not lightened. Host-tested over every palette entry and over a sweep of the colour cube (every 8th value in each channel), against both colours the title is drawn on, and the title button's mark (`title_text` on `title_button`, AA's 3:1 for a graphic). **High contrast ignores the accent**: programs and the display build the theme with `Theme::chosen_accented(format, contrast, light, accent)`, which returns the high contrast theme untouched when contrast is on. (`Theme::accented` itself applies the accent unconditionally; it and `chosen_accented` are constructors of the window server's, outside the lock as `chosen` is - `toolkit_api.rs`'s `Except` list.)

**Trusted screens keep the amber.** `compose_trusted` draws the lock's lines in `theme.title_focused`; the display keeps `self.theme` un-accented (`Theme::chosen`) and draws the desktop (`compose_with`) from a second theme, `self.accented` - so the lock and the greeter never change with the user's choice, and their code (TheJat-WSL's branches change it) is not touched (design review, blocking 2). The cost (round 2): a drawing site outside `compose_with` that should follow the accent must name `accented`. Every site was checked: the band's colours, the grip and the GPU's shades use no accented field; a fullscreen window's notices keep the plain theme as all notices do.

**The focus ring must be seen** (WCAG 1.4.11: 3:1 for a line or mark). The palette's dark accents are about 2.4:1 on the dark theme's window colour (design review, round 2). So the theme gets one more field, `focus`: the accent moved away from the window, panel and menu colours (towards white on the dark theme, towards black on the light one) until it is at least 3:1 against everything such a mark lies on - the window, a button, the panel and its focused task, the menu and its lit row (`accent::seen`). The desk icon's outline and the animations' outlines lie on the wallpaper or on windows, which no single colour covers: they were amber before and are not checked. `Role::Focus` and `Role::Accent` answer it, and every line and mark in the list above (focus rings, the caret, field edges, the task's and the menu's marks, outlines) is drawn in it; fills with text on them (title bars, selections, the start button) stay the accent with its ink. Today's amber is kept as it is (on the light theme it is 1.8:1 against the window: a gap older than look-1, left for its own change, as fixing it changes the default look).

**Protocol.**
- **Settings** writes a custom colour to settingsd (`desktop.accent`), which the display watches; a palette colour is asked of the display through the window request `Setting` (kind `ACCENT`, value the palette's place, 0-7), as `search` does - the display then keeps it.
- `abi::display::ACCENT` = **36** (35 is `FORGET`, login-screen-1): three bytes follow, R, G, B. From Settings, `search` and the shell, along the terminal's link as `THEME` is. `idl/display.idl`: `request Accent 36` (`red: u8`, `green: u8`, `blue: u8`).
- Window event `ACCENT` = **30** (`Event::Accent(u32)`, 0xRRGGBB; 29 is `PLACED`): three bytes, R, G, B. Sent as `Light` is: to every window when it changes, and to a new one right after `Opened` while it is not the default amber. A program that does not know it stays amber. `idl/window.idl`: `reply Accent` (`kind`, `red`, `green`, `blue`).
- libc: `TAAJ_WINDOW_ACCENT` = **20** (19 is `PLACED`), `u.rgb` 0xRRGGBB (a new union member; the union's size is unchanged).
- libtaajui (`gui/src/ui`): `RawEvent::Accent(rgb)`, the accent kept beside its `Looks`, and its theme (`theme_rgb`, the widgets' theme) made with `chosen_accented`. No new C call: the roles `ACCENT`, `FOCUS` and `SELECTION` already exist and now answer the accent.
- `taaj::app` keeps the accent (`App::accent`, private) and makes its theme `Theme::of(format, looks).accented(...)`; `AppEvent::Theme` as for `Light`.
- Qt's QPA (`ports/qt/qpa`) ignores `LIGHT` and `CONTRAST` today; it follows the accent when it follows those (not in look-1).

**Damage:** a change of accent damages the whole screen (as the theme's), and tells every window.

**Kept.** settingsd's `desktop.accent` = `#rrggbb` (lower-case hex), read untrusted (`gui::accent::read`: a palette name or `#` and six hex digits, spaces round it allowed, anything else refused and the accent kept as it is) and watched, as `desktop.theme` - a watch of its own, two more waits in the display's one wait (`FIXED`, checked against `WAIT_HANDLES_MAX` when built). The later settings (`desktop.corners`, `.shadow`, `.transparency`) do **not** each get one: their changes come on the existing `desktop.` prefix watch (`ask_desk_settings`; `desktop.accent`'s changes arrive there too, and are ignored there). Their values at the start: that watch's start-up read is extended from one name to a list (`ORDER_SETTING`, then each of these), asked one after another on the same answer channel - no new wait (`Watched` has one name and its `Value` says none: the step keeps which name it asked, and an empty answer moves on to the next). The accent keeps a watch of its own in step 1 because the display writes it (`Watched::set`, `forget_read`: a choice made while a read is on its way must win), which the shared watch does not do; moving it onto the shared one is a later tidy-up. A display started again (K204) asks settingsd again, as it does for the theme; the hold's `Session` is **not** changed, so an older display can still read a newer one's hold (design review). The first frames after such a restart may be amber for the time settingsd takes to answer (a few ms); a kept window is told `Accent(amber)` with the rest of the display's state at once and the real accent when settingsd answers, so its program may also draw amber for that moment.

## 2. Window shadows and rounded corners

**Shadows.** The same place as today (right and below, `SHADOW` 8 px, so `with_shadow` and every damage rectangle are unchanged), **the focused window's darker** (darkest 96 of 255 as today, others 64); popups' shadows as the focused window's (they are over it). Off in high contrast. A change of the shadow's strength (SHAPE) damages the whole screen.

- `compose::shadow_alpha(frame, darkest, x, y)` stays the one shape for the CPU and the GPU's shades (`compose::Over.shadows` becomes a list of `(frame, darkest)`), so a GPU-composed window under a shadow still looks as the CPU draws it (`both_ways` host test).
- **9-slice tiles** (`gui::shadow::Tiles`): for a `darkest`, the alpha of the shadow's three corner pieces (the top-right start of the right band, the bottom-right corner, the bottom-left start of the bottom band: each `SHADOW + SHADOW_OFFSET` square at most) and one edge profile (`SHADOW` values) - worked out once from `shadow_alpha` and kept. A frame's shadow is then: the right band's middle rows each the same profile, the bottom band's middle columns each one alpha a row - a darkening of a run by one alpha, the SIMD path - and the three corner pieces from their tiles. No per-pixel distance, no per-frame Gaussian.
- `gfx::Surface::darken(rect, alpha)` (new): each pixel mixed towards black by one alpha, bit for bit `Format::mix(p, 0, a)` as `shade` mixes it today, four or eight pixels at a time through `Way` (SSE2, AVX2, NEON); the profile and corner rows through `shade` from the tile.
- Tiles are keyed by `darkest` only (the shadow's shape does not follow the corner radius: see below): at most 6 (two per strength 1-3), about 400 bytes each; made at first use, kept.
- **A focus change** damages both windows' frames and shadows, not only their title bars (`Desktop::give_focus`): the shadow's darkness and the edge's colour change with the focus (design review, blocking 4). Each window's `with_shadow(frame)` whole: `Damage` would join the thin strips of the edges and bands into about that anyway (it keeps at most four rectangles), the content is copied from the program's image, not asked for, and a focus change mostly comes with a raise, which draws the window whole already.

**Rounded corners.** The frame's top corners rounded by **8** (`look::FRAME_RADIUS`, was 4) and, newly, anti-aliased against what is below (today's `frame_corner` is a yes/no test): through **coverage masks** (`look::CORNER_MASKS`, worked out when the display is built - a `const fn` - for every radius up to `RADIUS_MAX` = 8, read by `corner_cover`) instead of 16 samples a pixel in every frame (as `fill_round`'s inner loop does). `draw_frame` takes the radius as a parameter (its edge strips use the constant today).

- **Bottom corners stay square** in look-1. Rounding them would cut the program's content, which is composed in three places - `compose_with`, the GPU's pieces (`gpu_pieces`, which takes windows above as rectangles) and `present_sharp` (content at a monitor's scale) - and each would need the corner masks and an exception to its rectangle logic (design review, blocking 3). The top corners are the frame's own pixels, drawn by the CPU in every case, as today's radius 4 already is.
- The shadow's shape keeps its own rounding (`shadow_alpha`'s distance from the core), independent of the frame's radius.
- **Square** when maximised or snapped (`Window::maximised` is Some) and in high contrast.
- **Hit-testing** stays on the rectangle: a click in a rounded-off corner pixel still goes to the window, as today.

**Corner radius and shadow strength settings** (for theme packs, item 5): `abi::display::SHAPE` = **37**: two bytes, the radius (0 to `RADIUS_MAX`, 8) and the shadow's strength (0 none, 1 light, 2 normal, 3 strong: the focused window's darkest 48, 96, 144; others two thirds of that). Kept as one setting, `desktop.shape` ("C S", look-1 step 5). Radius 0 is square.

## 3. More animations

All in `gui::animation`, all pure functions of the clock (`Animation::at(now)`), all 150 ms (the morph 200 ms), ease-out (close: ease-in), drawing only, skipped frames, off with reduce motion and high contrast. **Transforms of existing pixels:** nothing asks a program to draw.

| Animation | How |
|---|---|
| **Close** | The window is gone from the desktop at once (its program told, its clicks over), but its last pixels and frame are kept by the display (a `Ghost`: the frame drawn and the client's own content image copied on the CPU - never from the back buffer, which has holes where the GPU draws - allocated with `try_reserve` - none, and no animation, if that fails or the bound would be passed; keyed by a ghost number of its own, not the window's reused `Id`; a window shown from its GPU resource (`OnGpu::Yes`) gets no ghost - it simply goes) and drawn fading and shrinking to 90% about its centre over 150 ms, through a new `gfx` primitive, `Surface::blend_scaled` (nearest-neighbour, fixed-point steps, any ratio below 1; its own `Way` path and forced-way tests). |
| **Maximise, restore, snap** | An outline morphing from the old frame to the new (`between`), as minimise's outline does - only its four thin bands damaged each frame. The window is at its new place at once. (A scaled ghost of the pixels would damage the whole union of both frames each frame - up to the whole screen - for 200 ms; left for later.) |
| **Menus, tooltips, notifications** | Opacity 0 to 255 over 100 ms (in) and 255 to 0 over 100 ms (out, the start menu and the desk's menu only: popups are the program's windows and close at once). Drawn with `blend` at the share. |
| **Switching desktops** | The old desk's windows slide out and the new desk's in, by the screen's width, over 200 ms: the composed screen of each desk as two copies (two screens' desk pixels, `try_reserve`d, given back at the end), moved by `copy`. Each desk's copy is composed on the CPU from the clients' images (no GPU pieces), and while the slide runs `gpu_pieces` returns None and `present_sharp` does nothing for the desk's area, so neither draws a window at its real place over the moving copies. A window shown from its program's GPU resource (`OnGpu::Yes`) has no current image in memory: if one is on either desk, the slide is skipped. Only the desk below the band moves. This is the one animation that redraws the whole desk each frame (a copy of each half: ~1 ms at 1920x1080); its first frame also composes the hidden desk once, which is counted in the logged frame cost. Skipped where the two copies would pass `CACHE_MAX` (a 4K screen, several monitors). |
| **Smooth scrolling** | **Not in look-1** (design review, blocking 5): the toolkit's programs are not told reduce motion today, so smooth scrolling could not obey it; and it needs new locked API (frame ticking in `List`, the text view, `taaj::app`). A later step adds window event **31** (`ReduceMotion`, provisional) and toolkit 3.4 with it. |

**The 2 ms budget**: an animation frame's drawing (the `drawn` cost, already logged as the longest and the mean) is held at **2 ms** at 1920x1080 under KVM by drawing only the damaged rectangles (the union of the old and new places); the desk slide is the exception said above, and its cost is logged as the others'.

**Everything drawn over windows** by these effects (ghosts, outlines, fading menus and notices) is added to the three lists of what lies over a window - `compose_with`'s `over`, `gpu_pieces`' `above` and `present_sharp`'s - so the top-window shortcut, the GPU's pieces and the sharp copy at a monitor's scale never draw a window's content over them (design review, blocking 3).

## 4. Transparency and blur

*As built (step 4, see the journal):* the blur is `gui::blur` (gfx has no allocator; `gfx::avg_row` is its SIMD part), halved and doubled **four** times, not two (two were a soft focus); the panel's glass is made once from the desk's first rows and copied; the start menu is blurred whenever it is composed (no cache across frames yet), with the damage grown to all of it; the switch is in Settings' Appearance page and the shell. *look-2:* the menu's glass is kept (`gui::blur::Glass`: the blur with its tint, at full resolution, and the pixels it was made of), laid again only over exactly those pixels, and made ahead - half a second after the last change where the menu opens, with the display idle, and on the press that opens it - so the fade's frames only lay it (in an animation's frame a stale one is laid, and made again after it); the fade's and a deferred frame's buffers are asked on the press, before the fade (the blur's with the glass, if made then), the blur's kept while the menu is open or fading, the fade's while it fades - only the glass is kept while it is closed (all of them kept, the hibernation test's 256 MiB machine had too little for its snapshot). Bounded by the menu's size (~1.9 MiB for the glass at 300x818, ~0.9 MiB at 300x402), let go when memory runs low and while nothing is frosted.

- **Blur:** dual-Kawase (`gfx::blur`), the method of KWin and Picom: the area under a blurred surface is downsampled twice (each step half the size, 5 taps) and upsampled twice (8 taps), at a quarter of the resolution in each axis, then laid under the surface's tint. Integer arithmetic on bytes, four pixels at a time through `Way`.
- **Only what is damaged and under a blurred surface** is blurred again: the blurred picture of each surface is cached (`Blurred { area, pixels }`, a quarter-resolution copy - at 1920x40 for the panel, 480x10 pixels) and used as long as nothing under it changes (damage meeting `area` grown by the blur's reach invalidates it).
- **The panel** (the band): nothing lies under it but the wallpaper, so its blur (made at a quarter of the resolution, as above) is upsampled once per wallpaper (and screen size) and kept **at full resolution, tinted** (1920 x 40 x 4 B = 300 KiB): the frosted panel then costs one copy per frame, as the solid band's fill does. The panel's colour is laid over the blur at the least opacity that keeps every text on it AA over the worst wallpaper pixel (black and white) - `band_muted` is the hardest: about 90% on the dark theme, 94% on the light one (design review, round 2: 80% and 75% fail at 3.3:1 and 2.9:1) - chosen by a host test, not by hand. Menus the same, for `menu_muted`. While its cache is dropped (memory pressure and the rest after it), the panel is drawn solid.
- **Under GPU composition** the back buffer has holes where the GPU draws a window: a blurred surface whose reach meets a GPU piece is drawn solid. A menu over content that changes every frame (a video) is blurred again at most 20 times a second; between, the last blur is used.
- **Menus** (the start menu, the desk's menu): blurred from what is below them; their background at the least opacity that keeps `menu_muted` AA (as the panel). The source is the composition itself: when the blur is invalidated, the damage is grown to the menu plus the blur's reach, and in that pass the blur is taken after the windows are drawn and before the menu - the back buffer never needs to hold the area without the menu. `Damage` only ever joins rectangles, never splits one (`Damage::add`), so the grown rectangle is composed whole, or inside a larger one: the blur's source is complete.
- **The lock and greeter background**: designed as the **wallpaper only** blurred - never the windows, whose content a locked screen must not show even blurred. Wired by TheJat-WSL's lock and greeter branches (look-1 provides `gfx::blur` and the cached blurred wallpaper).
- **A window with an alpha channel:** windows are XRGB today; per-pixel alpha needs a pixel format in the window protocol. Not in look-1 (Not done): a window's whole opacity (request 15) is what exists.
- **The switch:** `abi::display::TRANSPARENCY` = **38**: one byte, 1 on, 0 off (default on). Kept as `desktop.transparency`. Off: the panel and menus solid, translucent windows (request 15) solid. High contrast turns it off whatever it says. One helper, `effective_opacity(window)` (255 with high contrast or transparency off), replaces the opacity tests in `compose_with`'s shortcut and its CPU blend (`if *contrast { 255 } else { window.opacity }`), `present_sharp`'s `solid` and `gpu_opacity`, so all four agree; `adopt_windows` may keep reading the raw opacity (at worst a texture made that is not needed). A change damages the whole screen.

## 5. Theme packs

**A pack is data, never code**: a text file of at most 4 KiB, one `key = value` a line, `#` comments, UTF-8, read by `gui::pack::parse` strictly:

```
# TheTaaJ theme pack 1
pack = 1
name = Ocean
theme = dark            # dark | light
accent = #3484d8        # #rrggbb or a palette name
wallpaper = drawn       # drawn | a path under /system/wallpapers or ~/.local/wallpapers, plain names only
font = truetype         # pixel | truetype
corners = 8             # 0..8
shadow = 2              # 0..3
animations = on         # on | off (off sets reduce motion; on leaves the user's reduce motion as it is)
transparency = on       # on | off
```

- Every key at most once; unknown keys, a missing `pack = 1`, values out of range, control characters, a line over 128 bytes or a name over 32 bytes refuse the whole pack (no partial apply). Fuzzed (a host test over random and mutated packs): never panics, and for anything accepted `parse(write(p)) == p` (`write` normalises).
- **Applied by the sender, not the display:** Settings and `theme load FILE` parse the pack and send each setting's existing message (THEME, ACCENT, SHAPE, TRANSPARENCY, REDUCE_MOTION, the font setting, the wallpaper). The display never reads a pack, so a pack can do nothing a user's own clicks could not.
- `theme save FILE` writes the current settings as a pack (`gui::pack::write`). The user's packs in `~/.config/themes/`, the system's in `/system/themes/` (read-only, built into the image: "TheTaaJ" and "Daylight").

## 6. Cursor and icon themes (only if time allows)

Designed later; not in look-1 unless items 1-5 are done.

## The Looks cache: bounds

| Cache | Size | Made | Dropped |
|---|---|---|---|
| Shadow tiles | <= 6 x ~400 B | first use of a strength | never (too small to matter) |
| Corner masks | <= 9 x 64 B | first use of a radius | never (likewise) |
| Blurred panel | width x band x 4 B (1920 wide: 300 KiB) | first frame with transparency | pressure, wallpaper or size change |
| Blurred menu (look-2: `Glass`) | 2 x its size x 4 B (300x818: 1.9 MiB) kept; a third and the blur's buffers only while open or fading | ahead, while idle; the press | pressure, transparency off |
| Close ghosts | <= 2 windows' frames (<= 2 x 8 MiB at 1920x1080; a larger window gets none) | window closed with animations on | animation end, pressure |
| Desk slide | 2 x the desk's pixels | desk switched | animation end, pressure |

The caches live in one `Looks` value of the display's (`look::Caches`), beside `Backdrop`; `pressure_wait` (today `Backdrop`'s) moves to the `Server`, asking both. The total is bounded at **24 MiB** (`look::CACHE_MAX`); an animation that would need more is skipped (the change shown at once), and every large allocation is `try_reserve`d, so a refusal skips the effect instead of ending the display. `pressure_wait` waits on the signal while the desk's pixels **or any droppable look cache** are held. On the signal every droppable entry is let go at once, running animations end, and nothing is made again for `DESK_REST_NS` - the rule `let_desk_go` follows, so a hibernation's snapshot never finds them.

## Budgets (acceptance rules, measured)

Measured with `bench/run.py taaj` (the desktop rows: one composition, drag frames a second) under the perf lock, second runs, before and after alternated; and on the host with `gui`'s `look_bench` (ignored test, `--release`): a 1920x1080 frame with 10 shadowed, rounded windows and a blurred panel.

| What | Budget |
|---|---|
| 1080p frame, 10 shadowed windows, blurred panel | <= 2x today's composition (gui-fast-1's row) |
| Dragging a window with shadows | >= 1000 frames/s (today ~3,700) |
| An animation frame | <= 2 ms (the longest and the mean logged) |
| Idle | nothing drawn |

## Accessibility

- High contrast and reduce motion as above; the screen reader is unaffected (nothing it says changes).
- Every palette accent, and any custom one, gets AA text (4.5:1) on the title bar and start button (`accent::ink`), host-tested.
- A frosted panel's text is AA against its tint over the worst wallpaper.

## Security

- Trusted screens: no effect applies to them; nothing a program sends reaches them.
- A pack is data parsed strictly, applied by the sender as ordinary settings.
- Ghosts and blurs are the display's own copies of pixels already on the screen, dropped when done; a locked screen's blur is the wallpaper only.
- The accent message's three bytes are any colour: no colour can make the frame unreadable (`ink`), and the panel, the lock and the greeter keep the system's look.

## Seen in review, outside look-1

login-screen-1's window request `UNSAVED` = 31 and stack-batch-2's `OPEN_PATH` = 31 share a number (`gui/src/protocol.rs`): told to the owner with look-1's report.

## Order of work (the user's)

1. accent, 2. shadows and corners, 3. animations, 4. transparency and blur, 5. theme packs, 6. (if time) cursor and icon themes - one commit each, each with its host tests, coverage, bench, review and boots (gui64, aarch64-gui, monitors64; hibernate64-uefi x3 after shadows and after blur, x7 at the end).
