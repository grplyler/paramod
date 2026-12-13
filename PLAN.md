# PLAN: paramod, an AI-native parametric CAD app (Rust, gpui, wgpu)

Round 2 goal: human-editable sketches with Fusion-style sketch and design tools, a parameters manager, and assemblies of placed components. Simple and fully parametric.
state: .hyper/ (limits + rigor live in .hyper/config)

Goal: desktop app with side panel, 3D view, bottom drawer and chat; models are written in the Pmod
language (compact, functional, AI-friendly), with user-tweakable params, good non-photoreal
rendering, STEP export, MCP, and architectural/mechanical drawing sheets like ~/code/backdrop/drawings.

## Hand-off (2026-12-13)
All work is halted; no worker is running. `main` is pushed to the private remote `origin`.
Checks at hand-off: `cargo build --workspace && cargo test --workspace` passes, 230 tests, 0 failed. The app self-test (`./run.sh selftest`, opens a window, several minutes) was NOT re-run
after T45's last edits.

Open threads, in order:
1. **T45 theme-foundation** (todo, one step left): run `./run.sh selftest`, then
   `PM_SELFTEST_THEME=light ./run.sh selftest`, then `RELEASE=1 PM_SELFTEST_ONLY=v8 ./run.sh selftest`;
   fix failures by moving pixel clicks to probe names (see docs/ui.md "Implementation notes").
   Unrun edits: the `controls` and `paramsui` sections now click by probe name. Last full run
   before those edits: 172 passed, 9 failed (all pixel clicks, since moved to probes).
2. **T46 polish-shell** and **T47 polish-canvas** (todo, may run side by side; both edit
   `workspace/selftest.rs` and `widgets.rs`, so coordinate), then **T48 ui-qa**.
3. **T28 examples-2** (blocked): `examples/{table,caster,sketch_plate}.pmod` pass `pm check` and
   open in the app, but `pm build <file> --out out/T28` and a look at the renders and sheets was
   never done (the command was denied to the worker and the user has not approved it). The Phase 6
   gate waits on it.

Known limits and follow-ups (not threads): valves are held shut in the V8 `spinup` study (drives
cannot follow a joint value); a timed-out B-rep build leaves its thread running; truck booleans are
partly non-repeatable; STEP output of placed instances changed size after T44 and was not opened in
a CAD tool; navigation was tested with synthetic input only; only macOS has been run; the chat was
never run against the live API; the screenshot gallery (docs/screenshots.html) shows the UI before
T45.

Where things are: specs in `docs/*.md` (lang, engine, motion, section, sketch-ui, navigation, ui,
v8); run with `./run.sh`; `.hyper/` (git-ignored) holds the workers' log (`.hyper/log.md`) and check
logs; worker rules referenced below are in `~/.claude/hyperdo/WORKER.md` and are optional for a
different tool.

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
- Round 2 contracts (T20, in code): `pm_core::sketch_doc` (`SketchDoc`), `Part::path`/`def`
  (an assembly instance is a `Part` whose shape is `Transform(placement, definition)`),
  `pm_lang::{eval_at, sketches, write_sketch, solve_doc, add_param, rename_param, remove_param}`,
  `Engine::{sketches, update_sketch, add_param, rename_param, remove_param, append_code}`,
  `pm_sheet::BomRow` + `SheetMeta::bom`, `pm-app/src/sketch/mod.rs` (`SketchEditor`, `SketchEvent`).
  Specs: `docs/lang.md` "v1 additions" (reads: lang) and `docs/sketch-ui.md` (reads: sketch-ui).
- Round 3 contracts (T32, in code): `pm_core::motion` (`Mechanism`, `Joint`, `MotionStudy`,
  `MotionFrame`, `MassProps`), `Scene::{mechanisms, motions, densities}`, crate stubs `pm-motion`
  (kinematics, ours) and `pm-sim` (dynamics, rapier3d). Specs: `docs/motion.md` (reads: motion),
  `docs/section.md` (reads: section).
- UI system (round 4): `docs/ui.md` (reads: ui) is the source of truth for colour tokens in both themes, type, metrics, the control vocabulary, icons and layout. No colour is named outside `crates/pm-app/src/theme.rs`.
- Git: remote `origin` is the private GitHub repo; only the lead pushes. Commit your thread's files when your check passes
  (`git add` only your owned paths; never `git add -A`); do not push.

## Threads
archived: T0 T1 T2 T3 T4 T5 T6 T7 T8 T9 T10 T11 T12 T13 T14 T15 T16 T17 T18 T19 T20 · done · .hyper/archive/plan-core.md (T20 = round 2 contracts, by lead)

## Phase 4 Language and engine
gate: cargo test --workspace --exclude pm-app

### T21 lang-sketch · p:9 · m:sonnet · reads: lang, sketch-ui · owns: crates/pm-lang/** · deps: — · status: done
- [ ] `sketch on <plane> offset <expr> { }`, `construction` entities, `extrude(.., sym)`; a placed sketch extrudes/revolves from its plane (docs/lang.md "v1 additions")
- [ ] `sketches(source)`: every `let x = sketch {}` as a `SketchDoc` with names, guesses, constraint `expr` source + evaluated `value`, and `solved` (points, radii, dof, converged, closed, message)
- [ ] `write_sketch`: print a doc back in place (stable formatting, guesses written to 3 decimals, expressions kept verbatim) or append a new `let`; round trip `sketches` → `write_sketch` → `sketches` is identical
- [ ] `solve_doc` (in-memory solve from guesses + values, well under 5 ms for 50 entities), `add_param`, `rename_param`, `remove_param`
- [ ] Fold the sketch parts of "v1 additions" into the main sections of docs/lang.md
- [x] check: cargo test -p pm-lang

### T22 lang-assembly · p:8 · m:sonnet · reads: lang · owns: crates/pm-lang/** · deps: T21 · status: done
- [x] `comp`, `asm`, top-level `assembly`, transforms and patterns on components (instances, shared definition), instance naming, `Part::path`/`def`
- [x] `import "file" as name` with param overrides via `eval_at` (cycle and missing-file errors as diagnostics), `bbox`, `on`
- [x] A `drawing` named after an assembly or component resolves (record what the engine needs in `DrawingSpec.name`; no pm-core change)
- [x] Tests: 4 legs share one definition; nested asm paths; import override; `on` stacks exactly; changing one param moves every dependent instance
- [x] Fold "Components and assemblies" into the main sections of docs/lang.md
- [x] check: cargo test -p pm-lang

### T23 engine-assembly · p:8 · m:sonnet · reads: engine, lang · owns: crates/pm-engine/**, crates/pm-cli/** · deps: — · status: done
- [x] Mesh cache keyed by the definition (peel a part's outer `Transform`, hash the inner shape): build B-rep/SDF once per definition, transform the mesh per instance, reuse across rebuilds so a param change only rebuilds definitions that changed
- [x] Use `pm_lang::eval_at` with the file's directory; `Summary` parts carry `path`, `def`; add `Engine::tree()` (assembly tree with instance indices) for the UI
- [x] Exports: STEP names instances by path; drawings named after an assembly show all its instances and fill `SheetMeta::bom` (grouped by def + inner shape); named after a component show one definition
- [x] Agent tools: `describe_model` shows the tree; add `list_sketches` (docs as JSON) and keep docs/engine.md in step
- [x] Tests with hand-built scenes (do not wait for T22): 100 instances of one definition mesh once; a param change that leaves a definition untouched reuses its mesh
- [x] check: cargo test -p pm-engine

## Phase 5 App
gate: cargo build --workspace && cargo test -p pm-app

### T24 sketch-canvas · p:8 · m:opus · reads: sketch-ui · owns: crates/pm-app/src/sketch/** · deps: T21 · status: done
- [x] `SketchEditor` per docs/sketch-ui.md, keeping the public interface in `sketch/mod.rs`: painted canvas (grid, axes, entities, points, colours by solve state), pan/zoom/fit
- [x] Tools: Select (click, shift, box, drag with live `solve_doc`, delete), Line, Rectangle, Circle, Arc, Point, Construction toggle; snapping and inference with glyphs; generated names
- [x] Emit `SketchEvent::Changed` on every committed edit and `Finished`; sketch toolbar with shortcut keys and the status line
- [x] Unit tests for hit testing, snapping and each tool's doc edits (pure functions, no window)
- [x] check: cargo test -p pm-app sketch

### T25 sketch-constraints · p:7 · m:sonnet · reads: sketch-ui · owns: crates/pm-app/src/sketch/** · deps: T24 · status: done
- [ ] Constraint tools (Coincident, Horizontal, Vertical, Parallel, Perpendicular, Tangent, Equal, Midpoint, Fix) enabled by selection; constraint glyphs, selectable and deletable
- [ ] Dimension tool: length, distance, radius, angle; dimension graphics with witness lines and text placed clear of geometry; inline expression field with param-name completion; double-click to edit; bad expressions rejected with the engine's message
- [ ] Unit tests: each constraint/dimension edit on a doc; selection-to-constraint applicability
- [ ] check: cargo test -p pm-app sketch

### T26 workspace-tools · p:7 · m:sonnet · reads: sketch-ui, engine · owns: crates/pm-app/** except crates/pm-app/src/sketch/** · deps: T23 · status: done
- [x] Sketch mode in the workspace: Sketches list in the side panel, Create menu (New sketch with plane + offset, Extrude, Revolve dialogs that append code per docs/sketch-ui.md), swap viewport for `SketchEditor`, route `Changed` → `Engine::update_sketch` → `set_doc`, `Finished` → back to 3D
- [x] Parameters manager: add, rename, delete, with the engine's refusal messages shown inline
- [x] Parts tree from `Engine::tree()`: expand/collapse, eye toggle, alt-click isolate (filter meshes before `Viewport::set_meshes`), selection synced both ways
- [x] check: cargo check -p pm-app

### T27 bom · p:5 · m:sonnet · owns: crates/pm-sheet/** · deps: — · status: done
- [x] Parts-list table from `SheetMeta::bom` above the title block (item, name, qty, material, size), registered as a keep-out for view layout; item balloons on the iso view when it fits; nothing drawn for 0-1 rows
- [x] Tests + out/T27-bom.pdf looked at


### T30 sheet-size · p:5 · m:sonnet · owns: crates/pm-sheet/**, crates/pm-core/src/draft.rs (the `SheetSize` default only) · shares: crates/pm-engine/src/export.rs, crates/pm-engine/src/lib.rs, crates/pm-cli/src/main.rs, crates/pm-lang (default sheet only), docs/lang.md · deps: T23 T27 T22 · status: done
- [x] Default sheet is Letter, 8.5 x 11 in landscape (`SheetSize` default, the language's default for a `drawing` without `sheet`, the engine's default drawing). A `sheet` line in a drawing block still wins; examples that name a sheet keep it
- [x] Let the user set it: `Engine::set_default_sheet(SheetSize)` / `default_sheet()` (applies to drawings with no `sheet` line), `pm build --sheet <name>`, and `export`/`render_drawing` agent tools take an optional `sheet`
- [x] Scale type with the sheet: one scale factor from the sheet's short side drives every text size, arrow/tick size, line weight, title block and notes/parts-list size, so Letter is comfortably readable when printed at 100% (dimension text about 2.5 mm) and ArchD is proportionally larger; no hard-coded sizes left
- [x] Engine fix (export.rs): a drawing named after a sub-assembly that is placed several times ("caster", whose instances are "caster 1", "caster 2") must resolve to one copy of it, matching the base name without the instance number; today it falls back to drawing everything
- [x] Build bracket and wall at Letter, A3 and ArchD to out/T30/, look at each; lint stays empty on all examples
- [x] check: cargo test -p pm-sheet

### T31 readme · p:5 · m:sonnet · reads: lang, engine, sketch-ui · owns: README.md, docs/readme/** · deps: — · status: done
- [x] Rewrite README.md to a standard a stranger would star: one-line pitch, hero screenshot (docs/screenshots/app-housing.png), what it does in a short feature list, quick start (`./run.sh`, `./run.sh pm build ...`), a Pmod language tour with a real example and its render + drawing side by side, example gallery (images from docs/screenshots/), MCP setup for Claude Code (stdio and the app's HTTP URL) and the in-app chat, architecture (one mermaid diagram of the crates and data flow), known limits, roadmap (round 2: sketch tools, parameters manager, assemblies, marked in progress)
- [x] Every command and code block must be real: run each command, and `pm check` each Pmod snippet, before it goes in. Use relative image paths that render on GitHub. State limits honestly (macOS-only testing, exact-kernel limits, chat untested against the live API). No badges for things that do not exist, no licence claim (there is no LICENSE file yet)
- [x] Commit README.md (and docs/readme/** if you add images). Do not push: the lead creates the private GitHub repo and pushes
- [ ] check: for f in $(grep -o 'docs/[A-Za-z0-9_./-]*\.png' README.md | sort -u); do test -f "$f" || { echo "missing $f"; exit 1; }; done

## Phase 6 Finish
gate: cargo build --workspace && cargo test --workspace --exclude pm-app && for f in examples/*.pmod; do cargo run -q -p pm-cli -- check "$f" || exit 1; done

### T28 examples-2 · p:5 · m:sonnet · reads: lang · owns: examples/**, README.md · deps: T22 T23 T27 T31 · status: blocked:pm build (png/pdf/step) was denied by the permission classifier; pictures unreviewed
- [x] `examples/table.pmod` (assembly: top, 4 legs, bolts from `examples/parts/bolt.pmod` via import, params for size and bolt count), `examples/caster.pmod` (nested sub-assembly placed 4 times), `examples/sketch_plate.pmod` (two constrained sketches on different planes driven by shared params)
- [ ] Build each (png, pdf, step), look at every picture and sheet (parts list present on assemblies); fix or log `NEED` for what is wrong
- [x] README (written by T31; keep its structure and tone): add the new examples to the gallery and update the assemblies/imports sections to match what shipped
- [x] check: for f in examples/*.pmod; do cargo run -q -p pm-cli -- check "$f" || exit 1; done

### T29 app-qa-2 · p:8 · m:sonnet · reads: sketch-ui · owns: crates/pm-app/**, docs/screenshots.html, docs/screenshots/** · deps: T25 T26 T30 · status: done
- [x] Extend `--selftest` to drive for real: new sketch, draw a rectangle and a circle, constrain and dimension them with a param expression until fully constrained, finish, extrude as a new part, change the param and see the part follow; parameters add/rename/delete; assembly tree expand, hide, isolate, select
- [x] Fix what it finds; say plainly which steps were seen working and which were not
- [x] Drawings tab: sheet-size selector (Letter default, A4, A3, A2, A1, Tabloid, ArchC, ArchD) bound to `Engine::set_default_sheet`, remembered in ~/.config/paramod/settings.toml
- [x] Add sketch-mode and assembly screenshots (window only) to docs/screenshots.html and docs/screenshots/
- [x] From T26's report: re-run the full selftest and fix what fails, including `export svg` writing 0 bytes; drive the live sketch loop (edit in the canvas → source updates → model rebuilds) and confirm Extrude with Join changes the mesh, not only the source; fix `sketch_drag_moves_free_geometry_and_respects_constraints` if it still fails
- [x] From T25's report: call `SketchEditor::set_param_values` after every rebuild (workspace/tools.rs calls `set_params`, so typed expressions evaluate with every param as 1); drive the Dimension tool and a double-click dimension edit with real mouse input
- [x] check: cargo build -p pm-app && cargo test -p pm-app

## Phase 7 Motion kernel
gate: cargo test --workspace --exclude pm-app

### T33 lang-motion · p:6 · m:sonnet · reads: lang, motion · owns: crates/pm-lang/**, docs/lang.md · deps: T22 · status: done
- [x] `mechanism "name" = [...]` with `ground`, `fixed`, `revolute`, `slider`, `cylindrical`, `ball`, `gear`; body names resolve to instances or assembly paths; errors as diagnostics
- [x] `motion "name" { }` with `duration`, `fps`, `drive`, `load`, `kind`, `gravity`; expressions in `t` sampled per frame; `density(solid, d)` and material defaults into `Scene::densities`
- [x] Tests: slider-crank and a for-comprehension of 8 cylinders produce the right bodies, joints and samples; param change moves joint origins
- [x] Fix: a drawing named after a sub-assembly placed several times (`"caster"` for instances `caster 1..4`) still gets the "matches no part" warning; match the base name as the engine now does
- [x] Document it in docs/lang.md
- [x] check: cargo test -p pm-lang

### T34 motion-solver · p:6 · m:opus · reads: motion · owns: crates/pm-motion/** · deps: — · status: done
- [x] Constraint equations and analytic Jacobians for every joint kind and coupling on rigid-body poses (stable rotation parametrisation); Newton/LM with the previous frame as the start so branches do not flip
- [x] `mobility`, `solve`, `run` (clear `Unreachable` / `Overconstrained` errors), `driver_efforts` by virtual power with inertia, gravity and loads
- [x] Tests: slider-crank piston position against the closed-form formula to 1e-9 over a full turn; four-bar; 8-cylinder crank at 60 fps for 2 s solves in well under 100 ms total in release and closes every loop to 1e-9; coupled camshaft turns at half speed; effort of a pendulum driver matches the textbook value
- [x] check: cargo test -p pm-motion

### T35 render-section · p:6 · m:sonnet · reads: section · owns: crates/pm-render/** · shares: crates/pm-engine/src/lib.rs, crates/pm-app/src/viewport/mod.rs (only to keep `RenderOptions` construction compiling) · deps: — · status: done
- [x] `SectionPlane` in `RenderOptions` with clipping, per-part caps, hatch and cut outline per docs/section.md
- [x] `Renderer::set_part_transforms` applied to faces, edges, shadows, picking and caps
- [x] Render a multi-part scene cut on X, Y and Z, with and without hatch, and with one part moved by a transform, to out/T35-*.png; look at each
- [x] check: cargo test -p pm-render

### T36 sim · p:5 · m:sonnet · reads: motion · owns: crates/pm-sim/** · deps: — · status: done
- [x] `simulate` on rapier3d: bodies with the given mass properties, convex-decomposed or trimesh colliders from the meshes, joints mapped to rapier joints, drivers as motors, loads as forces, gravity, unit scaling; frames in model units
- [x] Guard against blow-ups (`Unstable`), deterministic output for the same input
- [x] Tests: free fall matches g·t²/2; a pendulum's period within 2%; a box resting on a ground box stays put; a motor-driven slider-crank keeps its loop closed within 0.5 mm
- [x] check: cargo test -p pm-sim

## Phase 8 Motion in the product
gate: cargo build --workspace && cargo test --workspace --exclude pm-app

### T37 engine-motion · p:6 · m:sonnet · reads: motion, section, engine · owns: crates/pm-engine/**, crates/pm-cli/** · deps: T33 T34 T35 T36 · status: done
- [x] Wire docs/motion.md "Engine API": part-to-body map, mass properties, `run_motion` (pm-motion for kinematic, pm-sim for dynamic) cached per revision, `pose`, per-part transforms
- [x] `render_png` variants with motion time and section plane; agent tools `list_mechanisms`, `run_motion`, extended `render_view`; docs/engine.md in step
- [x] CLI `pm motion` (frames, optional GIF), `pm bench`, `pm build --section`
- [x] check: cargo test -p pm-engine

### T38 app-motion · p:6 · m:sonnet · reads: motion, section · owns: crates/pm-app/** · deps: T37 T29 · status: done
- [x] Motion tab per docs/motion.md (study selector, play/pause/loop/speed, scrub bar, joint list with drag-to-pose, plot); playback pushes per-part transforms to the viewport at display rate without re-meshing
- [x] Section controls in the viewport overlay per docs/section.md, live while dragging and during playback
- [x] Extend `--selftest`: play a study, scrub, drag a joint, toggle the section on each axis; window-only screenshots
- [x] From earlier reports: cap the Parts tree's height (it pushes Sketches and Parameters off-screen on the table and cart); skip the duplicate last frame when looping; drag-to-pose drives the crank-type joints via `pose_from` with the previous frame as the guess; check that section hatch direction really alternates between neighbouring parts
- [x] check: cargo build -p pm-app && cargo test -p pm-app

## Phase 9 V8 benchmark
gate: cargo run -q --release -p pm-cli -- bench examples/v8.pmod

### T39 v8 · p:6 · m:opus · reads: lang, motion · owns: examples/v8.pmod, examples/v8/**, docs/v8.md, crates/pm-engine/tests/v8.rs · deps: T37 · status: done
- [x] `examples/v8.pmod`: a parametric 90 degree cross-plane V8 as an assembly (block with eight bores, crankshaft with four throws and counterweights, eight rods, eight pistons with pins, camshaft with lobes, sixteen valves, flywheel), params for bore, stroke, rod length, bank angle, deck height, rpm; shared definitions so it meshes once per component
- [x] Mechanism: main, pin, wrist and bore joints for all eight cylinders, cam geared 2:1 to the crank, valve lift driven from cam angle; motion study "run" at `rpm` with a firing-order gas-pressure load on each piston, plus a dynamic study that spins up from the loads
- [x] Test (crates/pm-engine/tests/v8.rs): mobility is 1; every piston's travel equals the stroke and matches the slider-crank formula; TDC order follows the firing order; no loop residual above 1e-6; changing `stroke` moves every piston's travel
- [x] Benchmark in docs/v8.md with real numbers from `pm bench` (build, meshes per definition, kinematic solve per frame, dynamic step, render with and without section), a section render through one bank, and the net torque curve from `driver_efforts`
- [x] check: cargo test -p pm-engine --test v8

### T41 v8-selfrun · p:6 · m:opus · reads: lang, motion · owns: crates/pm-lang/**, crates/pm-motion/**, crates/pm-sim/**, crates/pm-engine/**, crates/pm-cli/**, examples/v8.pmod, examples/v8/**, docs/v8.md, docs/lang.md, docs/motion.md, docs/engine.md · deps: T39 · status: done
- [x] State-dependent loads (`pm_core::StateLoad`, `MotionStudy::state_loads`, already in pm-core): language `load "bore 1" by "main" over 720 = expr` with `a` bound to the `by` joint's value (degrees for revolutes), sampled into the table; pm-sim applies it from the measured joint value every substep; `driver_efforts` and the engine use it from each frame's joint values
- [x] V8 `spinup` runs under its own gas loads with no crank motor: starts from a small initial speed or a short starter torque, accelerates in the right direction, and reaches a steady speed against a speed-proportional brake load; test asserts direction, firing order and that mean speed settles; un-ignore or replace `free_crank_spinup`
- [x] `pm build --png --section` and `render_view` frame the visible (cut) geometry instead of the whole model
- [x] V8 exterior so it reads as an engine from outside: valve covers over the valve gear, an intake manifold in the valley, exhaust manifolds, a front pulley and timing cover; shared definitions, exact B-rep where the kernel allows; look at iso renders from front and rear quarters
- [x] Update docs/v8.md (numbers from commands you ran), docs/lang.md and docs/motion.md
- [x] check: cargo test -p pm-lang -p pm-motion -p pm-sim -p pm-engine

### T42 motion-debt · p:6 · m:sonnet · reads: motion · owns: crates/pm-core/src/motion.rs (this change only, granted by the lead), crates/pm-lang/**, crates/pm-motion/**, crates/pm-sim/**, crates/pm-engine/**, examples/v8.pmod, docs/v8.md, docs/motion.md, docs/lang.md · deps: T41 · status: done
- [x] Replace the brake hack (a `StateLoad` with `period = 0`, read by `pm_motion::damper`) with a real contract field: `pm_core::Damper { joint, coefficient }` and `MotionStudy::dampers` (serde default); language `brake`, pm-sim, `driver_efforts` and the engine use it; no `period = 0` convention left anywhere
- [x] The V8 block must build as exact B-rep reliably: find where its ~15 s goes and cut it (fewer or cheaper boolean steps, split the block into exact sub-parts if needed), and make the B-rep time budget a setting (`PARAMOD_BREP_TIMEOUT` seconds, default raised if the cut is not enough); five consecutive release `pm bench examples/v8.pmod` runs with no fallback warning
- [x] State the valve limit plainly in docs/v8.md (valves held shut in `spinup`) and correct its numbers from commands you ran
- [x] check: cargo test -p pm-lang -p pm-motion -p pm-sim -p pm-engine

### T40 qa-3 · p:5 · m:sonnet · owns: README.md, docs/screenshots.html, docs/screenshots/** · deps: T38 T39 T41 · status: done
- [x] Open the V8 in the app; confirm it plays, the section shows pistons moving in the bores, and params rebuild it; record what worked and what did not
- [x] README and screenshot gallery: motion, simulation, section view and the V8 (window-only captures, a short GIF from `pm motion --gif` if it reads well)
- [ ] check: for f in $(grep -o 'docs/[A-Za-z0-9_./-]*\.\(png\|gif\)' README.md | sort -u); do test -f "$f" || { echo "missing $f"; exit 1; }; done

### T43 blender-nav · p:7 · m:sonnet · reads: sketch-ui · owns: crates/pm-app/** · shares: crates/pm-render/src/lib.rs (camera maths only), README.md (one short section, after T40 is done) · deps: T38 · status: done
- [ ] 3D viewport navigation as in Blender (Z up, turntable orbit about a pivot): middle-drag orbits, Shift+middle-drag pans, Ctrl+middle-drag and the wheel zoom (toward the cursor); trackpad: two-finger scroll orbits, Shift+scroll pans, Ctrl+scroll and pinch zoom; Alt+left-drag orbits (three-button emulation); left click still selects
- [ ] Numpad and keys: 1/3/7 front/right/top, Ctrl+1/3/7 back/left/bottom, 9 opposite side, 5 perspective/orthographic, 2/4/6/8 orbit in 15 degree steps, Ctrl+2/4/6/8 pan, +/- zoom, `.` frame the selection, Home frame everything; the same views on the main number row when the viewport has focus and no text field does; preset views switch to orthographic and orbiting away returns to perspective, as Blender does
- [ ] Navigation gizmo in the top-right of the viewport: X/Y/Z axis balls that follow the camera, click a ball to snap to that view (click again for the opposite), drag the gizmo to orbit; orbit pivots about the selection when there is one, else the model centre; smooth short transitions between views
- [ ] Sketch canvas to match: middle-drag pans, wheel zooms toward the cursor, Home fits
- [ ] Extend `--selftest` with real input for each gesture and key (camera state asserted, plus window-only screenshots of the gizmo and an orthographic preset); document the bindings in docs/navigation.md and a short README section
- [ ] check: cargo build -p pm-app && cargo test -p pm-app

### T44 export-regression · p:8 · m:sonnet · owns: crates/pm-brep/**, crates/pm-engine/**, crates/pm-app/src/workspace/selftest.rs, docs/engine.md · deps: T42 T43 · status: done
- [x] Reproduce: `PM_SELFTEST_ONLY=menus,exports ./run.sh selftest` fails "export step ... 0 bytes, logged=false" (and STL) on the caster example in the debug build; `PM_SELFTEST_ONLY=exports` alone passes; it passed before T42 raised the B-rep cap from 20 s to 60 s in pm-brep
- [x] Find the real cause (which part or parts spend the time, whether exports rebuild B-reps the mesher already built or already gave up on, whether the cap applies per part or per boolean) and fix it there: an export must reuse cached results and must never wait on a build that already timed out; do not just shorten the cap or lengthen the test's wait
- [x] Full `./run.sh selftest` passes (178 of 178) twice; `pm bench examples/v8.pmod` in release still builds the block exact; document `PARAMOD_BREP_TIMEOUT` in docs/engine.md
- [x] check: cargo test -p pm-brep -p pm-engine

## Phase 10 UI polish, light and dark
gate: cargo build --workspace && cargo test -p pm-app

### T45 theme-foundation · p:8 · m:sonnet · reads: ui · owns: crates/pm-app/** · deps: T43 T44 · status: todo
- [x] `theme.rs`: `ThemeMode` (System, Light, Dark), both palettes and every token in docs/ui.md behind the existing `Theme::*()` calls; follow the OS appearance live; save and load `theme` in settings.toml; unit test that computes contrast for every text token on every surface it is used on, in both themes (4.5:1)
- [x] No colour outside theme.rs: replace every hard-coded colour in the crate (viewport overlays and gizmo, sketch paint, editor, dialogs, widgets) with tokens; the 3D backdrop and sketch canvas follow the theme and the viewport's own "Dark" pill goes
- [x] `widgets.rs` becomes the one control vocabulary of docs/ui.md (button, ghost button, primary, segmented control, toggle pill, field, slider, row, tabs, menu, dialog shell with shadow), each with hover, pressed, focused, disabled; tooltips on icon-only controls
- [x] Icons: vendored 16 px stroke SVGs under crates/pm-app/assets/icons (Lucide, ISC licence, with its licence file; draw equivalents if they cannot be fetched), an asset source, an `icon(name)` widget; replace every text glyph used as an icon
- [x] Theme control (System / Light / Dark segmented, icons) at the right of the toolbar
- [ ] Selftest: a `probe` way to click a control by name instead of by pixel (record tagged elements' bounds at paint), used for every control this thread moves; a `theme` section that captures the main window in light and in dark (window only); the full selftest still passes
- [x] check: cargo build -p pm-app && cargo test -p pm-app

### T46 polish-shell · p:7 · m:sonnet · reads: ui · owns: crates/pm-app/src/workspace.rs, crates/pm-app/src/workspace/tools.rs, crates/pm-app/src/chat.rs, crates/pm-app/src/editor.rs · shares: crates/pm-app/src/workspace/selftest.rs, crates/pm-app/src/widgets.rs · deps: T45 · status: todo
- [ ] Toolbar, side panel (Parts, Sketches, Parameters), drawer tabs, status bar, chat panel, code editor and every dialog and menu rebuilt on the docs/ui.md vocabulary, metrics and type scale; remove the toolbar's duplicate view-preset buttons
- [ ] Parameter block per docs/ui.md; row actions (rename, delete, edit) as ghost icon buttons that appear on row hover or focus; empty states that say what to do next
- [ ] Every state present: hover, pressed, focus ring, disabled, busy, error; long names truncate; panels behave at the minimum window size
- [ ] Look at window captures of every screen you changed in light and in dark and fix what you see; selftest clicks you break move to probe names
- [ ] check: cargo build -p pm-app && cargo test -p pm-app

### T47 polish-canvas · p:7 · m:sonnet · reads: ui, section, motion, sketch-ui · owns: crates/pm-app/src/viewport/**, crates/pm-app/src/workspace/motion.rs, crates/pm-app/src/sketch/** · shares: crates/pm-app/src/workspace/selftest.rs, crates/pm-app/src/widgets.rs · deps: T45 · status: todo
- [ ] Viewport floating bars per docs/ui.md: display toggles, view presets as one segmented control, gizmo, section bar; all legible over both backdrops
- [ ] Motion tab: transport, scrub bar and readouts on one calm row; the joint list selects the plotted series (Value / Effort switch above the plot) and the series pill wall goes; plot axes, grid and cursor from tokens; works for 4 joints and for the V8's 41
- [ ] Sketch mode: toolbar, constraint bar, status line, dimension field and completion list on the vocabulary; canvas colours per docs/ui.md in both themes
- [ ] Look at window captures of every screen you changed in light and in dark and fix what you see; selftest clicks you break move to probe names
- [ ] check: cargo build -p pm-app && cargo test -p pm-app

### T48 ui-qa · p:6 · m:sonnet · reads: ui · owns: crates/pm-app/**, docs/screenshots.html, docs/screenshots/**, README.md · deps: T46 T47 · status: todo
- [ ] Full selftest passes in both themes (run it once per theme); fix what fails
- [ ] Walk every screen in light and dark against docs/ui.md (tokens, type steps, spacing, states, icons, contrast) from window captures; fix drift at its cause; list what remains
- [ ] Retake the gallery's app captures in the new UI (dark and light pairs for the main window, sketch mode, motion with section), update captions, README hero and a short "Light and dark" note
- [ ] check: cargo build -p pm-app && cargo test -p pm-app

