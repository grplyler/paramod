// Table: a top, four legs placed from one definition, and bolts imported from parts/bolt.pmod.
unit mm
param width  = 900 [500..1600] "Top width"
param depth  = 500 [300..900] "Top depth"
param height = 720 [400..1000] "Overall height"
param leg    = 50  [30..90] "Leg size"
param inset  = 30  [10..100] "Leg inset from the edge"
param bolts  = 3 [1..6 step 1] "Bolts per leg"

import "parts/bolt.pmod" as bolt

let top_t = 25
let top  = comp("top", box(width, depth, top_t) |> move(0, 0, height - top_t) |> color("wood") |> material("wood"))
let post = comp("leg", box(leg, leg, height - top_t) |> color("#6b4a2f") |> material("wood"))

// leg centres sit `inset` + half a leg from the edges
let dx = width / 2 - inset - leg / 2
let dy = depth / 2 - inset - leg / 2
let screw = bolt(d = 6, len = 30)
// a ring of bolts around the origin; the head sits on the top, the shank sinks 30 mm into it
let ring = polar(screw |> move(leg * 0.28, 0, 0), bolts)

assembly "table" = [
  top,
  post |> on(top, side = "bottom") |> grid(2, 2, 2 * dx, 2 * dy) |> move(-dx, -dy, 0),
  ring |> on(top, side = "top", offset = -30) |> grid(2, 2, 2 * dx, 2 * dy) |> move(-dx, -dy, 0),
]

drawing "table" {
  title "Table"
  view front; view top; view iso
  note "Parts list lists every distinct part with its quantity."
}
