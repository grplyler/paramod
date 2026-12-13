//! Drawing-tool state machines (pure): each click either advances the tool or edits the doc.
use super::model::*;
use pm_core::SketchDoc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Line,
    Rect,
    Circle,
    Arc,
    Point,
    Dimension,
}

impl Tool {
    pub const ALL: [Tool; 7] =
        [Tool::Select, Tool::Line, Tool::Rect, Tool::Circle, Tool::Arc, Tool::Point, Tool::Dimension];
    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Line => "Line",
            Tool::Rect => "Rectangle",
            Tool::Circle => "Circle",
            Tool::Arc => "Arc",
            Tool::Point => "Point",
            Tool::Dimension => "Dimension",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "esc",
            Tool::Line => "l",
            Tool::Rect => "r",
            Tool::Circle => "c",
            Tool::Arc => "a",
            Tool::Point => "p",
            Tool::Dimension => "d",
        }
    }
    pub fn from_key(k: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == k && *t != Tool::Select)
    }
    pub fn hint(self, pending: &Pending) -> &'static str {
        match (self, pending) {
            (Tool::Select, _) => "Click or drag a box to select; drag geometry to move it; Delete removes",
            (Tool::Line, Pending::None) => "Click the start point",
            (Tool::Line, _) => "Click the next point; Esc ends the chain",
            (Tool::Rect, Pending::None) => "Click the first corner",
            (Tool::Rect, _) => "Click the opposite corner",
            (Tool::Circle, Pending::None) => "Click the centre",
            (Tool::Circle, _) => "Click to set the radius",
            (Tool::Arc, Pending::None) => "Click the centre",
            (Tool::Arc, Pending::Arc { start: None, .. }) => "Click the start point",
            (Tool::Arc, _) => "Click the end point (counter-clockwise)",
            (Tool::Point, _) => "Click to place a point",
            (Tool::Dimension, Pending::Dim { picks }) => match picks.first() {
                Some(Sel::Point(_)) => "Click the second point",
                _ => "Click the line again for its length, or another line for the angle",
            },
            (Tool::Dimension, _) => "Click a line, a circle or arc, or a first point",
        }
    }
}

/// What a drawing tool has collected so far.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    None,
    /// Line tool after its first click (nothing placed yet).
    LineFirst { p: Snap },
    Line { start: String, last: String, lines: usize },
    Rect { c1: Snap },
    Circle { center: Snap },
    Arc { center: Snap, start: Option<Snap> },
    /// Dimension tool: the things picked so far (a point, or a line).
    Dim { picks: Vec<Sel> },
}

#[derive(Clone, Debug)]
pub struct Tools {
    pub tool: Tool,
    pub pending: Pending,
}

impl Default for Tools {
    fn default() -> Self {
        Self { tool: Tool::Select, pending: Pending::None }
    }
}

impl Tools {
    pub fn set(&mut self, t: Tool) {
        self.tool = t;
        self.pending = Pending::None;
    }

    /// Esc: drop the pending step, else go back to Select. Returns true if anything was pending.
    pub fn escape(&mut self) -> bool {
        if self.pending != Pending::None {
            self.pending = Pending::None;
            true
        } else {
            self.tool = Tool::Select;
            false
        }
    }

    /// The point horizontal/vertical inference measures from.
    pub fn anchor(&self, doc: &SketchDoc) -> Option<V2> {
        match &self.pending {
            Pending::LineFirst { p } => Some(p.pos),
            Pending::Line { last, .. } => point_index(doc, last).map(|i| positions(doc)[i]),
            Pending::Rect { c1 } => Some(c1.pos),
            Pending::Circle { center } => Some(center.pos),
            Pending::Arc { center, start: None } => Some(center.pos),
            _ => None,
        }
    }

    /// Whether this tool infers H/V lines (only the line tool adds those constraints).
    pub fn infers_hv(&self) -> bool {
        matches!(self.pending, Pending::Line { .. } | Pending::LineFirst { .. })
    }

    /// A click at snapped position `s`. Returns true when the doc was edited (commit).
    pub fn click(&mut self, doc: &mut SketchDoc, s: Snap) -> bool {
        match (self.tool, std::mem::replace(&mut self.pending, Pending::None)) {
            (Tool::Select | Tool::Dimension, _) => false,
            (Tool::Point, _) => {
                if matches!(s.kind, SnapKind::Point(_)) {
                    return false;
                }
                place_point(doc, &s);
                true
            }
            (Tool::Line, Pending::Line { start, last, lines }) => {
                let closing = matches!(&s.kind, SnapKind::Point(n) if *n == start) && lines >= 2;
                match add_line(doc, &last, &s) {
                    Some((end, _)) => {
                        if !closing {
                            self.pending = Pending::Line { start, last: end, lines: lines + 1 };
                        }
                        true
                    }
                    None => {
                        self.pending = Pending::Line { start, last, lines };
                        false
                    }
                }
            }
            (Tool::Line, Pending::LineFirst { p }) => {
                if dist(p.pos, s.pos) <= 1e-9 && p.kind == s.kind {
                    self.pending = Pending::LineFirst { p };
                    return false;
                }
                let mut tmp = doc.clone();
                let a = place_point(&mut tmp, &p);
                match add_line(&mut tmp, &a, &s) {
                    Some((end, _)) => {
                        *doc = tmp;
                        self.pending = Pending::Line { start: a, last: end, lines: 1 };
                        true
                    }
                    None => {
                        self.pending = Pending::LineFirst { p };
                        false
                    }
                }
            }
            (Tool::Line, _) => {
                self.pending = Pending::LineFirst { p: s };
                false
            }
            (Tool::Rect, Pending::Rect { c1 }) => match add_rect(doc, &c1, &s) {
                Some(_) => true,
                None => {
                    self.pending = Pending::Rect { c1 };
                    false
                }
            },
            (Tool::Rect, _) => {
                self.pending = Pending::Rect { c1: s };
                false
            }
            (Tool::Circle, Pending::Circle { center }) => match add_circle(doc, &center, dist(center.pos, s.pos)) {
                Some(_) => true,
                None => {
                    self.pending = Pending::Circle { center };
                    false
                }
            },
            (Tool::Circle, _) => {
                self.pending = Pending::Circle { center: s };
                false
            }
            (Tool::Arc, Pending::Arc { center, start: None }) => {
                if dist(center.pos, s.pos) > 1e-9 {
                    self.pending = Pending::Arc { center, start: Some(s) };
                } else {
                    self.pending = Pending::Arc { center, start: None };
                }
                false
            }
            (Tool::Arc, Pending::Arc { center, start: Some(st) }) => match add_arc(doc, &center, &st, s.pos) {
                Some(_) => true,
                None => {
                    self.pending = Pending::Arc { center, start: Some(st) };
                    false
                }
            },
            (Tool::Arc, _) => {
                self.pending = Pending::Arc { center: s, start: None };
                false
            }
        }
    }

    /// A click with the Dimension tool on `what` (the geometry under the cursor, if any).
    pub fn dim_click(&mut self, doc: &SketchDoc, what: Option<Sel>) -> DimClick {
        let picks = match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::Dim { picks } => picks,
            _ => vec![],
        };
        let kind_of = |s: &Sel| match s {
            Sel::Point(_) => 'p',
            Sel::Entity(n) => match entity_index(doc, n).map(|i| &doc.entities[i].kind) {
                Some(pm_core::SkEntityKind::Line { .. }) => 'l',
                _ => 'r',
            },
            Sel::Constraint(_) => '?',
        };
        let ready = |picks: &[Sel]| match dimension_for(doc, picks) {
            Some(plan) => DimClick::Ready(plan),
            None => DimClick::Note("Cannot dimension that".into()),
        };
        match (picks.first().map(kind_of), what) {
            (None, Some(w)) => match kind_of(&w) {
                'p' | 'l' => {
                    self.pending = Pending::Dim { picks: vec![w] };
                    DimClick::Picked
                }
                'r' => ready(&[w]),
                _ => DimClick::Note("Click a line, a circle or arc, or a point".into()),
            },
            (None, None) => DimClick::Note("Click a line, a circle or arc, or a point".into()),
            // a point wants a second point
            (Some('p'), Some(w)) if kind_of(&w) == 'p' && w != picks[0] => ready(&[picks[0].clone(), w]),
            (Some('p'), _) => {
                self.pending = Pending::Dim { picks };
                DimClick::Note("Click a second point (Esc to start over)".into())
            }
            // a line: the same line again or empty space is its length, another line the angle
            (Some('l'), w) => match w {
                Some(x) if kind_of(&x) == 'l' && x != picks[0] => ready(&[picks[0].clone(), x]),
                Some(x) if kind_of(&x) != 'l' => {
                    self.pending = Pending::Dim { picks };
                    DimClick::Note("Click the line again for its length, or another line for the angle".into())
                }
                _ => ready(&picks[..1]),
            },
            _ => DimClick::Note("Cannot dimension that".into()),
        }
    }

    /// Enter with a line picked: dimension its length.
    pub fn dim_confirm(&mut self, doc: &SketchDoc) -> Option<DimPlan> {
        if let Pending::Dim { picks } = &self.pending {
            let plan = dimension_for(doc, picks);
            if plan.is_some() {
                self.pending = Pending::None;
            }
            return plan;
        }
        None
    }
}

/// What a Dimension-tool click did.
#[derive(Clone, Debug, PartialEq)]
pub enum DimClick {
    /// Remembered a pick; waiting for more.
    Picked,
    /// Enough was picked: open the value field for this dimension.
    Ready(DimPlan),
    /// Nothing happened; say why.
    Note(String),
}
