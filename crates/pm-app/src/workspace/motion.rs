//! The Motion tab of the bottom drawer (docs/motion.md "App"): study selector, play/pause, loop,
//! speed, a scrub bar, the joint list with drag-to-pose and a plot of a joint value or driver
//! effort. A study is solved once (`Request::RunMotion`, cached by the engine per revision, on the
//! document worker thread); playback only picks a frame and pushes per-part transforms to the
//! viewport, so nothing is re-meshed or re-uploaded while it runs.
use super::*;
use crate::doc::PoseRequest;
use gpui::{Bounds, PathBuilder, Task, canvas, fill, point, size};
use pm_core::glam::Mat4;
use pm_core::{JointKind, Mechanism, MotionFrame, MotionStudy, StudyKind};
use pm_engine::MotionResult;

pub const MOTION_TAB: usize = 4;
const SPEEDS: [f64; 4] = [0.25, 0.5, 1.0, 2.0];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Series {
    Joint(usize),
    /// Effort of study driver `n` (N·m or N).
    Effort(usize),
}

pub struct MotionUi {
    /// Index into `Snapshot::motions`.
    pub study: usize,
    pub result: Option<Arc<MotionResult>>,
    /// Engine revision `result` belongs to.
    pub result_rev: u64,
    pub solving: bool,
    pub error: Option<String>,
    /// The tab has been opened: keep the study solved across rebuilds.
    pub active: bool,
    pub playing: bool,
    pub looping: bool,
    pub speed: f64,
    /// Seconds into the study.
    pub time: f64,
    /// Frame currently on screen.
    pub frame: usize,
    /// A hand pose (dragged joint) is on screen instead of a study frame.
    pub pose_active: bool,
    pub pose: Option<(MotionFrame, Vec<Mat4>)>,
    pub pose_err: Option<String>,
    /// Joint values set by hand since the last scrub or play.
    pub hand: Vec<(String, f64)>,
    pub series: usize,
    pub scrub: Rc<Cell<Bounds<Pixels>>>,
    pub joint_bars: Vec<Rc<Cell<Bounds<Pixels>>>>,
    pub last_tick: Instant,
    pub task: Option<Task<()>>,
    /// Transforms pushed to the viewport (for the self-test: how many pushes playback made).
    pub pushes: usize,
}

impl Default for MotionUi {
    fn default() -> Self {
        Self {
            study: 0,
            result: None,
            result_rev: 0,
            solving: false,
            error: None,
            active: false,
            playing: false,
            looping: true,
            speed: 1.0,
            time: 0.0,
            frame: 0,
            pose_active: false,
            pose: None,
            pose_err: None,
            hand: vec![],
            series: 0,
            scrub: Rc::default(),
            joint_bars: vec![],
            last_tick: Instant::now(),
            task: None,
            pushes: 0,
        }
    }
}

/// Joints worth dragging by hand: revolutes (or cylindricals) turning against the ground or
/// driven by the study, and not slaved by a gear. Sliders only when there is nothing else (a
/// slider at dead centre is singular, so it is not offered when a crank is).
pub fn draggable(mech: &Mechanism, study: Option<&MotionStudy>) -> Vec<usize> {
    let slaved: Vec<usize> = mech.couplings.iter().map(|c| c.driven).collect();
    let driver = |j: usize| study.is_some_and(|s| s.drivers.iter().any(|d| d.joint == j));
    let ok = |j: usize, kinds: &[JointKind]| {
        let jt = &mech.joints[j];
        kinds.contains(&jt.kind)
            && !slaved.contains(&j)
            && (driver(j) || mech.ground.is_some_and(|g| jt.a == g || jt.b == g))
    };
    let cranks: Vec<usize> = (0..mech.joints.len()).filter(|j| ok(*j, &[JointKind::Revolute, JointKind::Cylindrical])).collect();
    if !cranks.is_empty() {
        return cranks;
    }
    (0..mech.joints.len()).filter(|j| ok(*j, &[JointKind::Slider])).collect()
}

fn is_angle(k: JointKind) -> bool {
    matches!(k, JointKind::Revolute | JointKind::Cylindrical)
}

fn fmt_joint(k: JointKind, v: f64) -> String {
    if is_angle(k) {
        format!("{:.1}°", v.to_degrees())
    } else if matches!(k, JointKind::Slider) {
        format!("{v:.2}")
    } else {
        "-".into()
    }
}

fn kind_word(k: JointKind) -> &'static str {
    match k {
        JointKind::Fixed => "fixed",
        JointKind::Revolute => "revolute",
        JointKind::Slider => "slider",
        JointKind::Cylindrical => "cylindrical",
        JointKind::Ball => "ball",
    }
}

impl Workspace {
    // ---- state -----------------------------------------------------------------------------

    pub(super) fn motion_study(&self) -> Option<&(String, MotionStudy)> {
        self.snap.motions.get(self.motion.study)
    }

    pub(super) fn motion_mech(&self) -> Option<&Mechanism> {
        let (m, _) = self.motion_study()?;
        self.snap.mechanisms.iter().find(|x| &x.name == m)
    }

    /// The frame on screen: a hand pose, or the study frame.
    pub(super) fn motion_shown(&self) -> Option<&MotionFrame> {
        if self.motion.pose_active {
            return self.motion.pose.as_ref().map(|p| &p.0);
        }
        self.motion.result.as_ref().and_then(|r| r.frames.get(self.motion.frame))
    }

    pub(super) fn motion_series(&self) -> Vec<(String, Series)> {
        let (Some(mech), Some((_, st))) = (self.motion_mech(), self.motion_study()) else { return vec![] };
        let mut out = vec![];
        for (j, jt) in mech.joints.iter().enumerate() {
            if matches!(jt.kind, JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical) {
                out.push((jt.name.clone(), Series::Joint(j)));
            }
        }
        if st.kind == StudyKind::Kinematic {
            for (n, d) in st.drivers.iter().enumerate() {
                if let Some(jt) = mech.joints.get(d.joint) {
                    out.push((format!("{} effort", jt.name), Series::Effort(n)));
                }
            }
        }
        out
    }

    /// Opened the Motion tab: solve the selected study if it is not.
    pub(crate) fn motion_open(&mut self, cx: &mut Context<Self>) {
        self.motion.active = true;
        self.motion_request(cx);
    }

    fn motion_request(&mut self, cx: &mut Context<Self>) {
        let Some((_, st)) = self.motion_study() else { return };
        if self.motion.result.is_some() && self.motion.result_rev == self.snap.revision && self.motion.result.as_ref().is_some_and(|r| r.study.name == st.name) {
            return;
        }
        let name = st.name.clone();
        self.motion.solving = true;
        self.motion.error = None;
        self.doc.send(Request::RunMotion(name));
        cx.notify();
    }

    /// A different document: forget the solved study, the pose and the playback state.
    pub(super) fn motion_reset(&mut self, cx: &mut Context<Self>) {
        let had = self.motion.result.is_some() || self.motion.pose.is_some();
        self.motion = MotionUi { active: self.motion.active, looping: self.motion.looping, speed: self.motion.speed, joint_bars: std::mem::take(&mut self.motion.joint_bars), scrub: self.motion.scrub.clone(), ..Default::default() };
        if had {
            self.motion_push(cx);
        }
    }

    /// Called after every snapshot lands.
    pub(super) fn motion_after_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.snap.motions.is_empty() {
            self.motion_reset(cx);
            return;
        }
        if self.motion.study >= self.snap.motions.len() {
            self.motion.study = 0;
        }
        // The pose and the solved frames belong to the revision they were made for.
        if self.motion.active && self.motion.result_rev != self.snap.revision {
            self.motion.pose_active = false;
            self.motion.pose = None;
            self.motion.hand.clear();
            self.motion.result_rev = 0;
            self.motion_request(cx);
        }
    }

    pub(super) fn on_motion_msg(&mut self, msg: DocMsg, cx: &mut Context<Self>) {
        match msg {
            DocMsg::Motion { rev, study, result } => {
                if rev != self.snap.revision || self.motion_study().map(|s| &s.1.name) != Some(&study) {
                    return;
                }
                self.motion.solving = false;
                match result {
                    Ok(r) => {
                        self.motion.error = None;
                        self.motion.time = self.motion.time.clamp(0.0, r.study.duration);
                        self.motion.frame = r.frame_at(self.motion.time);
                        self.motion.result_rev = rev;
                        for n in &r.notes {
                            self.push_log(LogLevel::Info, format!("motion: {n}"));
                        }
                        self.push_log(
                            LogLevel::Info,
                            format!(
                                "Solved '{}': {} frames in {:.0} ms, residual {:.1e}, mobility {}",
                                r.study.name,
                                r.frames.len(),
                                r.solve_ms,
                                r.max_residual,
                                r.mobility
                            ),
                        );
                        self.motion.result = Some(r);
                        self.motion_push(cx);
                    }
                    Err(e) => {
                        self.motion.result = None;
                        self.motion.error = Some(e.clone());
                        self.push_log(LogLevel::Error, format!("motion '{study}': {e}"));
                        self.motion_push(cx);
                    }
                }
            }
            DocMsg::Pose { rev, result } => {
                if rev != self.snap.revision {
                    return;
                }
                match result {
                    Ok((frame, xf)) => {
                        if frame.residual > 1e-4 {
                            self.motion.pose_err = Some(format!("pose does not close (residual {:.2e}); try a smaller move", frame.residual));
                        } else {
                            self.motion.pose_err = None;
                            self.motion.pose = Some((frame, xf));
                            self.motion.pose_active = true;
                            self.motion_push(cx);
                        }
                    }
                    Err(e) => self.motion.pose_err = Some(e),
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Send the transforms for what is on screen to the viewport (no re-meshing).
    pub(super) fn motion_push(&mut self, cx: &mut Context<Self>) {
        let n = self.snap.meshes.len();
        let xf: Option<Vec<Mat4>> = if self.motion.pose_active {
            self.motion.pose.as_ref().map(|p| p.1.clone())
        } else {
            self.motion.result.as_ref().filter(|r| r.part_body.len() == n).map(|r| r.part_transforms(self.motion.frame))
        };
        let list: Vec<(usize, Mat4)> = match xf {
            Some(xf) if xf.len() == n => self.snap.meshes.iter().zip(xf).map(|(m, t)| (m.part, t)).collect(),
            _ => vec![],
        };
        self.motion.pushes += 1;
        self.viewport.update(cx, |v, cx| v.set_part_transforms(Arc::new(list), cx));
    }

    fn motion_frame_for(&self, r: &MotionResult, t: f64) -> usize {
        let n = r.frames.len();
        if n <= 1 {
            return 0;
        }
        let i = (t * r.study.fps).round().max(0.0) as usize;
        // A looping study closes on its first frame; the last frame equals it, so skip it.
        if self.motion.looping && self.motion.playing { i % (n - 1) } else { i.min(n - 1) }
    }

    pub(crate) fn motion_set_time(&mut self, t: f64, cx: &mut Context<Self>) {
        let Some(r) = self.motion.result.clone() else { return };
        self.motion.time = t.clamp(0.0, r.study.duration);
        self.motion.pose_active = false;
        self.motion.hand.clear();
        self.motion.pose_err = None;
        let f = self.motion_frame_for(&r, self.motion.time);
        self.motion.frame = f;
        self.motion_push(cx);
        cx.notify();
    }

    pub(crate) fn motion_play(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.motion.result.clone() else { return };
        if self.motion.playing {
            return;
        }
        if !self.motion.looping && self.motion.time >= r.study.duration - 1e-9 {
            self.motion.time = 0.0;
        }
        self.motion.playing = true;
        self.motion.pose_active = false;
        self.motion.hand.clear();
        self.motion.last_tick = Instant::now();
        self.motion.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                let go = this.update(cx, |w, cx| w.motion_tick(cx)).unwrap_or(false);
                if !go {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub(crate) fn motion_pause(&mut self, cx: &mut Context<Self>) {
        self.motion.playing = false;
        self.motion.task = None;
        cx.notify();
    }

    /// One display-rate step of playback; false stops the timer task.
    fn motion_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.motion.playing {
            return false;
        }
        let Some(r) = self.motion.result.clone() else {
            self.motion.playing = false;
            return false;
        };
        let now = Instant::now();
        let dt = now.duration_since(self.motion.last_tick).as_secs_f64();
        self.motion.last_tick = now;
        let n = r.frames.len();
        let fps = r.study.fps.max(1.0);
        let span = if n > 1 { (n - 1) as f64 / fps } else { 0.0 };
        let mut t = self.motion.time + dt * self.motion.speed;
        let mut keep = true;
        if span > 0.0 && t >= span {
            if self.motion.looping {
                t %= span;
            } else {
                t = span;
                keep = false;
            }
        }
        self.motion.time = t;
        let f = self.motion_frame_for(&r, t);
        if f != self.motion.frame || !keep {
            self.motion.frame = f;
            self.motion_push(cx);
            cx.notify();
        }
        if !keep {
            self.motion.playing = false;
        }
        keep
    }

    pub(super) fn scrub_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(r) = self.motion.result.clone() else { return };
        let b = self.motion.scrub.get();
        let w = f32::from(b.size.width).max(1.0);
        let f = ((x - f32::from(b.left())) / w).clamp(0.0, 1.0) as f64;
        let span = r.frames.len().saturating_sub(1) as f64 / r.study.fps.max(1.0);
        self.motion_set_time(f * span, cx);
    }

    /// Drag joint `j`'s slider to window x: pose the mechanism with that joint at the value.
    pub(super) fn joint_to(&mut self, j: usize, x: f32, cx: &mut Context<Self>) {
        let Some(mech) = self.motion_mech() else { return };
        let Some(jt) = mech.joints.get(j) else { return };
        let Some(b) = self.motion.joint_bars.get(j).map(|c| c.get()) else { return };
        let (lo, hi) = Self::joint_range(jt, &self.snap.summary);
        let w = f32::from(b.size.width).max(1.0);
        let t = ((x - f32::from(b.left())) / w).clamp(0.0, 1.0) as f64;
        let v = lo + t * (hi - lo);
        self.joint_pose(j, v, cx);
    }

    fn joint_range(jt: &pm_core::Joint, s: &pm_engine::Summary) -> (f64, f64) {
        if let Some((lo, hi)) = jt.limits {
            return (lo, hi);
        }
        if is_angle(jt.kind) {
            (-std::f64::consts::PI, std::f64::consts::PI)
        } else {
            let span = (0..3).map(|i| (s.bounds_max[i] - s.bounds_min[i]) as f64).fold(1.0, f64::max);
            (-span / 2.0, span / 2.0)
        }
    }

    /// Pose with joint `j` at `v` (radians or model units). The frame on screen is the guess, so
    /// a closed loop stays on its assembly branch.
    pub(crate) fn joint_pose(&mut self, j: usize, v: f64, cx: &mut Context<Self>) {
        let Some(mech) = self.motion_mech() else { return };
        let Some(name) = mech.joints.get(j).map(|jt| jt.name.clone()) else { return };
        let mname = mech.name.clone();
        self.motion.hand.retain(|(n, _)| *n != name);
        self.motion.hand.push((name, v));
        let guess = self.motion_shown().cloned();
        self.doc.send(Request::Pose(PoseRequest { mechanism: mname, values: self.motion.hand.clone(), guess }));
        // The slider follows the hand at once; the solved pose lands a moment later.
        cx.notify();
    }

    // ---- view ------------------------------------------------------------------------------

    fn motion_pill(id: impl Into<SharedString>, label: impl Into<SharedString>, on: bool) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id.into())
            .flex()
            .items_center()
            .justify_center()
            .h(px(22.))
            .px(px(8.))
            .rounded(px(4.))
            .text_size(px(11.))
            .cursor_pointer()
            .text_color(if on { Theme::text() } else { Theme::text_muted() })
            .when(on, |d| d.bg(Theme::accent_soft()))
            .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
            .child(label.into())
    }

    pub(super) fn render_motion(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.snap.motions.is_empty() {
            let msg = if self.snap.mechanisms.is_empty() {
                "No mechanism in this model. Declare joints with `mechanism \"name\" = [ground(..), revolute(..), ..]` and a `motion \"run\" { drive .. }` study (docs/motion.md)."
            } else {
                "This model has a mechanism but no motion study. Add `motion \"run\" { duration 2, fps 30, drive \"joint\" = 360 * t }`."
            };
            return div().size_full().child(empty_note(msg)).into_any_element();
        }
        let studies: Vec<SharedString> = self.snap.motions.iter().map(|(m, s)| SharedString::from(format!("{m} / {}", s.name))).collect();
        let open = self.open_select.as_deref() == Some("motion-study");
        let (w1, w2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let study_sel = div().w(px(190.)).flex().child(widgets::select(
            "motion-study",
            &studies,
            Some(self.motion.study),
            open,
            move |_, cx| {
                let _ = w1.update(cx, |w, cx| {
                    w.open_select = if w.open_select.as_deref() == Some("motion-study") { None } else { Some("motion-study".into()) };
                    cx.notify();
                });
            },
            move |i, _, cx| {
                let _ = w2.update(cx, |w, cx| {
                    w.open_select = None;
                    w.motion_pick_study(i, cx);
                });
            },
        ));

        let ready = self.motion.result.is_some();
        let play = if self.motion.playing { "Pause" } else { "Play" };
        let transport = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(study_sel)
            .child(
                widgets::primary_button("motion-play", play).w(px(60.)).on_click(cx.listener(|w, _, _, cx| {
                    if w.motion.playing {
                        w.motion_pause(cx);
                    } else {
                        w.motion_play(cx);
                    }
                })),
            )
            .child(
                Self::motion_pill("motion-loop", "Loop", self.motion.looping).on_click(cx.listener(|w, _, _, cx| {
                    w.motion.looping = !w.motion.looping;
                    cx.notify();
                })),
            )
            .child(div().w(px(1.)).h(px(14.)).bg(Theme::border_strong()))
            .children(SPEEDS.iter().enumerate().map(|(i, s)| {
                let s = *s;
                Self::motion_pill(format!("motion-speed-{i}"), format!("{s}x"), (self.motion.speed - s).abs() < 1e-9).on_click(cx.listener(move |w, _, _, cx| {
                    w.motion.speed = s;
                    cx.notify();
                }))
            }));

        // Scrub bar and readout.
        let (nframes, dur, fps) = self.motion.result.as_ref().map(|r| (r.frames.len(), r.study.duration, r.study.fps)).unwrap_or((0, 0.0, 0.0));
        let span = if nframes > 1 { (nframes - 1) as f64 / fps.max(1.0) } else { 0.0 };
        let frac = if span > 0.0 { (self.motion.frame as f64 / (nframes - 1) as f64) as f32 } else { 0.0 };
        let status = if self.motion.solving {
            "Solving…".to_string()
        } else if let Some(e) = &self.motion.error {
            format!("Solve failed: {e}")
        } else if self.motion.pose_active {
            "Hand pose. Scrub or press Play to return to the study.".to_string()
        } else if let Some(r) = &self.motion.result {
            format!("{:.2} / {:.2} s   frame {}/{}   mobility {}   residual {:.0e}   {:.0} ms", self.motion.frame as f64 / fps.max(1.0), dur, self.motion.frame + 1, nframes, r.mobility, r.max_residual.max(1e-16), r.solve_ms)
        } else {
            "Not solved".to_string()
        };
        let err = self.motion.error.is_some();
        let scrub = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div().w(px(300.)).flex().child(
                    widgets::slider("motion-scrub", frac, self.motion.scrub.clone()).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|w, ev: &gpui::MouseDownEvent, _, cx| {
                            w.drag = Some(Drag::Scrub);
                            w.scrub_to(f32::from(ev.position.x), cx);
                            cx.stop_propagation();
                        }),
                    ),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.))
                    .font_family(Theme::mono_font())
                    .text_color(if err { Theme::error() } else { Theme::text_muted() })
                    .child(status),
            );

        // Joints.
        let mech = self.motion_mech().cloned();
        let study = self.motion_study().map(|s| s.1.clone());
        let mut joints = widgets::scroll_list("motion-joints").size_full().py(px(2.));
        if let Some(mech) = &mech {
            let drag = draggable(mech, study.as_ref());
            while self.motion.joint_bars.len() < mech.joints.len() {
                self.motion.joint_bars.push(Rc::default());
            }
            let shown = self.motion_shown().cloned();
            let summary = self.snap.summary.clone();
            for (j, jt) in mech.joints.iter().enumerate() {
                let v = shown.as_ref().and_then(|f| f.joint_values.get(j)).copied().unwrap_or(0.0);
                let can = drag.contains(&j);
                let (lo, hi) = Self::joint_range(jt, &summary);
                let frac = if hi > lo { ((v - lo) / (hi - lo)) as f32 } else { 0.5 };
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(22.))
                    .px(px(10.))
                    .text_size(px(12.))
                    .child(div().w(px(96.)).flex_none().overflow_hidden().text_color(Theme::text()).child(jt.name.clone()))
                    .child(div().w(px(66.)).flex_none().text_size(px(10.)).text_color(Theme::text_faint()).child(kind_word(jt.kind)))
                    .child(div().w(px(58.)).flex_none().font_family(Theme::mono_font()).text_color(Theme::text_muted()).child(fmt_joint(jt.kind, v)));
                if can && ready {
                    row = row.child(
                        div().w(px(150.)).flex().child(
                            widgets::slider(SharedString::from(format!("motion-joint-{j}")), frac, self.motion.joint_bars[j].clone()).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |w, ev: &gpui::MouseDownEvent, _, cx| {
                                    w.drag = Some(Drag::Joint(j));
                                    w.joint_to(j, f32::from(ev.position.x), cx);
                                    cx.stop_propagation();
                                }),
                            ),
                        ),
                    );
                }
                joints = joints.child(row);
            }
        }
        let joints_col = div()
            .w(px(440.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(Theme::border())
            .child(div().flex_1().min_h_0().child(joints))
            .when_some(self.motion.pose_err.clone(), |d, e| {
                d.child(div().px(px(10.)).py(px(2.)).text_size(px(11.)).text_color(Theme::warning()).child(e))
            });

        // Plot.
        let series = self.motion_series();
        let cur = self.motion.series.min(series.len().saturating_sub(1));
        let mut pills = div().flex().flex_wrap().gap(px(2.)).px(px(8.)).py(px(4.));
        for (i, (name, _)) in series.iter().enumerate() {
            pills = pills.child(Self::motion_pill(format!("motion-series-{i}"), name.clone(), i == cur).on_click(cx.listener(move |w, _, _, cx| {
                w.motion.series = i;
                cx.notify();
            })));
        }
        let plot: AnyElement = match (series.get(cur), &self.motion.result, &mech) {
            (Some((name, s)), Some(r), Some(mech)) => {
                let (vals, unit): (Vec<f64>, String) = match *s {
                    Series::Joint(j) => {
                        let ang = mech.joints.get(j).is_some_and(|jt| is_angle(jt.kind));
                        (r.frames.iter().map(|f| f.joint_values.get(j).copied().unwrap_or(0.0)).map(|v| if ang { v.to_degrees() } else { v }).collect(), if ang { "deg".into() } else { "model units".into() })
                    }
                    Series::Effort(d) => (r.efforts.get(d).cloned().unwrap_or_default(), if mech.joints.get(study.as_ref().and_then(|s| s.drivers.get(d)).map(|d| d.joint).unwrap_or(0)).is_some_and(|jt| is_angle(jt.kind)) { "N·m".into() } else { "N".into() }),
                };
                let (lo, hi) = vals.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
                let label = format!("{name}  [{unit}]  min {}  max {}", sig3(lo), sig3(hi));
                let n = vals.len();
                let cur_i = self.motion.frame.min(n.saturating_sub(1));
                let vals = Arc::new(vals);
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(8.))
                    .pb(px(6.))
                    .child(div().h(px(16.)).text_size(px(10.)).text_color(Theme::text_faint()).child(label))
                    .child(div().flex_1().min_h_0().border_1().border_color(Theme::border()).child(plot_canvas(vals, cur_i)))
                    .into_any_element()
            }
            _ => empty_note("Solve the study to plot it."),
        };
        let plot_col = div().flex_1().min_w_0().h_full().flex().flex_col().child(pills).child(plot);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(Theme::border())
                    .child(transport)
                    .child(scrub),
            )
            .child(div().flex_1().min_h_0().flex().flex_row().child(joints_col).child(plot_col))
            .into_any_element()
    }

    pub(crate) fn motion_pick_study(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.snap.motions.len() {
            return;
        }
        self.motion.study = i;
        self.motion.series = 0;
        self.motion.result = None;
        self.motion.result_rev = 0;
        self.motion.pose_active = false;
        self.motion.pose = None;
        self.motion.hand.clear();
        self.motion.time = 0.0;
        self.motion.frame = 0;
        self.motion.playing = false;
        self.motion.task = None;
        self.motion_push(cx);
        self.motion_request(cx);
    }
}

/// A line plot of `vals` over the study, with a marker at frame `cur`.
fn plot_canvas(vals: Arc<Vec<f64>>, cur: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            window.paint_quad(fill(b, Theme::well()));
            let n = vals.len();
            if n < 2 {
                return;
            }
            let (mut lo, mut hi) = vals.iter().fold((f64::MAX, f64::MIN), |(a, c), v| (a.min(*v), c.max(*v)));
            if hi - lo < 1e-12 {
                lo -= 1.0;
                hi += 1.0;
            }
            let pad = 6.0f32;
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let at = |i: usize, v: f64| {
                point(
                    b.left() + px(w * i as f32 / (n - 1) as f32),
                    b.bottom() - px(pad + (h - 2.0 * pad) * ((v - lo) / (hi - lo)) as f32),
                )
            };
            // zero line
            if lo < 0.0 && hi > 0.0 {
                let y = at(0, 0.0).y;
                window.paint_quad(fill(Bounds::new(point(b.left(), y), size(b.size.width, px(1.))), Theme::border_strong()));
            }
            let mut pb = PathBuilder::stroke(px(1.5));
            pb.move_to(at(0, vals[0]));
            for (i, v) in vals.iter().enumerate().skip(1) {
                pb.line_to(at(i, *v));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, Theme::accent());
            }
            let c = at(cur.min(n - 1), vals[cur.min(n - 1)]);
            window.paint_quad(fill(Bounds::new(point(c.x - px(0.5), b.top()), size(px(1.), b.size.height)), Theme::text_faint()));
            window.paint_quad(fill(Bounds::new(point(c.x - px(3.), c.y - px(3.)), size(px(6.), px(6.))), Theme::text()));
        },
    )
    .size_full()
}


/// Three significant digits, so small efforts do not print as "-0.00".
fn sig3(v: f64) -> String {
    let a = v.abs();
    if !v.is_finite() {
        return "-".into();
    }
    if a == 0.0 {
        return "0".into();
    }
    if !(1e-3..1e6).contains(&a) {
        return format!("{v:.2e}");
    }
    let dec = (2 - a.log10().floor() as i32).clamp(0, 6) as usize;
    format!("{v:.dec$}")
}

#[cfg(test)]
mod sig_tests {
    use super::sig3;
    #[test]
    fn small_values_keep_their_digits() {
        assert_eq!(sig3(0.0), "0");
        assert_eq!(sig3(-0.00123), "-0.00123");
        assert_eq!(sig3(0.0004567), "4.57e-4");
        assert_eq!(sig3(12.3456), "12.3");
        assert_eq!(sig3(1234.6), "1235");
        assert_eq!(sig3(-0.5), "-0.500");
    }
}
