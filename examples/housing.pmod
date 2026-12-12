// Flanged bearing housing: a round flange on a hub, a bearing bore with a snap-ring recess,
// a bolt circle and a radial grease port.
unit mm
param bore    = 47 [20..80] "Bearing bore diameter"
param od      = 70 [50..120] "Hub outer diameter"
param flange  = 110 [80..160] "Flange diameter"
param height  = 38 [25..80] "Overall height"
param fl_t    = 10 [6..20] "Flange thickness"
param bolts   = 4 [3..8 step 1] "Bolt count"
param bolt_d  = 9 [5..14] "Bolt hole diameter"

let pcd    = (flange + od) / 4 + 2
// the flange carries its bolt holes in the 2D profile, so the extrusion stays an exact B-rep
let holes2 = polar(circle(d = bolt_d) |> move(pcd, 0), bolts)
let plate  = (circle(d = flange) - holes2) |> extrude(fl_t)
// the hub starts inside the flange so the union has no coplanar faces
let hub    = cyl(d = od, h = height - fl_t / 2) |> move(0, 0, fl_t / 2)
let seat   = cyl(d = bore + 8, h = 6) |> move(0, 0, height - 5)
let port   = cyl(d = 6, h = od) |> rot(-90, 0, 0) |> move(0, 0, fl_t + (height - fl_t) / 2)

let thru   = cyl(d = bore, h = height + 2) |> move(0, 0, -1)

part "housing" = ((plate + hub) - seat - thru - port)
  |> color("#9aa3ae") |> material("metal")

drawing "housing" {
  title "Flanged bearing housing"
  sheet A3
  style mechanical
  view front; view top; view iso
  section A y = 0
  note "Material: grey iron GG25. Bore H7, Ra 1.6. Break all edges 0.5."
}
