# Known limits

- **Tested on macOS only.** gpui and wgpu are cross-platform in principle, but nothing here has
  been built or run on Linux or Windows.
- **Exact STEP is conditional.** It needs the model to stay on the B-rep route: extruded profiles,
  revolves and through-face cuts. `fillet`, `shell`, `offset`, `blend`, and unions of solids that
  only share a face fall back to the SDF mesher and export a faceted STEP.
- **Manual dimensions measure the 2D projection.** Isometric views can foreshorten lengths. Some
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
