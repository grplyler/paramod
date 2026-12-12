// Recessed-panel wall: bays of sunk panels between stiles, with a base board and a crown, in inches.
// Modelled on a stage backdrop. Built from boxes only, so the STEP export is an exact B-rep.
unit in
param bays    = 3 [1..6 step 1] "Bays"
param bay_w   = 44 [30..60] "Bay width"
param height  = 96 [84..120] "Wall height"
param stile   = 4 [2..8] "Stile width between bays"
param lower_h = 24 [12..40] "Lower panel height"
param recess  = 0.75 [0.25..1.5] "Panel recess depth"
param thick   = 3 [1.5..6] "Wall thickness"

let length  = bays * bay_w + (bays + 1) * stile
let base_h  = 6
let crown   = 5
let rail    = 4
let lower_z = base_h + rail
let upper_z = lower_z + lower_h + rail
let upper_h = height - crown - rail - upper_z

fn bay_x(i) = stile + i * (bay_w + stile)
// a pocket box that pokes out through the wall face (y < 0), so the cut is a clean through-face cut
fn pocket(i, z, h) = box(bay_w, recess + 1, h) |> move(bay_x(i), -1, z)

let pockets = union([for i in 0..bays: pocket(i, lower_z, lower_h)]) + union([for i in 0..bays: pocket(i, upper_z, upper_h)])

// the wall stays clear of floor and ceiling lines so it shares no faces with the trim
let wall   = box(length, thick, height - 2) |> move(0, 0, 1)
let baseb  = box(length + 2, 1.5, base_h) |> move(-1, -1.25, 0)
let crownb = box(length + 4, 3, crown) |> move(-2, -2.75, height - crown)

part "wall" = ((wall - pockets) + baseb + crownb) |> color("#e6e1d6") |> material("matte")

drawing "wall" {
  title "Recessed-panel wall"
  sheet ArchD
  style architectural
  view front label "FRONT ELEVATION"
  view top label "PLAN"
  view right label "SIDE ELEVATION"
  section A x = stile + bay_w / 2
  note "All dimensions in inches."
  note "Wall is " + length + " in long and " + height + " in high; panels recessed " + recess + " in."
}
