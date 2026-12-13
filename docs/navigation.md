# 3D viewport navigation

Blender style: Z up, turntable orbit, the numpad views, an axis gizmo. The maths lives in
`crates/pm-app/src/viewport/nav.rs` as pure functions over `pm_render::Camera` (unit tested); the
viewport (`viewport/mod.rs`) only turns input into calls.

## Mouse

| Input | Action |
|---|---|
| Middle-drag | orbit |
| Shift + middle-drag | pan |
| Ctrl + middle-drag | zoom (drag up zooms in) |
| Wheel | zoom toward the cursor |
| Ctrl + wheel / Shift + wheel | pan sideways / up and down |
| Alt + left-drag | orbit (three-button emulation); Shift+Alt pans, Ctrl+Alt zooms |
| Left click | select a part |
| Left-drag on the model or empty space | orbit (an extra, there is no box select) |
| Shift + left-drag, right-drag | pan (extras) |

## Trackpad

Two-finger scroll orbits, Shift + scroll pans, Ctrl (or Cmd) + scroll zooms, pinch zooms; zoom goes
toward the cursor.

## Keys

Active when the viewport has keyboard focus (click in it) and no text field does. The number row
and the keypad send the same keys on macOS, so both work.

| Key | Action |
|---|---|
| 1 / 3 / 7 | Front / Right / Top |
| Ctrl + 1 / 3 / 7 | Back / Left / Bottom |
| 9 | opposite side of the current view |
| 5 | toggle perspective / orthographic |
| 2 / 4 / 6 / 8 | orbit 15 degrees (down / left / right / up) |
| Ctrl + 2 / 4 / 6 / 8 | pan |
| + / - | zoom in / out |
| . | frame the selection (the whole model when nothing is selected) |
| Home | frame the whole model |

Axis views switch to orthographic and orbiting away returns to perspective (Blender's auto
perspective). Pressing 5 or the Ortho button makes the projection explicit: orbiting keeps it.
macOS may reserve Ctrl+digit for "Switch to Desktop N"; turn that off in System Settings >
Keyboard > Shortcuts > Mission Control if Ctrl+1/3/7 do nothing.

## Pivot

Orbits turn about the selected part, or the model centre when nothing is selected; the pivot stays
where it is on screen. Zoom keeps the point under the cursor fixed.

## Gizmo

Top right of the viewport, under the view buttons: X (red), Y (green), Z (blue) balls follow the
camera, positive axes solid, negative ones small. Click a ball to look along that axis; click the
ball of the current view to go to the opposite side. Drag the gizmo to orbit. View changes take
about 0.18 s and are instant when the system asks for reduced motion.

## View buttons

The toolbar buttons (Iso, Front, Top, Right, Fit and the viewport's own row) use the same code:
they also frame the model; the keys and the gizmo keep the current pivot and zoom.

## Sketch canvas

Middle-drag (or right-drag) pans, wheel zooms toward the cursor, two-finger scroll pans, Ctrl+scroll
and pinch zoom, `F` or Home fits.

## Tests

`cargo test -p pm-app nav` for the maths. `./run.sh selftest` (section `nav`,
`PM_SELFTEST_ONLY=nav`) drives each gesture and key through the window's event pipeline and
saves window-only screenshots (`97-nav-gizmo`, `98-nav-ortho-back`, `99-nav-ortho-right`,
`96-nav-sketch`).
