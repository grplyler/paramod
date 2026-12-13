//! Rigid-body dynamics (rapier3d): gravity, contacts, motors, loads. CONTRACT (T32): signatures
//! fixed, bodies owned by the sim thread. Spec: docs/motion.md.
//!
//! Units: the caller works in model units (`SimOptions::unit_m` metres each); rapier runs in SI
//! (f32). Every body is a rapier rigid body placed at its centre of mass, so the transform
//! reported for it is `x' = R (x - com0) + com(t)` applied to as-built geometry.
//!
//! Joints are rapier impulse joints (loops are fine). Drivers are velocity motors with a position
//! correction term, so they follow the prescribed value without drifting. Couplings (gears) are
//! motors on the driven joint that follow the driver joint (one substep of lag). Loads are forces
//! or torques along the joint axis, applied to body `b` with the reaction on `a`. Time loads are
//! sampled at the substep's time; state loads (`MotionStudy::state_loads`) are looked up from the
//! measured value of their `by` joint every substep, so a crank under gas loads fires at its own
//! angle; dampers (`MotionStudy::dampers`) apply `-coefficient * rate` from the joint's measured rate.
use std::panic::{AssertUnwindSafe, catch_unwind};

use pm_core::glam::{DAffine3, DMat3, DQuat, DVec3};
use pm_core::{JointKind, MassProps, Mechanism, Mesh, MotionFrame, MotionStudy};
use rapier3d::parry::transformation::vhacd::VHACDParameters;
use rapier3d::prelude::*;

#[derive(Debug, thiserror::Error)]
pub enum SimError {
    #[error("simulation input is inconsistent: {0}")]
    BadInput(String),
    #[error("simulation blew up at t = {0:.3}")]
    Unstable(f64),
}

#[derive(Clone, Copy, Debug)]
pub struct SimOptions {
    /// Physics steps per output frame.
    pub substeps: u32,
    /// Bodies collide with each other (jointed pairs never do).
    pub contacts: bool,
    /// Metres per model unit.
    pub unit_m: f64,
}

impl Default for SimOptions {
    fn default() -> Self {
        Self { substeps: 8, contacts: true, unit_m: 0.001 }
    }
}

/// Run a dynamic study. `colliders[i]` are the meshes of body `i` at the as-built pose (model
/// units); `masses[i]` its mass properties. Drivers become velocity/position motors, loads are
/// applied along their joints. One frame per study frame.
pub fn simulate(mech: &Mechanism, study: &MotionStudy, masses: &[MassProps], colliders: &[Vec<&Mesh>], opts: &SimOptions) -> Result<Vec<MotionFrame>, SimError> {
    validate(mech, study, masses, colliders, opts)?;
    match catch_unwind(AssertUnwindSafe(|| run(mech, study, masses, colliders, opts))) {
        Ok(r) => r,
        Err(_) => Err(SimError::BadInput("the physics engine rejected the model (degenerate geometry or joints)".into())),
    }
}

fn bad<T>(msg: impl Into<String>) -> Result<T, SimError> {
    Err(SimError::BadInput(msg.into()))
}

fn validate(mech: &Mechanism, study: &MotionStudy, masses: &[MassProps], colliders: &[Vec<&Mesh>], opts: &SimOptions) -> Result<(), SimError> {
    let nb = mech.bodies.len();
    if masses.len() != nb || colliders.len() != nb {
        return bad(format!("{nb} bodies but {} mass entries and {} collider lists", masses.len(), colliders.len()));
    }
    if !(opts.unit_m.is_finite() && opts.unit_m > 0.0) {
        return bad("unit_m must be positive");
    }
    if opts.substeps == 0 {
        return bad("substeps must be at least 1");
    }
    if !(study.fps.is_finite() && study.fps > 0.0 && study.duration.is_finite() && study.duration >= 0.0) {
        return bad("study needs a positive fps and a non-negative duration");
    }
    if !study.gravity.is_finite() {
        return bad("gravity is not finite");
    }
    if let Some(g) = mech.ground
        && g >= nb
    {
        return bad(format!("ground body {g} does not exist"));
    }
    for (i, m) in masses.iter().enumerate() {
        if Some(i) == mech.ground {
            continue;
        }
        let ok = m.mass.is_finite() && m.mass > 0.0 && m.com.is_finite() && m.inertia.to_cols_array().iter().all(|v| v.is_finite());
        if !ok {
            return bad(format!("body {} ({}) needs a positive finite mass and a finite centre of mass and inertia", i, mech.bodies[i].name));
        }
        if m.inertia.x_axis.x + m.inertia.y_axis.y + m.inertia.z_axis.z <= 0.0 {
            return bad(format!("body {} ({}) has no rotational inertia", i, mech.bodies[i].name));
        }
    }
    for (ji, j) in mech.joints.iter().enumerate() {
        if j.a >= nb || j.b >= nb || j.a == j.b {
            return bad(format!("joint {} ({}) connects bodies {} and {}", ji, j.name, j.a, j.b));
        }
        if !(j.origin.is_finite() && j.axis.is_finite() && j.axis.length() > 1e-9) {
            return bad(format!("joint {} ({}) has a bad origin or axis", ji, j.name));
        }
        if let Some((lo, hi)) = j.limits
            && !(lo.is_finite() && hi.is_finite() && lo <= hi)
        {
            return bad(format!("joint {} ({}) has bad limits", ji, j.name));
        }
    }
    let has_value = |k: JointKind| matches!(k, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical);
    for d in &study.drivers {
        match mech.joints.get(d.joint) {
            Some(j) if has_value(j.kind) => {}
            _ => return bad(format!("driver on joint {} which does not exist or has no value", d.joint)),
        }
        if d.samples.iter().any(|v| !v.is_finite()) {
            return bad("driver samples are not finite");
        }
    }
    for l in &study.loads {
        match mech.joints.get(l.joint) {
            Some(j) if has_value(j.kind) => {}
            _ => return bad(format!("load on joint {} which does not exist or has no axis", l.joint)),
        }
        if l.samples.iter().any(|v| !v.is_finite()) {
            return bad("load samples are not finite");
        }
    }
    for sl in &study.state_loads {
        let ok = |j: usize| mech.joints.get(j).is_some_and(|j| has_value(j.kind));
        if !ok(sl.joint) || !ok(sl.by) {
            return bad(format!("state load on joint {} by joint {}: both must exist and have a value", sl.joint, sl.by));
        }
        if !sl.period.is_finite() || sl.period < 0.0 || sl.table.iter().any(|v| !v.is_finite()) {
            return bad("state load period or table is not finite");
        }
    }
    for d in &study.dampers {
        if !mech.joints.get(d.joint).is_some_and(|j| has_value(j.kind)) || !d.coefficient.is_finite() || d.coefficient < 0.0 {
            return bad(format!("damper on joint {} which does not exist, has no value, or has a negative or non-finite coefficient", d.joint));
        }
    }
    for c in &mech.couplings {
        let ok = c.driver < mech.joints.len() && c.driven < mech.joints.len() && c.driver != c.driven && has_value(mech.joints[c.driver].kind) && has_value(mech.joints[c.driven].kind) && c.ratio.is_finite() && c.offset.is_finite();
        if !ok {
            return bad(format!("coupling '{}' is not between two valued joints", c.name));
        }
    }
    Ok(())
}

fn v32(v: DVec3) -> Vector {
    Vector::new(v.x as f32, v.y as f32, v.z as f32)
}
fn d(v: Vector) -> DVec3 {
    DVec3::new(v.x as f64, v.y as f64, v.z as f64)
}
fn dq(q: &Rotation) -> DQuat {
    DQuat::from_xyzw(q.x as f64, q.y as f64, q.z as f64, q.w as f64).normalize()
}
fn wrap_pi(a: f64) -> f64 {
    let t = std::f64::consts::TAU;
    a - t * (a / t).round()
}

/// Closed meshes: volume by the divergence theorem; used to tell convex bodies from concave ones.
fn mesh_volume(pts: &[Vector], tris: &[[u32; 3]]) -> f64 {
    tris.iter().map(|t| d(pts[t[0] as usize]).dot(d(pts[t[1] as usize]).cross(d(pts[t[2] as usize]))) / 6.0).sum()
}

/// A collider shape for one mesh (points in body-local metres): a convex hull when the mesh is
/// (nearly) convex, else a trimesh for fixed bodies and a convex decomposition for moving ones.
fn shape_for(mesh: &Mesh, com: DVec3, scale: f64, fixed: bool) -> Option<SharedShape> {
    // Weld duplicated vertices (hard-shaded meshes repeat them) and drop degenerate triangles.
    let mut index = std::collections::HashMap::new();
    let mut pts: Vec<Vector> = Vec::new();
    let mut map = Vec::with_capacity(mesh.positions.len());
    let q = |v: f64| (v / scale * 1e4).round() as i64;
    for p in &mesh.positions {
        let w = (DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) - com) * scale;
        let key = (q(w.x), q(w.y), q(w.z));
        let id = *index.entry(key).or_insert_with(|| {
            pts.push(v32(w));
            (pts.len() - 1) as u32
        });
        map.push(id);
    }
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for t in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (*map.get(t[0] as usize)?, *map.get(t[1] as usize)?, *map.get(t[2] as usize)?);
        if a != b && b != c && a != c {
            tris.push([a, b, c]);
        }
    }
    if pts.len() < 4 || tris.is_empty() {
        return None;
    }
    let hull = SharedShape::convex_hull(&pts);
    if let Some(h) = &hull {
        let hv = h.mass_properties(1.0).mass() as f64;
        let mv = mesh_volume(&pts, &tris);
        if hv > 0.0 && mv / hv > 0.95 {
            return hull;
        }
        if mv <= 0.0 && fixed {
            // Not a closed outward-facing solid: keep the surface as it is.
        } else if mv <= 0.0 {
            return hull;
        }
    }
    if fixed {
        return SharedShape::trimesh(pts, tris).ok().or(hull);
    }
    let params = VHACDParameters { concavity: 0.02, resolution: 32, max_convex_hulls: 16, ..Default::default() };
    Some(SharedShape::convex_decomposition_with_params(&pts, &tris, &params))
}

#[derive(Clone)]
struct Jt {
    kind: JointKind,
    a: usize,
    b: usize,
    axis: DVec3,
    /// Anchor in each body's local frame (metres).
    ra: Vector,
    rb: Vector,
    handle: ImpulseJointHandle,
    /// Unwrapped value (model units / radians) and the previous raw angle.
    value: f64,
    raw: f64,
    prev_value: f64,
    driver: Option<usize>,
    /// Joint value to rapier's units: metres per model unit for sliders, 1 otherwise.
    to_si: f64,
}

impl Jt {
    fn rapier_axis(&self) -> JointAxis {
        if self.kind == JointKind::Slider { JointAxis::LinX } else { JointAxis::AngX }
    }
    fn is_angle(&self) -> bool {
        matches!(self.kind, JointKind::Revolute | JointKind::Cylindrical)
    }
}

/// Sample `s` (one per frame) at time `t`, linearly; also its slope per second.
fn sample(s: &[f64], t: f64, fps: f64) -> (f64, f64) {
    if s.is_empty() {
        return (0.0, 0.0);
    }
    let x = (t * fps).max(0.0);
    let k = x.floor() as usize;
    if k + 1 >= s.len() {
        return (*s.last().unwrap(), 0.0);
    }
    let f = x - k as f64;
    (s[k] + (s[k + 1] - s[k]) * f, (s[k + 1] - s[k]) * fps)
}

fn run(mech: &Mechanism, study: &MotionStudy, masses: &[MassProps], colliders: &[Vec<&Mesh>], opts: &SimOptions) -> Result<Vec<MotionFrame>, SimError> {
    let u = opts.unit_m;
    let nb = mech.bodies.len();
    let fps = study.fps;
    let nsub = opts.substeps.max(1);
    let dt = 1.0 / (fps * nsub as f64);

    let mut world = PhysicsWorld::new();
    world.gravity = v32(study.gravity);
    world.integration_parameters.dt = dt as f32;

    // Bodies, placed at their centre of mass (the ground at the origin).
    let mut p0 = vec![DVec3::ZERO; nb]; // model units
    let mut handles = Vec::with_capacity(nb);
    let mut sizes = Vec::new();
    for i in 0..nb {
        let fixed = Some(i) == mech.ground;
        let m = &masses[i];
        if !fixed {
            p0[i] = m.com;
        }
        let pos_m = p0[i] * u;
        let rb = if fixed { RigidBodyBuilder::fixed() } else { RigidBodyBuilder::dynamic().additional_mass_properties(MassProperties::with_inertia_matrix(Vector::ZERO, m.mass as f32, Matrix::from_cols(v32(m.inertia.x_axis), v32(m.inertia.y_axis), v32(m.inertia.z_axis)))) };
        let rb = rb.translation(v32(pos_m)).can_sleep(false);
        let h = world.insert_body(rb);
        handles.push(h);
        if opts.contacts {
            for mesh in &colliders[i] {
                if let Some(bb) = mesh.aabb() {
                    let e = [bb.max[0] - bb.min[0], bb.max[1] - bb.min[1], bb.max[2] - bb.min[2]];
                    sizes.push(e[0].max(e[1]).max(e[2]) as f64 * u);
                }
                if let Some(shape) = shape_for(mesh, p0[i], u, fixed) {
                    world.insert_collider(ColliderBuilder::new(shape).density(0.0), Some(h));
                }
            }
        }
    }
    if !sizes.is_empty() {
        let mean = sizes.iter().sum::<f64>() / sizes.len() as f64;
        world.integration_parameters.length_unit = mean.clamp(1e-3, 10.0) as f32;
    }

    // Joints.
    let mut jts: Vec<Jt> = Vec::with_capacity(mech.joints.len());
    for j in &mech.joints {
        let axis = j.axis.normalize();
        let o = j.origin * u;
        let (pa, pb) = (p0[j.a] * u, p0[j.b] * u);
        let q = Rotation::from_rotation_arc(Vector::X, v32(axis));
        let (fa, fb) = (Pose::from_parts(v32(o - pa), q), Pose::from_parts(v32(o - pb), q));
        let locked = match j.kind {
            JointKind::Fixed => JointAxesMask::LOCKED_FIXED_AXES,
            JointKind::Revolute => JointAxesMask::LOCKED_REVOLUTE_AXES,
            JointKind::Slider => JointAxesMask::LOCKED_PRISMATIC_AXES,
            JointKind::Cylindrical => JointAxesMask::LOCKED_FIXED_AXES - JointAxesMask::LIN_X - JointAxesMask::ANG_X,
            JointKind::Ball => JointAxesMask::LOCKED_SPHERICAL_AXES,
        };
        let mut b = GenericJointBuilder::new(locked).local_frame1(fa).local_frame2(fb).contacts_enabled(false);
        let to_si = if j.kind == JointKind::Slider { u } else { 1.0 };
        if let Some((lo, hi)) = j.limits {
            match j.kind {
                JointKind::Revolute | JointKind::Cylindrical => b = b.limits(JointAxis::AngX, [lo as f32, hi as f32]),
                JointKind::Slider => b = b.limits(JointAxis::LinX, [(lo * u) as f32, (hi * u) as f32]),
                _ => {}
            }
        }
        let handle = world.insert_impulse_joint(handles[j.a], handles[j.b], b.build());
        jts.push(Jt { kind: j.kind, a: j.a, b: j.b, axis, ra: v32(o - pa), rb: v32(o - pb), handle, value: 0.0, raw: 0.0, prev_value: 0.0, driver: None, to_si });
    }
    for (i, dr) in study.drivers.iter().enumerate() {
        jts[dr.joint].driver = Some(i);
    }
    // Couplings drive joints that have no driver of their own.
    let couplings: Vec<_> = mech.couplings.iter().filter(|c| jts[c.driven].driver.is_none()).collect();

    // Pose of every body (position metres, rotation) as f64.
    let poses = |world: &PhysicsWorld| -> Vec<(DVec3, DQuat)> { handles.iter().map(|h| (d(world.bodies[*h].translation()), dq(world.bodies[*h].rotation()))).collect() };
    // Joint measurements from body poses: (value in model units or radians, gap residual in metres).
    let measure = |jt: &Jt, pq: &[(DVec3, DQuat)]| -> (f64, f64, f64) {
        let (pa, qa) = pq[jt.a];
        let (pb, qb) = pq[jt.b];
        let wa = pa + qa * d(jt.ra);
        let wb = pb + qb * d(jt.rb);
        let gap = wb - wa;
        let axis_w = qa * jt.axis;
        match jt.kind {
            JointKind::Slider => (gap.dot(axis_w) / u, (gap - axis_w * gap.dot(axis_w)).length(), 0.0),
            JointKind::Revolute | JointKind::Cylindrical => {
                let r = qa.inverse() * qb;
                let ang = 2.0 * f64::atan2(DVec3::new(r.x, r.y, r.z).dot(jt.axis), r.w);
                let along = if jt.kind == JointKind::Cylindrical { gap.dot(axis_w) } else { 0.0 };
                (ang, (gap - axis_w * along).length(), 0.0)
            }
            JointKind::Fixed | JointKind::Ball => (0.0, gap.length(), 0.0),
        }
    };

    let record = |t: f64, world: &PhysicsWorld, jts: &[Jt]| -> MotionFrame {
        let pq = poses(world);
        let bodies = (0..nb)
            .map(|i| {
                if Some(i) == mech.ground {
                    return DAffine3::IDENTITY;
                }
                let (p, q) = pq[i];
                let m = DMat3::from_quat(q);
                DAffine3 { matrix3: m, translation: p / u - m * p0[i] }
            })
            .collect();
        let mut residual: f64 = 0.0;
        let joint_values = jts
            .iter()
            .map(|jt| {
                residual = residual.max(measure(jt, &pq).1 / u);
                if matches!(jt.kind, JointKind::Fixed | JointKind::Ball) { 0.0 } else { jt.value }
            })
            .collect();
        MotionFrame { time: t, bodies, joint_values, residual }
    };

    let nframes = study.frames();
    let mut frames = Vec::with_capacity(nframes);
    frames.push(record(0.0, &world, &jts));
    let mut t = 0.0;
    let mut last_vel = vec![0.0; jts.len()];
    let mut has_load = vec![false; jts.len()];
    study.loads.iter().for_each(|l| has_load[l.joint] = true);
    study.state_loads.iter().for_each(|l| has_load[l.joint] = true);
    study.dampers.iter().for_each(|d| has_load[d.joint] = true);
    for k in 1..nframes {
        for _ in 0..nsub {
            // Targets: prescribed joint values and their rates, then coupled joints.
            let mut target: Vec<Option<(f64, f64)>> = vec![None; jts.len()];
            for (ji, jt) in jts.iter().enumerate() {
                if let Some(di) = jt.driver {
                    target[ji] = Some(sample(&study.drivers[di].samples, t, fps));
                }
            }
            for c in &couplings {
                let (drv_val, drv_vel) = match target[c.driver] {
                    Some((v, r)) => (v, r),
                    None => (jts[c.driver].value, last_vel[c.driver]),
                };
                target[c.driven] = Some((c.ratio * drv_val + c.offset, c.ratio * drv_vel));
            }
            for (_, b) in world.bodies.iter_mut() {
                b.reset_forces(false);
                b.reset_torques(false);
            }
            let pq = poses(&world);
            // Every load on every joint this substep: time samples, state tables, dampers.
            let mut fj = vec![0.0; jts.len()];
            for l in &study.loads {
                fj[l.joint] += sample(&l.samples, t, fps).0;
            }
            for sl in &study.state_loads {
                fj[sl.joint] += sl.at(jts[sl.by].value);
            }
            for d in &study.dampers {
                fj[d.joint] -= d.coefficient * last_vel[d.joint];
            }
            for (ji, jt) in jts.iter().enumerate() {
                if has_load[ji] {
                    let f = fj[ji];
                    let axis_w = d_axis(pq[jt.a].1, jt.axis);
                    let apply = |world: &mut PhysicsWorld, body: usize, sign: f64| {
                        if Some(body) == mech.ground {
                            return;
                        }
                        let rb = &mut world.bodies[handles[body]];
                        if jt.kind == JointKind::Slider {
                            rb.add_force(v32(axis_w * (f * sign)), false);
                        } else {
                            rb.add_torque(v32(axis_w * (f * sign)), false);
                        }
                    };
                    apply(&mut world, jt.b, 1.0);
                    apply(&mut world, jt.a, -1.0);
                }
                if let Some((tv, tr)) = target[ji] {
                    let err = tv - jt.value;
                    let kp = 0.5 / dt;
                    let vel = tr + kp * err;
                    let ax = jt.rapier_axis();
                    if let Some(imp) = world.impulse_joints.get_mut(jt.handle, false) {
                        imp.data.set_motor_velocity(ax, (vel * jt.to_si) as f32, MOTOR_DAMPING);
                    }
                }
            }
            world.step();
            t += dt;
            // Bail out on non-finite or absurd states before they spread.
            if !world.quarantine().is_empty() {
                return Err(SimError::Unstable(t));
            }
            let pq = poses(&world);
            for (i, (p, _)) in pq.iter().enumerate() {
                let v = d(world.bodies[handles[i]].linvel());
                if !(p.is_finite() && v.is_finite()) || p.length() > 1e5 || v.length() > 1e4 {
                    return Err(SimError::Unstable(t));
                }
            }
            for (ji, jt) in jts.iter_mut().enumerate() {
                if jt.is_angle() {
                    let (raw, _, _) = measure(jt, &pq);
                    jt.value += wrap_pi(raw - jt.raw);
                    jt.raw = raw;
                } else if jt.kind == JointKind::Slider {
                    jt.value = measure(jt, &pq).0;
                }
                last_vel[ji] = (jt.value - jt.prev_value) / dt;
                jt.prev_value = jt.value;
            }
        }
        let frame = record(k as f64 / fps, &world, &jts);
        if !(frame.residual.is_finite() && frame.joint_values.iter().all(|v| v.is_finite())) || frame.residual > 1e4 {
            return Err(SimError::Unstable(frame.time));
        }
        frames.push(frame);
    }
    Ok(frames)
}

fn d_axis(q: DQuat, axis: DVec3) -> DVec3 {
    q * axis
}

/// Motor stiffness for velocity motors (rapier "damping" factor): large, so the target velocity
/// is followed essentially rigidly.
const MOTOR_DAMPING: f32 = 1.0e7;

#[cfg(test)]
mod tests;
