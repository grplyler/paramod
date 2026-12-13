// A sleeve bearing held between washers on a round-head pin.
// Enable thread detail to model the helical shaft and matching nut cutter.
// Keep it off for an exact STEP assembly with nominal diameters.
unit mm
param shaft = 8 [6..12] "Shaft diameter"
param pitch = 1.25 [1..1.5] "Thread pitch"
param threaded = false "Model thread detail (faceted)"
let cap = shaft * 1.8
let smooth = bolt(shaft, 22, cap, 4)
let screw = if threaded then bolt(shaft, 22, cap, 4, pitch) else smooth
let ring = washer(shaft + 0.4, 1, cap + 1)
let sleeve = bearing(shaft + 0.25, 12, cap)
let hex = nut(if threaded then shaft - 1.2 * pitch else shaft + 0.2, 5, cap)
let cut = thread(shaft + 0.2, 22, pitch)
let retainer = if threaded then (hex |> move(0,0,3)) - cut else hex |> move(0,0,3)

assembly "Pivot" = [
    comp("Pin", screw |> material("metal") |> color("steel")),
    comp("Sleeve", sleeve |> material("metal") |> color("#be8f52")) |> move(0,0,9),
    comp("Washer", ring |> material("metal") |> color("silver")) |> linear(2,[0,0,13]) |> move(0,0,8),
    comp("Nut", retainer |> material("metal") |> color("steel")),
]
