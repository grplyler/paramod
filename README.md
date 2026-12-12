# paramod

An AI-native parametric CAD app. Models are short text files written in **Pmod**, a small functional
language. Every number you want to tweak is a `param` with a slider; solids, sketches and drawing
sheets all come from the one file. The app shows a shaded 3D view, a code editor, a parts/params
panel, a drawings tab and a chat with an agent that edits the same model. Exports are STEP (exact
B-rep where the kernel can build one), STL, PNG, and PDF/SVG drawing sheets in mechanical or
architectural style.

Rust workspace: `pm-lang` (language), `pm-brep` (truck B-rep + STEP), `pm-sdf` (SDF mesher for fillets,
shells and anything B-rep cannot do), `pm-solve` (sketch constraints), `pm-render` (wgpu), `pm-draft`
and `pm-sheet` (drawings), `pm-engine` (the pipeline), `pm-mcp`, `pm-ai`, `pm-cli`, `pm-app` (gpui).

## Run

```sh
cargo run -p pm-app --release -- examples/bracket.pmod    # desktop app
cargo run -p pm-cli -- check examples/gear.pmod           # diagnostics + model summary
cargo run -p pm-cli -- build examples/gear.pmod --out out # STEP + PDF + PNG (add --stl --svg)
cargo run -p pm-cli -- params examples/gear.pmod          # list params
```

Chat needs `ANTHROPIC_API_KEY` (or `api_key` in `~/.config/paramod/settings.toml`); `PARAMOD_MODEL`
picks the model. Without a key everything else still works.

## Examples

| File | Shows |
| --- | --- |
| `bracket.pmod` | Perforated plate, parametric hole row, section view |
| `housing.pmod` | Flanged bearing housing: extruded flange with bolt circle, hub, stepped bore, radial port |
| `enclosure.pmod` | Filleted, shelled case with vent slots, screw bosses and a lid (SDF kernel) |
| `gear.pmod` | Spur gear from one computed polygon, lightening holes and keyway |
| `wall.pmod` | Recessed-panel wall in inches, architectural sheet with feet-inches dimensions |
| `pavilion.pmod` | Slab, columns and gabled roof in feet, plan and elevations |

## Language tour

Full reference: [`docs/lang.md`](docs/lang.md). A model is params, lets, parts and drawings.

```
unit mm
param width = 80 [40..200] "Width"            // slider with range
param holes = 4 [2..12 step 1] "Hole count"    // integer stepper

let plate = rect(width, 50, r = 6) |> extrude(6)             // 2D profile -> solid, pipes read top to bottom
let hole  = cyl(d = 6, h = 8) |> move(0, 25, -1)
let row   = union([for i in 0..holes: hole |> move(lerp(10, width - 10, i / (holes - 1)), 0, 0)])

part "bracket" = (plate - row) |> color("#b8bec9") |> material("metal")   // - is difference, + union, & intersection

drawing "bracket" { sheet A3; view front; view top; view iso; section A y = 25 }
```

- Solids: `box cyl cone sphere torus extrude revolve`. Profiles: `rect circle slot ngon polygon sketch {}`.
- Transforms and patterns: `move rot scale mirror linear polar grid`. Soft ops: `fillet shell offset blend`.
- A `sketch { ... }` declares points, lines, arcs and constraints; the solver turns it into a profile.
- A drawing is named after the part it shows. A part with no matching drawing gets a default sheet.
- Tip for exact STEP: build with extruded profiles and through-face cuts. Unions of solids that only
  share a face, and `fillet`/`shell`, fall back to the SDF mesher (faceted STEP).

## MCP (Claude Code and other agents)

The app serves MCP over HTTP while it runs (the status bar shows the URL, normally port 7878):

```sh
claude mcp add --transport http paramod http://127.0.0.1:7878/mcp
```

Headless, over stdio, with no app:

```sh
claude mcp add paramod -- cargo run -q -p pm-cli -- mcp examples/bracket.pmod
```

Tools: `lang_reference`, `get_source`, `set_source`, `edit_source`, `list_params`, `set_params`,
`describe_model`, `render_view`, `render_drawing`, `export`, `list_examples`, `get_example`
(see [`docs/engine.md`](docs/engine.md)). The agent can edit the model, render it, and look at the
drawing sheets to check its own work.
