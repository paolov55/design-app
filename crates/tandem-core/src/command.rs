//! Every edit, from a tool, a menu or an AI client, is one of these commands.
//!
//! A command runs against a `Target`: the format being looked at and the scope
//! (all formats, or only that one). Batches are atomic.

use std::sync::Arc;
use tandem_i18n::{tr, trf};

use raster_tools::{Op, Step};
use serde::{Deserialize, Serialize};

use crate::adapt::LayoutOption;
use crate::align::{AlignTo, AlignX, AlignY, Alignment, Spread};
use crate::asset::Asset;
use crate::autolayout::Stack;
use crate::find;
use crate::geom::Rect;
use crate::groups::{GroupBlend, GroupId};
use crate::guides::{Grid, GuideId};
use crate::model::{Clip, Document, FormatId, LayerColor, LayerId, LayerKind, Scope};
use crate::props::{Prop, Props, Rgba, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub format: FormatId,
    pub scope: Scope,
}

/// Also the form in which AI clients send commands, such as
/// `{"command": "rename", "id": 4, "name": "Logo"}`. The doc comments here are
/// what they are told, so a new command reaches them without further work.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// `rect` and the lengths in `props` are pixels of the target format. In
    /// `Scope::Format` the layer is hidden in every other format.
    AddLayer {
        kind: LayerKind,
        rect: Rect,
        #[serde(default)]
        props: Box<Props>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Stores the picture in the document and shows it on a new layer at
    /// `rect`, scoped like `AddLayer`.
    #[serde(skip)]
    AddImage {
        asset: Arc<Asset>,
        rect: Rect,
        name: Option<String>,
    },
    /// Shows the picture inside a shape: on a layer clipped to it that covers
    /// it in every format. A shape that already holds a picture gets this one
    /// in its place.
    #[serde(skip)]
    FillShape {
        id: LayerId,
        asset: Arc<Asset>,
        name: Option<String>,
    },
    /// Swaps the picture of an image layer.
    #[serde(skip)]
    ReplaceImage {
        id: LayerId,
        asset: Arc<Asset>,
    },
    /// Puts a newer version of a picture wherever the old one is used, in every
    /// format.
    #[serde(skip)]
    UpdatePicture {
        old: u64,
        asset: Arc<Asset>,
    },
    /// Replaces words in every text layer: in all formats, or only in the
    /// target format when the scope is one format. Words keep their style.
    /// Locked layers and chart labels are left as they are.
    ReplaceText {
        find: String,
        replace: String,
        #[serde(default)]
        match_case: bool,
        #[serde(default)]
        whole_words: bool,
    },
    /// Rewrites the letters of a text in capitals, small letters, or with
    /// capitals at the start of words or sentences. Words keep their style.
    /// `range` is the first and the one past the last character to change.
    ChangeCase {
        id: LayerId,
        case: crate::case::LetterCase,
        #[serde(default)]
        range: Option<[usize; 2]>,
    },
    /// Removes the layers, or hides them in the target format only.
    Delete {
        ids: Vec<LayerId>,
    },
    /// Changes one of the `properties` of a layer.
    Set {
        id: LayerId,
        value: Value,
    },
    /// Moves or resizes to `rect`, in pixels of the target format.
    SetRect {
        id: LayerId,
        rect: Rect,
    },
    /// Moves one layer by `dx`, `dy` pixels of the target format. This is not
    /// translation into another language: for that, rewrite the texts.
    Translate {
        id: LayerId,
        dx: f32,
        dy: f32,
    },
    /// Moves layers together, in pixels of the target format. With scope
    /// "all" the other formats follow by the same length in their design
    /// units, never by a larger share of their width or height, and without
    /// pushing out of a format what was inside it.
    MoveBy {
        ids: Vec<LayerId>,
        dx: f32,
        dy: f32,
    },
    /// Centres layers or places them against an edge, in every format by that
    /// format's own size (with scope "one", in the target format only). Use it
    /// rather than working out coordinates. It moves layer boxes: to centre the
    /// words inside a text box, also set the text's own alignment. Name every
    /// layer of a group to move the group as one.
    Align {
        ids: Vec<LayerId>,
        #[serde(default)]
        horizontal: Option<AlignX>,
        #[serde(default)]
        vertical: Option<AlignY>,
        /// The format's edges unless given.
        #[serde(default)]
        to: AlignTo,
        /// Space to leave from the edges, in design units (pixels of a 1080 px
        /// wide post, scaled with the format). Not used when aligning to layers.
        #[serde(default)]
        margin: f32,
        /// Move the layers as one block, keeping their arrangement.
        #[serde(default)]
        together: bool,
        /// The id of a group, to line up the layers inside it with each other.
        /// Otherwise a group whose layers are all named moves as one.
        #[serde(default)]
        within: Option<GroupId>,
    },
    /// Makes the gaps between three or more layers or groups equal. The outer
    /// two stay. With scope all, every format is spaced from where the layers
    /// sit in that format. Use this rather than working out coordinates.
    Distribute {
        ids: Vec<LayerId>,
        axis: Spread,
        /// The id of a group, to space the layers inside it. Otherwise a group
        /// whose layers are all named moves as one.
        #[serde(default)]
        within: Option<GroupId>,
    },
    /// A column, bar, line, pie or donut chart filling `rect` (pixels of the
    /// target format), as grouped shapes and texts laid out anew in every
    /// format. Returns its layers. To change the numbers, delete it and add it
    /// again.
    AddChart {
        chart: crate::chart::Chart,
        rect: Rect,
    },
    /// Draws the chart of a group again with other numbers or as another kind,
    /// in every format, keeping how its parts were styled and placed. `chart`
    /// replaces the whole of the group's chart.
    EditChart {
        group: GroupId,
        chart: crate::chart::Chart,
    },
    /// A table of rows and columns filling `rect` (pixels of the given format)
    /// and the matching part of every other format. Each format sets its own
    /// column widths, wrapping and text size, and may turn the table on its
    /// side. Its cells are ordinary text layers in one group.
    AddTable {
        table: crate::table::Table,
        rect: Rect,
    },
    /// Changes the words or settings of a table's group and lays it out again
    /// in every format, keeping how its parts were styled. `table` replaces the
    /// whole of the group's table.
    EditTable {
        group: GroupId,
        table: crate::table::Table,
    },
    /// A QR code of a link or some words, on a white square filling the middle
    /// of `rect` (pixels of the given format). Set the `qr` property of the
    /// code's layer to change what it says.
    AddQr {
        text: String,
        rect: Rect,
    },
    /// Stacks a group's members in a row or column that follows their sizes,
    /// or with no `layout` stops doing so. A shape at the bottom of the group
    /// that reaches round the rest becomes its background. Lengths are pixels
    /// of the given format.
    SetAutoLayout {
        group: GroupId,
        layout: Option<Stack>,
    },
    /// Replaces the shape of a path layer; `path` is in pixels of the target
    /// format.
    SetOutline {
        id: LayerId,
        path: Box<vector_tools::Path>,
    },
    /// Replaces several shapes or paths with one. Applies to every format,
    /// whatever the scope, since it changes which layers exist.
    Combine {
        ids: Vec<LayerId>,
        op: vector_tools::boolean::BooleanOp,
    },
    /// Connects the nearest ends of the open paths in these layers into one
    /// path, or closes a single open path. Applies to every format. Returns the
    /// layer holding the result.
    Join {
        ids: Vec<LayerId>,
    },
    /// Makes one path of these shapes, with holes where an even number of them
    /// overlap, in the bottom one's style. Applies to every format. Returns the
    /// layer holding the result.
    CompoundPath {
        ids: Vec<LayerId>,
    },
    /// Gives each piece of a path a layer of its own. Applies to every format.
    /// Returns the layers of the pieces.
    ReleaseCompoundPath {
        id: LayerId,
    },
    /// Shape Builder: the overlap areas of these shapes under `points` (pixels
    /// of the target format) become one new shape, or are removed when `erase`
    /// is set. Applies to every format. Returns the new shape.
    ShapeBuild {
        ids: Vec<LayerId>,
        points: Vec<(f32, f32)>,
        #[serde(default)]
        erase: bool,
    },
    /// The Live Paint bucket: fills the area under `point` (pixels of the
    /// target format) bounded by the outlines of these shapes. An area that is
    /// a whole shape recolours it; any other becomes a new shape. Applies to
    /// every format.
    PaintRegion {
        ids: Vec<LayerId>,
        point: (f32, f32),
        color: Rgba,
    },
    /// The eraser: rubs a round stroke `width` pixels wide, through `points`
    /// (pixels of the target format), out of these filled shapes. Follows the
    /// edit scope.
    Erase {
        ids: Vec<LayerId>,
        points: Vec<(f32, f32)>,
        width: f32,
    },
    /// The Blob Brush: paints a round stroke `width` pixels wide, through
    /// `points` (pixels of the target format), as a filled shape. It becomes one
    /// with the shapes among `ids` that it touches and that are plainly filled
    /// with `color`. Follows the edit scope. Returns the painted layer.
    Blob {
        #[serde(default)]
        ids: Vec<LayerId>,
        points: Vec<(f32, f32)>,
        width: f32,
        color: Rgba,
    },
    /// Offsets, outlines, simplifies or distorts a shape or path. Returns the
    /// layer holding the result.
    Reshape {
        id: LayerId,
        op: crate::outline::PathOp,
    },
    /// Cuts shapes along `blade`, an open path in pixels of the target
    /// format. Returns the layers added for the new pieces.
    Knife {
        ids: Vec<LayerId>,
        blade: Box<vector_tools::Path>,
    },
    /// Adds `steps` in-between shapes from one shape to another.
    Blend {
        from: LayerId,
        to: LayerId,
        steps: u32,
    },
    /// Repeats layers in a grid or around a circle, in every format, keeping
    /// their arrangement. Returns the copies.
    Repeat {
        ids: Vec<LayerId>,
        pattern: crate::repeat::Pattern,
    },
    /// Makes or releases clipping masks. Clipping one layer clips it to the
    /// layer below; clipping several makes the top one the mask of the rest.
    /// Applies to every format.
    SetClipped {
        ids: Vec<LayerId>,
        clipped: bool,
    },
    /// Image Trace: turns a picture layer into grouped path layers, one for
    /// each colour, above the picture, which is hidden. Returns the new layers.
    TraceImage {
        id: LayerId,
        trace: crate::trace::Trace,
    },
    /// Makes a text layer run along a shape or path, which it takes over.
    TextOnPath {
        text: LayerId,
        path: LayerId,
    },
    /// Turns text on a path back into ordinary text.
    ReleaseTextPath {
        id: LayerId,
    },
    /// Flows the words of a text layer inside a shape, which it takes over.
    /// Each format uses the shape as it lies there. The text keeps its size:
    /// words that find no room are hidden.
    TextInShape {
        text: LayerId,
        shape: LayerId,
    },
    /// The space between the words and the edges of their shape, in design
    /// units, and whether they start at the top instead of standing in the
    /// middle. Both hold for every format.
    TextShapeOptions {
        id: LayerId,
        inset: f32,
        top: bool,
    },
    /// Turns text in a shape back into ordinary text, in the shape's box.
    ReleaseTextInShape {
        id: LayerId,
    },
    /// Makes a rectangle, ellipse or text into an editable path. Text becomes
    /// outlines of its letters, in every format.
    ConvertToPath {
        id: LayerId,
    },
    /// Bends shapes and texts to fill the outline of `shape`, which is used up
    /// (hidden, in "This format"). Texts become outlines of their letters
    /// first. Returns the bent layers.
    FitIntoShape {
        ids: Vec<LayerId>,
        shape: LayerId,
    },
    /// Turns a layer to `degrees` clockwise about the centre of its box.
    SetRotation {
        id: LayerId,
        degrees: f32,
    },
    /// Multiplies font size, stroke width and corner radius.
    ScaleLengths {
        id: LayerId,
        factor: f32,
    },
    /// Adds a non-destructive edit to a picture layer and returns the edit's id.
    /// `step` is an object with `op` ("adjust" or "filter"), `type` and the
    /// settings of that type, such as
    /// `{"op": "adjust", "type": "exposure", "exposure": 0.5}`,
    /// `{"op": "adjust", "type": "hue_saturation", "saturation": -30}`,
    /// `{"op": "adjust", "type": "black_and_white"}` or
    /// `{"op": "filter", "type": "gaussian_blur", "radius": 8}`.
    AddEdit {
        id: LayerId,
        #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
        step: Box<Step>,
    },
    /// Replaces the edit that has the id of `step`; same form as `add_edit`.
    UpdateEdit {
        id: LayerId,
        #[cfg_attr(feature = "schema", schemars(with = "serde_json::Value"))]
        step: Box<Step>,
    },
    /// Removes the edit with id `step` from a picture layer.
    RemoveEdit {
        id: LayerId,
        step: u64,
    },
    Rename {
        id: LayerId,
        name: String,
    },
    SetLocked {
        id: LayerId,
        locked: bool,
    },
    /// Marks layers with a colour in the list, or with none takes it off. The
    /// design looks the same.
    SetLabel {
        ids: Vec<LayerId>,
        label: Option<LayerColor>,
    },
    /// Pins a comment to a point of a format, in that format's units. Comments
    /// are for whoever works on the design and are never exported.
    AddComment {
        format: FormatId,
        x: f32,
        y: f32,
        text: String,
    },
    EditComment {
        id: u64,
        text: String,
    },
    /// Moves a comment's pin to another point of its format.
    MoveComment {
        id: u64,
        x: f32,
        y: f32,
    },
    /// Marks a comment as dealt with, or with `done` false opens it again.
    ResolveComment {
        id: u64,
        done: bool,
    },
    DeleteComment {
        id: u64,
    },
    /// One step, or all the way, up or down the stack.
    Reorder {
        ids: Vec<LayerId>,
        up: bool,
        all_the_way: bool,
    },
    /// Index from the bottom of the stack.
    MoveLayer {
        id: LayerId,
        to: usize,
    },
    #[serde(skip)]
    Paste {
        clip: Box<Clip>,
        offset: f32,
    },
    Duplicate {
        ids: Vec<LayerId>,
        offset: f32,
    },
    ResetToShared {
        id: LayerId,
    },
    ResetProp {
        id: LayerId,
        prop: Prop,
    },
    ApplyToAll {
        id: LayerId,
    },
    AddFormat {
        name: String,
        width: u32,
        height: u32,
    },
    DuplicateFormat {
        id: FormatId,
    },
    RemoveFormat {
        id: FormatId,
    },
    RenameFormat {
        id: FormatId,
        name: String,
    },
    ResizeFormat {
        id: FormatId,
        width: u32,
        height: u32,
    },
    /// Makes the target format a carousel one slide longer: an empty slide
    /// before slide `at` (counted from 0), or after the last one. A carousel is
    /// 1080 wide per slide. In scope "all" every format with as many slides
    /// gets one too.
    AddSlide {
        #[serde(default)]
        at: Option<u32>,
    },
    /// Copies slide `index` (counted from 0) of the target format, with what is
    /// on it, to right after it.
    DuplicateSlide {
        index: u32,
    },
    /// Moves a slide of the target format to another place in the order.
    MoveSlide {
        from: u32,
        to: u32,
    },
    /// Takes a slide of the target format out, with what is on it.
    RemoveSlide {
        index: u32,
    },
    /// Arranges a format again in one of the ways `Document::layout_options`
    /// offers. Not for the format the design was made in.
    ArrangeFormat {
        id: FormatId,
        option: LayoutOption,
    },
    /// Which brand the design is made for, for every format. The person's to
    /// choose, so it cannot be sent in as data.
    #[serde(skip)]
    SetBrand {
        brand: Option<String>,
    },
    /// Background of all formats, or of the target format only.
    SetBackground {
        color: Rgba,
    },
    /// Replaces one colour wherever it is used: fills, lines, gradients and
    /// backgrounds. Colours are compared without their opacity.
    ReplaceColor {
        from: Rgba,
        to: Rgba,
    },
    /// Saves a colour in the design under a name, such as "Brand green", and
    /// returns its id. The design's saved colours are in `swatches`.
    AddSwatch {
        #[serde(default)]
        name: String,
        color: Rgba,
    },
    /// Renames a saved colour or changes it. A new value replaces the old one
    /// wherever the design uses it, in every format.
    SetSwatch {
        id: u64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<Rgba>,
    },
    /// Forgets a saved colour; what is drawn in it stays as it is.
    DeleteSwatch {
        id: u64,
    },
    /// Saves the font, size, spacing and colour of a text layer as a text style
    /// of the design and returns its id. The layer then follows the style. The
    /// design's styles are in `text_styles`.
    SaveTextStyle {
        layer: LayerId,
        #[serde(default)]
        name: String,
    },
    /// Gives text layers the look of a style and makes them follow it. Style 0
    /// lets go of the style and keeps the look.
    ApplyTextStyle {
        ids: Vec<LayerId>,
        style: u64,
    },
    /// Renames a text style or changes its look: `from` takes the look of a text
    /// layer, and `values` changes single ones, such as `[{"font_size": 80}]`.
    /// Every layer that follows the style takes what changed, in every format.
    SetTextStyle {
        style: u64,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        from: Option<LayerId>,
        #[serde(default)]
        values: Vec<Value>,
    },
    /// Forgets a text style; layers that followed it keep their look.
    DeleteTextStyle {
        style: u64,
    },
    /// Makes a symbol of layers, such as a logo, and returns its id. The layers
    /// become its first instance. The design's symbols are in `symbols`.
    MakeSymbol {
        ids: Vec<LayerId>,
        #[serde(default)]
        name: String,
    },
    /// Adds an instance of a symbol on top and returns its layers. `offset` is
    /// design units from where the symbol was saved.
    PlaceSymbol {
        symbol: u64,
        #[serde(default)]
        offset: f32,
    },
    /// Makes every instance of a symbol show what the instance holding `layer`
    /// shows. Each keeps its own place, size, turn and opacity.
    UpdateSymbol {
        layer: LayerId,
    },
    /// Saves what the instance holding `layer` shows in the target format as a
    /// variant of its symbol, such as "Pressed" or "No price". Change the
    /// instance first; one of the same name is replaced.
    SaveVariant {
        layer: LayerId,
        name: String,
    },
    /// Shows a variant in the instance holding `layer`, or with no `name` the
    /// default look, in the formats of the target scope.
    ShowVariant {
        layer: LayerId,
        #[serde(default)]
        name: Option<String>,
    },
    DeleteVariant {
        symbol: u64,
        name: String,
    },
    /// Gives the instance holding `layer` another symbol, fitted into its room.
    SwapSymbol {
        layer: LayerId,
        symbol: u64,
    },
    /// Makes the instances holding these layers ordinary layers.
    DetachSymbol {
        ids: Vec<LayerId>,
    },
    RenameSymbol {
        symbol: u64,
        name: String,
    },
    /// Forgets a symbol; its instances stay as ordinary layers.
    DeleteSymbol {
        symbol: u64,
    },
    /// Uses the font family `to` wherever text is set in `from`, in every
    /// format.
    ReplaceFont {
        from: String,
        to: String,
    },
    /// A ruler guide at `at` pixels of the target format. In `Scope::All`
    /// every format shows it.
    AddGuide {
        vertical: bool,
        at: f32,
    },
    /// Moves a guide to `at` pixels of the target format. A guide that every
    /// format shows moves in all of them.
    MoveGuide {
        id: GuideId,
        at: f32,
    },
    RemoveGuide {
        id: GuideId,
    },
    /// Removes every guide from every format.
    ClearGuides,
    /// The layout grid of the document, or none.
    SetGrid {
        grid: Option<Grid>,
    },
    /// Groups the layers, and any group they cover completely. Returns the new
    /// group. Grouping is shared by all formats.
    Group {
        ids: Vec<LayerId>,
    },
    /// Takes apart the groups whose layers are all listed.
    Ungroup {
        ids: Vec<LayerId>,
    },
    RenameGroup {
        id: GroupId,
        name: String,
    },
    /// The opacity (0 to 1) and blend mode of a group as one object. A blend
    /// of "PassThrough" lets each layer blend with what is under the group;
    /// a mode such as "Multiply" draws the group first and blends the result.
    /// With scope "one" only the target format changes.
    SetGroupLook {
        id: GroupId,
        #[serde(default)]
        opacity: Option<f32>,
        #[serde(default)]
        blend: Option<GroupBlend>,
    },
    /// Gives a group in the target format the look it has everywhere else.
    ResetGroupLook {
        id: GroupId,
    },
    /// Moves a layer into a group, or out of all groups.
    SetLayerGroup {
        id: LayerId,
        #[serde(default)]
        group: Option<GroupId>,
    },
    /// Moves a whole group to a position in the stack, counted from the bottom
    /// among the layers outside it.
    MoveGroup {
        id: GroupId,
        to: usize,
    },
    /// Moves layers and whole groups together to a position in the stack,
    /// counted from the bottom among the layers that stay, and into the group
    /// `into`, or out of all groups. A group keeps what it holds.
    MoveInto {
        #[serde(default)]
        ids: Vec<LayerId>,
        #[serde(default)]
        groups: Vec<GroupId>,
        #[serde(default)]
        into: Option<GroupId>,
        to: usize,
    },
    /// Resizes several layers as one by the two factors. `anchor` stays put,
    /// as fractions of the box around them: [0, 0] top left, [0.5, 0.5] centre.
    Scale {
        ids: Vec<LayerId>,
        anchor: (f32, f32),
        factor: (f32, f32),
    },
}

/// The JSON schema of every command an AI client can send.
#[cfg(feature = "schema")]
pub fn schema() -> serde_json::Value {
    schemars::schema_for!(Command).to_value()
}

/// Adds a layer drawn in the target format. In `Scope::Format` it is hidden
/// everywhere else.
fn add_layer(
    doc: &mut Document,
    Target { format, scope }: Target,
    kind: LayerKind,
    rect: Rect,
    props: Props,
    name: &Option<String>,
) -> LayerId {
    let id = match scope {
        Scope::All => doc.add_layer(kind, format, rect, props),
        Scope::Format => doc.add_layer_here(kind, format, rect, props),
    };
    if let (Some(name), Some(layer)) = (name, doc.layer_mut(id)) {
        layer.name = name.clone();
    }
    if scope == Scope::Format {
        doc.set_prop(id, format, Scope::All, Value::Visible(false));
        doc.set_prop(id, format, Scope::Format, Value::Visible(true));
    }
    id
}

impl Command {
    /// Runs one command and returns the ids of what it created.
    pub fn apply(&self, doc: &mut Document, target: Target) -> Result<Vec<u64>, String> {
        let created = self.apply_unwrapped(doc, target)?;
        crate::textwrap::refresh(doc);
        Ok(created)
    }

    /// [`Command::apply`] without working out text wrap again, which looks at
    /// every layer. For building a document from very many commands: call
    /// [`textwrap::refresh`](crate::textwrap::refresh) once when they are done.
    pub fn apply_unwrapped(&self, doc: &mut Document, target: Target) -> Result<Vec<u64>, String> {
        let Target { format, scope } = target;
        if doc.format(format).is_none() {
            return Err(trf!("There is no format {format}.", format));
        }
        let need = |doc: &Document, id: LayerId| {
            doc.layer(id)
                .map(|_| ())
                .ok_or(trf!("There is no layer {id}.", id))
        };
        // To stack again only the auto layouts whose members change.
        let stacks = crate::autolayout::watch(doc);
        let image = |doc: &Document, id: LayerId| match doc.layer(id) {
            Some(l) if l.kind == LayerKind::Image => Ok(()),
            Some(_) => Err(tr("Only images can be edited this way.").to_string()),
            None => Err(trf!("There is no layer {id}.", id)),
        };
        // Adjustment layers take edits too, but only colour adjustments.
        let editable = |doc: &Document, id: LayerId, step: Option<&Step>| match doc.layer(id) {
            Some(l) if l.kind == LayerKind::Adjustment => match step {
                Some(s) if !matches!(s.op, Op::Adjust(_)) => {
                    Err(tr("Adjustment layers take colour adjustments only.").to_string())
                }
                _ => Ok(()),
            },
            _ => image(doc, id),
        };
        let need_format = |doc: &Document, id: FormatId| {
            doc.format(id)
                .map(|_| ())
                .ok_or(trf!("There is no format {id}.", id))
        };
        let finite = |r: &Rect| {
            if [r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) && r.w >= 0.0 && r.h >= 0.0 {
                Ok(())
            } else {
                Err(tr("The size or position is not a valid number.").to_string())
            }
        };
        let created = match self {
            Command::AddLayer {
                kind,
                rect,
                props,
                name,
            } => {
                finite(rect)?;
                vec![add_layer(
                    doc,
                    target,
                    *kind,
                    *rect,
                    (**props).clone(),
                    name,
                )]
            }
            Command::AddImage { asset, rect, name } => {
                finite(rect)?;
                let props = Props {
                    asset: Some(doc.add_asset(Asset::clone(asset))),
                    ..Props::default()
                };
                vec![add_layer(doc, target, LayerKind::Image, *rect, props, name)]
            }
            Command::FillShape { id, asset, name } => {
                need(doc, *id)?;
                let at = doc.layers.iter().position(|l| l.id == *id).unwrap_or(0);
                let shape = &doc.layers[at];
                if !matches!(
                    shape.kind,
                    LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
                ) || shape.clipped
                {
                    return Err(tr("Pictures can only be placed into shapes.").into());
                }
                let holds = doc
                    .layers
                    .get(at + 1)
                    .filter(|l| l.clipped && l.kind == LayerKind::Image && l.group == shape.group);
                if let Some(held) = holds.map(|l| l.id) {
                    let asset = doc.add_asset(Asset::clone(asset));
                    doc.reset_framing(held, format, scope);
                    doc.set_prop(held, format, scope, Value::Asset(Some(asset)));
                    vec![held]
                } else {
                    let asset = doc.add_asset(Asset::clone(asset));
                    let picture = doc.fill_shape(at, asset, name.clone());
                    if scope == Scope::Format {
                        doc.set_prop(picture, format, Scope::All, Value::Visible(false));
                        doc.set_prop(picture, format, Scope::Format, Value::Visible(true));
                    }
                    vec![picture]
                }
            }
            Command::ReplaceImage { id, asset } => {
                need(doc, *id)?;
                if doc.layer(*id).is_some_and(|l| l.kind != LayerKind::Image) {
                    return Err(tr("Only image layers hold a picture.").into());
                }
                let asset = doc.add_asset(Asset::clone(asset));
                doc.reset_framing(*id, format, scope);
                doc.set_prop(*id, format, scope, Value::Asset(Some(asset)));
                Vec::new()
            }
            Command::UpdatePicture { old, asset } => {
                if doc.asset(*old).is_some() {
                    let new = doc.add_asset(Asset::clone(asset));
                    doc.update_picture(*old, new);
                }
                Vec::new()
            }
            Command::Delete { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                match scope {
                    Scope::All => doc.remove_layers(ids),
                    Scope::Format => {
                        for id in ids {
                            doc.set_prop(*id, format, scope, Value::Visible(false));
                        }
                    }
                }
                Vec::new()
            }
            Command::ChangeCase { id, case, range } => {
                need(doc, *id)?;
                let range = range.map(|[from, to]| (from, to));
                doc.change_case(*id, *case, range, format, scope)?;
                Vec::new()
            }
            Command::ReplaceText {
                find,
                replace,
                match_case,
                whole_words,
            } => {
                let search = find::Search {
                    what: find,
                    match_case: *match_case,
                    whole_words: *whole_words,
                };
                if find::replace(doc, search, replace, format, scope) == 0 {
                    return Err(trf!("\"{find}\" was not found", find));
                }
                Vec::new()
            }
            Command::Set { id, value } => {
                need(doc, *id)?;
                match value {
                    // The squares follow the words.
                    Value::Qr(text) => doc.set_qr(*id, format, scope, text)?,
                    value => doc.set_prop(*id, format, scope, value.clone()),
                }
                Vec::new()
            }
            Command::SetRect { id, rect } => {
                need(doc, *id)?;
                finite(rect)?;
                doc.set_rect(*id, format, scope, *rect);
                Vec::new()
            }
            Command::Translate { id, dx, dy } => {
                need(doc, *id)?;
                let rect = doc.layer(*id).and_then(|l| l.placements.get(&format));
                if let Some(rect) = rect.map(|p| p.rect.translated(*dx, *dy)) {
                    finite(&rect)?;
                    doc.set_rect(*id, format, scope, rect);
                }
                Vec::new()
            }
            Command::MoveBy { ids, dx, dy } => {
                for id in ids {
                    need(doc, *id)?;
                }
                finite(&Rect::new(*dx, *dy, 0.0, 0.0))?;
                doc.move_layers(ids, format, scope, (*dx, *dy));
                Vec::new()
            }
            Command::Distribute { ids, axis, within } => {
                for id in ids {
                    need(doc, *id)?;
                }
                doc.distribute(ids, format, scope, *axis, *within)?;
                Vec::new()
            }
            Command::Align {
                ids,
                horizontal,
                vertical,
                to,
                margin,
                together,
                within,
            } => {
                for id in ids {
                    need(doc, *id)?;
                }
                let how = Alignment {
                    horizontal: *horizontal,
                    vertical: *vertical,
                    to: *to,
                    margin: *margin,
                    together: *together,
                    within: *within,
                };
                doc.align(ids, format, scope, how)?;
                Vec::new()
            }
            Command::SetOutline { id, path } => {
                need(doc, *id)?;
                let shaped = doc.layer(*id).is_none_or(|l| {
                    l.kind == LayerKind::Path
                        || l.kind == LayerKind::Text
                            && !l.props(format).on_path.path.subpaths.is_empty()
                });
                if !shaped {
                    return Err(tr("Only paths have a shape to edit.").into());
                }
                if !path.is_finite() || path.bounds().is_none() {
                    return Err(tr("The path is empty or not a valid shape.").into());
                }
                doc.set_outline(*id, format, scope, path);
                Vec::new()
            }
            Command::Combine { ids, op } => {
                for id in ids {
                    need(doc, *id)?;
                }
                vec![doc.combine(ids, *op)?]
            }
            Command::Join { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                vec![doc.join_paths(ids)?]
            }
            Command::CompoundPath { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                vec![doc.make_compound(ids)?]
            }
            Command::ReleaseCompoundPath { id } => {
                need(doc, *id)?;
                doc.release_compound(*id)?
            }
            Command::ShapeBuild { ids, points, erase } => {
                for id in ids {
                    need(doc, *id)?;
                }
                let made = doc.shape_build(ids, format, points, *erase)?;
                made.into_iter().collect()
            }
            Command::PaintRegion { ids, point, color } => {
                for id in ids {
                    need(doc, *id)?;
                }
                if !point.0.is_finite() || !point.1.is_finite() {
                    return Err(tr("The point to paint at is not a number.").into());
                }
                let made = doc.paint_region(ids, format, *point, *color)?;
                made.into_iter().collect()
            }
            Command::Erase { ids, points, width } => {
                for id in ids {
                    need(doc, *id)?;
                }
                doc.erase(ids, format, scope, points, *width)?;
                Vec::new()
            }
            Command::Blob {
                ids,
                points,
                width,
                color,
            } => {
                for id in ids {
                    need(doc, *id)?;
                }
                vec![doc.blob(ids, format, scope, points, *width, *color)?]
            }
            Command::Reshape { id, op } => {
                need(doc, *id)?;
                vec![doc.reshape(*id, format, scope, op)?]
            }
            Command::Knife { ids, blade } => {
                for id in ids {
                    need(doc, *id)?;
                }
                if !blade.is_finite() || blade.bounds().is_none() {
                    return Err(tr("The cut is empty or not a valid line.").into());
                }
                doc.knife(ids, blade, format, scope)?
            }
            Command::Blend { from, to, steps } => {
                need(doc, *from)?;
                need(doc, *to)?;
                doc.blend(*from, *to, *steps, format, scope)?
            }
            Command::AddChart { chart, rect } => {
                let made = crate::adapt::with_text(|text| {
                    doc.add_chart(chart, *rect, format, scope, text)
                })?;
                if scope == Scope::All {
                    doc.make_room_for_chart(&made, format);
                }
                made
            }
            Command::EditChart { group, chart } => {
                crate::adapt::with_text(|text| doc.edit_chart(*group, chart, text))?
            }
            Command::AddTable { table, rect } => {
                crate::adapt::with_text(|text| doc.add_table(table, *rect, format, scope, text))?
            }
            Command::SetAutoLayout { group, layout } => {
                doc.set_auto_layout(*group, *layout, format, scope)?;
                Vec::new()
            }
            Command::AddQr { text, rect } => doc.add_qr(text, *rect, format, scope)?,
            Command::EditTable { group, table } => {
                crate::adapt::with_text(|text| doc.edit_table(*group, table, text))?
            }
            Command::Repeat { ids, pattern } => {
                for id in ids {
                    need(doc, *id)?;
                }
                crate::adapt::with_text(|text| doc.repeat(ids, *pattern, format, scope, text))?
            }
            Command::SetClipped { ids, clipped } => {
                for id in ids {
                    need(doc, *id)?;
                }
                doc.set_clipped(ids, *clipped)?;
                Vec::new()
            }
            Command::TraceImage { id, trace } => {
                need(doc, *id)?;
                doc.trace(*id, *trace, format, scope)?
            }
            Command::TextOnPath { text, path } => {
                need(doc, *text)?;
                need(doc, *path)?;
                doc.text_on_path(*text, *path)?;
                Vec::new()
            }
            Command::TextInShape { text, shape } => {
                need(doc, *text)?;
                need(doc, *shape)?;
                doc.text_in_shape(*text, *shape)?;
                Vec::new()
            }
            Command::TextShapeOptions { id, inset, top } => {
                need(doc, *id)?;
                doc.set_text_shape_options(*id, *inset, *top);
                Vec::new()
            }
            Command::ReleaseTextInShape { id } => {
                need(doc, *id)?;
                doc.release_text_shape(*id);
                Vec::new()
            }
            Command::FitIntoShape { ids, shape } => {
                for id in ids.iter().chain([shape]) {
                    need(doc, *id)?;
                }
                crate::adapt::with_text(|text| {
                    doc.fit_into_shape(ids, *shape, format, scope, text)
                })?
            }
            Command::ReleaseTextPath { id } => {
                need(doc, *id)?;
                doc.release_text_path(*id);
                Vec::new()
            }
            Command::ConvertToPath { id } => {
                need(doc, *id)?;
                if doc.layer(*id).is_some_and(|l| l.kind == LayerKind::Text) {
                    crate::adapt::with_text(|text| doc.create_outlines(*id, text))?;
                } else {
                    doc.convert_to_path(*id)?;
                }
                Vec::new()
            }
            Command::SetRotation { id, degrees } => {
                need(doc, *id)?;
                if !degrees.is_finite() {
                    return Err(tr("The angle is not a valid number.").into());
                }
                doc.set_rotation(*id, format, scope, *degrees);
                Vec::new()
            }
            Command::ScaleLengths { id, factor } => {
                need(doc, *id)?;
                if !factor.is_finite() || *factor <= 0.0 {
                    return Err(tr("The scale factor must be above zero.").into());
                }
                doc.scale_lengths(*id, format, scope, *factor);
                Vec::new()
            }
            Command::AddEdit { id, step } => {
                editable(doc, *id, Some(step))?;
                doc.add_edit(*id, format, scope, (**step).clone())
                    .into_iter()
                    .collect()
            }
            Command::UpdateEdit { id, step } => {
                editable(doc, *id, Some(step))?;
                if !doc.update_edit(*id, format, scope, (**step).clone()) {
                    return Err(trf!("There is no edit {id}.", id = step.id));
                }
                Vec::new()
            }
            Command::RemoveEdit { id, step } => {
                editable(doc, *id, None)?;
                doc.remove_edit(*id, format, scope, *step);
                Vec::new()
            }
            Command::Rename { id, name } => {
                need(doc, *id)?;
                if let Some(layer) = doc.layer_mut(*id) {
                    layer.name = name.clone();
                }
                Vec::new()
            }
            Command::AddComment { format, x, y, text } => {
                vec![doc.add_comment(*format, *x, *y, text)?]
            }
            Command::EditComment { id, text } => {
                doc.edit_comment(*id, text)?;
                Vec::new()
            }
            Command::MoveComment { id, x, y } => {
                doc.move_comment(*id, *x, *y)?;
                Vec::new()
            }
            Command::ResolveComment { id, done } => {
                doc.resolve_comment(*id, *done)?;
                Vec::new()
            }
            Command::DeleteComment { id } => {
                doc.delete_comment(*id)?;
                Vec::new()
            }
            Command::SetLabel { ids, label } => {
                for id in ids {
                    need(doc, *id)?;
                }
                for id in ids {
                    if let Some(layer) = doc.layer_mut(*id) {
                        layer.label = *label;
                    }
                }
                Vec::new()
            }
            Command::SetLocked { id, locked } => {
                need(doc, *id)?;
                if let Some(layer) = doc.layer_mut(*id) {
                    layer.locked = *locked;
                }
                Vec::new()
            }
            Command::Reorder {
                ids,
                up,
                all_the_way,
            } => {
                doc.reorder(ids, *up, *all_the_way);
                Vec::new()
            }
            Command::MoveLayer { id, to } => {
                need(doc, *id)?;
                doc.move_layer(*id, *to);
                Vec::new()
            }
            Command::Paste { clip, offset } => doc.paste(clip, *offset),
            Command::Duplicate { ids, offset } => doc.duplicate_layers(ids, *offset),
            Command::ResetToShared { id } => {
                need(doc, *id)?;
                doc.reset_to_shared(*id, format);
                Vec::new()
            }
            Command::ResetProp { id, prop } => {
                need(doc, *id)?;
                doc.reset_prop(*id, format, *prop);
                Vec::new()
            }
            Command::ApplyToAll { id } => {
                need(doc, *id)?;
                doc.apply_to_all(*id, format);
                Vec::new()
            }
            Command::AddFormat {
                name,
                width,
                height,
            } => {
                let new = doc.add_format(name, *width, *height);
                crate::adapt::with_text(|text| doc.lay_tables_in(new, text));
                vec![new]
            }
            Command::DuplicateFormat { id } => {
                need_format(doc, *id)?;
                doc.duplicate_format(*id).into_iter().collect()
            }
            Command::RemoveFormat { id } => {
                need_format(doc, *id)?;
                if doc.formats.len() <= 1 {
                    return Err(tr("A document needs at least one format.").into());
                }
                doc.remove_format(*id);
                Vec::new()
            }
            Command::RenameFormat { id, name } => {
                need_format(doc, *id)?;
                if let Some(f) = doc.format_mut(*id) {
                    f.name = name.clone();
                }
                Vec::new()
            }
            Command::ResizeFormat { id, width, height } => {
                need_format(doc, *id)?;
                doc.resize_format(*id, *width, *height);
                Vec::new()
            }
            Command::AddSlide { at } => {
                doc.add_slide(format, scope, *at)?;
                Vec::new()
            }
            Command::DuplicateSlide { index } => doc.duplicate_slide(format, scope, *index)?,
            Command::MoveSlide { from, to } => {
                doc.move_slide(format, scope, *from, *to)?;
                Vec::new()
            }
            Command::RemoveSlide { index } => {
                doc.remove_slide(format, scope, *index)?;
                Vec::new()
            }
            Command::ArrangeFormat { id, option } => {
                need_format(doc, *id)?;
                doc.arrange_format(*id, *option);
                Vec::new()
            }
            Command::ReplaceColor { from, to } => {
                doc.replace_color(*from, *to, format, scope);
                Vec::new()
            }
            Command::AddSwatch { name, color } => vec![doc.add_swatch(name, *color)],
            Command::SetSwatch { id, name, color } => {
                let missing = || trf!("There is no saved colour {id}.", id);
                if doc.swatch(*id).is_none() {
                    return Err(missing());
                }
                if let Some(name) = name {
                    doc.rename_swatch(*id, name);
                }
                if let Some(color) = color {
                    doc.set_swatch_color(*id, *color, format);
                }
                Vec::new()
            }
            Command::DeleteSwatch { id } => {
                if !doc.delete_swatch(*id) {
                    return Err(trf!("There is no saved colour {id}.", id));
                }
                Vec::new()
            }
            Command::SaveTextStyle { layer, name } => {
                vec![doc.save_text_style(*layer, format, name)?]
            }
            Command::ApplyTextStyle { ids, style } => {
                for id in ids {
                    doc.apply_text_style(*id, *style, format, scope)?;
                }
                Vec::new()
            }
            Command::SetTextStyle {
                style,
                name,
                from,
                values,
            } => {
                doc.set_text_style(*style, name.as_deref(), *from, values, format)?;
                Vec::new()
            }
            Command::DeleteTextStyle { style } => {
                doc.delete_text_style(*style)?;
                Vec::new()
            }
            Command::MakeSymbol { ids, name } => vec![doc.make_symbol(ids, name)?],
            Command::PlaceSymbol { symbol, offset } => {
                let offset = if offset.is_finite() { *offset } else { 0.0 };
                doc.place_symbol(*symbol, offset)?
            }
            Command::UpdateSymbol { layer } => {
                doc.update_symbol(*layer)?;
                Vec::new()
            }
            Command::SaveVariant { layer, name } => {
                doc.save_variant(*layer, target.format, name)?;
                Vec::new()
            }
            Command::ShowVariant { layer, name } => {
                doc.show_variant(*layer, target.format, target.scope, name.as_deref())?;
                Vec::new()
            }
            Command::DeleteVariant { symbol, name } => {
                doc.delete_variant(*symbol, name)?;
                Vec::new()
            }
            Command::SwapSymbol { layer, symbol } => doc.swap_symbol(*layer, *symbol)?,
            Command::DetachSymbol { ids } => {
                doc.detach_symbol(ids);
                Vec::new()
            }
            Command::RenameSymbol { symbol, name } => {
                doc.rename_symbol(*symbol, name)?;
                Vec::new()
            }
            Command::DeleteSymbol { symbol } => {
                doc.delete_symbol(*symbol)?;
                Vec::new()
            }
            Command::ReplaceFont { from, to } => {
                if to.trim().is_empty() {
                    return Err(tr("A font needs a name.").into());
                }
                doc.replace_font(from, to);
                Vec::new()
            }
            Command::SetBrand { brand } => {
                doc.brand = brand.clone();
                Vec::new()
            }
            Command::SetBackground { color } => {
                match scope {
                    Scope::All => {
                        doc.background = *color;
                        if let Some(f) = doc.format_mut(format) {
                            f.background = None;
                        }
                    }
                    Scope::Format => {
                        if let Some(f) = doc.format_mut(format) {
                            f.background = Some(*color);
                        }
                    }
                }
                Vec::new()
            }
            Command::AddGuide { vertical, at } => {
                if !at.is_finite() {
                    return Err(tr("The position is not a valid number.").into());
                }
                doc.add_guide(format, scope, *vertical, *at)
                    .into_iter()
                    .collect()
            }
            Command::MoveGuide { id, at } => {
                if !at.is_finite() {
                    return Err(tr("The position is not a valid number.").into());
                }
                if !doc.guides_in(format).any(|g| g.id == *id) {
                    return Err(trf!("There is no guide {id} in this format.", id));
                }
                doc.move_guide(*id, format, *at);
                Vec::new()
            }
            Command::RemoveGuide { id } => {
                if doc.guide(*id).is_none() {
                    return Err(trf!("There is no guide {id}.", id));
                }
                doc.remove_guide(*id);
                Vec::new()
            }
            Command::ClearGuides => {
                doc.guides.clear();
                Vec::new()
            }
            Command::SetGrid { grid } => {
                if let Some(g) = grid
                    && !(g.gutter.is_finite() && g.margin.is_finite())
                {
                    return Err(tr("The grid has a value that is not a number.").into());
                }
                doc.grid = *grid;
                Vec::new()
            }
            Command::Group { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                vec![doc.group_layers(ids)?]
            }
            Command::Ungroup { ids } => {
                for id in ids {
                    need(doc, *id)?;
                }
                doc.ungroup_layers(ids)?;
                Vec::new()
            }
            Command::RenameGroup { id, name } => {
                let group = doc.groups.iter_mut().find(|g| g.id == *id);
                group.ok_or(trf!("There is no group {id}.", id))?.name = name.clone();
                Vec::new()
            }
            Command::SetGroupLook { id, opacity, blend } => {
                doc.set_group_look(*id, format, scope, *opacity, *blend)?;
                Vec::new()
            }
            Command::ResetGroupLook { id } => {
                let group = doc.groups.iter_mut().find(|g| g.id == *id);
                let group = group.ok_or(trf!("There is no group {id}.", id))?;
                group.own_look.remove(&format);
                Vec::new()
            }
            Command::SetLayerGroup { id, group } => {
                need(doc, *id)?;
                if let Some(group) = group
                    && doc.group(*group).is_none()
                {
                    return Err(trf!("There is no group {group}.", group));
                }
                if let Some(layer) = doc.layer_mut(*id) {
                    layer.group = *group;
                }
                Vec::new()
            }
            Command::MoveGroup { id, to } => {
                if doc.group(*id).is_none() {
                    return Err(trf!("There is no group {id}.", id));
                }
                doc.move_group(*id, *to);
                Vec::new()
            }
            Command::MoveInto {
                ids,
                groups,
                into,
                to,
            } => {
                for id in ids {
                    need(doc, *id)?;
                }
                if let Some(into) = into
                    && doc.group(*into).is_none()
                {
                    return Err(trf!("There is no group {group}.", group = into));
                }
                doc.move_into(ids, groups, *into, *to)?;
                Vec::new()
            }
            Command::Scale {
                ids,
                anchor,
                factor,
            } => {
                for id in ids {
                    need(doc, *id)?;
                }
                let numbers = [anchor.0, anchor.1, factor.0, factor.1];
                if numbers.iter().any(|v| !v.is_finite()) || factor.0 <= 0.0 || factor.1 <= 0.0 {
                    return Err(tr("The scale factors must be above zero.").into());
                }
                doc.scale_layers(ids, format, scope, *anchor, *factor);
                Vec::new()
            }
        };
        // Whatever changed the stack, groups stay whole.
        doc.tidy_groups();
        crate::autolayout::refresh(doc, &stacks);
        Ok(created)
    }
}

/// Runs a batch. If any command fails, the document is left as it was.
pub fn apply_all(doc: &mut Document, commands: &[(Target, Command)]) -> Result<Vec<u64>, String> {
    let mut next = doc.clone();
    let mut created = Vec::new();
    for (target, command) in commands {
        created.extend(command.apply(&mut next, *target)?);
    }
    *doc = next;
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_batch_changes_nothing() {
        let mut doc = Document::new_social();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            props: Box::default(),
            name: None,
        };
        let bad = Command::Delete { ids: vec![999] };
        assert!(apply_all(&mut doc, &[(target, add.clone()), (target, bad)]).is_err());
        assert!(doc.layers.is_empty());
        assert_eq!(apply_all(&mut doc, &[(target, add)]).unwrap().len(), 1);
    }

    #[test]
    fn the_brand_is_kept_in_the_file_and_only_chosen_by_the_person() {
        let mut doc = Document::new_social();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::Format,
        };
        let without = crate::io::to_json(&doc).unwrap();
        assert!(!without.contains("\"brand\""));
        let brand = Some("Acme".to_string());
        apply_all(&mut doc, &[(target, Command::SetBrand { brand })]).unwrap();
        let reopened = crate::io::from_json(&crate::io::to_json(&doc).unwrap()).unwrap();
        assert_eq!(reopened.brand.as_deref(), Some("Acme"));
        // Not something an AI client or a script can send.
        let sent: Result<Command, _> =
            serde_json::from_str(r#"{"command": "set_brand", "brand": "Other"}"#);
        assert!(sent.is_err());
    }

    #[test]
    fn the_edit_examples_given_to_ai_clients_work() {
        for step in [
            r#"{"op": "adjust", "type": "exposure", "exposure": 0.5}"#,
            r#"{"op": "adjust", "type": "hue_saturation", "saturation": -30}"#,
            r#"{"op": "adjust", "type": "black_and_white"}"#,
            r#"{"op": "filter", "type": "gaussian_blur", "radius": 8}"#,
        ] {
            let command = format!(r#"{{"command": "add_edit", "id": 1, "step": {step}}}"#);
            let parsed: Result<Command, _> = serde_json::from_str(&command);
            assert!(parsed.is_ok(), "{step}: {parsed:?}");
        }
    }

    #[test]
    fn pictures_are_added_and_swapped_by_commands() {
        let mut doc = Document::new_social();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        let pixel = |name: &str| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(2, 2)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            Arc::new(Asset::decode(name, png.into_inner()).unwrap())
        };
        let add = Command::AddImage {
            asset: pixel("a.png"),
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            name: Some("Logo".into()),
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        let shown = |doc: &Document| {
            let asset = doc.layer(id).unwrap().props(target.format).asset.unwrap();
            doc.asset(asset).unwrap().name.clone()
        };
        assert_eq!(shown(&doc), "a.png");
        let story = Target {
            format: doc.formats[1].id,
            scope: Scope::Format,
        };
        let set = |doc: &mut Document, at: Target, value: Value| {
            Command::Set { id, value }.apply(doc, at).unwrap();
        };
        set(&mut doc, target, Value::Focus([0.1, 0.2]));
        set(&mut doc, story, Value::Focus([0.9, 0.9]));
        Command::ReplaceImage {
            id,
            asset: pixel("b.png"),
        }
        .apply(&mut doc, target)
        .unwrap();
        assert_eq!(shown(&doc), "b.png");
        // The position was chosen for the old picture, in every format.
        let layer = doc.layer(id).unwrap();
        assert_eq!(layer.props(target.format).focus, [0.5, 0.5]);
        assert_eq!(layer.props(story.format).focus, [0.5, 0.5]);
    }

    #[test]
    fn rotation_follows_the_scope() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let target = |format, scope| Target { format, scope };
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(100.0, 100.0, 300.0, 100.0),
            props: Box::default(),
            name: None,
        };
        let id = add.apply(&mut doc, target(feed, Scope::All)).unwrap()[0];
        let turn = |degrees| Command::SetRotation { id, degrees };
        let angle = |doc: &Document, f| doc.layer(id).unwrap().placements[&f].rotation;

        turn(30.0)
            .apply(&mut doc, target(story, Scope::Format))
            .unwrap();
        assert_eq!((angle(&doc, feed), angle(&doc, story)), (0.0, 30.0));
        // The story was arranged by hand now, so it keeps its own angle.
        turn(370.0)
            .apply(&mut doc, target(feed, Scope::All))
            .unwrap();
        assert_eq!((angle(&doc, feed), angle(&doc, story)), (10.0, 30.0));
        // A format added later starts from the layer's home.
        let wide = doc.add_format("Wide", 1920, 1080);
        assert_eq!(angle(&doc, wide), 10.0);
    }

    #[test]
    fn a_new_picture_keeps_the_adjustments_and_loses_the_retouching() {
        use raster_tools::{Adjustment, Op, Retouch, Step, Stroke};
        let png = tiny_skia::Pixmap::new(8, 8).unwrap().encode_png().unwrap();
        let photo = Arc::new(Asset::decode("a.png", png).unwrap());
        let mut doc = Document::default();
        let format = doc.add_format("A", 100, 100);
        let target = Target {
            format,
            scope: Scope::All,
        };
        let asset = doc.add_asset(Asset::clone(&photo));
        let add = Command::AddLayer {
            kind: LayerKind::Image,
            rect: crate::geom::Rect::new(0.0, 0.0, 100.0, 100.0),
            props: Box::new(Props {
                asset: Some(asset),
                ..Props::default()
            }),
            name: None,
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        let stroke = Stroke::new(Default::default(), [(2.0, 2.0)]);
        for op in [
            Op::Adjust(Adjustment::Invert),
            Op::Retouch(Retouch::SpotHealing { stroke }),
        ] {
            let step = Box::new(Step::new(op));
            Command::AddEdit { id, step }
                .apply(&mut doc, target)
                .unwrap();
        }
        let replace = Command::ReplaceImage { id, asset: photo };
        replace.apply(&mut doc, target).unwrap();
        let steps = doc.layer(id).unwrap().props(format).edits.steps;
        assert_eq!(steps.len(), 1);
        assert!(matches!(steps[0].op, Op::Adjust(_)));
    }
}
