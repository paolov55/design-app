//! Adapts a design from one format to others: an Instagram post into a story, a
//! square, a banner and so on, keeping the designer's per-format adjustments.
//!
//! The crate has no UI and no font stack. Build a [`Design`], then call [`adapt`]
//! (or [`adapt_with`] to supply real text metrics and manual overrides).
//!
//! ```
//! use layout_adapt::*;
//!
//! let design = Design {
//!     format: presets::instagram_post(),
//!     elements: vec![
//!         Element::new("bg", Rect::new(0.0, 0.0, 1080.0, 1350.0), ElementKind::Shape),
//!         Element::new(
//!             "title",
//!             Rect::new(90.0, 560.0, 900.0, 230.0),
//!             ElementKind::Text(TextSpec::new("Summer sale starts today", 96.0)),
//!         ),
//!     ],
//! };
//! let story = adapt(&design, &presets::instagram_story());
//! assert_eq!(story.placement("bg").unwrap().rect.h, 1920.0);
//! ```

mod engine;
mod geom;
mod measure;
mod model;
mod output;
mod overrides;
pub mod presets;

pub use engine::{Options, adapt, adapt_with, alternatives};
pub use geom::{Insets, Rect};
pub use measure::{ApproxMeasurer, TextMeasurer};
pub use model::*;
pub use output::{Adaptation, Arrangement, Placement, Warning};
pub use overrides::{Edit, Override, OverrideSet, fingerprint};
