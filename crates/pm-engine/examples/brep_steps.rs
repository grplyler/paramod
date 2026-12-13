//! Time the exact B-rep build of one part of a .pmod, step by step: the top-level union is built,
//! then each subtraction is added in turn (cumulative builds; the increment is that step's cost).
//! `PARAMOD_BREP_TIMEOUT=300 cargo run --release -p pm-engine --example brep_steps -- examples/v8.pmod block [full]`
use pm_core::Shape;
use std::time::Instant;

fn shape_name(s: &Shape) -> String {
    let d = format!("{s:?}");
    d.chars().take(70).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&args[1]).expect("read");
    let want = args.get(2).map(String::as_str).unwrap_or("block");
    let scene = pm_lang::eval(&src);
    let part = scene.parts.iter().find(|p| p.name == want).expect("part");
    let mut shape = &part.shape;
    while let Shape::Transform(_, c) = shape {
        shape = c;
    }
    if args.get(3).map(String::as_str) == Some("full") {
        let t = Instant::now();
        let ok = pm_brep::build(shape).is_ok();
        println!("full build: ok={ok} {:.2} s", t.elapsed().as_secs_f64());
        return;
    }
    let Shape::Diff(base, cutters) = shape else {
        let t = Instant::now();
        println!("{:?} total {:.2} s", pm_brep::build(shape).is_ok(), t.elapsed().as_secs_f64());
        return;
    };
    if let Shape::Union(ps) = &**base {
        let mut prev = 0.0;
        for k in 1..=ps.len() {
            let t = Instant::now();
            let ok = pm_brep::build(&Shape::Union(ps[..k].to_vec())).is_ok();
            let tt = t.elapsed().as_secs_f64();
            println!("union of first {k}: ok={ok} cumulative {tt:.2} s (+{:.2})  {}", tt - prev, shape_name(&ps[k - 1]));
            prev = tt;
        }
    }
    let mut prev = 0.0;
    for k in 1..=cutters.len() {
        let t = Instant::now();
        let ok = pm_brep::build(&Shape::Diff(base.clone(), cutters[..k].to_vec())).is_ok();
        let tt = t.elapsed().as_secs_f64();
        println!("cut {k}/{}: ok={ok} cumulative {tt:.2} s (+{:.2})  {}", cutters.len(), tt - prev, shape_name(&cutters[k - 1]));
        prev = tt;
        if !ok {
            break;
        }
    }
}
