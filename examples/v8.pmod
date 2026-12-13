// 90 degree cross-plane V8: block, heads, crankshaft with four throws and counterweights, eight
// rods and pistons, a gear-driven camshaft, sixteen valves and a flywheel. Every moving part is one
// shared definition placed many times. Crank axis along X, cylinder 1 at the front of the left bank,
// odd cylinders left (-Y), even right; firing order 1-8-4-3-6-5-7-2.
unit mm
param bore       = 101.6 [80..115] "Bore"
param stroke     = 88.4 [60..100] "Stroke"
param rod_len    = 145 [120..170] "Connecting rod length (centre to centre)"
param bank_angle = 90 [60..120] "Angle between the banks"
param deck       = 234 [200..270] "Deck height: crank axis to deck face along the bore"
param rpm        = 3000 [300..7000] "Crank speed for the run study"

// ---------------------------------------------------------------- layout
let r      = stroke / 2
let half   = bank_angle / 2
let sp     = max(bore * 1.1, 100)        // bore spacing along the crank
let rod_w  = 22                          // rod big-end width along X
let off    = rod_w / 2 + 0.5             // each bank sits half a rod off the throw centre
let pin_d  = 53
let main_d = 64
let fire   = [0, 630, 270, 180, 450, 360, 540, 90]   // crank angle of each cylinder's firing TDC, cylinder order
let x0     = -off - sp / 2               // block front face
let x1     = 3 * sp + off + sp / 2       // block rear face
let len    = x1 - x0
let wb     = bore + 28                   // bank width
let cav    = 86                          // crankcase cavity radius
let ch     = deck - r - rod_len - 1.5    // piston compression height: crown 1.5 below the deck at TDC
let skirt  = 25                          // piston skirt below the wrist pin
let zc     = max(118, (bore / 2 + 32) / sin(half))   // camshaft height in the valley, clear of the bores
let r1     = zc / 3                      // crank gear pitch radius; the cam gear is twice that
let vd     = bore * 0.42                 // valve head diameter
let vofs   = bore * 0.24                 // valve offset from the bore centre along X
let vlift  = 11                          // peak valve lift
let p_comp = 1.8                         // MPa: compression peak (gives back what it takes)
let p_burn = 4.5                         // MPa: combustion on top of it

// i = 0..7 is cylinder i + 1: throw floor(i / 2); even i left bank, odd i right bank.
fn tilt(i) = if i % 2 == 0 then half else -half             // bank tilt about X (degrees)
fn cx(i) = floor(i / 2) * sp + (if i % 2 == 0 then -off else off)
fn psi(i) = half - fire[2 * floor(i / 2)]                     // crank pin angle as built (about X, from +Z)
fn pin(i) = [cx(i), -r * sin(psi(i)), r * cos(psi(i))]
fn axis(i) = [0, -sin(tilt(i)), cos(tilt(i))]
fn sdist(i) = r * cos(psi(i) - tilt(i)) + sqrt(rod_len * rod_len - (r * sin(psi(i) - tilt(i))) ^ 2)
fn wrist(i) = [cx(i), -sdist(i) * sin(tilt(i)), sdist(i) * cos(tilt(i))]
fn rod_tilt(i) = atan2(-(wrist(i)[1] - pin(i)[1]), wrist(i)[2] - pin(i)[2])
// Firing TDC of cylinder i in crank degrees (the right bank shifts when the bank angle is not 90).
fn tdc(i) = fire[i] + (if i % 2 == 0 then 0 else 90 - bank_angle)
fn wrap(a) = a - 720 * floor((a + 360) / 720)                  // to [-360, 360)
fn crank(t) = 360 * rpm / 60 * t
// Gas force on piston i (N along its bore axis; negative pushes it toward the crank).
fn gas(th, i) = {
  let d = wrap(th - tdc(i))
  let pc = if abs(d) < 180 then p_comp * (0.5 + 0.5 * cos(d)) ^ 4 else 0
  let pb = if abs(d - 15) < 60 then p_burn * (0.5 + 0.5 * cos(3 * (d - 15))) else 0
  -(pi * bore * bore / 4) * (pc + pb)
}
// Valve k (0 exhaust, 1 intake) of cylinder i: lift (mm, opening toward the piston), 240 degree events
// centred 110 degrees either side of the overlap TDC.
fn lift(th, i, k) = {
  let d = wrap(th - tdc(i) - (if k == 0 then 250 else -250))
  if abs(d) < 120 then -vlift * (0.5 + 0.5 * cos(1.5 * d)) else 0
}
fn vx(i, k) = cx(i) + (if k == 0 then -vofs else vofs)
fn vpos(i, k) = [vx(i, k), -(deck + 3) * sin(tilt(i)), (deck + 3) * cos(tilt(i))]

// ---------------------------------------------------------------- block (ground)
// Pieces overlap rather than share faces, so the exact B-rep union holds.
fn bank_solid(a, e) = box(len - 2 * e, wb, deck + 20) |> move(x0 + e, -wb / 2, -20) |> rot(a, 0, 0)
// bores start where the two banks' bores no longer cross each other
let bore0 = bore / 2 / sin(bank_angle) + 2
fn bores(a, dx) = union([for k in 0..4: cyl(d = bore, h = deck + 1 - bore0) |> move(k * sp + dx, 0, bore0) |> rot(a, 0, 0)])
fn xcyl_at(d, xa, xb, y, z) = cyl(d = d, h = xb - xa) |> rot(0, 90, 0) |> move(xa, y, z)
let case   = box(len, 2 * (cav + 14), 100) |> move(x0, -(cav + 14), -40)
// the crank throws turn in these pockets; the solid between them is the main bearing bulkheads
let pockets = union([for k in 0..4: xcyl_at(2 * cav, k * sp - 41, k * sp + 41, 0, 0)])
let journal_hole = xcyl_at(main_d + 0.6, x0 - 1, x1 + 1, 0, 0)
let tunnel = xcyl_at(60, x0 - 1, x1 + 1, 0, zc)
// (cut one feature at a time, in this order: the B-rep kernel handles that best. Measured in T42:
// this order builds in about half the time of pockets-first and is the one that held across
// repeated builds, because the bores go in while the body still has few faces)
let block  = comp("block", union([bank_solid(half, 0.3), bank_solid(-half, 0.6), case])
  - bores(half, -off) - pockets - bores(-half, off) - journal_hole - tunnel
  |> color("#7d8590") |> material("metal"))

let pan_o = box(len, 2 * (cav + 14), 120) |> move(x0, -(cav + 14), -160)
let pan_i = box(len - 8, 2 * (cav + 10), 120) |> move(x0 + 4, -(cav + 10), -156)
let pan = comp("oil pan", (pan_o - pan_i) |> color("#2b2f36") |> material("metal"))

// cylinder head, built for a bank standing upright (bores at x = k * sp), then tilted onto it
let head_h = 55
let chambers = union([for k in 0..4: cyl(d = bore, h = 9) |> move(k * sp, 0, deck - 1)])
let stems = union([for k in 0..4: [for s in [-1, 1]: cyl(d = 9, h = head_h) |> move(k * sp + s * vofs, 0, deck + 7)]])
let head = comp("head", (box(4 * sp, wb, head_h) |> move(-sp / 2, -wb / 2, deck)) - chambers - stems
  |> color("#a3aab3") |> material("metal"))

// ---------------------------------------------------------------- crankshaft (one body with the flywheel)
// A web whose pin side points along psi, from x to x + 16: hub, pin boss, bridge, counterweight
// (+-60 degrees opposite the pin), staggered by fractions of a millimetre so no faces coincide.
let web0 = union([
  cyl(r = 38, h = 16),
  cyl(r = pin_d / 2 + 10, h = 16.4) |> move(r, 0, -0.2),
  polygon([[0, 36], [r, pin_d / 2 + 8], [r, -(pin_d / 2 + 8)], [0, -36]]) |> extrude(15.6) |> move(0, 0, 0.2),
  polygon([for j in 0..13: [70 * cos(120 + 10 * j), 70 * sin(120 + 10 * j)]]) |> extrude(16.2) |> move(0, 0, -0.1)])
fn web(x) = web0 |> rot(0, 90, 0) |> move(x, 0, 0)
// One throw (two webs and the pin) built with its pin straight down (psi = 180) and placed four times.
let throw = comp("throw", union([web(-40), web(24), xcyl_at(pin_d, -25, 25, 0, -r)]) |> color("#5f6670") |> material("metal"))
fn throw_at(k) = throw |> rot(psi(2 * k) - 180, 0, 0) |> move(k * sp, 0, 0)
// spur gear of n teeth on pitch radius rp, 12 thick, axis X from x; one tooth points along psi = 180
fn gear_at(n, rp, x) = (cyl(r = rp - 1.5, h = 12) + polar(box(4.5, 5, 12.4) |> move(rp - 2.75, -2.5, -0.2), n))
  |> rot(0, 90, 0) |> move(x, 0, 0)
let journal = comp("main journal", xcyl_at(main_d, 39, sp - 39, 0, 0) |> color("#5f6670") |> material("metal"))
let snout = comp("crank snout", union([xcyl_at(main_d, x0 - 5, -39, 0, 0), xcyl_at(40, -100, x0 - 4, 0, 0), gear_at(20, r1, -84)])
  |> color("#5f6670") |> material("metal"))
let tail = comp("crank flange", union([xcyl_at(main_d, 3 * sp + 39, x1 + 5, 0, 0), xcyl_at(110, x1 + 4, x1 + 18, 0, 0)])
  |> color("#5f6670") |> material("metal"))
let flywheel = comp("flywheel", union([xcyl_at(280, x1 + 17, x1 + 31, 0, 0), xcyl_at(290, x1 + 18, x1 + 24, 0, 0)])
  |> color("#3a3f46") |> material("metal"))
// Crank pulley (turns with the crank): two grooved sheaves on a hub, 1.5 mm in front of the timing cover (x = -98).
let pulley = comp("crank pulley", union([xcyl_at(150, -127, -120, 0, 0), xcyl_at(120, -120.2, -111.8, 0, 0),
  xcyl_at(150, -112, -105, 0, 0), xcyl_at(60, -105.2, -99.5, 0, 0)]) |> color("#3a3f46") |> material("metal"))
let crankshaft = asm("crank", [snout, pulley, [for k in 0..4: throw_at(k)], [for k in 0..3: journal |> move(k * sp, 0, 0)], tail, flywheel])

// ---------------------------------------------------------------- camshaft (half speed, opposite turn)
let lobe = comp("cam lobe", (cyl(r = 20, h = 12) + (cyl(r = 12, h = 12.4) |> move(14, 0, -0.2))) |> rot(0, 90, 0)
  |> move(-6, 0, 0) |> color("#4a5058") |> material("metal"))
// nose toward its bank at peak lift; the cam angle is -crank / 2
fn peak(i, k) = tdc(i) + (if k == 0 then 250 else -250)
fn lobe_at(i, k) = lobe |> rot(tilt(i) + peak(i, k) / 2 - 180, 0, 0) |> move(vx(i, k), 0, zc)
// the cam gear has a gap where the crank gear's top tooth meets it
let cam_core = comp("cam core", union([xcyl_at(34, -100, x1 - 10, 0, zc), gear_at(40, 2 * r1, -84) |> rot(4.5, 0, 0) |> move(0, 0, zc)])
  |> color("#4a5058") |> material("metal"))
let camshaft = asm("camshaft", [cam_core, [for i in 0..8: [for k in 0..2: lobe_at(i, k)]]])

// ---------------------------------------------------------------- rod, piston, valve (one definition each)
let big   = (cyl(d = 72, h = rod_w) - (cyl(d = pin_d + 0.4, h = rod_w + 2) |> move(0, 0, -1))) |> rot(0, 90, 0) |> move(-rod_w / 2, 0, 0)
let small = (cyl(d = 30, h = rod_w) - (cyl(d = 23.4, h = rod_w + 2) |> move(0, 0, -1))) |> rot(0, 90, 0) |> move(-rod_w / 2, 0, rod_len)
let beam  = box(14, 22, rod_len - 43, center = true) |> move(0, 0, 30 + (rod_len - 43) / 2)
let rod   = comp("rod", union([big, small, beam]) |> color("#b4bac3") |> material("metal"))

let pd = bore - 0.6
let piston_shell = (cyl(d = pd, h = ch + skirt) |> move(0, 0, -skirt)) - (cyl(d = pd - 12, h = skirt + 19) |> move(0, 0, -skirt - 1))
let wrist_pin = xcyl_at(23, -pd / 2 + 4, pd / 2 - 4, 0, 0)
let piston = comp("piston", (piston_shell + wrist_pin) |> color("#d5d9de") |> material("metal") |> density(2700))

let valve = comp("valve", union([cyl(d = vd, h = 4.5), cyl(d = 8, h = head_h + 20) |> move(0, 0, 3),
                                 cyl(d = 24, h = 5) |> move(0, 0, head_h + 19)]) |> color("#c8a46a") |> material("metal"))

// ---------------------------------------------------------------- exterior (ground, one definition each)
// Valve cover: a shell on the head top; the valve spring retainers (up to deck + 82) turn inside it.
let cover_h = 40
let valve_cover = comp("valve cover", (box(4 * sp - 6, wb - 6, cover_h) |> move(-sp / 2 + 3, -wb / 2 + 3, deck + head_h))
  - (box(4 * sp - 14, wb - 14, cover_h - 3.5) |> move(-sp / 2 + 7, -wb / 2 + 7, deck + head_h - 0.5))
  + (cyl(d = 34, h = 14) |> move(sp / 2, 0, deck + head_h + cover_h - 1))
  |> color("#8f1d21") |> material("metal"))
// Exhaust manifold for a bank standing upright, on its outer (-Y) face: four ports into a log, and a
// down pipe; the right bank uses the same definition turned end for end.
let ex_y = -(wb / 2 + 34)
let exhaust = comp("exhaust manifold", union([
  xcyl_at(44, -sp / 2 + 12, 3.5 * sp - 12, ex_y, deck + head_h / 2),
  [for k in 0..4: box(36, 33.7, 28) |> move(k * sp - 18, ex_y, deck + 13.5)],
  cyl(d = 38, h = 100) |> move(3 * sp + 20, ex_y, deck + head_h / 2 - 100)])
  |> color("#6b5a4b") |> material("metal"))
// Intake manifold: a wedge filling the valley between the heads, 1.5 mm off the bank faces and above
// the cam lobes; the plenum and throttle body sit on it as a second part.
fn vw(z) = (z * sin(half) - wb / 2) / cos(half) - 1.5     // half width of the valley at height z
let in_lo = zc + 36
let in_hi = wb / 2 * sin(half) + (deck + head_h) * cos(half) - 4
let intake = comp("intake manifold", polygon([[-vw(in_lo), in_lo], [vw(in_lo), in_lo], [vw(in_hi), in_hi], [-vw(in_hi), in_hi]])
  |> extrude(len - 24) |> rot(90, 0, 90) |> move(x0 + 12, 0, 0) |> color("#b9bcc0") |> material("metal"))
let plenum = comp("plenum", (box(len - 90, 120, 34) |> move(x0 + 45, -60, in_hi)) + (cyl(d = 70, h = 34) |> move(x0 + 95, 0, in_hi + 33))
  |> color("#b9bcc0") |> material("metal"))
// Timing cover over the crank and cam gears, open to the block's front face, with holes for the
// crank snout and the cam nose.
let tc_x = -98
let tc_y = 2 * r1 + 12
let tc_z = zc + 2 * r1 + 12
let timing_cover = comp("timing cover", (box(x0 - tc_x, 2 * tc_y, tc_z + 54) |> move(tc_x, -tc_y, -54))
  - (box(x0 - tc_x - 4 + 1, 2 * tc_y - 8, tc_z + 46) |> move(tc_x + 4, -tc_y + 4, -50))
  - xcyl_at(46, tc_x - 1, tc_x + 5, 0, 0) - xcyl_at(40, tc_x - 1, tc_x + 5, 0, zc)
  |> color("#4d535b") |> material("metal"))
// ---------------------------------------------------------------- assembly
assembly "v8" = [
  block, pan,
  head |> rot(half, 0, 0) |> move(-off, 0, 0),
  head |> rot(-half, 0, 0) |> move(off, 0, 0),
  valve_cover |> rot(half, 0, 0) |> move(-off, 0, 0),
  valve_cover |> rot(-half, 0, 0) |> move(off, 0, 0),
  exhaust |> rot(half, 0, 0) |> move(-off, 0, 0),
  exhaust |> rot(0, 0, 180) |> move(3 * sp, 0, 0) |> rot(-half, 0, 0) |> move(off, 0, 0),
  intake, plenum, timing_cover,
  crankshaft,
  camshaft,
  [for i in 0..8: rod |> rot(rod_tilt(i), 0, 0) |> move(pin(i))],
  [for i in 0..8: piston |> rot(tilt(i), 0, 0) |> move(wrist(i))],
  [for i in 0..8: [for k in 0..2: valve |> rot(tilt(i), 0, 0) |> move(vpos(i, k))]],
]

// ---------------------------------------------------------------- mechanism
mechanism "engine" = [
  ground("block"),
  revolute("main", "block", "crank", at = [0, 0, 0], axis = [1, 0, 0]),
  revolute("cam", "block", "camshaft", at = [0, 0, zc], axis = [1, 0, 0]),
  gear("timing", "main", "cam", ratio = -0.5),
  [for i in 0..8: [
    revolute("pin " + str(i + 1), "crank", "rod " + str(i + 1), at = pin(i), axis = [1, 0, 0]),
    revolute("wrist " + str(i + 1), "rod " + str(i + 1), "piston " + str(i + 1), at = wrist(i), axis = [1, 0, 0]),
    slider("bore " + str(i + 1), "block", "piston " + str(i + 1), at = wrist(i), axis = axis(i)),
  ]],
  // valves are free sliders along their bank; the studies drive their lift from the cam angle
  [for i in 0..8: [for k in 0..2:
    slider("valve " + str(2 * i + k + 1), "block", "valve " + str(2 * i + k + 1), at = vpos(i, k), axis = axis(i))]],
]

// Two crank revolutions (one full four-stroke cycle) at `rpm`, as finely as fps allows.
motion "run" {
  mechanism "engine"
  duration 120 / rpm
  fps min(1000, rpm * 72 / 60)
  drive "main" = crank(t)
  load "bore 1" by "main" over 720 = gas(a, 0)
  load "bore 2" by "main" over 720 = gas(a, 1)
  load "bore 3" by "main" over 720 = gas(a, 2)
  load "bore 4" by "main" over 720 = gas(a, 3)
  load "bore 5" by "main" over 720 = gas(a, 4)
  load "bore 6" by "main" over 720 = gas(a, 5)
  load "bore 7" by "main" over 720 = gas(a, 6)
  load "bore 8" by "main" over 720 = gas(a, 7)
  drive "valve 1" = lift(crank(t), 0, 0)
  drive "valve 2" = lift(crank(t), 0, 1)
  drive "valve 3" = lift(crank(t), 1, 0)
  drive "valve 4" = lift(crank(t), 1, 1)
  drive "valve 5" = lift(crank(t), 2, 0)
  drive "valve 6" = lift(crank(t), 2, 1)
  drive "valve 7" = lift(crank(t), 3, 0)
  drive "valve 8" = lift(crank(t), 3, 1)
  drive "valve 9" = lift(crank(t), 4, 0)
  drive "valve 10" = lift(crank(t), 4, 1)
  drive "valve 11" = lift(crank(t), 5, 0)
  drive "valve 12" = lift(crank(t), 5, 1)
  drive "valve 13" = lift(crank(t), 6, 0)
  drive "valve 14" = lift(crank(t), 6, 1)
  drive "valve 15" = lift(crank(t), 7, 0)
  drive "valve 16" = lift(crank(t), 7, 1)
}

// Rigid-body dynamics (rapier), no crank motor: the engine runs by itself. Every gas load is looked
// up from the simulated crank angle (`by "main"`), so each cylinder fires when its own piston comes
// up on compression. A starter turns it for the first 0.1 s; a brake proportional to crank speed
// (a dynamometer) absorbs the work, so it settles where the mean gas torque (about 320 N·m) equals
// the brake torque: near `rpm`. Valves stay shut here: lift is a function of the crank angle, and a
// drive can only follow time (see docs/v8.md).
let brake_c = 320 / (rpm * pi / 30)         // N·m per rad/s
motion "spinup" {
  mechanism "engine"
  kind dynamic
  duration 1.5
  fps 1000
  gravity [0, 0, -9.81]
  load "main" = if t < 0.1 then 150 else 0
  brake "main" = brake_c
  load "bore 1" by "main" over 720 = gas(a, 0)
  load "bore 2" by "main" over 720 = gas(a, 1)
  load "bore 3" by "main" over 720 = gas(a, 2)
  load "bore 4" by "main" over 720 = gas(a, 3)
  load "bore 5" by "main" over 720 = gas(a, 4)
  load "bore 6" by "main" over 720 = gas(a, 5)
  load "bore 7" by "main" over 720 = gas(a, 6)
  load "bore 8" by "main" over 720 = gas(a, 7)
  drive "valve 1" = 0
  drive "valve 2" = 0
  drive "valve 3" = 0
  drive "valve 4" = 0
  drive "valve 5" = 0
  drive "valve 6" = 0
  drive "valve 7" = 0
  drive "valve 8" = 0
  drive "valve 9" = 0
  drive "valve 10" = 0
  drive "valve 11" = 0
  drive "valve 12" = 0
  drive "valve 13" = 0
  drive "valve 14" = 0
  drive "valve 15" = 0
  drive "valve 16" = 0
}

// For watching: the same cycle slowed to 30 rpm (720 degrees in 4 s, 5 degree frames).
motion "show" {
  mechanism "engine"
  duration 4
  fps 36
  drive "main" = 180 * t
  drive "valve 1" = lift(180 * t, 0, 0)
  drive "valve 2" = lift(180 * t, 0, 1)
  drive "valve 3" = lift(180 * t, 1, 0)
  drive "valve 4" = lift(180 * t, 1, 1)
  drive "valve 5" = lift(180 * t, 2, 0)
  drive "valve 6" = lift(180 * t, 2, 1)
  drive "valve 7" = lift(180 * t, 3, 0)
  drive "valve 8" = lift(180 * t, 3, 1)
  drive "valve 9" = lift(180 * t, 4, 0)
  drive "valve 10" = lift(180 * t, 4, 1)
  drive "valve 11" = lift(180 * t, 5, 0)
  drive "valve 12" = lift(180 * t, 5, 1)
  drive "valve 13" = lift(180 * t, 6, 0)
  drive "valve 14" = lift(180 * t, 6, 1)
  drive "valve 15" = lift(180 * t, 7, 0)
  drive "valve 16" = lift(180 * t, 7, 1)
}
