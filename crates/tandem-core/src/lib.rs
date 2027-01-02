//! Tandem's document model and renderer, with no user interface.

pub mod adapt;
pub mod adjustment;
pub mod align;
pub mod appearance;
pub mod asset;
pub mod autolayout;
pub mod brush;
pub mod carousel;
mod case;
pub mod chart;
pub mod clipping;
mod color_profile;
pub mod command;
pub mod cut;
pub mod effects;
pub mod find;
pub mod geom;
pub mod groups;
pub mod guides;
pub mod history;
pub mod io;
pub mod makeroom;
pub mod merge;
pub mod model;
pub mod outline;
pub mod photo;
pub mod presets;
pub mod props;
pub mod qr;
pub mod recolour;
mod relink;
pub mod render;
pub mod repeat;
pub mod review;
pub mod runs;
pub mod scale;
mod shade;
pub mod shapebuild;
pub mod steps;
pub mod styles;
pub mod swatches;
pub mod symbols;
pub mod table;
pub mod text;
pub mod textpath;
mod textshape;
pub mod textwrap;
pub mod threed;
pub mod trace;
mod xlsx;

pub use adapt::LayoutOption;
pub use align::{AlignTo, AlignX, AlignY, Alignment, Spread};
pub use asset::Asset;
pub use case::LetterCase;
pub use chart::{Chart, ChartData, ChartKind, Datum, MAX_ITEMS};
pub use command::{Command, Target};
pub use geom::{Rect, turn, wrap_degrees};
pub use groups::{Group, GroupBlend, GroupId, GroupLook, OwnLook};
pub use guides::{Anchor, Grid, Guide, GuideId};
pub use history::History;
pub use model::{
    Clip, Document, Format, FormatId, Layer, LayerColor, LayerId, LayerKind, Placement, Scope,
};
pub use outline::{PathOp, Warp};
pub use props::{
    AreaText, ArrowKind, ArtShape, Blend, Brush, Cap, Color, ColorPoint, FillStyle, Freeform,
    Gradient, GradientKind, Join, LineStyle, ListStyle, OnPath, PatternFill, Prop, Props, Rgba,
    Stop, StrokeAlign, TextAlign, TextValign, TextWrap, ThreeD, Tip, TypeFeatures, Value,
    WarpStyle,
};
pub use props::{ExtraPaint, LineProfile, PaintKind, WIDTH_POINTS, Widths};
pub use raster_tools;
pub use repeat::Pattern;
pub use review::{Comment, SavedVersion};
pub use runs::{CharStyle, StyleRun};
pub use styles::{STYLE_PROPS, TextStyle};
pub use swatches::Swatch;
pub use symbols::{Link, Symbol, Variant};
pub use table::{Table, TableData, TableFit, TableStyle};
pub use text::SCRIPT_FONTS;
pub use text::TextEngine;
/// The vector library, for building paths to put in `Props::outline`.
pub use trace::Trace;
pub use vector_tools;
