# paramod

**Parametric CAD where the model is a short text file, so you and an AI agent can both edit it.**

![paramod showing a flanged bearing housing with sliders, code editor and chat](docs/screenshots/app-housing.png)

You write a model in **Pmod**, a small functional language. Every number worth tweaking is a `param`
and gets a slider. Solids, constraint-solved sketches and drawing sheets all come from that one
file. The app shows it shaded in 3D next to the code, and a chat agent (or any MCP client, such as
Claude Code) edits the same file, renders it and reads the drawing sheets to check its own work.

## What it does

- **Text-first modelling.** Short, readable `.pmod` files; pipes (`|>`), list comprehensions and
  `fn` keep patterns like bolt circles to one line. Errors carry line and column, and the rest of
  the file still evaluates.
- **Params become UI.** `param bolts = 4 [3..8 step 1] "Bolt count"` is a stepper in the side panel;
  dragging it rewrites the source and rebuilds.
- **Two geometry kernels.** Extrusions, revolves and boolean cuts build an exact B-rep (via
  [truck](https://github.com/ricosjp/truck)). Fillets, shells, offsets and smooth blends use an SDF
  mesher, so anything is buildable, but only the B-rep route gives an exact STEP.
- **Constraint sketches.** Points, lines, arcs and circles with `horizontal`, `length`, `tangent`,
  `radius`... constraints, solved into a profile.
- **Drawing sheets.** Orthographic and iso views, sections with hatching, automatic dimensions,
  hole and radius callouts and a title block. Mechanical or architectural style, PDF or SVG.
- **Non-photoreal renderer.** wgpu shading with edges, ambient occlusion and shadows; light and
  dark themes; PNG export.
- **Agent-ready.** One tool registry is served over MCP (stdio or HTTP) and to the in-app chat.
- **Exports:** STEP, STL, PNG, PDF, SVG.

## Quick start

Requirements: [rustup](https://rustup.rs) (the pinned toolchain, 1.100.0, installs itself on the
first build) and macOS with Xcode command line tools. The first build compiles gpui and wgpu and
takes a few minutes.

```sh
./run.sh                                  # open the app on examples/bracket.pmod
./run.sh examples/housing.pmod            # open the app on a model
RELEASE=1 ./run.sh                        # optimized build, much smoother viewport
```

Headless, through the `pm` CLI (no window needed):

```sh
./run.sh pm check examples/gear.pmod                  # diagnostics + model summary, exit 1 on errors
./run.sh pm params examples/gear.pmod                 # list params
./run.sh pm build examples/gear.pmod --out out        # STEP + PDF + PNG (default set)
./run.sh pm build examples/gear.pmod --out out --stl --svg   # or pick formats: --step --stl --pdf --svg --png
```

Chat needs `ANTHROPIC_API_KEY` (or `api_key = "..."` in `~/.config/paramod/settings.toml`);
`PARAMOD_MODEL` picks the model. Without a key everything else still works.

## A tour of Pmod

This is [`examples/bracket.pmod`](examples/bracket.pmod) trimmed to its core. Full reference:
[`docs/lang.md`](docs/lang.md).

```
unit mm
param width = 80 [40..200] "Width"            // slider with range
param holes = 4 [2..12 step 1] "Hole count"    // integer stepper

let plate = rect(width, 50, r = 6) |> extrude(6)             // 2D profile -> solid
let hole  = cyl(d = 6, h = 8) |> move(0, 25, -1)
let row   = union([for i in 0..holes: hole |> move(lerp(10, width - 10, i / (holes - 1)), 0, 0)])

part "bracket" = (plate - row) |> color("#b8bec9") |> material("metal")   // - is difference

drawing "bracket" { sheet A3; view front; view top; view iso; section A y = 25 }
```

The one `drawing` line produces the sheet on the right. Change `width` or `holes` and the solid, the
dimensions and the section all follow.

| Render | Drawing sheet (`pm build ... --pdf`) |
| --- | --- |
| <img src="docs/screenshots/render-bracket.png" alt="Shaded render of the bracket"> | <img src="docs/screenshots/sheet-bracket.png" alt="Drawing sheet of the bracket with top, front, section and iso views"> |

Sketches are constraint-solved. The points are only initial guesses; the constraints decide the shape:

```
param width = 60 [30..120] "Width"
let plate = sketch {
  point a = [0, 0]; point b = [60, 2]; point c = [58, 30]; point d = [1, 31]   // initial guesses
  line ab = a b; line bc = b c; line cd = c d; line da = d a
  fix a
  horizontal ab; vertical bc; horizontal cd; vertical da
  length ab = width; length bc = 30
}
part "plate" = plate |> extrude(5)
```

More in the reference: `revolve`, `polar` / `linear` / `grid` patterns, `mirror`, `blend`, units
with suffixes (`2in`), `fn` definitions, `if` expressions, choice and bool params, and drawing
options (sheet sizes, scale, hidden lines, notes, architectural style).

### Assemblies

A `comp` is a named solid that can be placed many times; instances share one definition, so
changing it changes every copy. `asm` groups components into a sub-assembly that can itself be
placed, `import` brings in another model with its params overridden, and `on` seats one thing
against a side of another from bounding boxes:

```
import "parts/bolt.pmod" as bolt
let top  = comp("top", box(width, depth, 25) |> move(0, 0, height - 25))
let post = comp("leg", box(50, 50, height - 25))

assembly "table" = [
  top,
  post |> on(top, side = "bottom") |> grid(2, 2, 2 * dx, 2 * dy) |> move(-dx, -dy, 0),
  bolt(d = 6, len = 30) |> on(top, side = "top", offset = -30),   // sink the shank into the top
]
drawing "table" { view front; view iso }      // adds a parts list: item, name, quantity
```

Drawing an assembly shows every instance and a parts list; a drawing named after a sub-assembly
placed several times shows one copy. Sheets default to US Letter (landscape). Full rules are in
[`docs/lang.md`](docs/lang.md).

## Examples

All in [`examples/`](examples/); the app's **Examples** menu opens them, and `pm check` verifies them.

| | | |
| --- | --- | --- |
| <img src="docs/screenshots/render-bracket.png" alt="bracket"><br>**bracket**: perforated plate, parametric hole row, section view | <img src="docs/screenshots/render-housing.png" alt="housing"><br>**housing**: flanged bearing housing with bolt circle, stepped bore and radial port | <img src="docs/screenshots/render-enclosure.png" alt="enclosure"><br>**enclosure**: filleted, shelled case with vents, screw bosses and a lid (SDF kernel) |
| <img src="docs/screenshots/render-gear.png" alt="gear"><br>**gear**: spur gear from one computed polygon, lightening holes and keyway | <img src="docs/screenshots/render-wall.png" alt="wall"><br>**wall**: recessed-panel wall in inches, architectural sheet with feet-inches dimensions | <img src="docs/screenshots/render-pavilion.png" alt="pavilion"><br>**pavilion**: slab, columns and gabled roof in feet, plan and elevations |

Assembly and sketch examples (round 2):

- **table** ([`examples/table.pmod`](examples/table.pmod)): a top, four legs placed from one `comp` definition, and bolts brought in with `import "parts/bolt.pmod" as bolt` (`bolt(d = 6, len = 30)` overrides its params). `on(top, side = "bottom")` seats the legs under the top and params set the size and bolts per leg. Its drawing carries a parts list.
- **caster** ([`examples/caster.pmod`](examples/caster.pmod)): a swivel caster built once as an `asm(...)` of plate, stem, fork and wheel, then placed four times under a deck.
- **sketch_plate** ([`examples/sketch_plate.pmod`](examples/sketch_plate.pmod)): a plate with a hole and a gusset from two constraint-solved sketches, one on the XY plane and one on XZ, both driven by the same params.

Generated sheets (the housing in mechanical style, the pavilion and wall in architectural style):

<img src="docs/screenshots/sheet-housing.png" alt="Mechanical drawing sheet of the bearing housing" width="49%"> <img src="docs/screenshots/sheet-pavilion.png" alt="Architectural drawing sheet of the pavilion" width="49%">

## The app

Parts and params on the left, the 3D view in the middle, a drawer at the bottom (code, problems,
drawings, console) and the assistant on the right. Panels toggle from the toolbar. Drawings update
live and export to PDF or SVG; the chat edits the model through the same tools you can call over MCP.

![Drawings tab and chat in the app](docs/screenshots/app-drawings-chat.png)

## MCP: use it from Claude Code

While the app runs it serves MCP over HTTP; the status bar shows the URL (normally port 7878).
Claude Code then edits the model you have open, and you watch the viewport update:

```sh
claude mcp add --transport http paramod http://127.0.0.1:7878/mcp
```

Headless, over stdio, with no app (the CLI owns its own copy of the model):

```sh
claude mcp add paramod -- ./run.sh pm mcp examples/bracket.pmod
```

Run these from the repository root, or give `claude mcp add` an absolute path to `run.sh`.

Tools: `lang_reference`, `get_source`, `set_source`, `edit_source`, `list_params`, `set_params`,
`describe_model`, `render_view`, `render_drawing`, `export`, `list_examples`, `get_example`. The
agent reads the language reference, writes or patches source, gets diagnostics back, renders the
solid and the drawing sheets as images and fixes what it sees. Details in
[`docs/engine.md`](docs/engine.md).

### In-app chat

The right-hand panel is the same agent loop with the same tools, calling the Anthropic API directly.
Set `ANTHROPIC_API_KEY` (or `api_key` in `~/.config/paramod/settings.toml`) and restart. Try
"make the holes 6 mm" or "add a keyway to the gear and show a section".

## Architecture

One crate per concern. `pm_engine::Engine` owns the pipeline, and the app, CLI, MCP server and chat
only talk to it.

```mermaid
flowchart LR
  src["model.pmod"] --> lang["pm-lang<br>parse + eval"]
  solve["pm-solve<br>sketch constraints"] --> lang
  lang --> scene["Scene<br>(pm-core)"]
  scene --> brep["pm-brep<br>truck B-rep"]
  scene --> sdf["pm-sdf<br>SDF mesher"]
  brep -- "exact" --> mesh["PartMesh"]
  sdf -- "fallback" --> mesh
  brep --> step["STEP"]
  mesh --> render["pm-render<br>wgpu"] --> png["PNG / viewport"]
  mesh --> draft["pm-draft<br>projection, sections"] --> sheet["pm-sheet<br>layout, dims"] --> pdf["PDF / SVG"]
  engine(["pm-engine<br>Engine + agent tools"])
  engine --- scene
  app["pm-app<br>gpui desktop"] --> engine
  cli["pm-cli<br>pm"] --> engine
  mcp["pm-mcp<br>stdio + HTTP"] --> engine
  ai["pm-ai<br>chat agent"] --> engine
```

The engine caches one mesh per distinct shape, so a slider drag rebuilds only what changed, and it
keeps the last good meshes while the source has errors so the viewport never goes blank.

## Known limits

- **Tested on macOS only.** gpui and wgpu are cross-platform in principle, but nothing here has
  been built or run on Linux or Windows.
- **Exact STEP is conditional.** It needs the model to stay on the B-rep route: extruded profiles,
  revolves and through-face cuts. `fillet`, `shell`, `offset`, `blend`, and unions of solids that
  only share a face fall back to the SDF mesher and export a faceted STEP.
- **Drawings are generated, not hand-edited.** Views and dimensions are placed automatically. Some
  measurements on curved parts come from tessellated geometry, so a value can differ in the last
  digit from the true curve.
- **Chat is not verified against the live Anthropic API.** It runs end to end against a local mock
  server in the app's self-test; no real-API session has been recorded. MCP over stdio was checked
  by hand with a JSON-RPC handshake and tool listing.
- **GUI automation is synthetic.** `./run.sh selftest` drives the real window with injected mouse,
  key and scroll events and screenshots only the paramod window; it is not a substitute for use on
  a real desk.
- No licence file yet, so no licence is granted for now.

## Roadmap

Round 2 is **in progress** and not in the current build:

- **Sketch tools:** a Fusion-style in-app sketch editor (lines, rectangles, circles, arcs, construction
  geometry, dimensions that accept param expressions, constraint tools), sketches on the XY/XZ/YZ planes, and extrude/revolve tools that append
  code to the model.
- **Parameters manager:** add, rename and delete params from the app.
- **Assemblies:** the language side has shipped (see "Assemblies" above); the app's assembly tree (expand, hide, isolate) is in progress.
- **Sheet size:** Letter is now the default drawing sheet (`sheet A3` etc. in a drawing, or `pm build --sheet`); the in-app selector is in progress.

Not planned yet: sketching on a model face, and joints or motion between assembly parts.

## Layout

`crates/` has the workspace crates above, `examples/` the models, `docs/` the language and engine
references plus screenshots (`docs/screenshots.html` is a gallery), `run.sh` the launcher.
