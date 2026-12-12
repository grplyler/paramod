//! AP214 STEP writer: exact solids through truck-stepio, faceted B-rep for mesh-only parts, one
//! named product per part, colours as presentation styles, scene unit.
use crate::StepPart;
use crate::build::Body;
use anyhow::{Result, bail};
use glam::DVec3;
use pm_core::{Mesh, Unit};
use std::collections::HashMap;
use std::fmt::Write;
use truck_modeling::{
    BSplineCurve, BoundedCurve, Curve, IntersectionCurve, KnotVec, Leader, MetricSpace, ParametricCurve, Point3,
    Surface,
};
use truck_stepio::out;

/// truck-stepio 0.3 numbers INTERSECTION_CURVE's second surface wrongly (duplicate ids), so
/// intersection edges are written as B-splines: a cubic fit when it converges, else a polyline.
fn intersection_to_bspline(ic: &IntersectionCurve<Leader, Surface>, size: f64) -> BSplineCurve<Point3> {
    let range = ic.range_tuple();
    let tol = (size * 1e-4).max(1e-6);
    for (pt, dt, trials) in [(tol, tol * 10.0, 20)] {
        let fit = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            BSplineCurve::cubic_approximation(ic, range, pt, dt, trials)
        }));
        if let Ok(Some(bs)) = fit {
            return bs;
        }
    }
    if std::env::var_os("PM_BREP_DEBUG").is_some() {
        eprintln!("intersection edge: cubic fit failed, polyline fallback");
    }
    // Dense samples of the exact intersection (not the coarse leader polyline).
    let pts: Vec<Point3> = (0..=128).map(|i| ic.subs(range.0 + (range.1 - range.0) * i as f64 / 128.0)).collect();
    let mut pts: Vec<Point3> = pts.into_iter().fold(Vec::new(), |mut v, p| {
        if v.last().is_none_or(|q: &Point3| q.distance(p) > 1e-12) {
            v.push(p);
        }
        v
    });
    if pts.len() < 2 {
        pts = vec![ic.subs(range.0), ic.subs(range.1)];
    }
    let mut acc = vec![0.0];
    for w in pts.windows(2) {
        acc.push(acc.last().unwrap() + w[0].distance(w[1]).max(1e-12));
    }
    let total = *acc.last().unwrap();
    let mut knots = vec![0.0];
    knots.extend(acc.iter().map(|a| a / total));
    knots.push(1.0);
    BSplineCurve::new(KnotVec::from(knots), pts)
}

fn real(v: f64) -> String {
    if !v.is_finite() {
        return "0.".into();
    }
    let s = format!("{v}");
    if s.contains('.') { s } else { format!("{s}.") }
}

fn esc(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).collect::<String>().replace('\'', "''")
}

fn srgb(c: f32) -> f64 {
    let c = c.clamp(0.0, 1.0) as f64;
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

struct W {
    s: String,
    next: usize,
}

impl W {
    fn add(&mut self, body: impl AsRef<str>) -> usize {
        let id = self.next;
        self.next += 1;
        let _ = writeln!(self.s, "#{id} = {};", body.as_ref());
        id
    }
}

fn refs(ids: &[usize]) -> String {
    let v: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
    format!("({})", v.join(", "))
}

fn timestamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, rem / 60 % 60, rem % 60)
}

pub(crate) fn write(parts: &[StepPart<'_>], unit: Unit) -> Result<String> {
    if parts.is_empty() {
        bail!("nothing to export: no parts");
    }
    // 1. Exact solids through truck-stepio (its entities are numbered from #16).
    let mut compressed = Vec::new();
    let mut exact_of_part: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    for (pi, p) in parts.iter().enumerate() {
        if let Some(bodies) = p.brep.and_then(|b| b.0.downcast_ref::<Vec<Body>>()) {
            for b in bodies {
                if b.solid.boundaries().is_empty() {
                    continue;
                }
                exact_of_part[pi].push(compressed.len());
                let mut cs = b.solid.compress();
                for sh in &mut cs.boundaries {
                    for e in &mut sh.edges {
                        if let Curve::IntersectionCurve(ic) = &e.curve {
                            e.curve = Curve::BSplineCurve(intersection_to_bspline(ic, (b.hi - b.lo).length()));
                        }
                    }
                }
                compressed.push(cs);
            }
        }
    }
    let mut data = String::new();
    let mut solid_ids: Vec<usize> = Vec::new();
    let mut max_id = 15usize;
    if !compressed.is_empty() {
        let models: out::StepModels<_, _, _> = compressed.iter().collect();
        let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut s = String::new();
            write!(s, "{models}").map(|_| s)
        }));
        let text = match text {
            Ok(Ok(t)) => t,
            _ => bail!("STEP writer failed on an exact solid"),
        };
        let mut started = false;
        for line in text.lines() {
            if !started {
                started = line.starts_with("#15 =");
                continue;
            }
            if let Some(rest) = line.strip_prefix('#')
                && let Some((num, body)) = rest.split_once(" = ")
                && let Ok(id) = num.parse::<usize>()
            {
                max_id = max_id.max(id);
                if body.starts_with("MANIFOLD_SOLID_BREP") || body.starts_with("BREP_WITH_VOIDS") {
                    solid_ids.push(id);
                }
            }
            // ADVANCED_FACE has FACE_SURFACE's attributes and is what AP214 advanced B-rep expects.
            data.push_str(&line.replacen("= FACE_SURFACE(", "= ADVANCED_FACE(", 1));
            data.push('\n');
        }
        if solid_ids.len() != compressed.len() {
            bail!("STEP writer produced {} solids for {} bodies", solid_ids.len(), compressed.len());
        }
    }

    // 2. Our own entities, numbered after truck's.
    let mut w = W { s: String::new(), next: max_id + 1 };
    let apc = w.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')");
    w.add(format!("APPLICATION_PROTOCOL_DEFINITION('international standard', 'automotive_design', 2000, #{apc})"));
    let pc = w.add(format!("PRODUCT_CONTEXT('', #{apc}, 'mechanical')"));
    let pdc = w.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition', #{apc}, 'design')"));
    let mm = w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )");
    let len_unit = match unit {
        Unit::Mm => mm,
        Unit::Cm => w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) )"),
        Unit::M => w.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) )"),
        Unit::In | Unit::Ft => {
            let (name, f) = if unit == Unit::In { ("INCH", 25.4) } else { ("FOOT", 304.8) };
            let m = w.add(format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({}), #{mm})", real(f)));
            let d = w.add("DIMENSIONAL_EXPONENTS(1., 0., 0., 0., 0., 0., 0.)");
            w.add(format!("( CONVERSION_BASED_UNIT('{name}', #{m}) LENGTH_UNIT() NAMED_UNIT(#{d}) )"))
        }
    };
    let ang = w.add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )");
    let sol = w.add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )");
    let unc = w.add(format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06), #{len_unit}, 'distance_accuracy_value', 'confusion accuracy')"
    ));
    let ctx = w.add(format!(
        "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len_unit}, #{ang}, #{sol})) REPRESENTATION_CONTEXT('Context #1', '3D Context with UNIT and UNCERTAINTY') )"
    ));

    // Truck numbers MANIFOLD_SOLID_BREP('' ...): give each exact solid its part name.
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut products = Vec::new();
    let mut styled = Vec::new();
    for (pi, p) in parts.iter().enumerate() {
        let name = esc(&p.part.name);
        let mut items: Vec<usize> = exact_of_part[pi].iter().map(|&k| solid_ids[k]).collect();
        let exact = !items.is_empty();
        if !exact {
            match faceted(&mut w, p.mesh, &name) {
                Some(fb) => items.push(fb),
                None => continue,
            }
        } else {
            for &id in &items {
                names.insert(id, name.clone());
            }
        }
        let prod = w.add(format!("PRODUCT('{name}', '{name}', '', (#{pc}))"));
        products.push(prod);
        let pdf = w.add(format!("PRODUCT_DEFINITION_FORMATION('', '', #{prod})"));
        let pd = w.add(format!("PRODUCT_DEFINITION('design', '', #{pdf}, #{pdc})"));
        let pds = w.add(format!("PRODUCT_DEFINITION_SHAPE('', '', #{pd})"));
                let rep = w.add(format!("ADVANCED_BREP_SHAPE_REPRESENTATION('{name}', {}, #{ctx})", refs(&items)));
        w.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds}, #{rep})"));
        let c = p.part.color;
        let col = w.add(format!("COLOUR_RGB('', {}, {}, {})", real(srgb(c[0])), real(srgb(c[1])), real(srgb(c[2]))));
        let fasc = w.add(format!("FILL_AREA_STYLE_COLOUR('', #{col})"));
        let fas = w.add(format!("FILL_AREA_STYLE('', (#{fasc}))"));
        let ssfa = w.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let mut styles = vec![ssfa];
        if c[3] < 0.999 {
            styles.push(w.add(format!("SURFACE_STYLE_TRANSPARENT({})", real(1.0 - c[3].clamp(0.0, 1.0) as f64))));
            let rend = w.add(format!("SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.NORMAL_SHADING., #{col}, ({}))", refs(&styles[1..]).trim_matches(|c| c == '(' || c == ')')));
            styles.truncate(1);
            styles.push(rend);
        }
        let sss = w.add(format!("SURFACE_SIDE_STYLE('', {})", refs(&styles)));
        let ssu = w.add(format!("SURFACE_STYLE_USAGE(.BOTH., #{sss})"));
        let psa = w.add(format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
        for &it in &items {
            styled.push(w.add(format!("STYLED_ITEM('color', (#{psa}), #{it})")));
        }
    }
    if products.is_empty() {
        bail!("nothing to export: every part is empty");
    }
    w.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part', $, {})", refs(&products)));
    w.add(format!("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('', {}, #{ctx})", refs(&styled)));

    // Name the exact solids.
    let mut named = String::with_capacity(data.len());
    for line in data.lines() {
        let id = line.strip_prefix('#').and_then(|r| r.split_once(" = ")).and_then(|(n, _)| n.parse::<usize>().ok());
        match id.and_then(|i| names.get(&i)) {
            Some(n) if line.contains("MANIFOLD_SOLID_BREP('',") => {
                named.push_str(&line.replacen("MANIFOLD_SOLID_BREP('',", &format!("MANIFOLD_SOLID_BREP('{n}',"), 1))
            }
            Some(n) if line.contains("BREP_WITH_VOIDS('',") => {
                named.push_str(&line.replacen("BREP_WITH_VOIDS('',", &format!("BREP_WITH_VOIDS('{n}',"), 1))
            }
            _ => named.push_str(line),
        }
        named.push('\n');
    }

    let mut f = String::new();
    f.push_str("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('paramod model'), '2;1');\n");
    let _ = writeln!(f, "FILE_NAME('model.step', '{}', (''), (''), 'paramod', 'paramod', '');", timestamp());
    f.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n");
    f.push_str(&named);
    f.push_str(&w.s);
    f.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(f)
}

/// Mesh as a MANIFOLD_SOLID_BREP of planar triangles with shared edges and vertices (OCC and
/// most CAD readers ignore FACETED_BREP, but read this).
fn faceted(w: &mut W, mesh: &Mesh, name: &str) -> Option<usize> {
    if mesh.indices.len() < 3 {
        return None;
    }
    let mut weld: HashMap<[u32; 3], usize> = HashMap::new();
    let mut pos: Vec<DVec3> = Vec::new();
    let vid: Vec<usize> = mesh
        .positions
        .iter()
        .map(|p| {
            let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
            *weld.entry(key).or_insert_with(|| {
                pos.push(DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64));
                pos.len() - 1
            })
        })
        .collect();
    let tris: Vec<[usize; 3]> = mesh
        .indices
        .chunks_exact(3)
        .map(|t| [vid[t[0] as usize], vid[t[1] as usize], vid[t[2] as usize]])
        .filter(|t| {
            t[0] != t[1] && t[1] != t[2] && t[0] != t[2] && (pos[t[1]] - pos[t[0]]).cross(pos[t[2]] - pos[t[0]]).length() > 1e-12
        })
        .collect();
    if tris.is_empty() {
        return None;
    }
    let pt = |w: &mut W, p: DVec3| w.add(format!("CARTESIAN_POINT('', ({}, {}, {}))", real(p.x), real(p.y), real(p.z)));
    let dir = |w: &mut W, d: DVec3| w.add(format!("DIRECTION('', ({}, {}, {}))", real(d.x), real(d.y), real(d.z)));
    let mut vpt: HashMap<usize, usize> = HashMap::new();
    let mut vertex = |w: &mut W, i: usize| -> usize {
        if let Some(v) = vpt.get(&i) {
            return *v;
        }
        let c = pt(w, pos[i]);
        let v = w.add(format!("VERTEX_POINT('', #{c})"));
        vpt.insert(i, v);
        v
    };
    // Undirected edge (lo, hi) -> EDGE_CURVE running lo -> hi.
    let mut edges: HashMap<(usize, usize), usize> = HashMap::new();
    let mut faces = Vec::new();
    for t in &tris {
        let mut oes = Vec::new();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let key = (a.min(b), a.max(b));
            let ec = match edges.get(&key) {
                Some(e) => *e,
                None => {
                    let (va, vb) = (vertex(w, key.0), vertex(w, key.1));
                    let d = pos[key.1] - pos[key.0];
                    let c = pt(w, pos[key.0]);
                    let dd = dir(w, d.normalize());
                    let vec = w.add(format!("VECTOR('', #{dd}, {})", real(d.length())));
                    let line = w.add(format!("LINE('', #{c}, #{vec})"));
                    let e = w.add(format!("EDGE_CURVE('', #{va}, #{vb}, #{line}, .T.)"));
                    edges.insert(key, e);
                    e
                }
            };
            let sense = if a == key.0 { ".T." } else { ".F." };
            oes.push(w.add(format!("ORIENTED_EDGE('', *, *, #{ec}, {sense})")));
        }
        let lp = w.add(format!("EDGE_LOOP('', {})", refs(&oes)));
        let fb = w.add(format!("FACE_OUTER_BOUND('', #{lp}, .T.)"));
        let (p0, p1, p2) = (pos[t[0]], pos[t[1]], pos[t[2]]);
        let n = (p1 - p0).cross(p2 - p0).normalize();
        let x = (p1 - p0).normalize();
        let o = pt(w, p0);
        let nd = dir(w, n);
        let xd = dir(w, x);
        let ax = w.add(format!("AXIS2_PLACEMENT_3D('', #{o}, #{nd}, #{xd})"));
        let pl = w.add(format!("PLANE('', #{ax})"));
        faces.push(w.add(format!("ADVANCED_FACE('', (#{fb}), #{pl}, .T.)")));
    }
    let shell = w.add(format!("CLOSED_SHELL('', {})", refs(&faces)));
    Some(w.add(format!("MANIFOLD_SOLID_BREP('{name}', #{shell})")))
}
