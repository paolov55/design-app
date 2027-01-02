//! UI-free vector editing tools (the "Illustrator side" of Tandem).
//!
//! Coordinates are document pixels with y pointing **down**, angles are in
//! **degrees** and positive angles turn **clockwise** on screen.
//!
//! The crate knows nothing about the app's document model. Its one geometry
//! type is [`Path`]; every tool takes paths (or points) and returns paths.
//! [`Path::to_bez`] gives a [`kurbo::BezPath`] to render with any library.
//!
//! | Level | Modules |
//! |---|---|
//! | Basic | [`shapes`], [`path`], [`edit`], [`pen`], [`freehand`] |
//! | Intermediate | [`boolean`], [`stroke`], [`paint`], [`arrange`] |
//! | Advanced | [`offset`], [`simplify`], [`clip`], [`text_path`], [`effects`] |

#![forbid(unsafe_code)]

pub use kurbo;
pub use kurbo::{Affine, BezPath, PathEl, Point, Rect, Vec2};
use tandem_i18n::noop;

pub mod arrange;
pub mod boolean;
pub mod brush;
pub mod clip;
pub mod contour;
pub mod edit;
pub mod effects;
pub mod freehand;
pub mod offset;
pub mod paint;
pub mod path;
pub mod pen;
#[cfg(feature = "schema")]
mod schema;
pub mod shapes;
pub mod simplify;
pub mod stroke;
pub mod text_path;

pub use paint::{Color, Gradient, Paint};
pub use path::{Anchor, AnchorKind, FillRule, Path, Subpath};
pub use shapes::Shape;
pub use stroke::StrokeStyle;

/// Why an operation could not be done. The input is never changed on error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An index does not exist in the path.
    OutOfRange,
    /// The operation makes no sense for this input; the text says why.
    Invalid(&'static str),
    /// Coordinates were NaN or infinite.
    NotFinite,
    /// The geometry engine could not resolve the shapes.
    Geometry(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::OutOfRange => f.write_str(noop("index out of range")),
            Error::Invalid(why) => f.write_str(why),
            Error::NotFinite => f.write_str(noop("coordinates are not finite numbers")),
            Error::Geometry(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
