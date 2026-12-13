// Plate with a gusset: two constraint-solved sketches on different planes, driven by shared params.
unit mm
param width = 70 [40..120] "Plate width (also the gusset base)"
param depth = 40 [25..80] "Plate depth"
param thick = 6 [3..15] "Material thickness"
param rise  = 35 [15..80] "Gusset height"
param hole  = 8 [4..16] "Hole diameter"

// Base plate, on the XY plane. The guesses are rough on purpose: the constraints decide.
let base = sketch {
  point a = [0, 0]; point b = [60, 2]; point c = [58, 30]; point d = [1, 31]
  line ab = a b; line bc = b c; line cd = c d; line da = d a
  point h = [30, 20]; circle bore = h 4
  fix a
  horizontal ab; vertical bc; horizontal cd; vertical da
  length ab = width; length bc = depth
  radius bore = hole / 2
  dx a h = width / 2; dy a h = depth / 2
}

// Gusset, on the XZ plane moved to the plate's back edge (the xz normal points to -Y).
let rib = sketch on xz offset -depth {
  point p = [0, 0]; point q = [60, 0]; point r = [2, 30]
  line pq = p q; line qr = q r; line rp = r p
  fix p
  horizontal pq; vertical rp
  length pq = width; length rp = rise
}

part "plate"  = base |> extrude(thick) |> color("#b8bec9") |> material("metal")
part "gusset" = rib |> extrude(thick) |> move(0, 0, thick) |> color("#9aa3b2") |> material("metal")

drawing "plate" {
  title "Plate"
  view top; view front; view iso
}
