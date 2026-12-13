// Hex-head bolt: head sits on z = 0..head, the shank hangs below. Used by table.pmod via import.
unit mm
param d   = 8  [3..20] "Nominal diameter"
param len = 30 [8..80] "Shank length"

let head = ngon(6, d * 0.9) |> extrude(d * 0.7)
let shank = cyl(d = d, h = len + d * 0.3) |> move(0, 0, -len)   // runs into the head so the union has no shared face

part "bolt" = (head + shank) |> color("#8a8f98") |> material("metal")
