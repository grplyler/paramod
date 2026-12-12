// Electronics enclosure: a filleted, shelled case with vent slots, four screw bosses and a lid.
unit mm
param length = 100 [60..200] "Length"
param width  = 64 [40..120] "Width"
param height = 36 [20..80] "Height (base and lid)"
param wall   = 2.4 [1.2..5] "Wall thickness"
param corner = 5 [1..10] "Corner radius"
param vents  = 6 [0..12 step 1] "Vent slots"
param vented = true "Cut vent slots"
param lift   = 14 [0..60] "Lid lift (exploded view)"

let split = height * 0.7                    // the lid takes the top 30 percent

let shell_body = box(length, width, height, center = true) |> move(0, 0, height / 2) |> fillet(corner) |> shell(wall)
let base_keep  = box(length + 2, width + 2, split + 1, center = true) |> move(0, 0, (split - 1) / 2)
let lid_keep   = box(length + 2, width + 2, height - split + 1, center = true) |> move(0, 0, split + (height - split + 1) / 2)

let slot_cut = box(2.4, width + 2, 12, center = true) |> move(0, 0, split / 2)
let vent_row = linear(slot_cut, vents, [5, 0, 0]) |> move(-(vents - 1) * 2.5, 0, 0)

let base_raw = shell_body & base_keep
let base_v   = if vented then base_raw - vent_row else base_raw

let boss = cyl(d = 7, h = split - wall - 1) |> move(length / 2 - 9, width / 2 - 9, wall)
let bosses = union([boss, boss |> mirror("x"), boss |> mirror("y"), boss |> mirror("x") |> mirror("y")])

part "base" = (base_v + bosses) |> color("#3c4a5c") |> material("plastic")
part "lid"  = ((shell_body & lid_keep) |> move(0, 0, lift)) |> color("#566a82") |> material("plastic")

drawing "base" {
  title "Enclosure base"
  sheet A3
  style mechanical
  view front; view top; view right; view iso
  section A y = 0
  note "Material: ABS, wall " + wall + " mm."
}
