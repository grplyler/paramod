//! Shared types every paramod crate codes against. Geometry IR is f64 (glam D* types), meshes are f32.
//! Conventions: right-handed, Z up, angles in degrees at the language surface and radians in the IR.
pub use glam;

pub mod diag;
pub mod draft;
pub mod mesh;
pub mod motion;
pub mod param;
pub mod scene;
pub mod shape;
pub mod sketch;
pub mod sketch_doc;

pub use diag::{Diagnostic, Severity, Span};
pub use draft::{DimMode, DraftStyle, DrawingSpec, SectionAxis, SheetSize, ViewGeom, ViewKind, ViewSpec};
pub use mesh::{Aabb, Backend, Mesh, PartMesh};
pub use motion::{Body, Coupling, Damper, Driver, Joint, JointKind, Load, MassProps, Mechanism, MotionFrame, MotionStudy, StateLoad, StudyKind};
pub use param::{Param, ParamKind, Value};
pub use scene::{Material, Part, Scene, Unit};
pub use shape::{Path2, Profile, Seg2, Shape};
pub use sketch::{Constraint, Entity, Sketch, Solution};
pub use sketch_doc::{SkConstraint, SkConstraintKind, SkEntity, SkEntityKind, SkPoint, SketchDoc, SketchPlane, SketchSolved};
