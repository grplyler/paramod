// Garden pavilion: a slab, a row of columns on the front and back, a flat soffit and a gabled roof.
// Feet: a 12 ft x 12 ft plan with a 9 ft eave.
unit ft
param width   = 12 [8..24] "Plan width (X)"
param depth   = 12 [8..24] "Plan depth (Y)"
param height  = 9 [7..14] "Eave height"
param rise    = 3.5 [1.5..8] "Roof rise"
param columns = 3 [2..6 step 1] "Columns per side"
param col_d   = 0.6 [0.35..1.2] "Column diameter"
param overhang = 1.25 [0.5..3] "Roof overhang"

let slab_t   = 0.5
let soffit_t = 0.7
let inset    = 0.9

let slab    = box(width + 2, depth + 2, slab_t, center = true) |> move(0, 0, slab_t / 2)
let col     = cyl(d = col_d, h = height - slab_t / 2 - soffit_t / 2) |> move(0, 0, slab_t / 2)
let xs      = [for i in 0..columns: lerp(-width / 2 + inset, width / 2 - inset, i / (columns - 1))]
let front   = union([for x in xs: col |> move(x, -(depth / 2 - inset), 0)])
let back    = union([for x in xs: col |> move(x, depth / 2 - inset, 0)])

let ceiling = box(width, depth, soffit_t, center = true) |> move(0, 0, height - soffit_t / 2)
let roof_w  = width + 2 * overhang
let roof    = polygon([[-roof_w / 2, 0], [roof_w / 2, 0], [0, rise]]) |> extrude(depth + 2 * overhang)
                |> rot(90, 0, 0) |> move(0, depth / 2 + overhang, height - 0.3)

part "pavilion" = (slab + front + back + ceiling + roof) |> color("#d8d2c4") |> material("matte")

drawing "pavilion" {
  title "Garden pavilion"
  sheet ArchD
  style architectural
  view top label "PLAN"
  view front label "FRONT ELEVATION"
  view right label "SIDE ELEVATION"
  note "Dimensions in feet and inches."
}
