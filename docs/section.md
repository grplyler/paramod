# Section view in the 3D viewport

A live cut through the model, like Fusion's Section Analysis: everything on one side of a plane is
hidden and the cut faces are capped so solids look solid.

## Renderer (pm-render owns it)

- `RenderOptions` gains `section: Option<SectionPlane>` where `SectionPlane { normal: Vec3, offset:
  f32, caps: bool, hatch: bool }` hides the half-space `dot(p, normal) > offset`.
- Caps are drawn per part in that part's colour (slightly darkened), with an optional screen-space
  45 degree hatch whose direction alternates between neighbouring parts, plus a crisp outline of
  the cut. Stencil counting per part is the expected technique; caps must stay correct for nested
  parts and for parts moving under `set_part_transforms`.
- `Renderer::set_part_transforms(&[glam::Mat4])`: an extra world transform per part (same order as
  `set_meshes`), applied on the GPU to faces, edges, shadows, picking and section caps. This is how
  motion plays without re-uploading geometry. Empty = all identity.
- Shadows and ambient occlusion treat the cut as real geometry. Picking returns the part whose cap
  or face is under the cursor.

## App

Viewport overlay: **Section** toggle; axis buttons X / Y / Z; an offset slider spanning the model's
bounds on that axis with a numeric field; Flip; Caps and Hatch toggles. Dragging the slider is
live. The section stays on during motion playback. `render_view` and `pm build --png` accept the
same plane (`--section x=12.5`).
