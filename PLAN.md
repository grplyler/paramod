# PLAN: paramod, an AI-native parametric CAD app (Rust, gpui, wgpu)
state: .hyper/ (limits + rigor live in .hyper/config)

Goal: desktop app with side panel, 3D view, bottom drawer and chat; models are written in the Pmod
language (compact, functional, AI-friendly), with user-tweakable params, good non-photoreal
rendering, STEP export, MCP, and architectural/mechanical drawing sheets like ~/code/backdrop/drawings.

## Contracts
- Workspace: `crates/pm-*`, one crate per thread. Toolchain pinned 1.100.0, edition 2024.
  Root `Cargo.toml` is lead-owned: private deps go in your own crate's `Cargo.toml`.
- **The contract is the code.** T0 wrote every crate's public signatures as stubs (`lib.rs`, marked
  `CONTRACT (T0)`). Fill in bodies; keep public signatures. Need a change: `NEED T<k>→lead: <what>`
  in the log, do not edit another crate.
- `pm-core`: shared types, lead-owned, read it first: `Shape`/`Profile` (the one geometry IR),
  `Scene`, `Part`, `Param`, `Mesh`/`PartMesh`, `Sketch`, `DrawingSpec`/`ViewGeom`, `Diagnostic`.
  f64 glam D-types in the IR, f32 in meshes. Z up, front view looks along +Y. IR angles in radians.
- Data flow: source → `pm_lang::eval` → `Scene` → per part `pm_brep::build`+`tessellate`, falling
  back to `pm_sdf::mesh` → `PartMesh` → `pm_render` (pixels), `pm_draft::project` → `pm_sheet`
  (SVG/PDF), `pm_brep::write_step`. `pm_engine::Engine` owns that pipeline; app, CLI, MCP and chat
  only talk to `Engine` and `pm_engine::tools`.
- Docs: `docs/lang.md` (language spec, also served to agents), `docs/engine.md` (pipeline + agent
  tool table). Listed in `reads:` where needed.
- Never panic across a crate boundary: return errors/diagnostics. Geometry code must not hang:
  bound iterations.
- Checks: `cargo check -p <crate>` and `cargo test -p <crate>` only (never `--workspace` while
  others build). Cargo locks `target/`; waiting on the lock is normal.
- Show your work: threads with visual output write a sample to `out/T<k>-*.{png,pdf,svg}` and look
  at it (Read the image) before calling it done. Plain, professional look; no photorealism.
- gpui is `gpui = "0.3.0"` + `gpui_platform = "0.3.0"` from zed-industries/gpui (crates.io). The
  API is new: read `~/.cargo/registry/src/index.crates.io-*/gpui-0.3.0/` and the examples in a
  clone of https://github.com/zed-industries/gpui (`crates/gpui/examples`) before writing UI code.
  `gpui-component` is not compatible (it targets a different gpui package): build widgets in-crate.

## Threads
archived: T0 · done · contracts (workspace, pm-core, stubs, docs) written by lead

## Phase 1 Kernel
gate: cargo test --workspace --exclude pm-app

### T1 lang · p:9 · m:sonnet · reads: lang · owns: crates/pm-lang/**, docs/lang.md, examples/bracket.pmod · deps: — · status: done
- [x] Lexer + parser with spans for all of docs/lang.md; errors recover per top-level item
- [x] Evaluator → `Scene`: params (with `value_span`), lets, fns, blocks, comprehensions, pipes, unit suffixes, all builtins (solids, profiles, transforms, patterns, soft ops, color/material)
- [x] `sketch {}` → `pm_core::Sketch` → `pm_solve::solve` → `Profile::Path` (works with the stub solver too; warn on dof > 0)
- [x] `drawing {}` → `DrawingSpec`; `set_param` rewrites the literal in place; diagnostics carry line/col
- [x] Write examples/bracket.pmod (the spec's example); keep docs/lang.md true to what you built
- [x] check: cargo test -p pm-lang

### T2 sdf · p:8 · m:opus · owns: crates/pm-sdf/** · deps: — · status: done
- [x] `distance` and `bounds` for every `Shape`/`Profile` variant (exact 2D profile distance incl. arcs; twist/taper extrude; fillet = inset then round; shell; blend)
- [x] `mesh`: adaptive octree + dual contouring with QEF so flat faces stay flat and edges stay sharp; watertight, CCW; bounded depth and time
- [x] Split vertices on creases for hard shading; fill `Mesh::edges` (creases > crease_deg, chained cleanly)
- [x] Tests: volume of box/sphere/cylinder/diff within 1%; no degenerate triangles; a 100 mm bracket meshes in well under 1 s in dev profile
- [x] check: cargo test -p pm-sdf

### T3 brep · p:8 · m:opus · owns: crates/pm-brep/** · deps: — · status: done
- [x] `build` with the `truck-*` crates: primitives, extrude/revolve of any `Profile` (lines + arcs, holes from 2D booleans), transforms, booleans via truck-shapeops; errors (catch_unwind + iteration caps), never hangs or panics
- [x] `tessellate`: mesh with hard normals + B-rep edges sampled into `Mesh::edges`
- [x] `write_step`: exact solids via truck-stepio; faceted B-rep for parts with no `Brep`; names, colours, unit
- [x] Tests: box-minus-cylinder builds, tessellates closed, and its STEP has valid header + entities; an SDF-only shape exports faceted
- [x] check: cargo test -p pm-brep

### T4 solve · p:5 · m:sonnet · owns: crates/pm-solve/** · deps: — · status: done
- [x] Residuals + analytic Jacobian for every `Constraint`; Levenberg-Marquardt with damping toward the initial guesses; index validation
- [x] `dof` from Jacobian rank; `Conflict` on inconsistent sets; iteration cap
- [x] Tests: rectangle, triangle with angle, tangent line-arc, under- and over-constrained cases
- [x] check: cargo test -p pm-solve

### T5 render · p:7 · m:sonnet · owns: crates/pm-render/** · deps: — · status: done
- [x] `Renderer` on wgpu 31 (own headless device, software fallback): offscreen MSAA target, RGBA readback, `encode_png`
- [x] Shading: three-light studio rig + hemisphere ambient, per-material response (metal, plastic, matte, glass, wood), soft shadow map onto a ground plane, SSAO, tone mapping; dark/light/transparent backdrops
- [x] Crisp feature edges from `Mesh::edges` (screen-space width, depth-biased), fading ground grid, selection/hover highlight, id buffer for `pick`
- [x] `Camera`: view/projection math (persp + ortho), finish `preset`, `pan`, `fit`
- [x] Render a hand-built multi-part scene to out/T5-*.png in both backdrops and look at them
- [x] check: cargo test -p pm-render

### T6 draft · p:6 · m:sonnet · owns: crates/pm-draft/** · deps: — · status: done
- [x] View frames for front/back/left/right/top/bottom/iso (third angle); project feature edges + silhouette edges
- [x] Hidden-line removal against the triangles (BVH or grid accelerated; split segments at crossings; classify visible/hidden); merge collinear pieces
- [x] Sections: cut meshes by the plane, stitch `cut_loops`, show what is behind the cut
- [x] Detect face-on circles/arcs from edge chains → `circles`; fill min/max
- [x] Tests on hand-built meshes (box with a hole): segment counts, hidden edges of the hole, section loops
- [x] check: cargo test -p pm-draft

### T7 sheet · p:6 · m:sonnet · owns: crates/pm-sheet/** · deps: — · status: done
- [x] Study ~/code/backdrop/drawings/pdfdraw.py and page 1-2 of backdrop_drawings.pdf: that is the quality bar (border, title block, view captions with scale, collision-aware dimension text, lint)
- [x] `layout`: arrange views (third-angle alignment for ortho views), choose a standard scale, line weights (visible heavy, hidden dashed thin, hatch, centre marks)
- [x] Auto dimensions: overall + step chains per view from `ViewGeom` extents/vertices, hole diameters from `circles`; text placed where it touches nothing, else reported in `Sheet::lint`
- [x] Styles: mechanical (arrows, mm, ⌀) and architectural (ticks, feet-inches fractions, elevation/plan captions); notes block; sheet index
- [x] `to_svg` and `to_pdf` (vector, embedded standard font text); write out/T7-*.pdf/svg from hand-built `ViewGeom`s in both styles and look at them
- [x] check: cargo test -p pm-sheet

## Phase 2 Interfaces
gate: cargo run -p pm-cli -- build examples/bracket.pmod --out out/gate && ls out/gate/bracket.step out/gate/bracket.pdf out/gate/bracket.png

### T8 engine · p:9 · m:sonnet · reads: engine · owns: crates/pm-engine/**, crates/pm-cli/** · deps: T1 T2 T3 T5 T6 T7 · status: done
- [x] Build pipeline per docs/engine.md (brep first, sdf fallback, panic/time guards, keep last good meshes), `summary` with volumes
- [x] `export`/`export_to` for step, stl, pdf, svg, png; default drawing when the model has none; `render_png`
- [x] `tools`: every tool in docs/engine.md with JSON schemas; errors as actionable text
- [x] `pm` CLI: `build <file> --out <dir> [--step --stl --pdf --svg --png]`, `check <file>`, `params <file>`, `mcp [file]` (stdio via pm-mcp)
- [x] check: cargo test -p pm-engine

### T9 mcp · p:4 · m:sonnet · reads: engine · owns: crates/pm-mcp/** · deps: — · status: done
- [x] `serve_stdio` and `serve_http` with `rmcp` (own tokio runtime inside the crate): list/call map 1:1 onto `pm_engine::tools`, images as MCP image content
- [x] Test with an in-process client against a fake tool call path (registry may still be empty: handle that)
- [x] check: cargo test -p pm-mcp

### T10 ai · p:4 · m:sonnet · reads: engine · owns: crates/pm-ai/** · deps: — · status: done
- [x] Load the `claude-api` skill first; follow it for model id, streaming and tool use
- [x] `ChatSession::send`: streaming Messages API agent loop over `pm_engine::tools` (blocking HTTP on the caller's thread, SSE parse, tool results incl. images, cancel flag, prompt caching of system + tools)
- [x] System prompt: role, workflow (read source, edit, check diagnostics, render to verify), plus `pm_lang::REFERENCE`
- [x] `AiConfig::load` (env, then ~/.config/paramod/settings.toml); tests with a canned SSE stream, no network
- [x] check: cargo test -p pm-ai

### T11 app-shell · p:7 · m:opus · reads: engine · owns: crates/pm-app/** except crates/pm-app/src/viewport/** · deps: — · status: done
- [x] Theme + small widget kit (button, icon button, tabs, splitter, slider, toggle, select, text input, multi-line code editor with line numbers, scroll list), dark professional look
- [x] Workspace: title/tool bar, left side panel (parts tree, params with sliders/toggles/selects bound to `Engine::set_param`), centre viewport slot, right chat panel, bottom drawer (tabs: Code, Problems, Drawings, Console), status bar; all panels resizable/collapsible
- [x] Document flow: open/save `.pmod`, edit code → debounce → rebuild on a background thread, diagnostics list jumps to line, `on_change` refresh when an agent edits
- [x] Chat panel on `pm_ai::ChatSession` (streamed text, tool activity chips, cancel, missing-key hint); start `pm_mcp::serve_http` and show its URL; export menu (STEP, STL, PDF, SVG, PNG)
- [x] `src/viewport/mod.rs`: placeholder `Viewport` view with the interface T12 will fill (set meshes, camera presets, selection callback)
- [x] check: cargo check -p pm-app

### T12 viewport · p:7 · m:sonnet · owns: crates/pm-app/src/viewport/** · deps: T5 T11 · status: done
- [x] gpui element that renders `pm_render` frames at device pixel size and paints them (`RenderImage` + `paint_image`, drop stale images); re-render only when camera, model or size changes, off the UI thread
- [x] Orbit / pan / zoom (mouse + trackpad), fit, view presets + ortho toggle, view cube or preset buttons, hover and click picking wired to the parts tree
- [x] Display toggles (edges, grid, shadows, AO, backdrop)
- [x] check: cargo check -p pm-app

## Phase 3 Finish
gate: cargo build --workspace && cargo test --workspace --exclude pm-app

### T13 examples · p:5 · m:sonnet · reads: lang, engine · owns: examples/**, README.md · deps: T8 · status: done
- [x] Six showcase models: mechanical (bracket, flanged bearing housing, filleted shelled enclosure with vents, gear or pulley) and architectural (panel wall like ~/code/backdrop, small pavilion), each with params and a `drawing` block
- [x] `pm build` each to out/examples/; look at every PNG and PDF; fix kernel bugs you hit in finished threads' crates (take a lock per WORKER.md) or log `NEED`
- [x] README: what it is, run, language tour, MCP setup for Claude Code
- [x] check: for f in examples/*.pmod; do cargo run -q -p pm-cli -- check "$f" || exit 1; done

### T16 draft-extents · p:7 · m:sonnet · owns: crates/pm-draft/** · deps: T8 · status: done
- [x] Bug: on `pm build examples/bracket.pmod` the Top view dimensions read 79.58 x 49.58 but the part is 80 x 50 (Front says 80). Rounded corners lose ~0.2 mm per side: view extents and the vertices dimensions snap to must include silhouette tangent extremes of curved faces (true extreme, not chord ends), in every view
- [x] Test: rounded-rect plate 80 x 50 r6 from the real pipeline (pm-lang + pm-brep dev-deps) has min/max exactly 80 x 50 within 1e-3 in top, front and right; a cylinder's front view is exactly its diameter wide
- [x] check: cargo test -p pm-draft

### T15 polish · p:6 · m:sonnet · owns: crates/pm-sheet/**, crates/pm-render/** · deps: T8 · status: done
- [x] Sheets, judged on `pm build examples/bracket.pmod` output next to ~/code/backdrop/drawings/backdrop_drawings.pdf: centre the view block in the free area and fill the sheet (pick the scale that fills best; add 1:1.5-style gaps only if standard, else rearrange views); no orphan dimension text outside its extension lines (see the stray "20"s on out/T7-mech.pdf top view); cutting-plane marker with arrows and letters on the parent view of each section; notes block sized to the sheet
- [x] Dense views (SDF-meshed parts): keep layout under ~2 s (spatial index for collision checks)
- [x] Render: ground grid subtler on the dark backdrop (thinner, lower contrast, major/minor lines); wood grain scaled to part size and toned down; re-render out/T5-*.png and look
- [x] check: cargo test -p pm-sheet && cargo test -p pm-render

### T17 drawings-2 · p:6 · m:sonnet · owns: crates/pm-sheet/**, crates/pm-draft/** · deps: T13 T15 T16 · status: done
- [x] Rebuild all six examples (`pm build examples/<n>.pmod --out out/T17`) and look at every sheet (`render_sheet_png` / the PDF) next to ~/code/backdrop/drawings/backdrop_drawings.pdf pages 1-2; list what looks wrong before changing code
- [x] Layout: use the whole sheet (views should not stack down the left with the right third empty: front/top/right in third-angle positions, iso top-right, sections placed beside or below), balanced margins
- [x] Dimensions: hole/feature positions on the view where the feature is seen face-on (not only in the section); de-crowd chains (drop sub-dimensions that do not fit, stagger tiers, no overlapping text or arrows); fix the stacked-dimension look on wall.pmod's plan; architectural sheets read like the backdrop ones (tick chains outside the outline, overall on the outer tier)
- [x] Rounded corners: detect corner arcs in pm-draft (without losing the tangent extreme points) and call out `R6` / `4x R6` once per size
- [x] No debug prints left in pm-draft; lint empty on all six examples
- [x] check: cargo test -p pm-sheet && cargo test -p pm-draft

### T18 exact-dims · p:6 · m:sonnet · owns: crates/pm-sheet/**, crates/pm-engine/src/export.rs · deps: T17 · status: done
- [x] Bug: T17's number snapping in crates/pm-sheet/src/fmt.rs rounds real dimensions (12.07 prints as 12) even for exact B-rep parts. A drawing must never misstate an exact dimension. Add `approx: bool` (default false) to `SheetMeta`; snap mesh noise only when it is true; otherwise print the true value at the style's precision (mm: up to 2 decimals, trailing zeros trimmed; architectural: nearest 1/16")
- [x] pm-engine `sheets()` sets `approx` when any part shown on that drawing was built by the SDF backend, and adds a note line "Dimensions approximate (meshed geometry)" on those sheets
- [x] Tests: a 12.07 x 30 exact box dimensions as 12.07; the six examples still have empty lint (crates/pm-sheet/tests/examples.rs)
- [x] check: cargo test -p pm-sheet && cargo test -p pm-engine

### T19 true-curves · p:6 · m:sonnet · owns: crates/pm-draft/** · deps: T18 · status: done
- [x] Bug: on exact B-rep parts, drawing values measured off tessellated curves are short by the chord sag: `pm build examples/housing.pmod` section bore reads 46.99 (source 47), gear shows 51.97 and 4.99. Find every place pm-draft measures off facets (section cut points where the plane crosses a mesh edge of a curved face, circle fits from chord vertices, extents) and correct to the true curve: use vertex normals / fitted circle (as src/extreme.rs does for silhouettes) to move cut points and fitted radii onto the real surface, so linework, `circles`, `cut_loops` and min/max agree with the model to 1e-3
- [x] Tests through the real pipeline (pm-lang + pm-brep): housing section bore is 47.000 +-1e-3; a plate with a D=10 hole gives circle radius 5.000 +-1e-3 in top view and a 10.000 wide gap in the section through it; existing tests still pass
- [x] Rebuild the six examples and confirm no x.99 / x.01 / x.97 values remain on B-rep sheets (grep the SVG text)
- [x] check: cargo test -p pm-draft && cargo test -p pm-sheet

### T14 app-qa · p:5 · m:sonnet · owns: crates/pm-app/** · deps: T9 T10 T12 T13 T15 T16 · status: done
- [x] Launch `paramod examples/bracket.pmod`; confirm it stays up, model shows, params move it, code edits rebuild, exports write files
- [x] Drawings tab shows the sheets (rasterised or vector) and stays in sync; examples menu
- [x] Fix layout/visual rough edges found; confirm the MCP URL answers `tools/list`
- [x] check: cargo build -p pm-app
