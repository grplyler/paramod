# Pmod language reference (v0)

Pmod is a small functional language for parametric solids. One `.pmod` file is one model. Everything
is an immutable expression; there are no statements with side effects. Comments are `// ...`.
Newlines and `;` both end a top-level item; whitespace is otherwise free.

Lengths are plain numbers in the file's unit. Angles are degrees. Z is up, X is right, Y is depth
(the front view looks along +Y).

## Top level

```
unit mm                                   // mm | cm | m | in | ft, default mm; at most once, first
param width  = 80 [40..200] "Overall width"        // number with range
param holes  = 4 [1..12 step 1] "Hole count"       // stepped (integer) number
param vented = true "Add vent slots"               // bool
param style  = "round" in ["round", "square"] "Corner style"   // choice
let wall = 3                              // constant; may use params and earlier lets
fn rib(l, h, t = wall) = polygon([[0,0],[l,0],[0,h]]) |> extrude(t)
part "body" = EXPR                        // a named output solid; any number of parts
import "bolt.pmod" as bolt                // another model, see Components and assemblies
assembly "table" = [ ... ]                // a tree of placed components, see below
mechanism "m" = [ ... ]                   // joints between its parts; motion "run" { }, see Mechanisms and motion
drawing "body" { ... }                    // see Drawings
```

The range, `step` and the doc string of a `param` are optional. A param's default must be a
literal (the app rewrites it when the user moves a slider).

## Expressions

- Literals: `12`, `1.5`, `true`, `"text"`, lists `[a, b, c]`. A point or vector is a list: `[x, y]`, `[x, y, z]`.
- A number may carry a unit suffix, converted to the file unit: `2in`, `10mm`, `1ft`, `0.5m`.
- Arithmetic `+ - * / % ^`, comparison `== != < <= > >=`, logic `and or not`.
- `if c then a else b`.
- Block with local names: `{ let a = 1; let b = a * 2; a + b }` (value is the last expression).
- Call: `f(a, b)`, with named arguments after positional ones: `cyl(r = 3, h = 10)`.
- Pipe: `x |> f(a, b)` is `f(x, a, b)`. Chains read top to bottom.
- Range: `0..n` (exclusive), `0..=n` (inclusive). List comprehension: `[for i in 0..n: expr]`,
  with a filter: `[for i in 0..n if i % 2 == 0: expr]`. Index `xs[i]`, length `len(xs)`.
- On solids and on profiles: `a + b` union, `a - b` difference, `a & b` intersection.

Math: `sin cos tan asin acos atan atan2` (degrees), `sqrt abs min max floor ceil round lerp(a,b,t)
clamp(x,lo,hi) sum(list)`, `str(x)` (number to text; `"a" + 3` also works), constant `pi`.
A line break ends an item, except after an operator, `,` or `=`, and before `|>`, `and`, `or`,
`then`, `else`, so long pipelines can be split across lines. Inside `( )` and `[ ]` line breaks are
ignored. A failing item reports its error and the rest of the file still evaluates; names bound by
a failed `let` stay silent in later errors.

## Solids

| Call | Result |
| --- | --- |
| `box(x, y, z, center = false)` | Box from the origin corner, or centered |
| `cyl(r \| d, h, center = false)` | Cylinder along Z from z = 0 |
| `cone(r1, r2, h)` | Cone or frustum along Z |
| `sphere(r \| d)` | Sphere at the origin |
| `torus(R, r)` | Ring radius `R`, tube radius `r`, around Z |
| `extrude(profile, h, twist = 0, scale = 1, sym = false)` | Profile swept up Z (a placed sketch: along its plane normal). Negative `h` goes the other way; `sym = true` centres the solid on the profile's plane |
| `revolve(profile, angle = 360)` | Profile's x is radius, y is height; swept around Z (a placed sketch: around its v axis) |

## Mechanical parts and cutters

Dimensions follow the model unit. Each call returns a solid along +Z. Subtract
a `hole` from the stock, placing the origin on its lower face. The seat opens
on the upper face at `z = h`. The tool extends 1% of `h` beyond both faces.

```
let stock = rect(60, 30, r = 3) |> extrude(5)
let flush = hole(d = 5, h = 5, countersink = 10, angle = 90)
let flat = hole(d = 5, h = 5, counterbore = 9, depth = 2)
part "plate" = stock - (flush |> move(15,15,0)) - (flat |> move(45,15,0))
```

| Call | Geometry |
| --- | --- |
| `hole(d, h)` | Straight through cutter of diameter d for thickness h |
| `hole(d, h, countersink = D, angle = 90)` | Taper to diameter D at the face, included angle in degrees |
| `hole(d, h, counterbore = D, depth = t)` | Flat-bottom seat of diameter D and depth t |
| `washer(d, h, outer)`, `bearing(d, h, outer)` | Washer or plain sleeve bearing with bore d and outside diameter outer |
| `bolt(d, h, head_d, head_h, pitch = ...)` | Round head above a shank of length h. Omit pitch for a smooth nominal shank |
| `nut(d, h, across)` | Hex nut with smooth bore d and width across flats |
| `thread(d, h, pitch, depth = 0.6 * pitch, left = false)` | Single-start helical V thread with major diameter d and radial depth. Subtract a matching tool for an internal thread |

Seat diameter must exceed d and seat depth must be less than h. Separate holes
within a box or extruded rectangle (including rounded corners) use a direct
B-rep construction. Cut in local XY before rotating the finished plate.
Other cuts use general booleans. The kernel can also sweep the combined outline
of two axis-aligned boxes with a shared extent on one axis.

Thread detail uses the SDF mesher and gives faceted STEP. Use nominal smooth
parts for exact STEP. These are dimension-driven models, with no implied thread
standard or fit. Explicit imports of the same name take precedence. See the
`hardware` and `door_hinge` examples.

## Profiles (2D)

`rect(w, h, center = false, r = 0)` (corner at the origin unless `center`; `r` is clamped to half the
short side), `circle(r | d)` and `slot(length, width)` and `ngon(n, r)` (centered on the origin; the
slot lies along X with round ends and `length` is overall; the ngon's first corner is on +X),
`polygon(points)` (as given), `offset(profile, d)`, and `sketch { ... }` (below). Profiles take `+ - &` and the
2D forms of `move`, `rot`, `scale`, `mirror`.

## Transforms and combinators

- `move(s, x, y, z)` or `move(s, [x, y, z])`; `rot(s, x, y, z)` (degrees about X then Y then Z) or
  `rot(s, axis = [0,0,1], a = 30)`; `scale(s, k)` or `scale(s, x, y, z)`; `mirror(s, "x" | "y" | "z")`.
- `union(list)`, `diff(a, list)`, `inter(list)` for lists; the operators for pairs.
- Patterns: `linear(s, n, [dx, dy, dz])`, `polar(s, n, axis = "z", angle = 360)`,
  `grid(s, nx, ny, dx, dy)`. Each returns the union of the copies (at most 10000). `polar` spreads
  `n` copies over `angle` (a full circle leaves no duplicate at the end; a partial arc puts the first
  and last copy on its ends); `axis` is `"x" | "y" | "z"` or a vector, through the origin.
  `mirror(s, axis)` flips across the plane through the origin with that normal. Patterns and
  transforms also work on 2D profiles (about the Z axis for `polar`).
- Soft ops (built with the SDF kernel): `fillet(s, r)` rounds every edge, `shell(s, t)` hollows to
  wall `t`, `offset(s, d)` grows or shrinks, `blend(a, b, k)` is a smooth union with radius `k`.
- Looks: `color(s, "#c0c4cc")` (`#rgb`, `#rrggbb`, `#rrggbbaa`, a colour name such as `red`,
  `silver`, `steel`, `wood`, or `[r, g, b]` in 0..1); `material(s, "metal" | "plastic" | "matte" | "glass" | "wood")`; `density(s, kg_per_m3)` sets the mass density used by motion studies (see Mechanisms and motion).
  A part has one colour and material: combining solids keeps the first one that was set.
- A `part` must be a solid; a 2D profile is an error (extrude or revolve it). Everything is checked:
  sizes and radii must be > 0, counts whole numbers, and every error carries line and column.

## Sketches (constraint solved)

```
let plate = sketch {
  point a = [0, 0]; point b = [60, 2]; point c = [58, 30]; point d = [1, 31]   // initial guesses
  line ab = a b; line bc = b c; line cd = c d; line da = d a
  fix a
  horizontal ab; vertical bc; horizontal cd; vertical da
  length ab = width; length bc = 30
}
```

Entities: `point`, `line p q`, `arc center start end`, `circle center r`. Constraints: `fix p`,
`coincident p q`, `horizontal l`, `vertical l`, `distance p q = d`, `dx p q = d`, `dy p q = d`,
`length l = d`, `parallel l m`, `perpendicular l m`, `angle l m = a`, `equal l m`, `radius e = r`,
`tangent l e`, `on p e`, `midpoint p l`. Put `construction` before `line`, `arc` or `circle` to make
geometry that takes part in constraints but not in the outline (`construction line axis = a c`). `fix p = [x, y]` pins a point somewhere other than its
guess. Values may use params and lets. The outline is the closed loop of lines and arcs: edges are
chained from the first one, in declaration order, wherever their end points meet (same point or
tied by `coincident`). Extra loops and `circle name = center r` entities become holes in the
largest loop. An under-constrained sketch still solves and warns with its free degrees of freedom;
an unclosed outline is an error. The result is a path whose last segment ends exactly at its start.

### Sketch planes

```
let side = sketch on xz offset 10 {        // planes: xy (default), xz, yz; offset is an expression
  point a = [0, 0]; point b = [40, 0]; point c = [40, 25]
  line ab = a b; line bc = b c; line ca = c a
  construction line axis = a c              // constrains, but is not part of the profile
  fix a; horizontal ab; vertical bc; length ab = width
}
part "rib" = side |> extrude(thick)         // extrudes along the plane normal from the plane
```

Plane axes (u, v, normal): `xy` = (X, Y, +Z); `xz` = (X, Z, -Y), drawn as seen from the front;
`yz` = (Y, Z, +X). The plane sits `offset` along its normal. `extrude(p, h, sym = false)`: negative
`h` goes the other way, `sym = true` centres the solid on the plane. `revolve` of a placed sketch
turns around the sketch's v axis (its u coordinate is the radius). A sketch value is still a profile
everywhere else (`+ - &`, `offset`, `move`, ...), where its plane is ignored. A sketch without `on`
lies in the XY plane at offset 0.

## Components and assemblies

```
import "bolt.pmod" as bolt                  // another model; relative to this file

let top = comp("top", box(width, depth, 20) |> move(0, 0, height))
let leg = comp("leg", cyl(d = 40, h = height))
let m8  = bolt(d = 8, len = 30)             // the imported model with params overridden

assembly "table" = [
  top,
  leg |> grid(2, 2, width - 80, depth - 80) |> move(40, 40, 0),   // 4 instances, one definition
  [for i in 0..4: m8 |> on(top, side = "top") |> move(20 + i * 50, 20, 0)],
]
```

- `comp(name, solid)` makes a component: a named solid that can be placed many times. Colour and
  material come from the solid. Components are not solids: they take placement, not booleans.
- `move`, `rot`, `scale`, `mirror` on a component (or an assembly value) place an instance; the
  definition is shared. `linear`, `polar`, `grid` on a component give a list of instances, not a
  union; transforms and patterns also apply to a list of instances.
- `asm(name, [children])` groups components, instances and other assemblies into a sub-assembly
  value that can itself be placed and patterned. Nested lists are flattened.
- `import "file.pmod" as name` binds a function: `name(param = value, ...)` evaluates that file
  with the overrides (by name only) and returns its parts and assemblies as one assembly value
  called `name`; a file that is just one `assembly` gives that assembly's children directly. The
  path is relative to the importing file's folder, a file's own `unit` is converted to ours, and a
  missing file, a bad override, an error inside the file or an import cycle is a diagnostic (the rest
  of the file still evaluates). Calls with the same overrides are evaluated once.
- Top level `assembly "name" = [children]` outputs the tree. Each instance becomes a `Part` whose
  shape is `Transform(placement, definition)`, `path` is the assembly names above it and `def` is
  the component name. Instances are named after the component, numbered when repeated among the
  same parent ("leg 1".."leg 4"); a sub-assembly placed more than once is numbered the same way
  ("caster 1", "caster 2"). Parts and assemblies can sit in one file.
- Placement helpers, plain expressions so they follow params: `bbox(s)` returns
  `[min, max, size, center]` (each `[x, y, z]`) of a solid, component, assembly or list of them;
  `on(s, target, side = "top", offset = 0)` moves `s` so it sits centred against that side of
  `target` (`top bottom left right front back`), touching, plus `offset` away from it. `s` can be a
  solid, a component or an assembly.

## Mechanisms and motion

Joints between the parts of an assembly, and studies that move them. Spec of the data:
`docs/motion.md`.

```
// density
part "slug" = box(10, 10, 10) |> density(11340)        // kg/m^3

mechanism "engine" = [
  ground("block"),
  revolute("main", "block", "crank", at = [0, 0, 0], axis = [1, 0, 0]),
  [for i in 0..8: [
    revolute("pin " + str(i + 1), "crank", "rod " + str(i + 1), at = pin(i), axis = [1, 0, 0]),
    slider("bore " + str(i + 1), "block", "piston " + str(i + 1), at = wrist(i), axis = bore_axis(i)),
  ]],
  gear("cam drive", "main", "cam", ratio = 0.5),
]

motion "run" {
  mechanism "engine"          // optional when the file has one mechanism
  duration 2                  // seconds, default 1
  fps 60                      // default 30
  drive "main" = 360 * rpm / 60 * t
  load "bore 1" = gas_force(360 * rpm / 60 * t)
  load "bore 2" by "main" over 720 = gas_force(a)   // follows the crank angle a (degrees), not time
  brake "main" = 0.8          // -0.8 N·m per rad/s of the joint's speed (dynamic studies)
  kind kinematic              // or dynamic; default kinematic
  gravity [0, 0, -9.81]       // m/s^2; `gravity off`; default off (kinematic) or [0, 0, -9.81] (dynamic)
}
```

- A `mechanism "name" = [...]` is a list (nested lists and comprehensions flatten) of `ground(body)`
  and joints `fixed`, `revolute`, `slider`, `cylindrical`, `ball`, written
  `kind(name, a, b, at = [x, y, z], axis = [x, y, z], min = .., max = ..)`, plus
  `gear(name, driver_joint, driven_joint, ratio, offset = 0)`, which sets
  `driven = ratio * driver + offset` in the units below. `at` and `axis` are world points and
  directions in the as-built pose and ordinary expressions, so the joints follow the params;
  `axis` need not be a unit vector. `at` is needed for `revolute`, `cylindrical` and `ball`;
  `axis` for `revolute`, `slider` and `cylindrical`; `min` and `max` (both or neither) limit the
  joint value. The as-built pose is joint value 0, and the joint value is body `b` relative to `a`.
- Units: revolute and cylindrical values (and `min`, `max`, `offset`, `drive`) are in degrees; slider
  values in the model unit. Loads are N along a slider and N·m about a revolute, as given.
  `Scene` carries radians and the model unit; the conversions, including the `gear` ratio, are done here.
- A body is named by an instance name (`"rod 1"`), an assembly path (`"engine/valvetrain"`: every part
  beneath it moves as one body), or a component name with exactly one instance. A bare name matches at
  any depth when the root-anchored path does not; a name that matches several places is an
  ambiguity error (write the full path). A part may belong to only one body. Parts in no joint belong
  to the ground. Bodies are looked up in the finished part list, so a mechanism may sit anywhere in
  the file; an unknown name, a joint from a body to itself, a duplicate joint name, a zero axis or a
  gear naming a missing joint is an error, and the rest of the model still builds.
- Every mechanism needs a ground. Without `ground(..)` the body that no joint moves (never the `b`
  of a joint) is used when there is exactly one; otherwise there is a warning, because the whole
  mechanism would float with six extra degrees of freedom.
- `drive "joint" = expr` and `load "joint" = expr` take any expression of `t` (seconds), the params
  and functions, sampled at `k / fps` for every frame `k`, and land in `Driver::samples` /
  `Load::samples`. The joint name is a string expression. Fixed and ball joints cannot be driven or
  loaded. The study is stored in `Scene::motions` as `(mechanism name, study)`; the study's own name
  is `MotionStudy::name`. A kinematic study with no `drive` warns.
- `load "joint" by "other" over P = expr` is a state-dependent load: `expr` is a function of `a`, the
  value of joint `other` (degrees for a revolute or cylindrical joint, the model unit for a slider),
  sampled at 1440 evenly spaced values of `a` over `[0, P)` and repeated every `P`. It lands in
  `MotionStudy::state_loads` (`StateLoad { joint, by, period, table }`, period in radians or model
  units). Dynamic studies look it up from the simulated value of `other` at every physics step, so a
  crank under gas loads fires at its own angle; kinematic studies use it in the driver efforts from
  each frame's joint values. `t` is not bound in it. A joint may have one time `load`, one
  `load .. by` and one `brake` at once; they add.
- `brake "joint" = c` (c >= 0, evaluated once) is a load of `-c` times the joint's rate: N·m per
  rad/s on a revolute, N per model unit per second on a slider. It lands in
  `MotionStudy::dampers` (`Damper { joint, coefficient }`, serde default, so older studies load).
  In a kinematic study it adds `c` times the driven rate to the driver effort.
- Mass: `density(solid, kg_per_m3)` on a solid or component; otherwise the material default (metal
  7850, plastic 1200, wood 600, glass 2500, matte 1000). `Scene::densities` has one entry per part,
  in part order, always filled.

## Drawings

```
drawing "bracket" {
  title "Mounting bracket"
  sheet A3                  // A4 A3 A2 A1 Letter Tabloid ArchC ArchD; omit for Letter (8.5 x 11 in landscape)
  scale 1:2                 // omit to fit automatically
  style mechanical          // mechanical | architectural
  view front; view top; view right; view iso
  view front hidden         // show hidden lines dashed
  section A x = width / 2   // cut plane x|y|z = offset
  note "Break all edges 0.5"
}
```

Views are `front back left right top bottom iso`. Dimensions are placed automatically.
A view may carry modifiers after its name: `hidden` (dashed hidden lines), `nodims`,
`label "PLAN"`, `scale 1:4`. Titles and notes are string expressions, so `note "Width " + width`
works. `scale 1:2` means paper:model (stored as 0.5). The drawing's name is what it shows: a part,
a component (one definition, alone), or an assembly (every instance beneath it, with a parts list
of item, name and quantity). A name that matches none of them is a warning. A sub-assembly placed
several times ("caster 1".."caster 4") matches its base name too: `drawing "caster"` shows the
first copy, `"caster 3"` a particular one.

## Example

```
unit mm
param width = 80 [40..200] "Width"
param depth = 50 [30..120] "Depth"
param thick = 6 [2..20] "Plate thickness"
param holes = 4 [2..12 step 1] "Hole count"

let plate = rect(width, depth, r = 6) |> extrude(thick)
let hole  = cyl(d = 6, h = thick + 2) |> move(0, depth / 2, -1)
let row   = union([for i in 0..holes: hole |> move(lerp(10, width - 10, i / (holes - 1)), 0, 0)])

part "bracket" = (plate - row) |> color("#b8bec9") |> material("metal")

drawing "bracket" { sheet A3; view front; view top; view iso; section A y = depth / 2 }
```
