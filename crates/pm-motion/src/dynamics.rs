//! Inverse dynamics by virtual power. For each driver, a unit rate of that driver (others held)
//! gives a velocity field of every body (a linear solve on the constraint Jacobian). The driver's
//! effort is the power of inertia, gravity and loads along that field. Body velocities are the
//! driver rates times the fields; accelerations are central differences of the exact velocities at
//! positions solved a small time step either side.
use crate::model::{Model, Row, State, is_angle};
use crate::sparse::{Blocks, Factor, V6};
use pm_core::glam::{DMat3, DVec3};
use pm_core::{JointKind, MassProps, MotionFrame, MotionStudy};

fn p(v: &V6) -> DVec3 {
    DVec3::new(v[0], v[1], v[2])
}
fn w(v: &V6) -> DVec3 {
    DVec3::new(v[3], v[4], v[5])
}

/// Rate and second derivative of a sampled signal at frame `i`.
fn rates(s: &[f64], i: usize, dt: f64) -> (f64, f64) {
    let n = s.len();
    if n < 2 || dt <= 0.0 {
        return (0.0, 0.0);
    }
    let at = |k: usize| s[k.min(n - 1)];
    let i = i.min(n - 1);
    let v = if i == 0 {
        (at(1) - at(0)) / dt
    } else if i == n - 1 {
        (at(n - 1) - at(n - 2)) / dt
    } else {
        (at(i + 1) - at(i - 1)) / (2.0 * dt)
    };
    let a = if n < 3 {
        0.0
    } else {
        let c = i.clamp(1, n - 2);
        (at(c + 1) - 2.0 * at(c) + at(c - 1)) / (dt * dt)
    };
    (v, a)
}

/// Velocity field per driver at this state: body twists `[dp, dθ]` per unit driver rate.
fn fields(m: &Model, st: &State, refs: &[f64], driven: &[(usize, f64)]) -> Option<Vec<Vec<V6>>> {
    let mut rows: Vec<Row> = Vec::new();
    m.rows(st, refs, driven, &mut rows);
    let nm = m.n_mech_rows();
    let mut a = Blocks::new(&m.sym);
    let mut scratch = vec![[0.0; 6]; m.nvar];
    m.assemble(&rows, |_, _| 0.0, &mut a, &mut scratch);
    let f = Factor::new(&m.sym, &a, 1e-13)?;
    let mut out = Vec::new();
    for (d, &(j, _)) in driven.iter().enumerate() {
        let k = if is_angle(m.joints[j].kind) { m.scale } else { 1.0 };
        let target = |ri: usize| if ri == nm + d { k } else { 0.0 };
        let mut x = vec![[0.0; 6]; m.nvar];
        // Solve, then refine twice against the true residual.
        for _ in 0..3 {
            let mut rhs = vec![[0.0; 6]; m.nvar];
            for (ri, row) in rows.iter().enumerate() {
                let jx: f64 = row.ents().iter().map(|(s, g)| (0..6).map(|c| g[c] * x[*s][c]).sum::<f64>()).sum();
                let res = target(ri) - jx;
                for (s, g) in row.ents() {
                    for c in 0..6 {
                        rhs[*s][c] += g[c] * res;
                    }
                }
            }
            let dx = f.solve(&m.sym, &rhs);
            for s in 0..m.nvar {
                for c in 0..6 {
                    x[s][c] += dx[s][c];
                }
            }
        }
        out.push(x);
    }
    Some(out)
}

pub(crate) fn efforts(m: &Model, study: &MotionStudy, frames: &[MotionFrame], masses: &[MassProps], unit_m: f64) -> Vec<Vec<f64>> {
    let nd = study.drivers.len();
    let mut out = vec![vec![0.0; frames.len()]; nd];
    if nd == 0 || m.nvar == 0 {
        return out;
    }
    if study.drivers.iter().any(|d| d.samples.is_empty() || m.check_driven(&[(d.joint, d.samples[0])]).is_err()) {
        return out;
    }
    let dt = 1.0 / study.fps.max(1e-9);
    let g = study.gravity;
    for (i, frame) in frames.iter().enumerate() {
        let st = m.state_from(frame);
        let refs = if frame.joint_values.len() == m.joints.len() { frame.joint_values.clone() } else { vec![0.0; m.joints.len()] };
        let q: Vec<f64> = study.drivers.iter().map(|d| d.samples[i.min(d.samples.len() - 1)]).collect();
        let r: Vec<(f64, f64)> = study.drivers.iter().map(|d| rates(&d.samples, i, dt)).collect();
        let driven: Vec<(usize, f64)> = study.drivers.iter().zip(&q).map(|(d, &v)| (d.joint, v)).collect();
        let Some(f0) = fields(m, &st, &refs, &driven) else { continue };

        // Time step for the acceleration differences: ~1e-4 rad (or 1e-4 of the scale) of driver motion.
        let speed = study
            .drivers
            .iter()
            .zip(&r)
            .map(|(d, (v, _))| if is_angle(m.joints[d.joint].kind) { v.abs() } else { v.abs() / m.scale })
            .fold(0.0, f64::max);
        let h = (1e-4 / speed.max(1e-12)).min(1e-3);
        let side = |sgn: f64| -> Option<(State, Vec<V6>)> {
            let drv: Vec<(usize, f64)> = driven.iter().zip(&r).map(|(&(j, v), (rv, ra))| (j, v + sgn * h * rv + 0.5 * h * h * ra)).collect();
            let mut s = st.clone();
            let mut rf = refs.clone();
            for &(j, t) in &drv {
                if is_angle(m.joints[j].kind) {
                    rf[j] = t;
                }
            }
            m.newton(&mut s, &mut rf, &drv, 1e-13 * m.scale, 30);
            let fl = fields(m, &s, &rf, &drv)?;
            let vel = (0..m.nvar)
                .map(|sl| {
                    let mut v = [0.0; 6];
                    for (d, (rv, ra)) in r.iter().enumerate() {
                        let rate = rv + sgn * h * ra;
                        for c in 0..6 {
                            v[c] += rate * fl[d][sl][c];
                        }
                    }
                    v
                })
                .collect();
            Some((s, vel))
        };
        let (Some((sp, vp)), Some((sm, vm))) = (side(1.0), side(-1.0)) else { continue };

        for b in 0..m.nb {
            let (Some(sl), Some(mp)) = (m.slot[b], masses.get(b)) else { continue };
            let rot = DMat3::from_quat(st.rot[b]);
            let c = rot * mp.com;
            let com_vel = |s: &State, v: &V6| p(v) + w(v).cross(DMat3::from_quat(s.rot[b]) * mp.com);
            let omega: DVec3 = r.iter().enumerate().map(|(d, (rv, _))| w(&f0[d][sl]) * *rv).sum();
            let acc = (com_vel(&sp, &vp[sl]) - com_vel(&sm, &vm[sl])) / (2.0 * h) * unit_m;
            let alpha = (w(&vp[sl]) - w(&vm[sl])) / (2.0 * h);
            let iw = rot * mp.inertia * rot.transpose();
            let force = (acc - g) * mp.mass;
            let torque = iw * alpha + omega.cross(iw * omega);
            for d in 0..nd {
                let fv = &f0[d][sl];
                let dv = (p(fv) + w(fv).cross(c)) * unit_m;
                out[d][i] += force.dot(dv) + torque.dot(w(fv));
            }
        }
        // Loads along joints: time samples, state tables (looked up at this frame's joint
        // values) and dampers (rate of the joint from neighbouring frames).
        let mut jl: Vec<(usize, f64)> = Vec::new();
        for load in &study.loads {
            if load.joint < m.joints.len() && !load.samples.is_empty() {
                jl.push((load.joint, load.samples[i.min(load.samples.len() - 1)]));
            }
        }
        for sl in &study.state_loads {
            if sl.joint >= m.joints.len() || sl.by >= frame.joint_values.len() {
                continue;
            }
            jl.push((sl.joint, sl.at(frame.joint_values[sl.by])));
        }
        for d in &study.dampers {
            if d.joint >= m.joints.len() {
                continue;
            }
            let s: Vec<f64> = frames.iter().map(|f| f.joint_values.get(d.joint).copied().unwrap_or(0.0)).collect();
            jl.push((d.joint, -d.coefficient * rates(&s, i, dt).0));
        }
        for (lj, f) in jl {
            let jf = &m.joints[lj];
            let val = m.value(lj, &st);
            let k = if jf.kind == JointKind::Slider { unit_m } else { 1.0 };
            for d in 0..nd {
                let dot = |s: Option<usize>, g: &V6| s.map_or(0.0, |s| (0..6).map(|c| g[c] * f0[d][s][c]).sum::<f64>());
                let dval = dot(m.slot[jf.a], &val.ga) + dot(m.slot[jf.b], &val.gb);
                out[d][i] -= f * dval * k;
            }
        }
        for (d, drv) in study.drivers.iter().enumerate() {
            if m.joints[drv.joint].kind == JointKind::Slider {
                out[d][i] /= unit_m;
            }
        }
    }
    out
}

