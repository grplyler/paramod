# Engine and agent tools

`pm_engine::Engine` is the only way anything reads or changes the model. The app, `pm` CLI, MCP
server and chat agent share one `SharedEngine = Arc<Mutex<Engine>>`. Signatures: `crates/pm-engine/src/lib.rs`.

## Build pipeline (inside `set_source`)

1. `pm_lang::eval_at(source, dir)` (`dir` = the file's directory, for `import`) gives a `Scene`
   (params, parts, drawing specs, diagnostics).
2. Per part, peel the outer `Transform`s off its shape: the rest is its *definition*, keyed by its
   exact contents. Each distinct definition is built once: if `!shape.needs_sdf()`, try
   `pm_brep::build` then `tessellate` (catch panics, cap the time); on any failure, or for SDF-only
   trees, use `pm_sdf::mesh`. Record the `Backend`. Each instance's `PartMesh` is the definition
   mesh moved by its placement, so 100 instances of one component cost one mesh. The cache lives
   across rebuilds (entries unused for 8 builds are dropped), so a param change rebuilds only the
   definitions whose shape changed; moving instances rebuilds nothing. `Engine::mesh_builds()`
   counts definitions built.
3. Keep the previous meshes when the new source has errors, so the viewport never goes blank.

`Engine::tree()` returns the assembly tree (`TreeNode`: assemblies with children, instances with
their part index into `meshes()`), built from each part's `path`. `summary()` carries it, and each
`PartSummary` has `path` and `def`.

Exports: STEP writes the exact B-rep where step 2 built one and a faceted solid otherwise; an
instance in an assembly is named by its path (`table/leg 1`). Drawings run `pm_draft::project` per
view, `pm_sheet::layout` per drawing, then `to_svg` / `to_pdf`. A model with no `drawing` block gets
a default sheet (front, top, right, iso). PNG uses `pm_render`.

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
| `describe_model` | none | `Summary` JSON: unit, bounds, parts (path, def, backend, size, volume), drawings; with assemblies, the tree as indented text |
| `list_sketches` | none | Every sketch as an editable `SketchDoc` JSON (plane, entities, constraints with expressions and values, solver result) |
| `render_view` | `view?` (front..iso), `width?`, `height?` | PNG image of the shaded model |
| `render_drawing` | `drawing?`, `sheet?`, `sheet_size?` | PNG image of a drawing sheet, so the agent can check it |
| `export` | `format` (step, stl, pdf, svg, png), `path`, `drawing?`, `sheet_size?` | Paths written |
| `list_examples` / `get_example` | none / `name` | Bundled example models from `examples/` |

Mutating tools: `set_source`, `edit_source`, `set_params`. After each, the engine fires `on_change`
and the app refreshes. Tool errors are returned as text the agent can act on (line, column, message).

## Files

Native format is the `.pmod` source text. `examples/*.pmod` are bundled into the engine with
`include_str!`.
