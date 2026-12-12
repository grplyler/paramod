# Engine and agent tools

`pm_engine::Engine` is the only way anything reads or changes the model. The app, `pm` CLI, MCP
server and chat agent share one `SharedEngine = Arc<Mutex<Engine>>`. Signatures: `crates/pm-engine/src/lib.rs`.

## Build pipeline (inside `set_source`)

1. `pm_lang::eval(source)` gives a `Scene` (params, parts, drawing specs, diagnostics).
2. Per part: if `!shape.needs_sdf()`, try `pm_brep::build` then `tessellate` (catch panics, cap the
   time); on any failure, or for SDF-only trees, use `pm_sdf::mesh`. Record the `Backend`.
3. Keep the previous meshes when the new source has errors, so the viewport never goes blank.

Exports: STEP writes the exact B-rep where step 2 built one and a faceted solid otherwise. Drawings
run `pm_draft::project` per view, `pm_sheet::layout` per drawing, then `to_svg` / `to_pdf`. A model
with no `drawing` block gets a default sheet (front, top, right, iso). PNG uses `pm_render`.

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
| `describe_model` | none | `Summary` JSON: unit, bounds, parts (backend, size, volume), drawings |
| `render_view` | `view?` (front..iso), `width?`, `height?` | PNG image of the shaded model |
| `render_drawing` | `drawing?`, `sheet?` | PNG image of a drawing sheet, so the agent can check it |
| `export` | `format` (step, stl, pdf, svg, png), `path`, `drawing?` | Paths written |
| `list_examples` / `get_example` | none / `name` | Bundled example models from `examples/` |

Mutating tools: `set_source`, `edit_source`, `set_params`. After each, the engine fires `on_change`
and the app refreshes. Tool errors are returned as text the agent can act on (line, column, message).

## Files

Native format is the `.pmod` source text. `examples/*.pmod` are bundled into the engine with
`include_str!`.
