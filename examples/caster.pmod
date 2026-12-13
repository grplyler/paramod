// Caster cart: a swivel caster (a nested sub-assembly of stem, fork and wheel) placed four times.
unit mm
param length = 600 [300..1200] "Deck length"
param width  = 400 [200..800] "Deck width"
param wheel_d = 60 [40..100] "Wheel diameter"
param stem_h = 25 [15..50] "Stem height"

let fork_h = wheel_d * 0.8
let drop = stem_h + 6 + wheel_d      // plate underside to the ground

// one caster, built around the origin with its mounting plate on z = 0
let plate = comp("plate", box(50, 50, 4, center = true) |> move(0, 0, -2) |> color("#6b7280") |> material("metal"))
let stem  = comp("stem", cyl(d = 12, h = stem_h) |> move(0, 0, -stem_h) |> color("#9ca3af") |> material("metal"))
// U-shaped fork: a profile in (Y, Z) extruded along X, with a slot for the wheel
let fork_u = rect(26, fork_h, center = true) - (rect(18, fork_h - 5, center = true) |> move(0, -2.5 - 0.5))
let fork  = comp("fork", fork_u |> move(0, fork_h / 2, 0) |> extrude(30) |> rot(axis = [1, 1, 1], a = 120) |> move(-15, 0, -stem_h - fork_h) |> color("#6b7280") |> material("metal"))
let wheel = comp("wheel", cyl(d = wheel_d, h = 14, center = true) |> rot(90, 0, 0) |> move(0, 0, -stem_h - 6 - wheel_d / 2) |> color("#1f2937") |> material("matte"))
let caster = asm("caster", [plate, stem, fork, wheel])

let deck = comp("deck", box(length, width, 18) |> move(0, 0, drop) |> color("wood") |> material("wood"))

assembly "cart" = [
  deck,
  caster |> move(35, 35, drop) |> grid(2, 2, length - 70, width - 70),
]

drawing "cart" {
  title "Caster cart"
  view front; view top; view iso
}
drawing "caster 1" {
  title "Swivel caster"
  view front; view right; view iso
}
