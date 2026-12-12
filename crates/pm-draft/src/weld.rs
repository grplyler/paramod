//! Tolerance welding of 3D points through a spatial hash.
use pm_core::glam::DVec3;
use std::collections::HashMap;

pub struct Welder {
    tol: f64,
    map: HashMap<(i64, i64, i64), Vec<u32>>,
    pub pts: Vec<DVec3>,
}

impl Welder {
    pub fn new(tol: f64) -> Welder {
        Welder { tol: tol.max(1e-12), map: HashMap::new(), pts: Vec::new() }
    }
    fn cell(&self, p: DVec3) -> (i64, i64, i64) {
        ((p.x / self.tol).floor() as i64, (p.y / self.tol).floor() as i64, (p.z / self.tol).floor() as i64)
    }
    pub fn id(&mut self, p: DVec3) -> u32 {
        let c = self.cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(v) = self.map.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) {
                        for &i in v {
                            if self.pts[i as usize].distance(p) <= self.tol {
                                return i;
                            }
                        }
                    }
                }
            }
        }
        let i = self.pts.len() as u32;
        self.pts.push(p);
        self.map.entry(c).or_default().push(i);
        i
    }
}
