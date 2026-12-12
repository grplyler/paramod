// Mounting bracket: a perforated base plate with a gusset rib and a mounting boss.
unit mm
param width = 80 [40..200] "Width"
param depth = 50 [30..120] "Depth"
param thick = 6 [2..20] "Plate thickness"
param holes = 4 [2..12 step 1] "Hole count"

let plate = rect(width, depth, r = 6) |> extrude(thick)
let hole  = cyl(d = 6, h = thick + 2) |> move(0, depth / 2, -1)
let row   = union([for i in 0..holes: hole |> move(lerp(10, width - 10, i / (holes - 1)), 0, 0)])

part "bracket" = (plate - row) |> color("#b8bec9") |> material("metal")

drawing "bracket" {
  title "Mounting bracket"
  sheet A3
  view front; view top; view iso
  section A y = depth / 2
  note "Material: aluminium 6061. Break all edges 0.5."
}
