# Motion, simulation and solving

Types: `crates/pm-core/src/motion.rs`. Two solvers behind one data model:

- **pm-motion** (ours): kinematics. Joints are exact constraints on rigid-body poses, solved by
  Newton/Levenberg-Marquardt, so closed loops (slider-cranks, four-bars) close to solver tolerance
  with no drift, and a frame at any time is reproducible. Also mobility (free degrees of freedom)
  and inverse dynamics (what torque the crank sees). This is what plays in the viewport by default.
- **pm-sim** (rapier3d): dynamics for `kind dynamic` studies: gravity, contacts, motors, loads,
  free bodies. Used where inertia and collisions are the point; it is approximate (impulse solver).

## Language

```
assembly "engine" = [block, crank, rods, pistons]

mechanism "engine" = [
  ground("block"),
  revolute("main", "block", "crank", at = [0, 0, 0], axis = [1, 0, 0]),
  [for i in 0..8: [
    revolute("pin " + str(i + 1),   "crank", "rod " + str(i + 1),    at = pin(i),   axis = [1, 0, 0]),
    revolute("wrist " + str(i + 1), "rod " + str(i + 1), "piston " + str(i + 1), at = wrist(i), axis = [1, 0, 0]),
    slider("bore " + str(i + 1),    "block", "piston " + str(i + 1), at = wrist(i), axis = bore_axis(i)),
  ]],
  gear("cam drive", "main", "cam", ratio = 0.5),
]

motion "run" {
  mechanism "engine"          // optional when the file has one
  duration 2                  // seconds
  fps 60
  drive "main" = 360 * rpm / 60 * t      // t in seconds; degrees for revolutes, length for sliders
  load "bore 1" = gas_force(360 * rpm / 60 * t)   // N along the joint (N·m on revolutes)
  load "bore 2" by "main" over 720 = gas_force(a) // follows the crank angle a (degrees), not t
  brake "main" = 0.8                               // -0.8 N·m per rad/s of crank speed
  kind kinematic              // or: dynamic
  gravity [0, 0, -9.81]       // m/s^2; default off for kinematic, on for dynamic
}
```

- A mechanism is a list (nested lists flatten) of `ground(body)` and joint constructors:
  `fixed`, `revolute`, `slider`, `cylindrical`, `ball` as `kind(name, a, b, at = point, axis = dir,
  min = .., max = ..)`, and couplings `gear(name, driver_joint, driven_joint, ratio, offset = 0)`.
- A body name is an instance name (`"rod 1"`) or an assembly path (`"engine/valvetrain"`, the whole
  sub-assembly moves as one). Parts named in no joint belong to the ground. Unknown names are
  diagnostics; the model still builds.
- `at` and `axis` are in world space at the as-built pose and are ordinary expressions, so the
  joints follow the params. The as-built pose is joint value 0.
- `drive` and `load` expressions may use `t` and every param and `fn`; they are sampled once per
  frame into `Driver::samples` / `Load::samples` (degrees converted to radians).
- **State-dependent loads** (`load .. by "joint" over P = f(a)`, `MotionStudy::state_loads`): the
  value is looked up from joint `by`'s value, not from time. This is what makes a dynamic study run
  by itself: in pm-sim the gas force on each piston follows the simulated crank angle at every
  physics step, so a cylinder fires when its own piston comes up, whatever the speed. With time
  loads a free crank fires out of phase (T39 measured the V8 running backwards first). pm-motion's
  `driver_efforts` applies them from each frame's joint values (angles are unwrapped, so a 720
  degree table works over many turns). `brake "joint" = c` is a speed-proportional load
  (`-c * rate`), carried in `MotionStudy::dampers` (`Damper { joint, coefficient }`, see docs/lang.md); without something that
  grows with speed, an engine under a speed-independent gas model never settles.
- Self-running examples: `crates/pm-engine/tests/one_cylinder.pmod` (study `selfrun`: a 0.1 s
  starter torque, then gas loads by crank angle against a brake; settles near 900 rpm) and the V8's
  `spinup` (docs/v8.md).
- Mass: `density(solid, kg_per_m3)`; otherwise the material's default (metal 7850, plastic 1200,
  wood 600, glass 2500, matte 1000) goes into `Scene::densities`.

## Engine API (pm-engine owns the wiring)

- Bodies map to built parts: a frame's `bodies[i]` transform applies to every `PartMesh` of that
  body. The engine keeps `part -> body` and returns per-part transforms.
- `Engine::mechanisms()`, `Engine::motions()`; `Engine::run_motion(name) -> MotionResult { frames,
  part_transforms(frame), efforts, mobility, solve_ms, max_residual }`, cached per revision;
  `Engine::pose(mechanism, &[(joint, value)])` for dragging a joint by hand; mass properties from
  mesh volume, density and unit.
- Agent tools: `list_mechanisms` (bodies, joints, mobility), `run_motion` (summary numbers and a
  table of chosen joint values over time), `render_view` gains `motion`, `time` and `section`.
- CLI: `pm motion <file> [--study name] --out <dir> [--frames N] [--gif]` writes rendered frames;
  `pm bench <file>` prints build, solve and render timings.

## App

A **Motion** tab in the bottom drawer: study selector, play/pause, loop, speed, a scrub bar with
time and frame, the joint list (name, kind, live value; drag a free joint's slider to pose the
mechanism by hand), and a small plot of any joint value or driver effort over the study. The
viewport applies per-part transforms each frame without re-meshing.
