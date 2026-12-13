# UI system

The app is a working tool: an engineer sits in it for hours with a model, in a dim room or a bright
office. The interface stays quiet so the model, the drawing and the numbers carry the screen. Two
themes, one vocabulary. This file is the source of truth for colour, type, metrics and control
behaviour; `crates/pm-app/src/theme.rs` implements it and nothing else in the app names a colour.

## Themes

`ThemeMode` is `System` (default, follows the OS and changes live), `Light` or `Dark`. It is saved
as `theme = "system" | "light" | "dark"` in `~/.config/paramod/settings.toml` and switched from a
three-way control at the right end of the toolbar (monitor, sun, moon icons). The 3D backdrop and
the sketch canvas follow the theme; there is no separate "Dark" switch in the viewport.

Every `Theme::*()` call resolves against the active mode at render time, so a switch repaints the
whole window with no restart.

| Token | Role | Dark | Light |
|---|---|---|---|
| `bg` | window, gutters behind panels | `#131518` | `#e9ebee` |
| `panel` | side panel, chat, drawer | `#1a1d21` | `#f6f7f8` |
| `bar` | toolbar, status bar, tab strips | `#1f2227` | `#eceef1` |
| `well` | inputs, code editor, lists | `#111316` | `#ffffff` |
| `raised` | buttons, menus, dialogs | `#262a30` | `#ffffff` |
| `hover` | hovered row or control | `#2c3138` | `#e3e6ea` |
| `active` | pressed, or "on" state of a toggle | `#353b44` | `#d6dae0` |
| `border` | hairlines between regions | `#2a2e35` | `#d5d9de` |
| `border_strong` | control outlines | `#3a4049` | `#bcc2ca` |
| `text` | primary text | `#e3e6ea` | `#1c2026` |
| `text_muted` | labels, secondary text | `#9aa1ab` | `#5a626d` |
| `text_faint` | hints, placeholders, units | `#818994` | `#656d77` |
| `accent` | selection marks, links, active tab, focus ring | `#5b9bff` | `#1f5fd6` |
| `accent_fill` | primary button, slider fill, switch on | `#2f6feb` | `#2563d9` |
| `on_accent` | text and icons on `accent_fill` | `#ffffff` | `#ffffff` |
| `accent_soft` | selected row tint | accent at 18% | accent at 12% |
| `selection` | text selection | accent at 30% | accent at 22% |
| `error` | errors | `#f0655d` | `#c7362f` |
| `warning` | warnings | `#d9a336` | `#8f640a` |
| `ok` | ready, success | `#46c05a` | `#1a7a33` |
| `info` | information | `#5b9bff` | `#1f5fd6` |
| `scrim` | behind dialogs | black at 50% | `#1c2026` at 28% |
| `overlay` | floating bars over the viewport | `bar` at 92% | `bar` at 92% |
| `shadow` | menus, dialogs, floating bars | black at 45% | `#1c2026` at 16% |

Syntax colours (code editor): keyword, number, string, comment, call, plain. Dark keeps the current
set with comment raised to `#818994`; light is `#8839b8`, `#a05a12`, `#2f7d32`, `#656d77`,
`#1f5fd6`, `text`.

Sketch canvas: background `well`; grid lines from `text` at 3% and 8% (every fifth); geometry
under-constrained `accent`, fully constrained `text`, conflicting `error`, construction `warning`
dashed, dimensions `text_muted` with `text` labels on a `panel` plate, selection `accent_fill`.

Rules: text on any surface meets 4.5:1 (3:1 for the 11 px uppercase section labels only if they are
bold; otherwise 4.5:1). Accent marks state (selected, active, focused, primary action) and nothing
else. Semantic colours mean the same thing in both themes. Part colours come from the model and are
never themed.

## Type

One family: the system UI font. Monospace (`Theme::mono_font()`) only for code, numeric values that
change in place (joint values, coordinates, frame counters) and file paths.

| Step | Size | Use |
|---|---|---|
| caption | 11 px | section labels (uppercase, +0.04 em, medium weight), units, hints, status bar |
| body | 12 px | every control, list row, tab, field |
| emphasis | 13 px | document title, dialog titles (medium weight) |

Line height 16 px for rows of 24 px and 28 px. No other sizes.

## Metrics

Spacing scale: 2, 4, 6, 8, 12, 16, 24. Panel padding 12; gap between a section label and its
content 6; gap between sections 16 with a hairline; gap between related controls 4 to 6.

Control height 24 (toolbars, inline) or 28 (dialogs, fields that take typing). Radius: 5 for
controls and rows, 8 for menus, dialogs and floating bars, full for switches and status dots.
Hairlines are 1 px `border`. Menus, dialogs and floating bars cast one shadow: 0 8 px offset, 24 px
blur, `shadow`.

## Controls

One vocabulary, defined once in `widgets.rs`; screens never restyle a control locally.

- **Button**: `raised` fill with `border_strong` outline. **Ghost button** (toolbars, row actions):
  no fill or outline until hover. **Primary button**: `accent_fill` with `on_accent`; one per
  surface at most.
- **Segmented control** for mutually exclusive choices (view presets, section axis, playback
  speed, theme): one outlined group, the chosen segment in `active` with `text`.
- **Toggle pill** for independent on/off display options (Edges, Grid, Shadows, AO, Ortho): `active`
  fill when on.
- **Field**: `well` fill, `border_strong` outline, `accent` outline when focused.
- **Slider**: 2 px track in `border_strong`, filled part `accent_fill`, 12 px thumb in `on_accent`
  with a `border_strong` ring.
- **Row** (tree, lists): 24 px, `hover` on hover, `accent_soft` with `text` when selected.
- **Tabs**: text only, 2 px `accent` underline on the active tab.

Every control has all of: default, hover, pressed, focused (2 px `accent` ring outside the control),
disabled (`text_faint` content, no hover, default cursor). Icon-only controls have a tooltip that
names the action.

## Icons

Drawn icons only, never text glyphs: 16 px, 1.5 px stroke, round caps and joins, tinted with the
text colour of their control. Vendored SVGs in `crates/pm-app/assets/icons/`, loaded through gpui's
asset source and drawn with `svg()`.

## Layout

- Toolbar (36 px): app name; file actions as ghost buttons (New, Open, Save, Export, Examples,
  Create); document title centred with a dirty dot; at the right the theme control and the three
  panel toggles. No view-preset buttons here: those live in the viewport.
- Viewport: display toggles top-left, view presets as one segmented control top-right with the axis
  gizmo below it, section bar bottom-left. All three are floating bars (`overlay`, radius 8,
  shadow).
- Side panel: Parts, Sketches, Parameters, each a labelled section. A parameter is one compact
  block: name and description on one line, slider and numeric field on the next.
- Drawer: tabs Code, Problems, Drawings, Console, Motion. In the Motion tab the joint list is the
  series selector (click a row to plot it; a two-way "Value / Effort" control above the plot); there
  is no wall of series pills.
- Status bar (24 px, caption size): state dot and text at the left; size, part and triangle counts
  and the MCP address at the right.

## Motion

State changes only: 120 ms ease-out on hover fills and focus rings where gpui supports it, 180 ms
for view transitions (already in place). Nothing animates on load.

## Implementation notes (state at hand-off)

All paths under `crates/pm-app/src/`. `theme.rs` holds both palettes and a contrast unit test;
`widgets.rs` is the control vocabulary; `assets.rs` loads the vendored Lucide icons
(`assets/icons/`, ISC licence); `probe.rs` lets the self-test click controls by name.

- Widgets: `btn(id, label, Kind::{Outline,Ghost,Primary}, enabled)`, `button`, `ghost_button`,
  `primary_button`, `menu_button(id, label, open)`, `icon_button(id, icon, tip)` (builder with
  `.on`, `.enabled`, `.size`, `.on_click`), `segmented(id, &[Seg], active, on_select)`,
  `toggle_pill`, `toggle`, `tabs`, `slider`, `splitter`, `row(id, selected)`,
  `field_shell(focused, height)`, `section_header`, `hairline`, `chip`, `status_chip`,
  `empty_note`, `scroll_list`, `menu`, `menu_item`, `menu_sep`, `popup`, `select`, `dialog`,
  `icon(name)`, `tip(text)`, `ring` (focus-visible style). Constants `RADIUS`, `RADIUS_LG`,
  `CONTROL_H` (24), `FIELD_H` (28).
- gpui limits: an `svg` does not inherit text colour, so set `.text_color(..)` on `icon(..)`;
  `.hover()` may be set once per element, so disabled state goes in at construction; there are no
  colour transitions, so the 120 ms hover fade is not implemented.
- Icons: add the SVG to `assets/icons/` with `stroke-width="2.25"` and list it in the `icons!`
  macro in `assets.rs`. About half the vendored icons are unused; prune when the polish is done.
- Probes: every widget that takes an id tags itself with it; tag anything else with
  `use crate::widgets::ProbeExt;` and `.probe("name")`. In the self-test, `d.click_p("name").await`
  clicks the tagged element's centre and `d.probe_pt("name")` returns it. Tags are valid for the
  current frame only.
- Self-test theme: `PM_SELFTEST_THEME=light|system|dark` (dark by default).
- Not done yet: toolbar is 38 px (spec 36) and still has the duplicate view presets; section labels
  have no letter-spacing; viewport pills, the section bar, sketch and motion controls still use
  local styling; the chat tool chip stretches full width.
