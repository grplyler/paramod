# paramod

**Tiny parametric CAD where the model is a short text file, so you and an AI agent can both edit it.**

**[Download for Mac](https://github.com/grplyler/paramod/releases/latest)** (Apple Silicon)

![paramod showing a flanged bearing housing with sliders, code editor and chat](docs/screenshots/app-housing.png)

You or an AI writes a model in **Pmod**, a small functional language. Every number worth tweaking is a `param`
and gets a slider. Solids, constraint-solved sketches and drawing sheets all come from that one
file. The app shows it shaded in 3D next to the code, and a chat agent (or any MCP client, such as
Claude Code) edits the same file, renders it and reads the drawing sheets to check its own work.

## Why not just Blender?

Blender is great for maximum visual fidelity and features, but Paramod gives you MUCH faster iteration speed, 
much lower token usage, and instant parameterized adjustment without to make another chat/tool call.

PLUS you get automatic mechanical/engineering drawings that update automatically with your model.

## Why not Sculta?

Sculta was a key inspiration inspiration for this, but whereas sculta is for generalized mesh modeling, Paramod focus 
on cad style parametric modeling.

## Whats been done?


### Paramod is still in a beta/play-around state.

- [x] Core functional language based/b-rep modeling engine
- [x] High-speed SDF-based mesh generator
- [x] STEP and STL Export
- [x] Essential UI components (3D view, assembly, params, drawing)
- [x] Decent rendering visuals
- [x] Basic preview materials
- [x] Automatic Drawing generation
- [x] Basic Mechanical motion studies and simulations

### What still needs to be done

- [ ] Human manual editing features (right now its limited to mostly viewing)
- [ ] Custom dimensions in the drawing
- [ ] Multi-page drawings and adding drawing generation cues to the pmod language.
- [ ] Material Editing
- [ ] Graphics settings UI
- [ ] Support using Claude/ChatGPT subscription instead of API key (IMPORTANT!)

## Shoutouts

- The UI is built with the awesome (and newly release) [gpui](https://github.com/zed-industries/gpui) from Zed Industries! (Thanks guys! Rust needed this!)
- Development orchestrator: Much of the development was done with my lightweight Agent Orchestration [Hyperdo](https://github.com/grplyler/hyperdo)

## Screenshots

### Change a number, the model follows

Every `param` in the file gets a slider. Edit the code, drag a slider or ask the assistant.

![The housing in the app with sliders, code and a chat edit](docs/screenshots/app-light.png)

### Drawings make themselves

Views, sections, dimensions and title blocks, exported as PDF or SVG.

| Bearing housing | Pavilion |
| --- | --- |
| <img src="docs/screenshots/sheet-housing.png" alt="Mechanical drawing sheet of the bearing housing"> | <img src="docs/screenshots/sheet-pavilion.png" alt="Architectural drawing sheet of the pavilion"> |

![Drawings tab and chat in the app](docs/screenshots/app-drawings-chat.png)

### Things move

A parametric V8 with 71 parts: play it, scrub it, or cut it open while it runs.

![The V8 in the app with the Motion tab open](docs/screenshots/app-v8-motion.png)

| Cut open and running | Door hinge |
| --- | --- |
| <img src="docs/screenshots/v8-section.gif" alt="Animated section through the V8"> | <img src="docs/screenshots/door-hinge.gif" alt="Door hinge folding shut and opening again"> |

![Live section view through the V8](docs/screenshots/app-v8-section.png)

### Sketches and assemblies

| Constraint-solved sketches | Assembly tree |
| --- | --- |
| <img src="docs/screenshots/app-sketch-constrained.png" alt="Fully constrained sketch in the app"> | <img src="docs/screenshots/app-assembly-table.png" alt="Table assembly with one leg selected"> |

### Gallery

| | | |
| --- | --- | --- |
| <img src="docs/screenshots/render-housing.png" alt="Bearing housing"><br>Bearing housing | <img src="docs/screenshots/render-gear.png" alt="Spur gear"><br>Spur gear | <img src="docs/screenshots/render-enclosure.png" alt="Enclosure"><br>Enclosure |
| <img src="docs/screenshots/render-door-hinge.png" alt="Door hinge"><br>Door hinge | <img src="docs/screenshots/render-toddler-chair.png" alt="Toddler chair"><br>Toddler chair | <img src="docs/screenshots/render-table.png" alt="Table"><br>Table |
| <img src="docs/screenshots/render-caster.png" alt="Caster cart"><br>Caster cart | <img src="docs/screenshots/render-pavilion.png" alt="Pavilion"><br>Pavilion | <img src="docs/screenshots/v8-iso.png" alt="V8 engine"><br>V8 engine |

## What a model looks like

```
param width = 80 [40..200] "Width"
param holes = 4 [2..12 step 1] "Hole count"

let plate = rect(width, 50, r = 6) |> extrude(6)
let hole  = cyl(d = 6, h = 8) |> move(0, 25, -1)
let row   = union([for i in 0..holes: hole |> move(lerp(10, width - 10, i / (holes - 1)), 0, 0)])

part "bracket" = plate - row
drawing "bracket" { view front; view top; view iso }
```

<img src="docs/screenshots/render-bracket.png" alt="Render of the bracket" width="49%"> <img src="docs/screenshots/sheet-bracket.png" alt="Drawing sheet of the bracket" width="49%">

## Try it

[Download the Mac app](https://github.com/grplyler/paramod/releases/latest) (Apple Silicon). It isn't notarized, so the first time you open it, macOS will block it. Allow it in **System Settings > Privacy & Security > Open Anyway**.

To build it yourself, you need macOS, Xcode command line tools and [rustup](https://rustup.rs). The first build takes a few minutes.

```sh
RELEASE=1 ./run.sh examples/housing.pmod
```

To let Claude Code edit the model you have open:

```sh
claude mcp add --transport http paramod http://127.0.0.1:7878/mcp
```

For the in-app chat, set `ANTHROPIC_API_KEY`.

## Good to know

- Only tested on macOS.
- Fillets, shells and smooth blends export as faceted STEP; most other shapes export exactly.

The full list is in [known limits](docs/limits.md).

## Docs

[Pmod language](docs/lang.md) · [Motion](docs/motion.md) · [Section view](docs/section.md) · [Drawing editor](docs/drawing-editor.md) · [3D navigation](docs/navigation.md) · [Engine and MCP tools](docs/engine.md) · [Architecture](docs/architecture.md) · [The V8](docs/v8.md)

## Contributing

See the [contributing guide](CONTRIBUTING.md).

## License

[Apache License 2.0](LICENSE)
