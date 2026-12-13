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
- **Motion.** `mechanism` blocks join assembly parts with revolute, slider, cylindrical, ball and
  fixed joints and gear couplings; `motion` blocks drive them. An exact constraint solver closes
  loops (slider-cranks, a V8's eight of them) to 1e-11, reports mobility, and plays in the viewport.
- **Simulation.** `kind dynamic` studies run on rapier3d: gravity, motors, loads that follow the
  crank angle, a speed-proportional `brake`, so an engine can spin itself up.
- **Section view.** A live cut through the 3D view (X, Y or Z, capped and hatched, still on while
  the mechanism plays), and the same cut in PNG export.
- **A V8 benchmark.** [`examples/v8.pmod`](examples/v8.pmod): 71 parts, a parametric 90 degree
  V8 with crank, cam, rods, pistons and 16 valves that runs, sections and rebuilds from six params.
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
./run.sh pm motion examples/v8.pmod --out out/v8 --study show --frames 48 --gif   # solve a study, render frames + GIF
./run.sh pm bench examples/v8.pmod                    # build, motion solve and render timings
./run.sh pm build examples/v8.pmod --out out --png --section x=-11.5,hatch   # PNG cut open (x=OFFSET, ,flip ,nocaps)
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

## Motion, simulation and section views

Joints and studies live in the same file as the geometry. This is a complete slider-crank (a
trimmed [`crates/pm-engine/tests/slider_crank.pmod`](crates/pm-engine/tests/slider_crank.pmod));
`pm check` passes it, and `pm motion` solves 25 frames at mobility 1 in about 1 ms with a loop
residual of 1e-10:

```
unit mm
param crank_r = 20 [10..30] "Crank radius"
param rod_len = 120 [80..200] "Connecting rod length"
param rpm     = 60 [1..600] "Crank speed"

let h    = sqrt(rod_len * rod_len - crank_r * crank_r)   // wrist height with the pin level
let tilt = asin(crank_r / rod_len)

let block  = comp("block", box(120, 40, 10) |> move(-60, -25, -50))
let crank  = comp("crank", (cyl(r = 30, h = 10) |> rot(90, 0, 0) |> move(0, 5, 0))
                         + (cyl(d = 10, h = 22) |> rot(90, 0, 0) |> move(crank_r, 11, 0)))
let rod    = comp("rod", box(10, 6, rod_len) |> move(-5, -3, 0) |> rot(0, -tilt, 0) |> move(crank_r, 0, 0))
let piston = comp("piston", cyl(d = 34, h = 35) |> move(0, 0, h - 10))
assembly "engine" = [block, crank, rod, piston]

mechanism "crank" = [
  ground("block"),
  revolute("main",  "block", "crank",  at = [0, 0, 0],       axis = [0, 1, 0]),
  revolute("pin",   "crank", "rod",    at = [crank_r, 0, 0], axis = [0, 1, 0]),
  revolute("wrist", "rod",   "piston", at = [0, 0, h],       axis = [0, 1, 0]),
  slider("bore",    "block", "piston", at = [0, 0, h],       axis = [0, 0, 1]),
]

motion "run" {
  duration 1
  fps 24
  drive "main" = 360 * rpm / 60 * t      // degrees, t in seconds
}
```

`at` and `axis` are ordinary expressions in world space at the as-built pose, so the joints follow
the params. A body is an instance name or an assembly path; parts named in no joint belong to the
ground. A **kinematic** study (the default) drives joints by expression of `t` and solves every
frame exactly; its frame at any time is reproducible, and it also gives mobility and the torque the
driver sees (inverse dynamics). A **dynamic** study hands the same joints to rapier3d:

```
motion "spin" {
  kind dynamic                           // rapier3d: gravity, masses from density, loads
  duration 2
  fps 200
  load "main" = if t < 0.2 then 2 else 0 // N·m starter torque for 0.2 s ...
  brake "main" = 0.05                    // ... then -0.05 N·m per rad/s of crank speed
}
```

(Appended to the model above, `pm check` passes and `pm motion --study spin` solves 401 frames in
about 0.3 s.) `load "bore 1" by "main" over 720 = gas(a)` makes a load follow a joint's value
instead of time, so a cylinder fires at its own crank angle however fast the crank turns.

In the app, a **Motion** tab in the bottom drawer holds the study selector, play, loop and speed,
a scrub bar, every joint's live value (drag a free joint's slider to pose the mechanism by hand) and
a plot of any joint value or driver effort. Playback moves the parts on the GPU without
re-meshing. The **Section** pill in the viewport adds the cut: axis X, Y or Z, an offset slider
over the model bounds, Flip, Caps and Hatch. Full rules: [`docs/motion.md`](docs/motion.md) and
[`docs/section.md`](docs/section.md).

![The V8 in the app: Motion tab, study show, crank at 275 degrees](docs/screenshots/app-v8-motion.png)

### The V8

[`examples/v8.pmod`](examples/v8.pmod) is the stress test: a parametric cross-plane V8 (bore 101.6,
stroke 88.4, firing order 1-8-4-3-6-5-7-2) as an assembly of a block, heads, a four-throw crank,
a gear-driven cam with sixteen lobes, eight rods, eight pistons, sixteen valves and the outside
(valve covers, intake, exhaust, timing cover, pulley). Six params (`bore`, `stroke`, `rod_len`,
`bank_angle`, `deck`, `rpm`) rebuild it; changing `stroke` rebuilds two definitions. Three studies:
`run` (kinematic, 720 degrees at `rpm`), `show` (the same cycle at 30 rpm, 5 degree frames, for
watching) and `spinup` (dynamic: a 0.1 s starter, then only the gas loads against a brake, and it
settles near 3100 rpm by itself). The cut below is `pm motion examples/v8.pmod --out out/v8 --study
show --frames 48 --gif --view right --section x=-11.5 --size 360x320`, a section through cylinder 1
(cylinder 2 is cut off-centre):

![Animated section through the V8: pistons moving in the bores, crank and cam turning](docs/screenshots/v8-section.gif)

| Rear quarter | Section at x = -11.5, cylinder 1 at top dead centre |
| --- | --- |
| <img src="docs/screenshots/v8-iso.png" alt="Render of the V8 from the rear quarter"> | <img src="docs/screenshots/v8-section.png" alt="Section through cylinder 1 of the V8 seen from the rear"> |

Measured on an Apple M1 Pro with other builds running (load average 18 to 24), release build:

| | |
| --- | --- |
| `pm bench examples/v8.pmod` build | 17.6 s, 71 parts, 537859 triangles, all exact B-rep |
| `run`: 41 frames, mobility 17 | 38 ms |
| `show`: 145 frames | 184 ms |
| `spinup`: 1501 frames, dynamic | 3.0 s |
| render, 960x720 iso PNG | 297 ms (includes renderer start-up) |

Details, interference checks and the net torque curve are in [`docs/v8.md`](docs/v8.md).

## Examples

All in [`examples/`](examples/); the app's **Examples** menu opens them, and `pm check` verifies them.

| | | |
| --- | --- | --- |
| <img src="docs/screenshots/render-bracket.png" alt="bracket"><br>**bracket**: perforated plate, parametric hole row, section view | <img src="docs/screenshots/render-housing.png" alt="housing"><br>**housing**: flanged bearing housing with bolt circle, stepped bore and radial port | <img src="docs/screenshots/render-enclosure.png" alt="enclosure"><br>**enclosure**: filleted, shelled case with vents, screw bosses and a lid (SDF kernel) |
| <img src="docs/screenshots/render-gear.png" alt="gear"><br>**gear**: spur gear from one computed polygon, lightening holes and keyway | <img src="docs/screenshots/render-wall.png" alt="wall"><br>**wall**: recessed-panel wall in inches, architectural sheet with feet-inches dimensions | <img src="docs/screenshots/render-pavilion.png" alt="pavilion"><br>**pavilion**: slab, columns and gabled roof in feet, plan and elevations |

Motion example: **v8** ([`examples/v8.pmod`](examples/v8.pmod)), described above.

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

### Navigating the 3D view

Blender style (Z up, turntable orbit): middle-drag orbits, Shift+middle-drag pans, Ctrl+middle-drag
and the wheel zoom toward the cursor, Alt+left-drag orbits. On a trackpad, two-finger scroll orbits,
Shift+scroll pans, pinch and Ctrl+scroll zoom. Click a part to select it; dragging on empty space
orbits too. With the viewport focused: 1/3/7 are Front/Right/Top (Ctrl for the opposite side), 5
toggles perspective and orthographic, 2/4/6/8 orbit in 15 degree steps, `.` frames the selection and
Home frames everything. The axis gizmo at the top right snaps to a view when you click a ball and
orbits when you drag it. All bindings: [docs/navigation.md](docs/navigation.md).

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
`describe_model`, `list_sketches`, `render_view` (takes `motion`, `time` and `section`), `list_mechanisms`,
`run_motion`, `render_drawing`, `export`, `list_examples`, `get_example`. The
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
- **The V8's valves are held shut in the dynamic study.** A `drive` follows time, not crank angle, and
  a `gear` coupling is linear, so a lift profile driven in a free-running study would be out of
  phase. `spinup` holds all 16 valves closed; the kinematic studies (`run`, `show`) lift them from
  the crank angle. Pushrods, lifters and rockers are not modelled, so the cam turns but nothing
  rides on it.
- **Mobility of the V8 is 17, not 1.** The crank train is 1; the 16 valve sliders are free joints
  that the studies drive. Holding the valves (as the test does) gives 1.
- **Collisions are effectively off for heavy parts.** The dynamic solver only collides parts under
  4000 triangles (convex decomposition of big meshes is too slow); every V8 moving part is larger,
  so `spinup` is joints, loads and inertia only. Interference was checked on the kinematic frames
  by vertex tests (0 inside) and clearance arithmetic, not by a mesh-to-mesh collision test.
- **The V8 block is the slow part of the build.** It takes about 11 to 15 s as exact B-rep on a
  loaded machine. Exact builds are capped at 60 s per part (`PARAMOD_BREP_TIMEOUT`, in seconds);
  past the cap a part warns and falls back to the SDF mesher (faceted, STEP not exact). The
  underlying boolean kernel is not fully repeatable, so the order of cuts in the model was chosen
  by measurement. `bank_angle` 60 and 120 build but the block falls back to SDF.
- **Section planes are axis aligned**, so a cut along a 45 degree bank is not possible; "through one
  cylinder" means a cut across the crank. Section renders from `pm build --png --section` use the
  iso view only; `pm motion --view right --section ...` gives a straight-on cut.
- **Dynamic joints are impulse joints**, so they open up a little under large loads (the
  V8 `spinup` stays within 0.02 mm at 16 substeps per frame); kinematic frames close to 1e-11.
- **Chat is not verified against the live Anthropic API.** It runs end to end against a local mock
  server in the app's self-test; no real-API session has been recorded. MCP over stdio was checked
  by hand with a JSON-RPC handshake and tool listing.
- **GUI automation is synthetic.** `./run.sh selftest` drives the real window with injected mouse,
  key and scroll events and screenshots only the paramod window; it is not a substitute for use on
  a real desk.
- No licence file yet, so no licence is granted for now.

## Roadmap

Round 2 (a Fusion-style sketch editor, a parameters manager, an assembly tree, a sheet size selector)
and round 3 (motion, simulation, section view, the V8) are in the build. Not planned yet: sketching
on a model face, and parts that ride on each other (the V8's cam turns but nothing follows it).

## Layout

`crates/` has the workspace crates above, `examples/` the models, `docs/` the language and engine
references plus screenshots (`docs/screenshots.html` is a gallery), `run.sh` the launcher.
