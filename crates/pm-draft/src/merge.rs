//! Merge collinear, overlapping or touching 2D segments.
use pm_core::glam::DVec2;

struct Item {
    dir: DVec2,
    ang: f64,
    off: f64,
    t0: f64,
    t1: f64,
}

pub fn merge_segments(segs: &[[DVec2; 2]], tol: f64) -> Vec<[DVec2; 2]> {
    let mut items: Vec<Item> = Vec::with_capacity(segs.len());
    for s in segs {
        let (mut a, mut b) = (s[0], s[1]);
        let len = (b - a).length();
        if len < tol {
            continue;
        }
        let mut dir = (b - a) / len;
        if dir.x < -1e-9 || (dir.x.abs() <= 1e-9 && dir.y < 0.0) {
            std::mem::swap(&mut a, &mut b);
            dir = -dir;
        }
        if dir.x.abs() <= 1e-9 {
            dir = DVec2::new(0.0, 1.0);
        }
        let nrm = DVec2::new(-dir.y, dir.x);
        items.push(Item { dir, ang: dir.y.atan2(dir.x), off: nrm.dot(a), t0: dir.dot(a), t1: dir.dot(b) });
    }
    items.sort_by(|a, b| a.ang.total_cmp(&b.ang));
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let ang0 = items[i].ang;
        let mut j = i;
        while j < items.len() && items[j].ang - ang0 <= 1e-5 {
            j += 1;
        }
        let mut grp: Vec<&Item> = items[i..j].iter().collect();
        grp.sort_by(|a, b| a.off.total_cmp(&b.off));
        let dir = items[i].dir;
        let nrm = DVec2::new(-dir.y, dir.x);
        let mut k = 0;
        while k < grp.len() {
            let o0 = grp[k].off;
            let mut m = k;
            while m < grp.len() && grp[m].off - o0 <= tol {
                m += 1;
            }
            let off = grp[k..m].iter().map(|g| g.off).sum::<f64>() / (m - k) as f64;
            let mut iv: Vec<(f64, f64)> = grp[k..m].iter().map(|g| (g.t0.min(g.t1), g.t0.max(g.t1))).collect();
            iv.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut cur = iv[0];
            let mut emit = |c: (f64, f64)| {
                if c.1 - c.0 >= tol {
                    out.push([dir * c.0 + nrm * off, dir * c.1 + nrm * off]);
                }
            };
            for &(a, b) in &iv[1..] {
                if a <= cur.1 + tol {
                    cur.1 = cur.1.max(b);
                } else {
                    emit(cur);
                    cur = (a, b);
                }
            }
            emit(cur);
            k = m;
        }
        i = j;
    }
    out
}
