// Spur gear: trapezoidal teeth built as one polygon, lightening holes, a bore and a keyway.
unit mm
param teeth   = 24 [12..60 step 1] "Tooth count"
param module  = 2 [1..5] "Module (mm per tooth)"
param face    = 14 [6..40] "Face width"
param bore    = 12 [6..30] "Bore diameter"
param holes   = 5 [0..8 step 1] "Lightening holes"

let pitch_r = module * teeth / 2
let tip_r   = pitch_r + module
let root_r  = pitch_r - 1.25 * module
let step    = 360 / teeth

// four points per tooth: root edge, tip edge, tip edge, root edge
let outline = polygon([for k in 0..(4 * teeth):
  {
    let i = floor(k / 4)
    let j = k % 4
    let a = i * step + (if j == 0 then -0.28 else if j == 1 then -0.14 else if j == 2 then 0.14 else 0.28) * step
    let r = if j == 0 or j == 3 then root_r else tip_r
    [r * cos(a), r * sin(a)]
  }])

let web_r   = (root_r + bore / 2) / 2
let web_d   = root_r - bore / 2 - 8
let lighten = if holes > 0 then polar(circle(d = web_d) |> move(web_r, 0), holes) else circle(d = 0.01) |> move(0, 0)
let key_d   = 2.5                       // keyway depth beyond the bore
let keyway  = rect(4, key_d + 3, center = true) |> move(0, bore / 2 + key_d - (key_d + 3) / 2)

let blank = (outline - circle(d = bore) - keyway - lighten) |> extrude(face)

part "gear" = blank |> color("#c8a64a") |> material("metal")

drawing "gear" {
  title "Spur gear"
  sheet A4
  style mechanical
  view front; view top; view iso
  note "Module " + module + ", " + teeth + " teeth, pressure angle 20 deg."
}
