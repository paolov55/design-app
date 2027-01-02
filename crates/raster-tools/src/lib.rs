//! Photoshop-style photo editing without a UI: framing, adjustments, filters, selections, masks,
//! brushes, retouching and layer effects. Edits are non-destructive, so one photo can appear in
//! several formats with shared edits and a different crop in each.
//!
//! ```
//! use std::sync::Arc;
//! use raster_tools::*;
//!
//! let photo = Arc::new(Image::filled(1600, 1200, [90, 120, 160, 255]));
//! let mut shared = EditStack::default();
//! shared.push(Adjustment::Exposure { exposure: 0.4, offset: 0.0, gamma: 1.0 });
//!
//! let mut renderer = Renderer::default();
//! let local = EditStack::default();
//! for (width, height) in [(1080, 1350), (1080, 1920)] {
//!     let framing = Framing::cover(photo.width, photo.height, width, height, Point::new(0.5, 0.5));
//!     let view = FormatView { shared: &shared, framing: &framing, local: &local, width, height, local_scale: 1.0 };
//!     let pixels = renderer.render_format(1, &photo, view);
//!     assert_eq!((pixels.width, pixels.height), (width, height));
//! }
//! ```

// Pixel code indexes channels across several buffers at once; iterators would hide that.
#![allow(clippy::needless_range_loop, clippy::manual_checked_ops)]

pub mod adjust;
pub mod blend;
pub mod blur;
pub mod catalog;
pub mod color;
mod defringe;
pub mod edit;
pub mod effects;
pub mod filter;
pub mod geom;
pub mod image;
pub mod mask;
mod noise;
pub mod paint;
pub mod retouch;
pub mod select;
pub mod subject;
pub mod transform;

pub use adjust::{
    Adjustment, Histogram, LevelsChannel, auto_contrast, auto_tone, histogram, parse_cube,
};
pub use blend::{BlendMode, composite};
pub use catalog::{Kind, Level, Param, Tool, catalog, create_step};
pub use defringe::defringe;
pub use edit::{EditStack, FormatView, Op, Renderer, Step, apply_step, render};
pub use effects::{Effect, LayerStyle, Rendered, apply_effects};
pub use filter::Filter;
pub use geom::{Point, Rect};
pub use image::{Image, Mask};
pub use mask::{MaskPart, MaskShape, MaskSpec};
pub use paint::{Brush, Stroke, StrokePoint};
pub use retouch::{LiquifyMode, Redraw, Retouch, bake_fill, redraw_input};
pub use select::Combine;
pub use transform::{Framing, cover_crop, straighten_crop, suggest_focus};
