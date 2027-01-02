//! Original icon set for the Tandem editor.
//!
//! Every icon is a 24x24 SVG drawn in pure white, so it can be tinted at runtime
//! (egui: `Image::tint`). Sizes in the UI are 20 pt on the tool rail and 15 to 17 pt
//! in panels.

macro_rules! icons {
    ($($variant:ident => $name:literal,)*) => {
        /// One icon of the set. The file name is `svg/<name()>.svg`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant,)* }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant,)*];

            pub const fn name(self) -> &'static str {
                match self { $(Icon::$variant => $name,)* }
            }

            /// SVG source.
            pub const fn svg(self) -> &'static str {
                match self {
                    $(Icon::$variant => include_str!(concat!("../svg/", $name, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    AlignBottom => "align-bottom",
    AlignHcenter => "align-hcenter",
    AlignLeft => "align-left",
    AlignRight => "align-right",
    AlignTop => "align-top",
    AlignVcenter => "align-vcenter",
    ApplyToAll => "apply-to-all",
    Bold => "bold",
    BringForward => "bring-forward",
    BringToFront => "bring-to-front",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    Close => "close",
    Comment => "comment",
    Copy => "copy",
    CornerRadius => "corner-radius",
    Crop => "crop",
    Curvature => "curvature",
    Width => "width",
    Cut => "cut",
    Delete => "delete",
    DirectSelect => "direct-select",
    DistributeH => "distribute-h",
    DistributeV => "distribute-v",
    Duplicate => "duplicate",
    Ellipse => "ellipse",
    Export => "export",
    ExportAll => "export-all",
    Eye => "eye",
    EyeOff => "eye-off",
    Brush => "brush",
    BlobBrush => "blob-brush",
    Eraser => "eraser",
    Stamp => "stamp",
    Heal => "heal",
    Eyedropper => "eyedropper",
    FileNew => "file-new",
    FileOpen => "file-open",
    FitAll => "fit-all",
    FitSelection => "fit-selection",
    FontSize => "font-size",
    Format => "format",
    Gradient => "gradient",
    Grip => "grip",
    Group => "group",
    Hand => "hand",
    Help => "help",
    Image => "image",
    Info => "info",
    Italic => "italic",
    Knife => "knife",
    ShapeBuilder => "shape-builder",
    Line => "line",
    Measure => "measure",
    LineHeight => "line-height",
    Lock => "lock",
    Minus => "minus",
    More => "more",
    Move => "move",
    Opacity => "opacity",
    Panels => "panels",
    Paste => "paste",
    PasteInPlace => "paste-in-place",
    Pen => "pen",
    Plus => "plus",
    Pencil => "pencil",
    Polygon => "polygon",
    PathExclude => "path-exclude",
    PathIntersect => "path-intersect",
    PathSubtract => "path-subtract",
    PathUnite => "path-unite",
    PresetCustom => "preset-custom",
    PresetFeed => "preset-feed",
    PresetLink => "preset-link",
    PresetSquare => "preset-square",
    PresetStory => "preset-story",
    PresetTall => "preset-tall",
    PresetThumbnail => "preset-thumbnail",
    PresetWide => "preset-wide",
    Rectangle => "rectangle",
    Redo => "redo",
    Rename => "rename",
    ResetShared => "reset-shared",
    ResizeFormat => "resize-format",
    Rotation => "rotation",
    Rotate => "rotate",
    Scale => "scale",
    Reflect => "reflect",
    Arc => "arc",
    Spiral => "spiral",
    Grid => "grid",
    PaintBucket => "paint-bucket",
    Lasso => "lasso",
    MagicWand => "magic-wand",
    Smooth => "smooth",
    PathEraser => "path-eraser",
    PolarGrid => "polar-grid",
    SafeZones => "safe-zones",
    SelectArea => "select-area",
    Save => "save",
    SaveAs => "save-as",
    ScopeAll => "scope-all",
    ScopeOne => "scope-one",
    Search => "search",
    SendBackward => "send-backward",
    SendToBack => "send-to-back",
    Settings => "settings",
    Snapping => "snapping",
    Star => "star",
    Strikethrough => "strikethrough",
    StrokeWidth => "stroke-width",
    Text => "text",
    TextAlignCenter => "text-align-center",
    TextAlignLeft => "text-align-left",
    TextAlignRight => "text-align-right",
    TextValignBottom => "text-valign-bottom",
    TextValignMiddle => "text-valign-middle",
    TextValignTop => "text-valign-top",
    Underline => "underline",
    Undo => "undo",
    Ungroup => "ungroup",
    Unlock => "unlock",
    Warning => "warning",
    Zoom => "zoom",
    ZoomOut => "zoom-out",
}

impl Icon {
    /// URI for `egui::ImageSource::Bytes`, unique per icon.
    pub fn uri(self) -> String {
        format!("bytes://tandem-icon/{}.svg", self.name())
    }

    /// Rasterizes the icon to `size` x `size` pixels as straight-alpha RGBA.
    /// Pass physical pixels (points times `pixels_per_point`). The pixels are white,
    /// so multiply by the wanted colour (egui does this with `Image::tint`).
    #[cfg(feature = "raster")]
    pub fn rgba(self, size: u32) -> Vec<u8> {
        raster::rgba(self.svg(), size)
    }
}

/// The Kinwell logo, in its own colours, for a dark background.
pub const LOGO: &str = include_str!("../brand/kinwell.svg");

/// App and document icons.
pub mod app {
    /// 256x256 PNG for the window and taskbar (`eframe::icon_data::from_png_bytes`).
    pub const WINDOW_PNG: &[u8] = include_bytes!("../app-icon/png/kinwell-256.png");
    /// 1024x1024 PNG with the macOS margin, for setting the Dock icon at runtime.
    pub const MAC_PNG: &[u8] = include_bytes!("../app-icon/png/kinwell-mac-1024.png");
}

#[cfg(feature = "raster")]
pub mod raster {
    use resvg::{tiny_skia, usvg};

    /// Renders an SVG `height` pixels tall, as wide as its shape asks, to
    /// straight-alpha RGBA. Returns the width, the height and the pixels.
    pub fn rgba_tall(svg: &str, height: u32) -> (u32, u32, Vec<u8>) {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("valid SVG");
        let scale = height as f32 / tree.size().height();
        let width = (tree.size().width() * scale).ceil() as u32;
        let mut pixmap = tiny_skia::Pixmap::new(width, height).expect("size above zero");
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        (width, height, straight(&pixmap))
    }

    fn straight(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
        pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect()
    }

    /// Renders any square SVG to straight-alpha RGBA.
    pub fn rgba(svg: &str, size: u32) -> Vec<u8> {
        let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).expect("valid SVG");
        let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("size above zero");
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        straight(&pixmap)
    }
}
