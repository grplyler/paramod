// Five-knuckle butt hinge. The open leaves lie in the XZ plane.
// Play "Swing" to fold the door leaf onto the jamb and open it again.
unit mm
param height = 89 [76..120] "Leaf height (mm)"
param span = 89 [76..110] "Open width (mm)"
param gauge = 3.4 [3.2..3.5] "Leaf thickness (mm)"
param clearance = 0.2 [0.1..0.5] "Diametral pin clearance (mm)"
param travel = 180 [30..180] "Swing (degrees)"

let outer = 5
let shaft = 2.5
let bore = shaft + clearance / 2
let inset = 0.35
let root = outer + 0.6
let shim = 0.8
let length = (height - 4 * shim) / 5
let pitch = length + shim

// A rounded blank and three staggered 5 mm holes with 10 mm flush seats for flat-head screws.
// Local +Z points from the mounting surface toward the screw heads.
let blank = rect(span / 2 - root, height, r = 3) |> extrude(gauge) |> move(root, 0, 0)
let drill = hole(d = 5, h = gauge, countersink = 10)
let plate = (blank - (drill |> move(span / 2 - 12, 12, 0))
                   - (drill |> move(18, height / 2, 0))
                   - (drill |> move(span / 2 - 12, height - 12, 0)))
    |> rot(90, 0, 0) |> move(0, gauge + inset, 0)

// Alternate the barrels on a common vertical axis.
// Relieve the connecting neck slightly on all four sides.
let web = box(7, gauge - 0.3, length - 0.7) |> move(2.9, inset + 0.15, 0.35)
let lug = (polygon([[bore,0],[outer,0],[outer,length],[bore,length]]) |> revolve()) + web
fn leaf(first, count) = (plate + (lug |> linear(count, [0, 0, 2 * pitch])
    |> move(0, 0, first * pitch))) |> color("#cf9c57") |> material("metal")

// Lift-out steel pin with a bevelled head and a lead-in on its lower end.
let pin = polygon([[0,-0.8],[2,-0.8],[shaft,-0.3],[shaft,height],
    [5.4,height],[5.4,height+1.3],[4.6,height+2.1],[0,height+2.1]])
    |> revolve() |> color("#939da6") |> material("metal")
let thrust = washer(d = 5.6, outer = 9.8, h = shim)
    |> color("#68503c") |> material("metal") |> density(8800)

assembly "Hinge" = [
    asm("Frame", [
        comp("Jamb leaf", leaf(0, 3) |> mirror("x")),
        comp("Pin", pin),
        comp("Thrust washer", thrust) |> linear(4, [0, 0, pitch]) |> move(0, 0, length),
    ]),
    comp("Door leaf", leaf(1, 2)),
]

// The seated pin and thrust washers stay with the jamb during the study.
mechanism "Pivot" = [
    ground("Hinge/Frame"),
    revolute("Fold", "Hinge/Frame", "Door leaf", at = [0,0,0], axis = [0,0,-1], min = 0, max = 180),
]
motion "Swing" {
    duration 4
    fps 60
    drive "Fold" = travel * (1 - cos(90 * t)) / 2
}
