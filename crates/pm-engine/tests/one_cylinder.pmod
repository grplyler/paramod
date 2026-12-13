unit mm
param crank_r = 20 [10..30] "Crank radius"
param rod_len = 120 [80..200] "Connecting rod length"
param brake_c = 0.02 [0..1] "Brake: N·m per rad/s of crank speed"

// Wrist pin height when the crank pin is level with the main bearing.
let h = sqrt(rod_len * rod_len - crank_r * crank_r)
let tilt = asin(crank_r / rod_len)

let web    = box(60, 6, 225) |> move(-30, 12, -45)
let base   = box(120, 40, 10) |> move(-60, -25, -50)
let sleeve = (cyl(d = 46, h = 90) |> move(0, 0, 85)) - (cyl(d = 36, h = 92) |> move(0, 0, 84))
let block  = comp("block", union([web, base, sleeve]))

let disk  = cyl(r = 30, h = 10) |> rot(90, 0, 0) |> move(0, 5, 0)
let pin   = cyl(d = 10, h = 22) |> rot(90, 0, 0) |> move(crank_r, 11, 0)
let wheel = cyl(r = 80, h = 25) |> rot(90, 0, 0) |> move(0, -15, 0)
let crank = comp("crank", union([disk, pin, wheel]) |> material("metal"))

let bar  = box(10, 6, rod_len) |> move(-5, -3, 0)
let eye  = cyl(d = 16, h = 8) |> rot(90, 0, 0) |> move(0, 4, 0)
let rod  = comp("rod", union([bar, eye, eye |> move(0, 0, rod_len)]) |> rot(0, -tilt, 0) |> move(crank_r, 0, 0))

let piston = comp("piston", cyl(d = 34, h = 35) |> move(0, 0, h - 10))

assembly "engine" = [block, crank, rod, piston]

mechanism "crank" = [
  ground("block"),
  revolute("main", "block", "crank", at = [0, 0, 0], axis = [0, 1, 0]),
  revolute("pin", "crank", "rod", at = [crank_r, 0, 0], axis = [0, 1, 0]),
  revolute("wrist", "rod", "piston", at = [0, 0, h], axis = [0, 1, 0]),
  slider("bore", "block", "piston", at = [0, 0, h], axis = [0, 0, 1]),
]

// One cylinder, four-stroke: firing TDC at crank angle 270 (the pin straight up; the crank turns
// positive about +Y). Compression gives back what it takes; combustion peaks 15 degrees after TDC.
let area = pi * 34 * 34 / 4
fn wrap(a) = a - 720 * floor((a + 360) / 720)
fn gas(a) = {
  let d = wrap(a - 270)
  let pc = if abs(d) < 180 then 1.8 * (0.5 + 0.5 * cos(d)) ^ 4 else 0
  let pb = if abs(d - 15) < 60 then 4.5 * (0.5 + 0.5 * cos(3 * (d - 15))) else 0
  -area * (pc + pb)
}

// Runs by itself: a short starter torque, then only the gas load (looked up from the simulated
// crank angle) against a speed-proportional brake.
motion "selfrun" {
  kind dynamic
  duration 3
  fps 500
  load "bore" by "main" over 720 = gas(a)
  load "main" = if t < 0.1 then 20 else 0
  brake "main" = brake_c
}
