# Editing a drawing

Choose **Drawing** in the toolbar or **Edit drawing** in the Drawings tab. Click the
sheet name to cycle through sheets. Choose **Model** to return to the 3D workspace.

- **Move view** selects a view. Drag it on the sheet, use **− / +** to change its printed
  scale, or **Reset view** to restore its original placement and scale. Scroll to zoom
  on screen and drag empty paper to pan. **Fit sheet** restores the full page.
- **Line** measures one projected segment. **Two edges** measures perpendicular
  distance between parallel edges. **Two points** measures straight-line distance
  between endpoints. **Angle** measures two nonparallel edges, including edges
  whose extensions intersect. Move into the desired sector to pick the angle.
- Pick references in one view, then click to place the dimension. Escape or a
  right-click cancels the current selection. Hide automatic dimensions on a crowded
  view, remove its last manual dimension, or use **Undo** to reverse a sheet edit.

Save the model normally. A `// @paramod-sheet-v1` metadata line in the .pmod file
stores edits by drawing name, page and view order, including the implicit default
drawing. PDF and SVG use the same edits. Review placements after reordering views.
If a model edit changes the selected geometry, the workspace flags missing references
and omits those measurements from the sheet until you recreate them.
