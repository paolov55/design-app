//! Menu bar, context bar, tool rail, formats and layers, inspector, status bar.

use eframe::egui::{self, Color32};
use tandem_core::vector_tools::arrange::Axis;
use tandem_core::vector_tools::boolean::BooleanOp;
use tandem_core::{
    Document, FormatId, GroupId, LayerColor, LayerId, LetterCase, ListStyle, PathOp, Pattern, Rgba,
    Scope, Trace, Warp,
};
use tandem_i18n::noop;

use crate::app::workspace::Part;
use crate::canvas::Canvas;
use crate::editor::Editor;
use crate::icons::Icons;
use crate::image_edits::ImageOp;
use crate::theme;

mod context_bar;
mod context_menu;
mod fonts;
mod formats;
mod header;
mod help;
mod history;
mod image;
mod inspector;
mod layers;
mod menu;
#[cfg(test)]
mod names;
#[cfg(any(target_os = "macos", test))]
mod native_menu;
mod scope_bar;
mod search;
mod status;
mod thumbs;
mod tone;
mod tool_rail;
mod widgets;
pub(crate) use widgets::{folded, was_shown};

use formats::formats;
use history::history;
use layers::layers;
use widgets::*;

pub use context_bar::context_bar;
pub use context_menu::context_menu;
pub use header::header;
pub use help::Help;
pub use inspector::inspector;
pub use inspector::{EFFECTS, has_effect, toggle_effect};
pub use menu::menu_bar;
#[cfg(target_os = "macos")]
pub use native_menu::{
    Answer, Node, Situation, Typed, answer, greying, menu_tree, same_but_greying, typed,
};
pub use scope_bar::scope_bar;
pub use search::{Found, Outcome, Search, command_search, keyed, shortcut_list};
pub use status::status_bar;
pub use tool_rail::tool_rail;

/// What to make of the selected layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionFile {
    /// A transparent picture, this many times the size of the design.
    Png(u8),
    Svg,
}

/// One of the OpenType switches of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    SmallCaps,
    Alternates,
    Ligatures,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStyle {
    Bold,
    Italic,
    Underline,
    Strikethrough,
}

/// Something a menu or button asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Fill the selected part of a picture from what surrounds it.
    ContentAwareFill,
    /// Take the selected object out of a picture with the on-device model.
    #[cfg_attr(not(feature = "ai-remove"), allow(dead_code))]
    RemoveObject,
    /// Hide what is outside the selected part of a picture.
    MaskToSelection,
    New,
    NewFromTemplate,
    Open,
    OpenSample,
    /// Open the file at this place in the recent list.
    OpenRecent(usize),
    ClearRecent,
    Save,
    SaveAs,
    PlaceImage,
    SaveBrand,
    ExportSpreadsheet,
    Package,
    OpenBrand,
    /// An empty layer to paint on.
    NewPaintLayer,
    ReplaceImage,
    Image(ImageOp),
    /// Add this filter of the catalog to the selected pictures.
    Filter(&'static str),
    /// A layer that applies this adjustment to everything below it.
    NewAdjustmentLayer(&'static str),
    ExportAll,
    ExportAgain,
    /// Every format with the saved export settings at this place in the list,
    /// without the window.
    ExportPreset(usize),
    /// The selected layers on their own, as a file.
    ExportSelection(SelectionFile),
    ExportFormat(FormatId),
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    /// The format being worked on, onto the clipboard as a picture.
    CopyPicture,
    Paste,
    /// Whatever is on the system clipboard, asked for from a menu.
    PasteClipboard,
    PasteInPlace,
    CopyStyle,
    PasteStyle,
    PasteFront,
    PasteBack,
    Duplicate,
    /// Ctrl+J: the pixel selection on a new layer, or else a duplicate.
    LayerViaCopy,
    /// Ctrl+Shift+J: the pixel selection moved to a new layer.
    LayerViaCut,
    Delete,
    /// The Delete key: clears the pixel selection, or else deletes the layers.
    Clear,
    /// Alt+Delete: paints the pixel selection in the brush's colour.
    FillSelection,
    SelectAll,
    /// Selects what stands out from the backdrop of the selected picture.
    SelectSubject,
    /// Crops the picture to what is selected of it.
    CropToSelection,
    /// Lets the selected picture's corners be dragged.
    DistortPicture,
    SelectSame(crate::editor::Same),
    Deselect,
    Forward,
    Backward,
    Front,
    Back,
    Hide,
    Lock,
    UnlockAll,
    ShowAll,
    Group,
    Ungroup,
    /// Keep the selected layers to use in other designs.
    SaveToLibrary,
    /// Make the selected layers a symbol of this design.
    MakeSymbol,
    ConvertToPath,
    Combine(BooleanOp),
    Reshape(PathOp),
    /// Bends the selected texts and shapes, or straightens them.
    Warp(Option<Warp>),
    /// Opens the settings of a Distort effect.
    Distort(PathOp),
    /// Opens Transform Each on the selection.
    TransformEach,
    /// Opens the Chart window.
    Chart,
    /// Opens the Chart window on the selected chart.
    EditChart,
    /// Opens the Table window.
    Table,
    /// Opens the Table window on the selected table.
    EditTable,
    /// Stacks the selection so that it follows its contents.
    AutoLayout,
    RemoveAutoLayout,
    /// A change to the slides of the active format.
    Slide(crate::slides::SlideStep),
    /// Opens the QR code window.
    Qr,
    /// Opens the QR code window on the selected code.
    EditQr,
    /// Bends the selection into the shape on top of it.
    FitIntoShape,
    Blend,
    Trace(Trace),
    Join,
    /// The Align buttons: picked path points, or else the selected layers.
    Align(crate::editor::Align),
    CompoundPath,
    ReleaseCompoundPath,
    CutPoints,
    Repeat(Pattern),
    /// Picks a picture file to fill the selection with, tiled.
    PatternPicture,
    TextOnPath,
    ReleaseTextPath,
    TextInShape,
    ReleaseTextShape,
    ClipMask,
    ReleaseMask,
    ToggleMask,
    Flip {
        horizontal: bool,
    },
    Distribute(Axis),
    ResetToShared,
    ApplyToAll,
    ToggleScope,
    /// Hides what was just made everywhere but here.
    KeepNewLayersHere,
    ZoomIn,
    ZoomOut,
    Zoom100,
    FitAll,
    FitSelection,
    ToggleSafeZones,
    ToggleComments,
    /// Ask the assistant to work through the open comments.
    HandleComments,
    Versions,
    Preview,
    ToggleSnapping,
    /// The language to speak; `None` follows the computer.
    Language(Option<tandem_i18n::Lang>),
    /// Whether to ask about newer versions as the app starts.
    ToggleUpdateCheck,
    ToggleRulers,
    ToggleHistory,
    FindReplace,
    CloseTab,
    NextTab,
    PreviousTab,
    ToggleGuides,
    LockGuides,
    ClearGuides,
    ToggleGrid,
    ToggleOutlineView,
    GridSettings,
    /// The ready-made look or saved one at this place.
    ApplyLook(usize),
    SaveLook,
    DeleteLook(usize),
    CopyAdjustments,
    PasteAdjustments,
    TogglePanels,
    /// Marks the selected layers with a colour, or takes the mark off.
    LabelColor(Option<LayerColor>),
    /// Opens the window that renames the selected layers.
    RenameLayers,
    /// Draws the app's words and controls at this many percent.
    InterfaceSize(u16),
    /// Puts one panel away, or back.
    TogglePart(Part),
    /// A saved workspace by its place in the list, or None for the shipped one.
    Workspace(Option<usize>),
    SaveWorkspace,
    DeleteWorkspace(usize),
    Shortcuts,
    /// Turns bold, italic or a line on the selected text on or off.
    TextStyle(TextStyle),
    ChangeCase(LetterCase),
    TextList(ListStyle),
    ToggleFeature(Feature),
    /// Makes texts flow round the selected objects, or stops them.
    TextWrap(bool),
    /// Makes the selected texts and shapes 3D, or flat again.
    ThreeD(bool),
    /// Makes the selected text larger or smaller by this many points.
    TextSize(f32),
    TextAlign(tandem_core::TextAlign),
    TextValign(tandem_core::TextValign),
    /// Brings back the part of a picture last let go of.
    Reselect,
    SelectInverse,
    /// Adds or removes a layer effect, by its place in `EFFECTS`.
    Effect(usize),
    /// Selects one layer, whatever it is grouped in.
    SelectLayer(tandem_core::LayerId),
    /// Selects the next layer up or down.
    SelectStep {
        up: bool,
    },
    /// Shows the first-use guide again.
    Guide,
    /// Opens the guide to the common jobs.
    HowTo,
    /// Opens the window for choosing other keys.
    ChangeShortcuts,
    /// Opens the search for tools and commands.
    SearchCommands,
    CustomFormat,
    Assistant,
}

/// Widget state that is not part of the document.
#[derive(Default)]
pub struct PanelState {
    pub(super) renaming: Option<(Renamed, String, bool)>,
    pub(super) dragged_layer: Option<LayerId>,
    pub(super) dragged_group: Option<GroupId>,
    /// The layers row last clicked without Shift, where a range starts.
    pub(super) anchor: Option<LayerId>,
    thumbs: thumbs::Thumbs,
    /// The layer shown alone by Alt+click on its eye, and what that hid.
    solo: Option<(LayerId, Vec<LayerId>)>,
    /// The selection as the layers list last drew it, to notice one made
    /// elsewhere.
    seen: Vec<LayerId>,
    /// What was already hidden or locked in a group when its eye or lock was
    /// used, so that using it again leaves those as they were.
    group_hidden: std::collections::HashMap<(GroupId, tandem_core::FormatId), Vec<LayerId>>,
    group_locked: std::collections::HashMap<GroupId, Vec<LayerId>>,
    /// Groups shown closed in the layers panel.
    pub(super) collapsed: std::collections::HashSet<GroupId>,
    /// What the layers list is narrowed to.
    filter: layers::Filter,
    history: history::HistoryList,
    fonts: fonts::Fonts,
    /// The colour being changed everywhere, while its picker is open.
    pub(super) recolour: Option<Recolour>,
    /// The saved colour being changed, and the design its drag started from.
    pub(super) swatch_drag: Option<(u64, Box<Document>)>,
    /// The saved elements, read the first time they are asked for.
    pub(super) library: inspector::Shelf,
    /// The pictures of the layouts a format can be given.
    layouts: inspector::Layouts,
    /// Where several layers started, while their size is being typed.
    sizing: Option<inspector::Sizing>,
}

impl PanelState {
    /// Lets go of what was about the design that was being shown.
    pub(crate) fn forget_design(&mut self) {
        self.renaming = None;
        self.dragged_layer = None;
        self.dragged_group = None;
        self.anchor = None;
        self.sizing = None;
        self.solo = None;
        self.collapsed.clear();
        self.seen.clear();
        self.group_hidden.clear();
        self.group_locked.clear();
        self.filter = Default::default();
        self.recolour = None;
        self.swatch_drag = None;
        self.history.forget();
    }

    /// Empties the box that searches the layers, if it was being typed in.
    pub(crate) fn escape_search(&mut self) -> bool {
        self.filter.escape()
    }

    pub(crate) fn history_shown(&self) -> bool {
        !self.history.hidden
    }

    pub(crate) fn show_history(&mut self, shown: bool) {
        self.history.hidden = !shown;
    }

    /// Shows or hides the history list under the layers.
    pub(crate) fn toggle_history(&mut self) {
        self.history.hidden = !self.history.hidden;
    }
}

pub(super) struct Recolour {
    /// The swatches as they were listed, so that the row holds still.
    pub(super) shown: Vec<Rgba>,
    pub(super) index: usize,
    /// The colour and design that the drag in progress started from.
    pub(super) drag: Option<(Rgba, Box<Document>)>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Renamed {
    Layer(LayerId),
    Group(GroupId),
    Format(FormatId),
}

pub(super) const WARPS: [(Warp, &str); 8] = [
    (Warp::Arc, noop("Arc")),
    (Warp::ArcLower, noop("Arc lower")),
    (Warp::ArcUpper, noop("Arc upper")),
    (Warp::Bulge, noop("Bulge")),
    (Warp::Flag, noop("Flag")),
    (Warp::Wave, noop("Wave")),
    (Warp::Rise, noop("Rise")),
    (Warp::Squeeze, noop("Squeeze")),
];

pub(super) fn accent(scope: Scope) -> Color32 {
    match scope {
        Scope::All => theme::SHARED,
        Scope::Format => theme::LOCAL,
    }
}

/// The least height of the history: its heading and one step. Any less and it
/// would be drawn over the layers.
const HISTORY: f32 = 90.0;

/// The height the formats and a few layers need above the history.
const LEFT_WITHOUT_HISTORY: f32 = 420.0;

pub fn left_panel(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    canvas: &mut Canvas,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    if !state.history.hidden {
        let tall = ui.available_height();
        // In a short window, or with everything drawn large, the layers keep
        // room for a few rows before the history takes its share.
        let most = (tall - LEFT_WITHOUT_HISTORY).clamp(HISTORY, (tall * 0.6).max(HISTORY));
        egui::Panel::bottom("history")
            .resizable(true)
            .default_size((tall * 0.25).clamp(90.0, 220.0))
            .size_range(HISTORY..=most)
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                top: 8,
                ..Default::default()
            }))
            .show(ui, |ui| history(ui, editor, canvas, &mut state.history));
    }
    formats(ui, editor, canvas, icons, state, actions);
    ui.separator();
    layers(ui, editor, icons, state, actions);
}
