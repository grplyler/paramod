// Pip | low toddler chair. All dimensions in inches.
// Bevel arm ends and rear apron top. Lay out rear posts along the grain. Joinery and hardware omitted. Ease remaining exposed edges
// after assembly, leaving glue faces and panel seams square.
unit in
param seatHeight = 7 [6..7.5 step 0.25] "Seat height (in)"
param width = 12 [11..14 step 0.5] "Outside width (in)"

param seatBoards = 4 [3..4 step 1] "Seat boards (3 = 7.5 in, 4 = 10 in)"

param recline = 10 [5..15 step 1] "Back tilt from vertical (degrees)"

let post = 1.5
let board = 2.5
let thick = 0.75
let depth = seatBoards * board
let span = width - 2 * post
let seatBase = seatHeight - thick
let frontHeight = seatHeight + board
let slope = tan(recline)
let backRun = 3 * board
let edgeRadius = 0.125
let setback = backRun * sin(recline)
let tallLeg = seatHeight + backRun * cos(recline)
// The long rear edge runs along a factory edge of the 2x4.
// Measure stock width perpendicular to it and length along it.
let footDepth = post
let ripWidth = footDepth * cos(recline) + seatHeight * sin(recline)
let blankLength = backRun + seatHeight * cos(recline) + footDepth * sin(recline)
let rearTop = setback + ripWidth * cos(recline)
let rearHeight = tallLeg - ripWidth * sin(recline)
let armLength = depth + (board + post) * slope
let sideLength = depth - post
let sage = "#52847A"
let maple = "#E9B87D"
fn timber(s, finish) = s |> material("wood") |> color(finish)
fn leg(h) = rect(post, post, r = 0.125) |> extrude(h) |> timber(sage)

// Sketch in side view (depth, height) and sweep across the chair.
fn across(points, w) = polygon(points) |> extrude(w) |> rot(90, 0, 90)
let upright = across([[0,0], [footDepth,0], [rearTop,rearHeight],
    [setback,tallLeg], [0,seatHeight]], post)

// Continuous front posts pass through the leading seat board.
let armBlank = rect(post, post, r = 0.25) |> extrude(armLength + 1) |> rot(-90, 0, 0) |> move(0, 0, post)
let bevel = across([[depth + (board - 1)*slope,-1], [armLength + 2,-1],
    [armLength + 2,post + 1], [armLength + slope,post + 1]], post + 2) |> move(-1,0,0)
let arm = comp("Armrest 2x2", (armBlank - bevel) |> timber(maple))
let front = comp("Front leg 2x2", leg(frontHeight))
let rear = comp("Rear post 2x4", upright |> timber(sage))
let side = comp("Side apron 1x3", box(thick, sideLength, board) |> timber(sage))
let cross = comp("Front apron 1x3", box(span, thick, board) |> timber(sage))
// Match the underside of the lowest tilted board.
let rearApron = comp("Rear apron 1x3", across([[0,0], [thick,0],
    [thick,board - thick*slope], [0,board]], span) |> timber(sage))
let seatBlank = rect(thick, board, r = 0.125) |> extrude(width) |> rot(0, 90, 0) |> move(0, 0, thick)
let seat = comp("Seat 1x3", seatBlank |> timber(maple))
// Cut through both front corners, extending cutters beyond the outside faces.
let notch = box(post + 1, post + 1, thick + 2) |> move(-1, -1, -1)
let frontSeat = comp("Notched seat 1x3", (seatBlank - notch - (notch |> move(width - post + 1, 0, 0))) |> timber(maple))
let back = comp("Back 1x3", rect(thick, board, r = edgeRadius) |> extrude(span) |> rot(0, 90, 0) |> move(0, 0, thick) |> rot(90, 0, 0) |> move(0, thick, 0) |> timber(maple))

// The rear apron rises to the seat surface, closing the space under the back.
assembly "Pip" = [
  [for x in [0, width - post]: asm("Side", [
    front, rear |> move(0, depth, 0),
    arm |> move(0, 0, frontHeight),
    side |> move((post - thick)/2, post, seatBase - board)
  ]) |> move(x, 0, 0)],
  cross |> move(post, (post - thick)/2, seatBase - board),
  rearApron |> move(post, depth, seatHeight - board),
  frontSeat |> move(0, 0, seatBase),
  [for i in 1..seatBoards: seat |> move(0, i * board, seatBase)],
  [for i in 0..3: back |> move(0, 0, i * board) |> rot(-recline, 0, 0) |> move(post, depth, seatHeight)]
]

drawing "Pip" {
  title "Pip | Toddler armchair"
  sheet Tabloid
  view front; view right; view top; view iso
  note "All sizes in inches, including parts list"
  note "2x2 legs 2 x " + frontHeight + ", arms 2 x " + round(armLength*1000)/1000
  note "2x4 blanks 2 x " + ceil(blankLength*16)/16 + " min. Rip to " + round(ripWidth*1000)/1000
  note "Rear edge along grain. Square top. Foot depth " + footDepth
  note "1x3 seat " + seatBoards + " x " + width + ", back 3 x " + span + ", aprons 2 x " + sideLength + " and 2 x " + span
  note "Front seat: notch both front corners 1.5 x 1.5 through."
  note "Rear slope " + recline + " deg. Front taper starts at " + seatHeight
  note "Bevel feet, arm ends and rear apron " + recline + " deg."
  note "Concept only. Verify joints, strength and stability before use."
}
