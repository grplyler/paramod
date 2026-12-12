# Sketch editing and design tools (app)

Cues from Fusion 360, kept small. The `.pmod` source stays the truth: every tool edits a
`SketchDoc` (pm-core `sketch_doc.rs`) or appends a line of code, the engine rewrites the source and
rebuilds, and the code editor shows the result. Anything a tool makes can also be edited as text.

## Flow

1. **Create > New sketch**: pick a plane (XY, XZ, YZ) and an offset. A `let sketchN = sketch on .. { }`
   is added and the app enters sketch mode.
2. **Sketch mode**: the viewport area shows the 2D sketch canvas (`SketchEditor`), looking straight
   at the plane, with the sketch toolbar above it. The side panel still shows params.
3. **Finish sketch** returns to the 3D view. Double-click a sketch in the side panel's Sketches
   list to edit it again.
4. **Create > Extrude / Revolve**: pick a sketch, enter a distance or angle (a number or an
   expression), choose New part, Join or Cut with a target part. The tool appends the code, creating
   a param for the distance when the user ticks "make parameter".

## Canvas

- Pan: middle or right drag, or two-finger scroll. Zoom: wheel or pinch, about the cursor. `F` fits.
- Adaptive grid with the two plane axes drawn stronger and labelled (e.g. X, Z). Origin marked.
- Colours: under-constrained geometry blue, fully constrained geometry neutral (white on dark),
  construction lines dashed orange, selection and hover highlighted, a failed solve red.
- Status line: "Fully constrained" or "N degrees of freedom", and the solver message if any.

## Tools (toolbar + Fusion shortcuts)

| Tool | Key | Behaviour |
| --- | --- | --- |
| Select | Esc | Click, shift-click, box select. Drag a point or line to move under-constrained geometry (live `pm_lang::solve_doc`; commit on release). Delete removes the selection and constraints that referred to it. |
| Line | L | Click points; chains until Esc or closing on the start point. |
| Rectangle | R | Two corners: 4 points, 4 lines, horizontal/vertical constraints. |
| Circle | C | Centre, then radius. |
| Arc | A | Centre, start, end (CCW). |
| Point | P | Single point. |
| Construction | X | Toggle the selected entities. |
| Dimension | D | Click a line (length), two points (distance), a circle or arc (radius), two lines (angle); then type a number or an expression using param names (`width / 2`). Double-click a dimension to edit it. |
| Constraints | | Coincident, Horizontal, Vertical, Parallel, Perpendicular, Tangent, Equal, Midpoint, Fix: applied to the selection, greyed out when the selection does not fit. |

While drawing: snap to existing points (adds a coincident constraint, or reuses the point), to the
origin, and to horizontal/vertical from the last point (adds the constraint); a small glyph shows
which inference will apply. Constraint glyphs sit next to their geometry and can be selected and deleted.

Names for new points and entities are generated (`p7`, `l4`, `c2`) and never reuse a name in the doc.

## Parameters

The Parameters section gets **+** (name, value, optional min/max/step, description), rename and
delete (refused while still used, with the lines that use it). Dimension and tool fields accept any
expression, so one param can drive many sketches and parts.

## Assemblies in the UI

The Parts section is a tree: assemblies expand to their children; each row has an eye toggle (hide),
and alt-click isolates. Selecting a row highlights that instance in the 3D view and vice versa.
Rows show the component name and instance count on assemblies.
