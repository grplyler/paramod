# Engine and agent tools

`pm_engine::Engine` is the only way anything reads or changes the model. The app, `pm` CLI, MCP
server and chat agent share one `SharedEngine = Arc<Mutex<Engine>>`. Signatures: `crates/pm-engine/src/lib.rs`.

## Build pipeline (inside `set_source`)

1. `pm_lang::eval_with_locations(source, dir)` (`dir` = the file's directory, for `import`) gives a `Scene`
   (params, parts, drawing specs, diagnostics) and a separate source map. A Boolean failure
   reports the operation, operand index and a suggested fix. Revisions resolve the location
   again even on a cache hit. Ambiguous operands fall back to the part or assembly expression.
2. Per part, peel the outer `Transform`s off its shape: the rest is its *definition*, keyed by its
   exact contents. Each distinct definition is built once: if `!shape.needs_sdf()`, try
   `pm_brep::build` then `tessellate` (catch panics, cap the time); on any failure, or for SDF-only
   trees, use `pm_sdf::mesh`. Record the `Backend`. Each instance's `PartMesh` is the definition
   mesh moved by its placement, so 100 instances of one component cost one mesh. The cache lives
   across rebuilds (entries unused for 8 builds are dropped), so a param change rebuilds only the
   definitions whose shape changed; moving instances rebuilds nothing. `Engine::mesh_builds()`
   counts definitions built. Unchanged instances at the same index reuse their placed mesh.
3. Keep the previous meshes when the new source has errors, so the viewport never goes blank.

`Engine::tree()` returns the assembly tree (`TreeNode`: assemblies with children, instances with
their part index into `meshes()`), built from each part's `path`. `summary()` carries it, and each
`PartSummary` has `path` and `def`.

Exports: STEP writes the exact B-rep where step 2 built one and a faceted solid otherwise; an
instance in an assembly is named by its path (`table/leg 1`). Drawings run `pm_draft::project` per
view, `pm_sheet::layout` per drawing, then `to_svg` / `to_pdf`. A model with no `drawing` block gets
a default sheet (front, top, right, iso). PNG uses `pm_render`.

B-rep time cap: one `pm_brep::build` (one definition, not the whole model) is abandoned after
`PARAMOD_BREP_TIMEOUT` seconds (a positive number, default 60); the definition then falls back to
the SDF mesher and its STEP is faceted. The V8 block needs about 14 s in release, so the default
leaves headroom for slower machines. The cap is per build call, so a shape that times out costs the
whole cap once at mesh time. An export never calls `build`: an instance placed away from the origin
is the definition's cached exact solid moved with `pm_brep::place` (no boolean is redone), and a
definition that already fell back stays faceted. pm-brep does not use truck's own transform
of an intersection curve, which scales its tolerance with a 4x4 eigenvalue solve that never returns
for some translations (the caster fork at y = 365 hung, so each of two instances waited out the cap).

Sheet size: a drawing without a `sheet` line uses the engine's default, Letter (8.5 x 11 in
landscape). Change it with `Engine::set_default_sheet(SheetSize)` (`default_sheet()` reads it),
`pm build --sheet <name>`, or the optional `sheet_size` argument of the `render_drawing` and `export`
tools (one call only). A `sheet` line in the source always wins. Type scales with the sheet: pm-sheet
lays out in layout units and scales by one factor from the short side (`Sheet::type_scale`), so
dimension text is 2.5 mm on Letter and proportionally larger on bigger sheets.

What a drawing shows depends on its name. Named after an assembly: every instance beneath it, with
a parts list (`SheetMeta::bom`, one row per component and inner shape: item, name, qty, material,
overall size). Named after a component: that one definition at the origin. Named after a plain
part: that part. Any other name (including the default sheet): everything, with a parts list when
the model has assemblies.

## Motion and section

Wiring for docs/motion.md and docs/section.md lives in `pm-engine/src/motion.rs`. Mechanisms come
from the last good build (`Engine::mechanisms()`, `motions()`), so a source error never blanks a
running motion. A body's parts follow it: `MotionResult::part_body` maps each `meshes()` entry to a
body (None = ground) and `part_transforms(frame)` gives one `Mat4` per mesh, ready for
`Renderer::set_part_transforms`; nothing is re-meshed.

- `run_motion(study)` (empty = first) solves the study and caches it per `revision`. Kinematic
  studies use `pm_motion::run` plus `driver_efforts`; dynamic ones `pm_sim::simulate`. Mass
  properties (`mass_props`) come from mesh volume (signed-tetra integrals), the part's density
  (`Scene::densities`) and the scene unit; a body with no closed volume gets a token 1 g mass and a
  note in `MotionResult::notes`. For dynamic studies only parts under 4000 triangles collide, and
  the engine runs `substeps = ceil(16000 / fps)` clamped to 8..64 per frame (a 1/16000 s step from 250
  to 2000 fps; 64 substeps, a coarser step, below 250 fps, e.g. 1/1536 s at 24 fps): impulse joints
  under kN gas loads open up roughly as 1/substeps^2 (one cylinder at 500 fps: 1.9 mm gap at 8
  substeps, 0.12 mm at 32).
- `pose(mechanism, &[(joint, value)])` / `pose_from(.., guess)`: hand-posed mechanism (radians for
  revolutes, model units for sliders) with per-part transforms; pass the previous frame as `guess`.
- `render_png_at(view, w, h, motion: Option<(study, seconds)>, section: Option<SectionPlane>)`:
  one PNG; the camera frames the whole motion, so successive times share one view. With a section,
  the camera frames what stays visible: each part's box (posed, over the motion) cut back to the kept
  side of the plane, and parts wholly beyond it left out. `pm build --png --section` does the same.
  `render_motion_frames` renders many frames with one renderer (about 5 ms a frame at 640x480);
  `encode_gif` makes a looping GIF in-process.
- `parse_section("x=12.5,flip,nocaps,hatch")`: offset in model units; the half-space beyond it
  along the axis is hidden, `flip` hides the other side. `flip` is how to see the caps from the
  front view of a cut at y.
- `Engine::new` signature and all earlier methods are unchanged; everything above is additive.

CLI: `pm motion <file> --out <dir> [--study n] [--frames N] [--gif] [--view v] [--size WxH]
[--section s]` writes `<study>-NNNN.png` frames (and `<study>.gif`); `pm bench <file>` prints build,
motion solve and render timings; `pm build --png --section x=12.5` cuts the PNG.

## Agent tools (`pm_engine::tools`)

One registry, served unchanged by MCP and by the in-app chat. All arguments are a JSON object.

| Tool | Arguments | Returns |
| --- | --- | --- |
| `lang_reference` | none | The Pmod language reference (`pm_lang::REFERENCE`) |
| `get_source` | none | Source with line numbers, plus current diagnostics |
| `set_source` | `source` | Diagnostics and model summary after rebuild |
| `edit_source` | `old`, `new`, `all?` | Exact string replace (must match once unless `all`); then as `set_source` |
| `list_params` | none | Name, value, kind, range, doc for each param |
| `set_params` | `values` (object name to value) | Summary after rebuild |
| `build_and_validate` | `source?`, `study?`, `samples?`, `clearance?`, `preview?`, `view?`, `width?`, `height?` | Build diagnostics, timing, quality, summary, sampled conflicts, motion and preview |
| `describe_model` | none | `Summary` JSON: unit, bounds, parts (path, def, backend, size, volume), drawings; with assemblies, the tree as indented text |
| `list_sketches` | none | Every sketch as an editable `SketchDoc` JSON (plane, entities, constraints with expressions and values, solver result) |
| `render_view` | `view?` (front..iso), `width?`, `height?`, `motion?` (study), `time?` (s), `section?` (`{axis, offset, flip?, caps?, hatch?}`) | PNG image of the shaded model, optionally posed at a motion time and cut by a section plane |
| `list_mechanisms` | none | Per mechanism: ground, bodies and their parts, joints (kind, bodies, axis, limits), couplings, mobility, studies |
| `run_motion` | `study?`, `joints?`, `rows?` | Solver time, worst residual, driver effort range, and a table of joint values over time (degrees / model units) |
| `render_drawing` | `drawing?`, `sheet?`, `sheet_size?` | PNG image of a drawing sheet, so the agent can check it |
| `export` | `format` (step, stl, pdf, svg, png, gif), `path`, `drawing?`, `sheet_size?`, GIF options below | Paths written |
| `list_examples` / `get_example` | none / `name` | Bundled example models from `examples/` |

Supplying source to `build_and_validate` replaces the editor text. Omitting it checks the current build.
After a source change from this tool, `set_source`, `edit_source` or `set_params`, the engine fires `on_change`
and the app refreshes. Tool errors are returned as text the agent can act on (line, column, message).

### Checking a mechanism

After opening the hinge, call `build_and_validate` with
`{"study":"Swing","samples":241,"clearance":0,"preview":false}`.
The default is nine poses of the first study, or one static pose without a study.
The preview defaults to the as-built isometric view. A renderer failure leaves
the numerical report available with a `preview_error`. Source errors suppress
the last good model in this report. Check `quality.all_brep` for exact geometry
separately from `status`, which describes conflicts or failed checks.

After rejecting distant bounding boxes, the checker probes mesh points and an
interior grid, then refines the best sample using both solids' signed distance
fields. Negative `estimated_gap` indicates a sampled interior overlap. Its
magnitude is a local estimate, not a minimum translation distance. Contact
within 0.000001 mm is permitted at zero requested clearance. Positive clearance
applies to every pair, including washers and other intended contacts. The report
retains the worst sample per pair and lists up to 100 pairs. Check `incomplete`
for missing geometry or work limits (2 million pair checks or 12,000 nearby
pairs). Thin features or between-frame interference may be missed.

For a looping animation call `export` with
`{"format":"gif","path":"out/hinge.gif","study":"Swing","frames":60}`.
Optional `view`, `width` and `height` default to iso and 640 × 480. The default
frame budget is 48, capped by the solver frames, 240 and GIF timing resolution.
The renderer uses one camera for the entire motion and encodes each frame in memory.

## Files

Native format is the `.pmod` source text. `examples/*.pmod` are bundled into the engine with
`include_str!`.
