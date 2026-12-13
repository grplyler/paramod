//! Blender style navigation maths for the 3D viewport (T43): turntable orbit about a pivot,
//! pan, zoom toward the cursor, axis views, orthographic switching and view transitions. Pure
//! functions over `pm_render::Camera` (Z up, `yaw` 0 looks along +Y, `pitch` above the horizon);
//! nothing here touches gpui, so every rule is unit tested below.
use pm_core::Aabb;
use pm_core::glam::{Mat4, Vec3};
use pm_render::{Camera, ViewPreset};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Numpad 2/4/6/8 step, as in Blender (15 degrees).
pub const ORBIT_STEP: f32 = 15.0 * PI / 180.0;
/// Mouse orbit speed, radians per pixel.
pub const ORBIT_PX: f32 = 0.008;
/// Seconds a view change takes.
pub const TRANSITION: f32 = 0.18;

/// Wrap an angle to (-pi, pi].
pub fn wrap_pi(a: f32) -> f32 {
    let mut a = a % TAU;
    if a > PI {
        a -= TAU;
    } else if a <= -PI {
        a += TAU;
    }
    a
}

/// Turntable orbit: `dyaw` about world Z, `dpitch` up from the horizon (clamped at the poles),
/// keeping `pivot` at the same place on the screen. With the pivot at the camera target this is
/// the plain orbit; with another pivot (the selection, say) the view centre swings around it.
pub fn orbit_about(cam: &Camera, pivot: Vec3, dyaw: f32, dpitch: f32) -> Camera {
    let mut out = *cam;
    out.yaw = wrap_pi(cam.yaw + dyaw);
    out.pitch = (cam.pitch + dpitch).clamp(-FRAC_PI_2, FRAC_PI_2);
    let (r0, u0, f0) = cam.basis();
    let (r1, u1, f1) = out.basis();
    let d = pivot - cam.target;
    let (a, b, c) = (d.dot(r0), d.dot(u0), d.dot(f0));
    out.target = pivot - (r1 * a + u1 * b + f1 * c);
    out
}

/// Pan by a screen-space drag of `(dx, dy)` pixels in a viewport `height` pixels tall: the scene
/// follows the cursor.
pub fn pan_px(cam: &Camera, dx: f32, dy: f32, height: f32) -> Camera {
    let mut out = *cam;
    out.pan(dx / height.max(1.0), dy / height.max(1.0));
    out
}

/// Move the camera itself along its right/up axes by fractions of the view height (keyboard pan).
pub fn pan_steps(cam: &Camera, right: f32, up: f32) -> Camera {
    let (r, u, _) = cam.basis();
    let h = cam.view_height();
    let mut out = *cam;
    out.target += r * right * h + u * up * h;
    out
}

/// Zoom by `factor` (< 1 = in) keeping the world point under the cursor fixed. `ndc` is the
/// cursor in the viewport, x right and y up, both in -1..1. Exact for orthographic views and for
/// everything at the target depth in perspective.
pub fn zoom_at(cam: &Camera, ndc: (f32, f32), factor: f32, aspect: f32) -> Camera {
    let mut out = *cam;
    out.distance = (cam.distance * factor).clamp(1e-4, 1e7);
    let f = out.distance / cam.distance;
    let (r, u, _) = cam.basis();
    let hh = cam.view_height() * 0.5;
    out.target += (r * ndc.0 * hh * aspect + u * ndc.1 * hh) * (1.0 - f);
    out
}

/// Plain zoom about the view centre.
pub fn zoom_centre(cam: &Camera, factor: f32) -> Camera {
    zoom_at(cam, (0.0, 0.0), factor, 1.0)
}

/// Yaw and pitch of an axis view (Blender: Front looks along +Y, Right from +X, Top from +Z).
pub fn view_angles(v: ViewPreset) -> (f32, f32) {
    match v {
        ViewPreset::Front => (0.0, 0.0),
        ViewPreset::Back => (PI, 0.0),
        ViewPreset::Right => (FRAC_PI_2, 0.0),
        ViewPreset::Left => (-FRAC_PI_2, 0.0),
        ViewPreset::Top => (0.0, FRAC_PI_2),
        ViewPreset::Bottom => (0.0, -FRAC_PI_2),
        ViewPreset::Iso => (0.75, 0.55),
    }
}

/// The camera looking from `v`, keeping the pivot and zoom. Axis views go orthographic (Blender's
/// "auto perspective"); Iso is not an axis view and keeps the projection.
pub fn snap_view(cam: &Camera, v: ViewPreset) -> Camera {
    let (yaw, pitch) = view_angles(v);
    Camera { yaw, pitch, ortho: if v == ViewPreset::Iso { cam.ortho } else { true }, ..*cam }
}

/// Which axis view the camera is exactly in, if any.
pub fn axis_view(cam: &Camera) -> Option<ViewPreset> {
    use ViewPreset::*;
    [Front, Back, Left, Right, Top, Bottom].into_iter().find(|v| {
        let (y, p) = view_angles(*v);
        let pole = p.abs() > 1.5;
        (cam.pitch - p).abs() < 1e-3 && (pole || wrap_pi(cam.yaw - y).abs() < 1e-3)
    })
}

/// Numpad 9: the view from the other side (yaw + 180 degrees, pitch flipped).
pub fn opposite(cam: &Camera) -> Camera {
    Camera { yaw: wrap_pi(cam.yaw + PI), pitch: -cam.pitch, ..*cam }
}

/// The opposite axis view (Front <-> Back, ...).
pub fn opposite_view(v: ViewPreset) -> ViewPreset {
    use ViewPreset::*;
    match v {
        Front => Back,
        Back => Front,
        Left => Right,
        Right => Left,
        Top => Bottom,
        Bottom => Top,
        Iso => Iso,
    }
}

/// Back off until `bounds` fits, keeping the angles and the projection.
pub fn frame(cam: &Camera, bounds: Aabb) -> Camera {
    let mut out = *cam;
    out.fit(bounds);
    out
}

/// Axis aligned box of `b` moved by `m` (the box of its eight transformed corners).
pub fn transformed_bounds(b: Aabb, m: Mat4) -> Aabb {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { b.min[0] } else { b.max[0] },
            if i & 2 == 0 { b.min[1] } else { b.max[1] },
            if i & 4 == 0 { b.min[2] } else { b.max[2] },
        );
        let p = m.transform_point3(c);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    Aabb { min: lo.to_array(), max: hi.to_array() }
}

pub fn centre(b: Aabb) -> Vec3 {
    (Vec3::from(b.min) + Vec3::from(b.max)) * 0.5
}

/// Smooth start and stop.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Blend two cameras: yaw the short way round, distance geometrically. The projection flips at
/// the end (an orthographic goal arrives as perspective and settles; going back is instant).
pub fn lerp(a: &Camera, b: &Camera, t: f32) -> Camera {
    if t >= 1.0 {
        return *b;
    }
    let mut out = *a;
    out.target = a.target.lerp(b.target, t);
    out.distance = (a.distance.max(1e-4).ln() * (1.0 - t) + b.distance.max(1e-4).ln() * t).exp();
    out.yaw = wrap_pi(a.yaw + wrap_pi(b.yaw - a.yaw) * t);
    out.pitch = a.pitch + (b.pitch - a.pitch) * t;
    out.ortho = a.ortho && b.ortho;
    out
}

/// One ball of the navigation gizmo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    /// 0 = X, 1 = Y, 2 = Z.
    pub axis: usize,
    pub positive: bool,
    /// Position in the gizmo, x right and y up, unit disc.
    pub x: f32,
    pub y: f32,
    /// Towards the viewer is positive; draw smaller depths first.
    pub depth: f32,
    /// The view this ball snaps to.
    pub view: ViewPreset,
}

/// The six axis balls for the current camera, furthest first.
pub fn gizmo_balls(cam: &Camera) -> [Ball; 6] {
    let (r, u, f) = cam.basis();
    let mk = |axis: usize, positive: bool, view: ViewPreset| {
        let mut v = Vec3::ZERO;
        v[axis] = if positive { 1.0 } else { -1.0 };
        Ball { axis, positive, x: v.dot(r), y: v.dot(u), depth: -v.dot(f), view }
    };
    let mut b = [
        mk(0, true, ViewPreset::Right),
        mk(0, false, ViewPreset::Left),
        mk(1, true, ViewPreset::Back),
        mk(1, false, ViewPreset::Front),
        mk(2, true, ViewPreset::Top),
        mk(2, false, ViewPreset::Bottom),
    ];
    b.sort_by(|p, q| p.depth.total_cmp(&q.depth));
    b
}

/// The view a click on `ball` goes to: its own, or the opposite when already looking from there.
pub fn gizmo_target(cam: &Camera, ball: &Ball) -> ViewPreset {
    if axis_view(cam) == Some(ball.view) { opposite_view(ball.view) } else { ball.view }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        Camera { target: Vec3::new(1.0, 2.0, 3.0), distance: 10.0, yaw: 0.4, pitch: 0.3, fov_y: 0.6, ortho: false }
    }

    /// Screen position (ndc) of a world point with the camera's own matrices.
    fn project(c: &Camera, p: Vec3, aspect: f32) -> (f32, f32) {
        let m = c.proj_matrix(aspect, 0.1, 1000.0) * c.view_matrix();
        let q = m * p.extend(1.0);
        (q.x / q.w, q.y / q.w)
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn orbit_keeps_the_pivot_on_screen() {
        let c = cam();
        let pivot = Vec3::new(4.0, -1.0, 2.0);
        let before = project(&c, pivot, 1.5);
        let o = orbit_about(&c, pivot, 0.7, -0.2);
        assert!(close(before, project(&o, pivot, 1.5)), "{before:?} vs {:?}", project(&o, pivot, 1.5));
        assert!((o.yaw - wrap_pi(c.yaw + 0.7)).abs() < 1e-6 && (o.pitch - 0.1).abs() < 1e-6);
        assert_eq!(o.distance, c.distance);
        // about the target itself nothing moves
        let t = orbit_about(&c, c.target, 1.0, 0.1);
        assert!((t.target - c.target).length() < 1e-5);
    }

    #[test]
    fn orbit_clamps_at_the_poles_and_keeps_pivot() {
        let c = cam();
        let pivot = Vec3::new(0.0, 0.0, 0.0);
        let o = orbit_about(&c, pivot, 0.0, 5.0);
        assert!((o.pitch - FRAC_PI_2).abs() < 1e-6);
        assert!(close(project(&c, pivot, 1.0), project(&o, pivot, 1.0)));
        let o = orbit_about(&c, pivot, 0.0, -5.0);
        assert!((o.pitch + FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn turntable_drag_right_turns_the_model_right() {
        // Front view, drag right: the camera swings towards -X so the model's right side
        // comes round to face us.
        let c = snap_view(&cam(), ViewPreset::Front);
        let o = orbit_about(&c, c.target, -0.1, 0.0);
        assert!(o.position().x < c.position().x);
    }

    #[test]
    fn pan_moves_the_scene_with_the_cursor() {
        let c = snap_view(&cam(), ViewPreset::Front);
        let p = Vec3::new(1.0, 2.0, 3.0);
        let before = project(&c, p, 1.0);
        let o = pan_px(&c, 50.0, 0.0, 500.0);
        let after = project(&o, p, 1.0);
        assert!(after.0 > before.0 + 0.01 && (after.1 - before.1).abs() < 1e-5);
        // exactly the cursor distance at the target plane: 50 px of 500 = 0.1 of the height
        assert!((after.0 - before.0 - 0.2).abs() < 1e-3, "{}", after.0 - before.0);
        let o = pan_px(&c, 0.0, 50.0, 500.0);
        assert!(project(&o, p, 1.0).1 < before.1);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        for ortho in [true, false] {
            let mut c = cam();
            c.ortho = ortho;
            let aspect = 1.6;
            let ndc = (0.5, -0.3);
            // the world point at the target depth under the cursor
            let (r, u, _) = c.basis();
            let hh = c.view_height() * 0.5;
            let w = c.target + r * ndc.0 * hh * aspect + u * ndc.1 * hh;
            assert!(close(project(&c, w, aspect), ndc));
            for factor in [0.5, 0.9, 1.3] {
                let z = zoom_at(&c, ndc, factor, aspect);
                assert!((z.distance - c.distance * factor).abs() < 1e-4);
                if ortho {
                    // exact in ortho: the point under the cursor stays under it
                    assert!(close(project(&z, w, aspect), ndc), "ortho {factor}: {:?}", project(&z, w, aspect));
                }
            }
            // at the centre it is a plain zoom
            let z = zoom_at(&c, (0.0, 0.0), 0.5, aspect);
            assert!((z.target - c.target).length() < 1e-6);
        }
    }

    #[test]
    fn zoom_in_perspective_keeps_target_plane_point_fixed() {
        // The point on the *new* target plane under the cursor equals the old one's screen spot.
        let c = cam();
        let aspect = 1.0;
        let ndc = (0.4, 0.2);
        let z = zoom_at(&c, ndc, 0.5, aspect);
        let (r, u, _) = z.basis();
        let hh = z.view_height() * 0.5;
        let w = z.target + r * ndc.0 * hh * aspect + u * ndc.1 * hh;
        assert!(close(project(&z, w, aspect), ndc));
        let (r0, u0, _) = c.basis();
        let hh0 = c.view_height() * 0.5;
        let w0 = c.target + r0 * ndc.0 * hh0 * aspect + u0 * ndc.1 * hh0;
        assert!((w - w0).length() < 1e-4, "same world point: {w:?} vs {w0:?}");
    }

    #[test]
    fn axis_views_match_blender() {
        let c = cam();
        let front = snap_view(&c, ViewPreset::Front);
        assert!(front.ortho && axis_view(&front) == Some(ViewPreset::Front));
        // Front: +X right, +Z up, +Y away from the viewer
        let balls = gizmo_balls(&front);
        let get = |a: usize, pos: bool| *balls.iter().find(|b| b.axis == a && b.positive == pos).unwrap();
        assert!(get(0, true).x > 0.99 && get(0, true).y.abs() < 1e-5);
        assert!(get(2, true).y > 0.99);
        assert!(get(1, true).depth < -0.99 && get(1, false).depth > 0.99);
        // camera is on the -Y side looking +Y
        assert!(front.position().y < front.target.y);
        // Right (3): from +X; Top (7): from +Z with +X right and +Y up the screen
        assert!(snap_view(&c, ViewPreset::Right).position().x > c.target.x);
        let top = snap_view(&c, ViewPreset::Top);
        assert!(top.position().z > top.target.z);
        let tb = gizmo_balls(&top);
        let ty = tb.iter().find(|b| b.axis == 1 && b.positive).unwrap();
        let tx = tb.iter().find(|b| b.axis == 0 && b.positive).unwrap();
        assert!(ty.y > 0.99 && tx.x > 0.99);
        // Iso keeps the projection
        assert!(!snap_view(&c, ViewPreset::Iso).ortho);
        let mut o = c;
        o.ortho = true;
        assert!(snap_view(&o, ViewPreset::Iso).ortho);
        assert_eq!(axis_view(&c), None);
    }

    #[test]
    fn opposite_flips_the_side() {
        let c = cam();
        let f = snap_view(&c, ViewPreset::Front);
        assert_eq!(axis_view(&opposite(&f)), Some(ViewPreset::Back));
        let t = snap_view(&c, ViewPreset::Top);
        assert_eq!(axis_view(&opposite(&t)), Some(ViewPreset::Bottom));
        let r = snap_view(&c, ViewPreset::Right);
        assert_eq!(axis_view(&opposite(&r)), Some(ViewPreset::Left));
        // opposite twice is the same view
        let o2 = opposite(&opposite(&c));
        assert!((o2.pitch - c.pitch).abs() < 1e-5 && wrap_pi(o2.yaw - c.yaw).abs() < 1e-5);
        for v in [ViewPreset::Front, ViewPreset::Left, ViewPreset::Top] {
            assert_eq!(opposite_view(opposite_view(v)), v);
        }
    }

    #[test]
    fn gizmo_click_goes_to_the_view_then_the_opposite() {
        let c = cam();
        let ball = *gizmo_balls(&c).iter().find(|b| b.axis == 2 && b.positive).unwrap();
        let first = gizmo_target(&c, &ball);
        assert_eq!(first, ViewPreset::Top);
        let at_top = snap_view(&c, first);
        let ball = *gizmo_balls(&at_top).iter().find(|b| b.axis == 2 && b.positive).unwrap();
        assert_eq!(gizmo_target(&at_top, &ball), ViewPreset::Bottom);
        // balls are sorted furthest first
        let b = gizmo_balls(&c);
        assert!(b.windows(2).all(|w| w[0].depth <= w[1].depth));
    }

    #[test]
    fn orbit_steps_are_fifteen_degrees() {
        let c = snap_view(&cam(), ViewPreset::Front);
        let o = orbit_about(&c, c.target, ORBIT_STEP, 0.0);
        assert!((o.yaw.to_degrees() - 15.0).abs() < 1e-3);
        let o = orbit_about(&c, c.target, 0.0, -ORBIT_STEP);
        assert!((o.pitch.to_degrees() + 15.0).abs() < 1e-3);
    }

    #[test]
    fn keyboard_pan_moves_by_view_fractions() {
        let c = snap_view(&cam(), ViewPreset::Front);
        let o = pan_steps(&c, 0.1, 0.0);
        assert!(((o.target.x - c.target.x) - 0.1 * c.view_height()).abs() < 1e-4);
        let o = pan_steps(&c, 0.0, -0.1);
        assert!(o.target.z < c.target.z);
    }

    #[test]
    fn lerp_takes_the_short_way_and_ends_exactly() {
        let mut a = cam();
        a.yaw = 3.0;
        let mut b = cam();
        b.yaw = -3.0;
        let m = lerp(&a, &b, 0.5);
        // 3.0 -> -3.0 the short way crosses pi, not 0
        assert!(m.yaw.abs() > 3.0, "{}", m.yaw);
        assert_eq!(lerp(&a, &b, 1.0), b);
        let mut c = cam();
        c.distance = 100.0;
        let mid = lerp(&cam(), &c, 0.5);
        assert!((mid.distance - (10.0f32 * 100.0).sqrt()).abs() < 1e-3);
        // ortho only once both ends are
        let mut o = cam();
        o.ortho = true;
        assert!(!lerp(&cam(), &o, 0.5).ortho && lerp(&cam(), &o, 1.0).ortho);
        assert!(ease(0.0) == 0.0 && ease(1.0) == 1.0 && ease(0.5) == 0.5);
    }

    #[test]
    fn transformed_bounds_and_frame() {
        let b = Aabb { min: [0.0, 0.0, 0.0], max: [2.0, 4.0, 6.0] };
        let m = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let t = transformed_bounds(b, m);
        assert_eq!(t.min, [10.0, 0.0, 0.0]);
        assert_eq!(centre(t), Vec3::new(11.0, 2.0, 3.0));
        let r = transformed_bounds(b, Mat4::from_rotation_z(FRAC_PI_2));
        assert!((r.min[0] + 4.0).abs() < 1e-4 && (r.max[0]).abs() < 1e-4);
        let f = frame(&cam(), t);
        assert_eq!(f.target, centre(t));
        assert_eq!((f.yaw, f.pitch, f.ortho), (cam().yaw, cam().pitch, cam().ortho));
    }

    #[test]
    fn wrap_pi_stays_in_range() {
        for a in [-10.0f32, -PI, -0.1, 0.0, PI, 7.0, 100.0] {
            let w = wrap_pi(a);
            assert!(w > -PI - 1e-6 && w <= PI + 1e-6, "{a} -> {w}");
            assert!(((w - a) / TAU).round() * TAU - (w - a) < 1e-3);
        }
    }
}
