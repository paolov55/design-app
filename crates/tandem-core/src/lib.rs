//! Tandem's document model and renderer, with no user interface.

pub mod adapt;
pub mod asset;
pub mod geom;
pub mod history;
pub mod io;
pub mod model;
pub mod presets;
pub mod props;
pub mod render;
pub mod text;

pub use asset::Asset;
pub use geom::Rect;
pub use history::History;
pub use model::{Document, Format, FormatId, Layer, LayerId, LayerKind, Placement, Scope};
pub use props::{Prop, Props, Rgba, TextAlign, Value};
pub use text::TextEngine;
