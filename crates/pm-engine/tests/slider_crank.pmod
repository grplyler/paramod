unit mm
param crank_r = 20 [10..30] "Crank radius"
param rod_len = 120 [80..200] "Connecting rod length"
param rpm = 60 [1..600] "Crank speed"

// Wrist pin height when the crank pin is level with the main bearing.
let h = sqrt(rod_len * rod_len - crank_r * crank_r)
let tilt = asin(crank_r / rod_len)

let web    = box(60, 6, 225) |> move(-30, 12, -45)
let base   = box(120, 40, 10) |> move(-60, -25, -50)
let sleeve = (cyl(d = 46, h = 90) |> move(0, 0, 85)) - (cyl(d = 36, h = 92) |> move(0, 0, 84))
let block  = comp("block", union([web, base, sleeve]))

let disk  = cyl(r = 30, h = 10) |> rot(90, 0, 0) |> move(0, 5, 0)
let pin   = cyl(d = 10, h = 22) |> rot(90, 0, 0) |> move(crank_r, 11, 0)
let crank = comp("crank", disk + pin)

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

motion "run" {
  duration 1
  fps 24
  drive "main" = 360 * rpm / 60 * t
}
