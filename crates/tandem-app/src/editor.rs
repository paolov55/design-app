//! Editing state and commands, independent of the widgets that trigger them.

use crate::image_edits::ImageOp;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};
use tandem_i18n::{noop, tr, trf};

use tandem_core::align::{AlignTo, AlignX, AlignY, Spread};
use tandem_core::appearance;
use tandem_core::outline;
use tandem_core::photo;
use tandem_core::render::{layer_rect, lines_rect};
use tandem_core::runs;
use tandem_core::vector_tools::arrange::Axis;
use tandem_core::vector_tools::boolean::BooleanOp;
use tandem_core::vector_tools::paint::Color;
use tandem_core::vector_tools::{self, Affine, Point};
use tandem_core::{
    Asset, Brush, Clip, Command, Document, FillStyle, FormatId, Freeform, Gradient, GradientKind,
    GroupId, History, LayerId, LayerKind, LetterCase, PathOp, Pattern, PatternFill, Props, Rect,
    Rgba, Scope, Target, TextEngine, ThreeD, Trace, Value, Warp, WarpStyle, command, io, steps,
    turn, wrap_degrees,
};

use crate::image_edits::{Area, AreaShape, BrushSettings, CloneSource};
use crate::looks::Looks;
use crate::panels::Feature;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Move,
    /// Turns the selection about a chosen centre.
    Rotate,
    /// Resizes the selection about a chosen centre.
    Scale,
    /// Mirrors the selection across a chosen line.
    Reflect,
    Format,
    Text,
    Rect,
    Ellipse,
    Image,
    /// Drags a new crop over a picture.
    Crop,
    /// Selects part of a picture.
    Area,
    /// Paints on a picture.
    Brush,
    /// Rubs a picture out, without losing its pixels.
    Eraser,
    /// Paints filled shapes that run into each other.
    BlobBrush,
    /// Paints a copy of another part of the picture.
    Clone,
    /// Repairs blemishes, smudges and red eyes.
    Heal,
    /// Edits the anchors and handles of a path.
    Node,
    /// Selects what a loop drawn by hand takes in.
    Lasso,
    /// Selects everything of the colour clicked.
    MagicWand,
    Pen,
    Line,
    Pencil,
    /// Smooths the part of a path it is dragged along.
    Smooth,
    /// Rubs out the part of a path it is dragged along.
    PathEraser,
    /// Draws a smooth curve through clicked points.
    Curvature,
    Width,
    Polygon,
    Star,
    /// A quarter of an ellipse.
    Arc,
    Spiral,
    /// A rectangle divided into cells.
    Grid,
    /// Rings and spokes.
    PolarGrid,
    /// Cuts shapes along a drawn line.
    Knife,
    /// Cuts a path where its outline is clicked.
    Scissors,
    /// Merges or erases the areas of overlapping shapes dragged across.
    ShapeBuilder,
    /// Picks up colours and styles from the design.
    Eyedropper,
    /// Reads distances and angles.
    Measure,
    /// Pins comments to points of the formats.
    Comment,
    /// Lays a gradient over the selected layers along a drag.
    Gradient,
    /// Fills the area clicked with the paint colour.
    PaintBucket,
    Hand,
    Zoom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

/// Where `p`, in format pixels, is in a layer's box: 0 to 1 across and down,
/// as the box was before it was turned.
pub fn box_unit(rect: Rect, rotation: f32, p: (f32, f32)) -> (f32, f32) {
    let (x, y) = turn(p, rect.center(), -rotation);
    (
        (x - rect.x) / rect.w.max(0.001),
        (y - rect.y) / rect.h.max(0.001),
    )
}

/// The other way round from `box_unit`.
pub fn box_point(rect: Rect, rotation: f32, (x, y): (f32, f32)) -> (f32, f32) {
    let p = (rect.x + x * rect.w, rect.y + y * rect.h);
    turn(p, rect.center(), rotation)
}

/// A selected layer filled with a freeform gradient, as one format has it.
pub struct Freeformed {
    pub id: LayerId,
    pub rect: Rect,
    pub rotation: f32,
    pub fill: Freeform,
}

/// A selected layer filled with a gradient, as one format has it.
pub struct Gradiented {
    pub id: LayerId,
    pub rect: Rect,
    pub rotation: f32,
    pub gradient: Gradient,
}

/// The layer's gradient laid from `from` to `to` in format pixels. Gradients
/// are kept in units of the layer's box, so every format shows the same one.
fn gradient_along(
    props: &Props,
    rect: Rect,
    rotation: f32,
    from: (f32, f32),
    to: (f32, f32),
) -> Gradient {
    let unit = |p: (f32, f32)| {
        let (x, y) = box_unit(rect, rotation, p);
        Point::new(f64::from(x), f64::from(y))
    };
    let (from, to) = (unit(from), unit(to));
    let mut gradient = match &props.fill_style {
        FillStyle::Gradient(gradient) => gradient.clone(),
        FillStyle::Solid | FillStyle::Pattern(_) | FillStyle::Freeform(_) => {
            let [r, g, b, a] = props.fill;
            // Towards white, or towards black from a light colour.
            let light = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 2000;
            let other = if light { 0 } else { 255 };
            let start = if a == 0 { [0, 0, 0, 255] } else { [r, g, b, a] };
            let end = [other, other, other, 255];
            Gradient::linear(0.0, Color(start), Color(end))
        }
    };
    gradient.kind = match gradient.kind {
        GradientKind::Linear { .. } => GradientKind::Linear { from, to },
        GradientKind::Radial { .. } => GradientKind::Radial {
            center: from,
            radius: from.distance(to),
        },
        GradientKind::Conic { .. } => GradientKind::Conic {
            center: from,
            start_deg: (to - from).atan2().to_degrees(),
        },
    };
    gradient
}

/// What "Select same" compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Same {
    Fill,
    LineColour,
    LineWidth,
    Appearance,
    Font,
}

impl Same {
    /// Whether two layers look alike in this respect. Layers that are not
    /// text never share a font, and layers without a line are alike.
    fn matches(self, a: (LayerKind, &Props), b: (LayerKind, &Props)) -> bool {
        let ((kind_a, a), (kind_b, b)) = (a, b);
        let lined = |p: &Props| p.stroke_width > 0.0 && p.stroke[3] > 0;
        let fill = || {
            kind_a != LayerKind::Image
                && kind_b != LayerKind::Image
                && a.fill == b.fill
                && a.fill_style == b.fill_style
        };
        let colour = || lined(a) == lined(b) && (!lined(a) || a.stroke == b.stroke);
        let width = || {
            lined(a) == lined(b) && (!lined(a) || (a.stroke_width - b.stroke_width).abs() < 0.01)
        };
        match self {
            Same::Fill => fill(),
            Same::LineColour => colour(),
            Same::LineWidth => width(),
            Same::Appearance => {
                fill()
                    && colour()
                    && width()
                    && a.opacity == b.opacity
                    && a.blend == b.blend
                    && a.effects == b.effects
            }
            Same::Font => {
                kind_a == LayerKind::Text
                    && kind_b == LayerKind::Text
                    && a.font_family == b.font_family
            }
        }
    }
}

/// What the polygon and star tools draw next.
#[derive(Clone, Copy, Debug)]
pub struct ShapeSettings {
    pub sides: u32,
    pub points: u32,
    /// Inner radius of a star as a fraction of the outer one.
    pub inner: f32,
    /// Cells of a rectangular grid.
    pub columns: u32,
    pub rows: u32,
    /// Circles and dividing lines of a polar grid.
    pub rings: u32,
    pub spokes: u32,
    pub turns: f32,
    /// How much closer a spiral is to its centre after each quarter turn.
    pub decay: f32,
}

impl Default for ShapeSettings {
    fn default() -> Self {
        ShapeSettings {
            sides: 6,
            points: 5,
            inner: 0.5,
            columns: 4,
            rows: 4,
            rings: 4,
            spokes: 8,
            turns: 3.0,
            decay: 0.8,
        }
    }
}

/// How a copy differs from what it was copied from.
struct CopyStep {
    /// How far its middle moved.
    by: (f32, f32),
    degrees: f32,
    /// How much its width and height grew.
    factor: (f32, f32),
}

/// Offset of pasted and duplicated layers, in design units.
const PASTE_OFFSET: f32 = 24.0;

/// What belongs to one document, kept while another one is being worked on.
/// Tools, brushes and the clipboard are the person's, and stay in the `Editor`.
pub struct Shelf {
    seen: Option<FileStamp>,
    doc: Document,
    active: FormatId,
    selection: Vec<LayerId>,
    entered: Option<GroupId>,
    scope: Scope,
    area: Option<Area>,
    last_area: Option<Area>,
    masking: Option<LayerId>,
    clone_from: Option<CloneSource>,
    copied: Option<(Vec<LayerId>, Vec<LayerId>)>,
    reveal: Option<u64>,
    path: Option<PathBuf>,
    name: Option<String>,
    dirty: bool,
    history: History,
    pending: Option<Document>,
    was_dirty: bool,
    blank: bool,
}

/// When a file was last written and how long it is, to tell whether something
/// else has written it since.
type FileStamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<FileStamp> {
    let file = std::fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

/// Names a new design's formats in the language in use.
pub fn name_formats(doc: &mut Document) {
    for format in &mut doc.formats {
        format.name = tr(&format.name).to_string();
    }
}

/// The empty design the app starts from.
pub fn new_design() -> Document {
    let mut doc = Document::new_social();
    name_formats(&mut doc);
    doc
}

impl Shelf {
    /// A new, untouched design.
    pub fn blank() -> Self {
        let doc = new_design();
        Shelf {
            seen: None,
            active: doc.formats[0].id,
            doc,
            selection: Vec::new(),
            entered: None,
            scope: Scope::All,
            area: None,
            last_area: None,
            masking: None,
            clone_from: None,
            copied: None,
            reveal: None,
            path: None,
            name: None,
            dirty: false,
            history: History::default(),
            pending: None,
            was_dirty: false,
            blank: true,
        }
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn title(&self) -> String {
        title(self.path.as_deref(), self.name.as_deref())
    }
}

/// What a design is called: its file, or else the name it came in with.
fn title(path: Option<&Path>, name: Option<&str>) -> String {
    path.and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| name.map(String::from))
        .unwrap_or_else(|| tr("Untitled").into())
}

pub struct Editor {
    pub doc: Document,
    pub text: TextEngine,
    pub selection: Vec<LayerId>,
    /// The group that clicks reach into; see `selection`.
    pub entered: Option<GroupId>,
    /// The format that was last clicked or edited.
    pub active: FormatId,
    /// The slide of a carousel last clicked, counted from 0.
    pub slide: u32,
    pub scope: Scope,
    pub tool: Tool,
    /// Characters selected while typing on the canvas. Bold, italic, the lines,
    /// fill, font and size then change only those.
    pub text_range: Option<(LayerId, Range<usize>)>,
    pub shape: ShapeSettings,
    /// The selected part of a picture, and how the next one is drawn.
    pub area: Option<Area>,
    /// The part last let go of, for Reselect.
    pub last_area: Option<Area>,
    pub area_shape: AreaShape,
    /// How far from the clicked colour the magic wand reaches, 0 to 255.
    pub tolerance: u8,
    /// The same for Quick select, which wants less: it follows many colours.
    pub quick_tolerance: u8,
    /// Whether the magic wand keeps to what is joined to the click.
    pub contiguous: bool,
    /// How far from the clicked colour Colour range still selects.
    pub fuzziness: f32,
    /// The picture whose mask the brush and eraser paint, instead of the picture.
    pub masking: Option<LayerId>,
    /// The picture whose corners are being dragged, to distort it.
    pub distorting: Option<LayerId>,
    /// Ready-made and saved looks for pictures.
    pub looks: Looks,
    /// The adjustments of a picture, waiting to be pasted onto others.
    pub copied_adjustments: Option<Vec<tandem_core::raster_tools::Step>>,
    /// The panel asked to remove the selected object with the model; the window does it.
    #[cfg(feature = "ai-remove")]
    pub removal_asked: bool,
    pub brush: BrushSettings,
    /// Where the clone stamp and healing brush copy from.
    pub clone_from: Option<CloneSource>,
    /// The layers last copied and their copies, for repeating how one moved.
    copied: Option<(Vec<LayerId>, Vec<LayerId>)>,
    /// An edit whose settings the panel should open, once.
    pub reveal: Option<u64>,
    /// Distance for "offset path", in design units.
    pub offset: f32,
    /// How many shapes "blend" adds.
    pub blend_steps: u32,
    /// How many colours "image trace" keeps.
    pub trace_colors: u8,
    /// Radius for "round corners", in design units.
    pub round: f32,
    /// What "warp" does next: the envelope and its bend from -1 to 1.
    pub warp: (Warp, f32),
    /// Columns, rows and gap for "repeat in a grid".
    pub repeat_grid: (u32, u32, f32),
    /// Copies and radius for "repeat around a circle".
    pub repeat_radial: (u32, f32),
    /// How close to a thin path a click has to be, in format pixels.
    pub reach: f32,
    seen: Option<FileStamp>,
    pub path: Option<PathBuf>,
    /// What an unsaved design is called, such as the file it was imported from.
    pub name: Option<String>,
    pub dirty: bool,
    /// Started as a new design, which opening another may take the place of.
    pub blank: bool,
    /// Changes whenever the document does, to know when to draw again.
    pub revision: u64,
    pub status: Option<(String, Instant)>,
    /// Set by undo and redo: the canvas brings these layers of the active
    /// format into view, or its board when there are none.
    pub bring: Option<Vec<LayerId>>,
    /// The layers last made while editing one format, and which format.
    new_layers: Option<(FormatId, Vec<LayerId>)>,
    /// Goes up when another document replaces this one.
    pub generation: u64,
    history: History,
    /// The document before the edit that is in progress.
    pending: Option<Document>,
    /// Whether there was unsaved work before that edit.
    was_dirty: bool,
    clipboard: Option<Clip>,
    /// What Copy style took: the kind of layer and how it looked.
    style: Option<(LayerKind, Box<Props>)>,
}

impl Editor {
    pub fn new(doc: Document, text: TextEngine) -> Self {
        let active = doc.formats[0].id;
        Editor {
            slide: 0,
            doc,
            text,
            selection: Vec::new(),
            entered: None,
            active,
            scope: Scope::All,
            text_range: None,
            tool: Tool::Move,
            shape: ShapeSettings::default(),
            area: None,
            last_area: None,
            area_shape: AreaShape::default(),
            tolerance: 32,
            quick_tolerance: 16,
            contiguous: true,
            fuzziness: 40.0,
            masking: None,
            distorting: None,
            looks: Looks::default(),
            copied_adjustments: None,
            #[cfg(feature = "ai-remove")]
            removal_asked: false,
            brush: BrushSettings::default(),
            clone_from: None,
            copied: None,
            reveal: None,
            offset: 20.0,
            blend_steps: 5,
            trace_colors: 6,
            round: 24.0,
            warp: (Warp::Arc, 0.3),
            repeat_grid: (3, 3, 24.0),
            repeat_radial: (8, 200.0),
            reach: 6.0,
            seen: None,
            path: None,
            name: None,
            dirty: false,
            blank: false,
            revision: 1,
            status: None,
            bring: None,
            new_layers: None,
            generation: 0,
            history: History::default(),
            pending: None,
            was_dirty: false,
            clipboard: None,
            style: None,
        }
    }

    pub fn say(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.status = Some((tr(&message).to_string(), Instant::now()));
    }

    // ----- history -------------------------------------------------------

    /// Applies an edit. Edits until the next `commit` undo as one step.
    pub fn change<R>(&mut self, edit: impl FnOnce(&mut Document, &mut TextEngine) -> R) -> R {
        if self.pending.is_none() {
            self.was_dirty = self.dirty;
            self.pending = Some(self.doc.clone());
        }
        let result = edit(&mut self.doc, &mut self.text);
        self.touched();
        result
    }

    pub fn target(&self) -> Target {
        Target {
            format: self.active,
            scope: self.scope,
        }
    }

    /// Runs a command as part of the edit in progress.
    pub fn run(&mut self, command: Command) -> Vec<u64> {
        let target = self.target();
        let adds = adds_layers(&command);
        match self.change(|doc, _| command.apply(doc, target)) {
            Ok(created) => {
                if adds {
                    self.note_new_layers(target, &created);
                }
                created
            }
            Err(error) => {
                self.say(error);
                Vec::new()
            }
        }
    }

    /// Keeps the design as it is under a name. Not an undo step: undo never
    /// takes a saved version away.
    pub fn save_version(&mut self, name: &str, saved_at: u64) {
        self.commit();
        if self.doc.save_version(name, saved_at) {
            self.touched();
        }
    }

    pub fn delete_version(&mut self, index: usize) {
        self.commit();
        if index < self.doc.versions.len() {
            self.doc.versions.remove(index);
            self.touched();
        }
    }

    /// Puts a saved version back, as one undo step.
    pub fn restore_version(&mut self, index: usize) -> bool {
        self.commit();
        let before = self.doc.clone();
        let Some(version) = self.doc.versions.get(index) else {
            return false;
        };
        let name = trf!("Restore version {name}", name = version.name);
        if !self.doc.restore_version(index) {
            return false;
        }
        self.history.push_named(before, name);
        self.touched();
        self.validate();
        true
    }

    /// Runs commands as a finished undo step of their own.
    pub fn run_step(&mut self, commands: impl IntoIterator<Item = Command>) -> Vec<u64> {
        self.commit();
        let target = self.target();
        let batch: Vec<_> = commands.into_iter().map(|c| (target, c)).collect();
        match self.apply_batch(&batch) {
            Ok(created) => created,
            Err(error) => {
                self.say(error);
                Vec::new()
            }
        }
    }

    /// The entry point for clients other than the widgets, such as AI tools:
    /// all commands apply, as one undo step, or none do.
    pub fn apply_batch(&mut self, batch: &[(Target, Command)]) -> Result<Vec<u64>, String> {
        self.commit();
        let before = self.doc.clone();
        let created = command::apply_all(&mut self.doc, batch)?;
        if !batch.is_empty() {
            self.history.push(before);
            self.touched();
            self.validate();
        }
        let adds = batch.iter().find(|(_, command)| adds_layers(command));
        if let Some(&(target, _)) = adds {
            self.note_new_layers(target, &created);
        }
        Ok(created)
    }

    /// Changes the document as part of the last step, so that one undo takes
    /// back both.
    pub fn amend(&mut self, change: impl FnOnce(&mut Document, &mut TextEngine)) {
        change(&mut self.doc, &mut self.text);
        self.touched();
        self.validate();
    }

    /// Swaps in another document's content as one step that can be undone.
    pub fn replace_in_one_step(&mut self, doc: Document) {
        self.commit();
        self.history.push(std::mem::replace(&mut self.doc, doc));
        self.touched();
        self.validate();
    }

    /// Replaces the document as part of the edit in progress.
    pub fn replace(&mut self, doc: Document) {
        if self.pending.is_none() {
            self.was_dirty = self.dirty;
            self.pending = Some(std::mem::replace(&mut self.doc, doc));
        } else {
            self.doc = doc;
        }
        self.touched();
    }

    pub fn commit(&mut self) {
        if let Some(before) = self.pending.take() {
            // Setting what was already there, such as typing a colour's own
            // code, is no step: undoing it would seem to do nothing, and it
            // would throw away what could be redone.
            if before == self.doc {
                self.dirty = self.was_dirty;
            } else {
                self.history.push(before);
            }
        }
    }

    /// Drops the edit in progress, as if it had never started.
    pub fn cancel(&mut self) {
        if let Some(before) = self.pending.take() {
            self.doc = before;
            self.dirty = self.was_dirty;
            self.revision += 1;
        }
    }

    /// Puts selected members of an auto layout back in line after a drag, as
    /// part of the drag.
    pub(crate) fn settle_auto_layout(&mut self) {
        let stacked = |id: &LayerId| {
            let path = self.doc.group_path(*id);
            path.iter()
                .any(|&g| self.doc.group(g).is_some_and(|g| g.auto.is_some()))
        };
        if self.selection.iter().any(stacked)
            && let Some(before) = &self.pending
        {
            self.doc.settle_auto_layout(before, &self.selection);
            self.touched();
        }
    }

    fn touched(&mut self) {
        // Commands do this themselves; this is for whatever else moves things.
        tandem_core::textwrap::refresh(&mut self.doc);
        self.dirty = true;
        self.revision += 1;
    }

    /// Drops selected layers and formats that no longer exist.
    pub fn validate(&mut self) {
        self.selection.retain(|id| self.doc.layer(*id).is_some());
        if self.doc.format(self.active).is_none() {
            self.active = self.doc.formats[0].id;
        }
    }

    pub fn undo(&mut self) {
        self.travel(History::undo);
    }

    pub fn redo(&mut self) {
        self.travel(History::redo);
    }

    /// Goes through the history and shows what changed on the way.
    fn travel(&mut self, go: impl FnOnce(&mut History, &mut Document) -> bool) {
        self.commit();
        let before = self.doc.clone();
        if go(&mut self.history, &mut self.doc) {
            self.touched();
            self.validate();
            self.show_what_changed(&before);
        }
    }

    /// A step that stayed in one format is shown there, and the layers it
    /// changed are selected, so that nothing is undone out of sight.
    fn show_what_changed(&mut self, before: &Document) {
        let after = &self.doc;
        let mut own = (after.formats.iter()).filter(|f| before.format(f.id) != Some(*f));
        let format = match (own.next(), own.next()) {
            (Some(one), None) => Some(one.id),
            (None, _) => steps::reach(before, after).or_else(|| lived_in(before, after)),
            _ => None,
        };
        let changed: Vec<LayerId> = (after.layers.iter())
            .filter(|l| before.layer(l.id) != Some(*l))
            .map(|l| l.id)
            .collect();
        // Where a format itself changed, or every layer at once, selecting
        // them all would show nothing.
        let picked = before.formats == after.formats
            && (changed.len() == 1 || changed.len() < after.layers.len());
        if let Some(&first) = changed.first()
            && picked
        {
            let path = after.group_path(first);
            let whole = path.first().is_none_or(|&group| {
                let members = after.group_members(group);
                members.iter().all(|id| changed.contains(id))
            });
            self.entered = path.last().copied().filter(|_| !whole);
            self.selection = changed;
        }
        if let Some(format) = format {
            self.active = format;
        }
        self.bring = Some(if picked {
            self.selection.clone()
        } else {
            Vec::new()
        });
    }

    /// The steps in the undo history, oldest first, each with the one format it
    /// stayed in, if it did. Step 0 is where it begins.
    pub fn history_steps(&self) -> Vec<(String, Option<FormatId>)> {
        let current = self.pending.as_ref().unwrap_or(&self.doc);
        let states: Vec<_> = self.history.states(current).collect();
        let named = states
            .windows(2)
            .zip(self.history.names())
            .map(|(w, name)| {
                let only = steps::reach(w[0], w[1]).or_else(|| lived_in(w[0], w[1]));
                let what = name.map_or_else(|| steps::describe(w[0], w[1]), String::from);
                (what, only)
            });
        std::iter::once((tr("Start").into(), None))
            .chain(named)
            .collect()
    }

    /// The step the document is at.
    pub fn history_position(&self) -> usize {
        self.history.position()
    }

    /// Changes whenever `history_steps` may.
    pub fn history_version(&self) -> (u64, u64) {
        (self.generation, self.history.version())
    }

    pub fn go_to_step(&mut self, step: usize) {
        self.commit();
        if step != self.history.position() {
            self.travel(|history, doc| history.go_to(doc, step));
        }
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_some() || self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    // ----- queries -------------------------------------------------------

    pub fn rect(&mut self, id: LayerId, format: FormatId) -> Option<Rect> {
        let layer = self.doc.layer(id)?;
        layer_rect(&mut self.text, layer, format)
    }

    /// Topmost visible, unlocked layer under a point of a format. A paint layer is
    /// only there where something was painted on it.
    pub fn hit(&mut self, format: FormatId, x: f32, y: f32) -> Option<LayerId> {
        self.topmost(format, x, y, true)
    }

    /// [`Self::hit`] with paint layers taken whole, for the tools that paint on them.
    pub fn hit_to_paint(&mut self, format: FormatId, x: f32, y: f32) -> Option<LayerId> {
        self.topmost(format, x, y, false)
    }

    /// Every layer shown at a point of a format, topmost first: locked ones
    /// too, so that they can be chosen by name.
    pub fn layers_under(&mut self, format: FormatId, x: f32, y: f32) -> Vec<LayerId> {
        let mut found = Vec::new();
        for index in (0..self.doc.layers.len()).rev() {
            if self.shows_at(index, format, x, y, true) {
                found.push(self.doc.layers[index].id);
            }
        }
        found
    }

    fn topmost(
        &mut self,
        format: FormatId,
        x: f32,
        y: f32,
        through_unpainted: bool,
    ) -> Option<LayerId> {
        for index in (0..self.doc.layers.len()).rev() {
            if !self.doc.layers[index].locked
                && self.shows_at(index, format, x, y, through_unpainted)
            {
                return Some(self.doc.layers[index].id);
            }
        }
        None
    }

    /// Whether the layer at `index` can be seen and clicked at a point.
    fn shows_at(
        &mut self,
        index: usize,
        format: FormatId,
        x: f32,
        y: f32,
        through_unpainted: bool,
    ) -> bool {
        let layer = &self.doc.layers[index];
        // An adjustment layer has nothing to click on: it is picked in the list.
        if !layer.props(format).visible
            || layer.kind == LayerKind::Adjustment
            || !covers(layer, format, &mut self.text, self.reach, x, y)
        {
            return false;
        }
        // A clipped layer is only there where its mask is.
        if let Some(base) = self.doc.clip_base(index) {
            let base = &self.doc.layers[base];
            if !base.props(format).visible
                || !covers(base, format, &mut self.text, self.reach, x, y)
            {
                return false;
            }
        }
        !through_unpainted || !unpainted(&self.doc, layer, format, &mut self.text, x, y)
    }

    /// The selected text layer and shape, if text can be put on that shape.
    pub fn text_and_path(&self) -> Option<(LayerId, LayerId)> {
        let [a, b] = self.selection[..] else {
            return None;
        };
        let kind = |id| self.doc.layer(id).map(|l| l.kind);
        let shape = |k| {
            matches!(
                k,
                Some(LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path)
            )
        };
        match (kind(a), kind(b)) {
            (Some(LayerKind::Text), k) if shape(k) => Some((a, b)),
            (k, Some(LayerKind::Text)) if shape(k) => Some((b, a)),
            _ => None,
        }
    }

    pub fn put_text_on_path(&mut self) {
        let Some((text, path)) = self.text_and_path() else {
            self.say("Select one text layer and one shape or path.");
            return;
        };
        self.run_step([Command::TextOnPath { text, path }]);
        if self.doc.layer(path).is_none() {
            self.selection = vec![text];
            self.note_shared_only("Text on a path");
        }
    }

    /// Which are the selected texts on a path.
    pub(crate) fn on_a_path(&self) -> Vec<LayerId> {
        let format = self.active;
        let found = |id: &&LayerId| {
            let layer = self.doc.layer(**id);
            layer.is_some_and(|l| l.props(format).is_on_path())
        };
        self.selection.iter().filter(found).copied().collect()
    }

    pub fn release_text_from_path(&mut self) {
        let commands: Vec<Command> = self
            .on_a_path()
            .into_iter()
            .map(|id| Command::ReleaseTextPath { id })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    pub fn put_text_in_shape(&mut self) {
        let Some((text, shape)) = self.text_and_path() else {
            self.say("Select one text layer and one shape or closed path.");
            return;
        };
        self.run_step([Command::TextInShape { text, shape }]);
        if self.doc.layer(shape).is_none() {
            self.selection = vec![text];
            self.note_shared_only("Text in a shape");
        }
    }

    /// Which are the selected texts inside a shape.
    pub(crate) fn in_a_shape(&self) -> Vec<LayerId> {
        let format = self.active;
        let found = |id: &&LayerId| {
            let layer = self.doc.layer(**id);
            layer.is_some_and(|l| l.props(format).is_in_area())
        };
        self.selection.iter().filter(found).copied().collect()
    }

    pub fn release_text_from_shape(&mut self) {
        let commands: Vec<Command> = self
            .in_a_shape()
            .into_iter()
            .map(|id| Command::ReleaseTextInShape { id })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    /// Whether some words of a text in a shape are hidden in one format.
    pub(crate) fn text_overflows(&mut self, id: LayerId, format: FormatId) -> bool {
        let Some(layer) = self.doc.layer(id) else {
            return false;
        };
        let Some(p) = layer.placements.get(&format) else {
            return false;
        };
        let props = layer.props(format);
        let size = props.font_size * p.scale;
        self.text.overflows(&props, size, p.rect.w)
    }

    /// The colour showing at a point of a format, photos included.
    pub(crate) fn color_at(&mut self, format: FormatId, x: f32, y: f32) -> Option<Rgba> {
        let mut pixel = tiny_skia::Pixmap::new(1, 1)?;
        let view = tiny_skia::Transform::from_translate(-x.floor(), -y.floor());
        tandem_core::render::render(&self.doc, format, &mut self.text, &mut pixel.as_mut(), view);
        let c = pixel.pixel(0, 0)?.demultiply();
        Some([c.red(), c.green(), c.blue(), 255])
    }

    /// Alt+click with the Brush: paints from now on with the colour at a point of
    /// `format`.
    pub fn pick_paint(&mut self, format: FormatId, x: f32, y: f32) {
        let Some([r, g, b, _]) = self.color_at(format, x, y) else {
            return;
        };
        self.brush.color = [r, g, b];
    }

    /// The eyedropper: paints the selection with the colour at a point of
    /// `format`, or with `style` copies the whole look of the layer there.
    pub fn eyedrop(&mut self, format: FormatId, x: f32, y: f32, style: bool) {
        if self.selection.is_empty() {
            self.say("Select what to paint first, then click a colour.");
            return;
        }
        let source = if style {
            let Some(id) = self.hit(format, x, y) else {
                self.say("There is no layer there to copy the style from.");
                return;
            };
            // A photo has no style to give, only its colours.
            self.doc
                .layer(id)
                .filter(|l| l.kind != LayerKind::Image)
                .map(|l| (id, l.kind, l.props(format)))
        } else {
            None
        };
        let color = self.color_at(format, x, y);

        let mut commands = Vec::new();
        for &id in &self.selection {
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            if layer.locked || layer.kind == LayerKind::Image {
                continue;
            }
            if let Some((from, kind, look)) = &source {
                if *from == id {
                    continue;
                }
                commands.extend(
                    style_of(*kind, look, layer.kind).map(|value| Command::Set { id, value }),
                );
            } else if let Some(color) = color {
                let mut set = |value| commands.push(Command::Set { id, value });
                let props = layer.props(self.active);
                // Something drawn only as a line takes the colour there.
                if !props.has_fill() && props.stroke_width > 0.0 {
                    set(Value::Stroke(color));
                } else {
                    set(Value::Fill(color));
                    set(Value::FillStyle(FillStyle::Solid));
                }
            }
        }
        if commands.is_empty() {
            self.say("Nothing selected can take a colour.");
            return;
        }
        self.run_step(commands);
    }

    /// Figma's and Canva's Copy style: remembers how the selected layer
    /// looks, to give to others, in this design or another.
    pub fn copy_style(&mut self) {
        let look = (self.selection.iter())
            .filter_map(|&id| self.doc.layer(id))
            // A photo has no style to give.
            .find(|l| l.kind != LayerKind::Image)
            .map(|l| (l.kind, Box::new(l.props(self.active))));
        if look.is_some() {
            self.style = look;
            self.say("Style copied.");
        } else {
            self.say("Select a shape or a text to copy its style.");
        }
    }

    pub fn has_style(&self) -> bool {
        self.style.is_some()
    }

    pub fn paste_style(&mut self) {
        let Some((kind, look)) = self.style.clone() else {
            self.say("Copy a style first.");
            return;
        };
        let commands: Vec<_> = (self.unlocked_selection().into_iter())
            .filter_map(|id| self.doc.layer(id))
            .filter(|l| l.kind != LayerKind::Image)
            .flat_map(|l| {
                let id = l.id;
                style_of(kind, &look, l.kind).map(move |value| Command::Set { id, value })
            })
            .collect();
        if commands.is_empty() {
            self.say("Nothing selected can take a style.");
            return;
        }
        self.run_step(commands);
    }

    /// The colours the design already uses, most used first.
    pub fn design_colors(&self) -> Vec<Rgba> {
        let mut used: Vec<(Rgba, usize)> = Vec::new();
        let mut add = |c: Rgba| {
            if c[3] == 0 {
                return;
            }
            let solid = [c[0], c[1], c[2], 255];
            match used.iter_mut().find(|u| u.0 == solid) {
                Some(u) => u.1 += 1,
                None => used.push((solid, 1)),
            }
        };
        for format in &self.doc.formats {
            add(self.doc.background_of(format.id));
        }
        for layer in &self.doc.layers {
            for &format in layer.placements.keys() {
                let props = layer.props(format);
                if layer.kind != LayerKind::Image {
                    match &props.fill_style {
                        FillStyle::Solid => add(props.fill),
                        FillStyle::Gradient(g) => g.stops.iter().for_each(|s| add(s.color.0)),
                        FillStyle::Freeform(f) => f.points.iter().for_each(|p| add(p.color.0)),
                        FillStyle::Pattern(_) => {}
                    }
                }
                if props.stroke_width > 0.0 {
                    add(props.stroke);
                }
                props.appearance.iter().for_each(|e| add(e.color));
            }
        }
        used.sort_by_key(|u| std::cmp::Reverse(u.1));
        used.into_iter().take(16).map(|u| u.0).collect()
    }

    /// Gives the line of each selected layer this colour, adding a line to
    /// layers that have none.
    pub fn set_line_color(&mut self, color: Rgba) {
        let format = self.active;
        for id in self.selection.clone() {
            let Some(width) = self.doc.layer(id).map(|l| l.props(format).stroke_width) else {
                continue;
            };
            self.run(Command::Set {
                id,
                value: Value::Stroke(color),
            });
            if width <= 0.0 {
                self.run(Command::Set {
                    id,
                    value: Value::StrokeWidth(4.0),
                });
            }
        }
    }

    /// Swaps the fill and line colours of the selection. Photos and gradient
    /// fills are left alone.
    pub fn swap_fill_and_line(&mut self) {
        let format = self.active;
        let mut commands = Vec::new();
        for &id in &self.selection {
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            let props = layer.props(format);
            if layer.locked
                || layer.kind == LayerKind::Image
                || props.fill_style != FillStyle::Solid
            {
                continue;
            }
            let [r, g, b, _] = props.stroke;
            // A line of no width is no line: it swaps in as "no fill".
            let fill = if props.stroke_width > 0.0 {
                props.stroke
            } else {
                [r, g, b, 0]
            };
            let width = match (props.fill[3] > 0, props.stroke_width > 0.0) {
                (false, _) => 0.0,
                (true, true) => props.stroke_width,
                (true, false) => 4.0,
            };
            for value in [
                Value::Fill(fill),
                Value::Stroke(props.fill),
                Value::StrokeWidth(width),
            ] {
                commands.push(Command::Set { id, value });
            }
        }
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    /// D: white shapes with a black line and black text, as Illustrator resets
    /// them; with a brush in hand, black paint, as in Photoshop.
    pub fn default_colors(&mut self) {
        const BLACK: Rgba = [0, 0, 0, 255];
        match self.tool {
            Tool::Brush => return self.brush.color = [0; 3],
            Tool::BlobBrush => return self.brush.blob = [0; 3],
            _ => {}
        }
        let mut commands = Vec::new();
        for &id in &self.selection {
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            let (fill, width) = match layer.kind {
                LayerKind::Image | LayerKind::Adjustment => continue,
                LayerKind::Text => (BLACK, 0.0),
                _ => ([255; 4], 4.0),
            };
            if layer.locked {
                continue;
            }
            for value in [
                Value::FillStyle(FillStyle::Solid),
                Value::Fill(fill),
                Value::Stroke(BLACK),
                Value::StrokeWidth(width),
            ] {
                commands.push(Command::Set { id, value });
            }
        }
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    /// Clips the selection (see `Command::SetClipped`) or releases it.
    pub fn set_clipped(&mut self, clipped: bool) {
        let ids = self.selection.clone();
        if ids.is_empty() {
            return;
        }
        self.note_shared_only("A clipping mask");
        self.run_step([Command::SetClipped { ids, clipped }]);
    }

    /// Makes a clipping mask, or releases it if the selection is one already.
    pub fn toggle_clipped(&mut self) {
        let in_a_mask = self.selection.iter().any(|id| {
            self.doc
                .layer_index(*id)
                .is_some_and(|i| self.doc.layers[i].clipped)
        });
        self.set_clipped(!in_a_mask);
    }

    /// Degrees the layer is turned by in a format.
    pub fn rotation(&self, id: LayerId, format: FormatId) -> f32 {
        self.doc
            .layer(id)
            .and_then(|l| l.placements.get(&format))
            .map_or(0.0, |p| p.rotation)
    }

    /// The upright box around a layer as it shows, turned or not.
    pub fn bounds(&mut self, id: LayerId, format: FormatId) -> Option<Rect> {
        let degrees = self.rotation(id, format);
        self.rect(id, format).map(|r| r.turned_bounds(degrees))
    }

    /// Bounding box of the selection in a format.
    pub fn selection_bounds(&mut self, format: FormatId) -> Option<Rect> {
        let ids = self.selection.clone();
        ids.into_iter()
            .filter_map(|id| self.bounds(id, format))
            .reduce(|a, b| a.union(&b))
    }

    pub fn format_name(&self, id: FormatId) -> String {
        self.doc
            .format(id)
            .map(|f| f.name.clone())
            .unwrap_or_default()
    }

    // ----- layer commands -------------------------------------------------

    /// Adds a layer drawn in the active format. In "This format" scope it is
    /// hidden everywhere else.
    pub fn add_layer(&mut self, kind: LayerKind, rect: Rect, props: Props) -> Option<LayerId> {
        let id = self
            .run_step([Command::AddLayer {
                kind,
                rect,
                props: Box::new(props),
                name: None,
            }])
            .first()
            .copied()?;
        self.selection = vec![id];
        Some(id)
    }

    /// The geometry of a path layer as placed in a format, in its pixels.
    pub fn placed_path(&self, id: LayerId, format: FormatId) -> Option<vector_tools::Path> {
        let layer = self.doc.layer(id)?;
        let props = layer.props(format);
        let unit = match layer.kind {
            LayerKind::Path => props.outline?,
            // Words on a path: the path is theirs to edit.
            LayerKind::Text if !props.on_path.path.subpaths.is_empty() => props.on_path.path,
            _ => return None,
        };
        let rect = layer.placements.get(&format)?.rect;
        Some(outline::place(&unit, rect))
    }

    /// The shape a text flows in, where it shows in one format.
    pub fn area_outline(&self, id: LayerId, format: FormatId) -> Option<vector_tools::Path> {
        let layer = self.doc.layer(id)?;
        let props = layer.props(format);
        if !props.is_in_area() {
            return None;
        }
        let rect = layer.placements.get(&format)?.rect;
        let path = outline::place(&props.area.path, rect);
        Some(self.turned_path(id, format, path, 1.0))
    }

    /// `placed_path`, turned the way the layer shows.
    pub fn shown_path(&self, id: LayerId, format: FormatId) -> Option<vector_tools::Path> {
        let path = self.placed_path(id, format)?;
        Some(self.turned_path(id, format, path, 1.0))
    }

    /// A path edited where it shows, back in the upright frame it is stored in.
    pub fn upright_path(
        &self,
        id: LayerId,
        format: FormatId,
        path: vector_tools::Path,
    ) -> vector_tools::Path {
        self.turned_path(id, format, path, -1.0)
    }

    fn turned_path(
        &self,
        id: LayerId,
        format: FormatId,
        path: vector_tools::Path,
        direction: f32,
    ) -> vector_tools::Path {
        let degrees = self.rotation(id, format) * direction;
        let Some(layer) = self.doc.layer(id) else {
            return path;
        };
        match layer.placements.get(&format) {
            Some(p) if degrees != 0.0 => {
                let (x, y) = p.rect.center();
                path.transformed(vector_tools::Affine::rotate_about(
                    f64::from(degrees).to_radians(),
                    Point::new(f64::from(x), f64::from(y)),
                ))
            }
            _ => path,
        }
    }

    /// Adds a path drawn in the pixels of the active format.
    pub fn add_path(&mut self, path: &vector_tools::Path, props: Props) -> Option<LayerId> {
        let (unit, rect) = outline::split(path)?;
        let props = Props {
            outline: Some(unit),
            ..props
        };
        self.add_layer(LayerKind::Path, rect, props)
    }

    /// Turns the selected rectangles, ellipses and text into editable paths.
    pub fn convert_selected_to_path(&mut self) {
        let shapes: Vec<_> = self
            .selection
            .iter()
            .copied()
            .filter(|id| {
                self.doc.layer(*id).is_some_and(|l| {
                    !l.locked
                        && matches!(
                            l.kind,
                            LayerKind::Rect | LayerKind::Ellipse | LayerKind::Text
                        )
                })
            })
            .map(|id| Command::ConvertToPath { id })
            .collect();
        if shapes.is_empty() {
            self.say("Only shapes and text can become paths.");
            return;
        }
        let words = self.has_text_selected();
        self.run_step(shapes);
        if words {
            self.say("The text is now shapes, in every format. Undo to edit the words.");
        }
    }

    pub fn has_text_selected(&self) -> bool {
        self.selection.iter().any(|id| {
            self.doc
                .layer(*id)
                .is_some_and(|l| l.kind == LayerKind::Text)
        })
    }

    /// Whether the selection is something the pathfinder accepts.
    pub fn can_combine(&self) -> bool {
        self.selection.len() > 1
            && self.selection.iter().all(|id| {
                self.doc.layer(*id).is_some_and(|l| {
                    !l.locked && !matches!(l.kind, LayerKind::Text | LayerKind::Image)
                })
            })
    }

    pub fn combine_selected(&mut self, op: BooleanOp) {
        let ids = self.selection.clone();
        let made = self.run_step([Command::Combine { ids, op }]);
        if !made.is_empty() {
            self.selection = made;
            self.note_shared_only("Combining shapes");
        }
    }

    /// Offsets, outlines, simplifies or distorts the selected shapes, as one
    /// undo step. The results become the selection.
    pub fn reshape_selected(&mut self, op: PathOp) {
        // Text stays text: a warp bends it live and other operations skip it.
        let mut commands = Vec::new();
        for id in self.unlocked_selection() {
            match self.doc.layer(id).map(|l| l.kind) {
                None | Some(LayerKind::Image) => {}
                Some(LayerKind::Text) => {
                    if let PathOp::Warp { shape, bend } = op {
                        let value = Value::Warp(WarpStyle { shape, bend });
                        commands.push(Command::Set { id, value });
                    }
                }
                Some(_) => commands.push(Command::Reshape { id, op }),
            }
        }
        if commands.is_empty() {
            self.say("Select a shape or path first.");
            return;
        }
        let made = self.run_step(commands);
        if !made.is_empty() {
            self.selection = made;
        }
    }

    /// The selected shapes and paths that an effect can change.
    pub fn reshapable_selection(&self) -> Vec<LayerId> {
        let mut ids = self.unlocked_selection();
        ids.retain(|id| {
            let kind = self.doc.layer(*id).map(|l| l.kind);
            !matches!(
                kind,
                None | Some(LayerKind::Text | LayerKind::Image | LayerKind::Adjustment)
            )
        });
        ids
    }

    /// Reshapes layers without finishing the undo step, replacing the preview
    /// before it. `commit` keeps the result and `cancel` drops it.
    pub fn preview_reshape(&mut self, ids: &[LayerId], op: PathOp) {
        self.cancel();
        for &id in ids {
            self.run(Command::Reshape { id, op });
        }
    }

    /// The two selected shapes, bottom first, if a blend can join them.
    pub fn blend_ends(&self) -> Option<(LayerId, LayerId)> {
        if self.selection.len() != 2 || !self.can_combine() {
            return None;
        }
        let mut ends = self
            .doc
            .layers
            .iter()
            .map(|l| l.id)
            .filter(|id| self.selection.contains(id));
        Some((ends.next()?, ends.next()?))
    }

    /// Joins the ends of the selected paths, or closes a single open one.
    pub fn join_selected(&mut self) {
        let ids = self.unlocked_selection();
        if ids.is_empty() {
            self.say("Select the paths to join.");
            return;
        }
        let made = self.run_step([Command::Join { ids }]);
        if !made.is_empty() {
            self.selection = made;
        }
    }

    /// Bends the rest of the selection to fill the shape on top of it.
    pub fn fit_into_top_shape(&mut self) {
        let mut ids: Vec<LayerId> = self
            .doc
            .layers
            .iter()
            .map(|l| l.id)
            .filter(|id| self.selection.contains(id))
            .collect();
        let Some(shape) = ids.pop().filter(|_| !ids.is_empty()) else {
            self.say("Select what to fit, and a shape above it.");
            return;
        };
        let made = self.run_step([Command::FitIntoShape { ids, shape }]);
        if !made.is_empty() {
            self.selection = made;
        }
    }

    pub fn make_compound(&mut self) {
        let ids = self.unlocked_selection();
        let made = self.run_step([Command::CompoundPath { ids }]);
        if !made.is_empty() {
            self.selection = made;
            self.note_shared_only("A compound path");
        }
    }

    /// Releases every selected compound path into its pieces.
    /// Which selected layers are made of several outlines.
    pub(crate) fn compound(&self) -> Vec<LayerId> {
        let mut ids = self.unlocked_selection();
        ids.retain(|&id| {
            let path = self.doc.outline_in(id, self.active);
            path.is_some_and(|p| p.subpaths.len() > 1)
        });
        ids
    }

    pub fn release_compound(&mut self) {
        let commands: Vec<Command> = self
            .compound()
            .into_iter()
            .map(|id| Command::ReleaseCompoundPath { id })
            .collect();
        if commands.is_empty() {
            self.say("Select a compound path first.");
            return;
        }
        let made = self.run_step(commands);
        if !made.is_empty() {
            self.selection = made;
        }
    }

    pub fn blend_selected(&mut self) {
        let Some((from, to)) = self.blend_ends() else {
            self.say("Select two shapes or paths to blend.");
            return;
        };
        let steps = self.blend_steps;
        let made = self.run_step([Command::Blend { from, to, steps }]);
        if !made.is_empty() {
            self.selection = made;
        }
    }

    /// Repeats the selection; the originals and the copies end up selected.
    pub fn repeat_selected(&mut self, pattern: Pattern) {
        if self.selection.is_empty() {
            self.say("Select something to repeat.");
            return;
        }
        let ids = self.selection.clone();
        let made = self.run_step([Command::Repeat { ids, pattern }]);
        self.selection.extend(made);
    }

    /// Image Trace on the selected pictures, as one undo step. The traced
    /// shapes become the selection.
    pub fn trace_selected(&mut self, trace: Trace) {
        let commands: Vec<Command> = self
            .selected_images()
            .into_iter()
            .map(|(id, ..)| Command::TraceImage { id, trace })
            .collect();
        if commands.is_empty() {
            self.say(tr("Select a picture first."));
            return;
        }
        let made = self.run_step(commands);
        if !made.is_empty() {
            self.say(match made.len() {
                1 => tr("Traced into 1 shape. The picture is hidden under it.").to_string(),
                made => trf!(
                    "Traced into {made} shapes. The picture is hidden under them.",
                    made
                ),
            });
            self.selection = made;
        }
    }

    /// The eraser on shapes: the selected ones, or with nothing selected every
    /// shape of the active format that the stroke reaches.
    pub fn erase_shapes(&mut self, points: Vec<(f32, f32)>) {
        let ids = if self.selection.is_empty() {
            self.doc.layers.iter().map(|l| l.id).collect()
        } else {
            self.reshapable_selection()
        };
        let width = self.brush.size;
        self.run_step([Command::Erase { ids, points, width }]);
        self.selection.retain(|id| self.doc.layer(*id).is_some());
    }

    /// The Blob Brush, in its own colour. It joins shapes of that colour that
    /// it touches: among the selected ones, or with nothing selected any.
    pub fn blob(&mut self, points: Vec<(f32, f32)>) {
        let selected = !self.selection.is_empty();
        let ids = if selected {
            self.reshapable_selection()
        } else {
            self.doc.layers.iter().map(|l| l.id).collect()
        };
        let [r, g, b] = self.brush.blob;
        let made = self.run_step([Command::Blob {
            ids,
            points,
            width: self.brush.size,
            color: [r, g, b, 255],
        }]);
        // With nothing selected it stays so, for the next stroke to join any. A
        // selection the paint did not merge with is let go, so that the next
        // fill or Delete cannot hit it by surprise.
        if made.iter().any(|id| self.selection.contains(id)) {
            self.selection.retain(|id| self.doc.layer(*id).is_some());
        } else if !made.is_empty() {
            self.selection.clear();
        }
    }

    /// Shape Builder on the selected shapes, along a drag over the active
    /// format. The shapes stay selected, ready for the next drag.
    pub fn shape_build(&mut self, points: Vec<(f32, f32)>, erase: bool) {
        let mut ids = self.reshapable_selection();
        let made = self.run_step([Command::ShapeBuild {
            ids: ids.clone(),
            points,
            erase,
        }]);
        ids.retain(|id| self.doc.layer(*id).is_some());
        ids.extend(made);
        self.selection = ids;
    }

    /// Cuts the selected shapes along `blade`, or with nothing selected every
    /// shape of the active format that it reaches.
    pub fn knife(&mut self, blade: vector_tools::Path) {
        let format = self.active;
        let Some(reach) = blade.bounds() else {
            return;
        };
        let chosen = if self.selection.is_empty() {
            self.doc.layers.iter().map(|l| l.id).collect()
        } else {
            self.selection.clone()
        };
        let ids: Vec<LayerId> = chosen
            .into_iter()
            .filter(|id| {
                let shape = self.doc.layer(*id).is_some_and(|l| {
                    !l.locked
                        && l.props(format).visible
                        && !matches!(l.kind, LayerKind::Text | LayerKind::Image)
                });
                shape
                    && self
                        .doc
                        .outline_in(*id, format)
                        .and_then(|p| p.bounds())
                        .is_some_and(|b| b.overlaps(reach))
            })
            .collect();
        let added = self.run_step([Command::Knife {
            ids: ids.clone(),
            blade: Box::new(blade),
        }]);
        if !added.is_empty() {
            self.selection = added;
        }
    }

    /// Makes the gaps between the selected layers equal, in every format from
    /// where they sit there; the outer two stay.
    pub fn distribute(&mut self, axis: Axis) {
        let axis = match axis {
            Axis::Horizontal => Spread::Horizontal,
            Axis::Vertical => Spread::Vertical,
        };
        self.run_step([Command::Distribute {
            ids: self.selection.clone(),
            axis,
            within: self.entered,
        }]);
    }

    /// Mirrors the selected paths about their own centres.
    pub fn flip(&mut self, horizontal: bool) {
        // A picture is flipped inside its frame.
        let pictures = self.selected_images().len();
        if pictures > 0 && pictures == self.selection.len() {
            self.image_op(if horizontal {
                ImageOp::FlipHorizontal
            } else {
                ImageOp::FlipVertical
            });
            return;
        }
        let format = self.active;
        let commands: Vec<Command> = self
            .unlocked_selection()
            .into_iter()
            .flat_map(|id| {
                let degrees = self.rotation(id, format);
                let path = self.placed_path(id, format)?;
                let centre = path.bounds()?.center().to_vec2();
                let mirror = if horizontal {
                    Affine::scale_non_uniform(-1.0, 1.0)
                } else {
                    Affine::scale_non_uniform(1.0, -1.0)
                };
                let about = Affine::translate(centre) * mirror * Affine::translate(-centre);
                let mirrored = Command::SetOutline {
                    id,
                    path: Box::new(path.transformed(about)),
                };
                // A mirrored shape leans the other way.
                let turned = (degrees != 0.0).then_some(Command::SetRotation {
                    id,
                    degrees: -degrees,
                });
                Some([Some(mirrored), turned].into_iter().flatten())
            })
            .flatten()
            .collect();
        if commands.is_empty() {
            self.say("Flip works on paths. Use Object > Convert to path first.");
        } else {
            self.run_step(commands);
        }
    }

    /// Puts another picture in the selected image layers.
    pub fn replace_selected_image(&mut self, asset: Asset) {
        let asset = Arc::new(asset);
        let pictures: Vec<_> = self
            .selection
            .iter()
            .copied()
            .filter(|id| {
                self.doc
                    .layer(*id)
                    .is_some_and(|l| !l.locked && l.kind == LayerKind::Image)
            })
            .collect();
        let retouched = pictures.iter().any(|id| {
            let edits = self.doc.layer(*id).map(|l| l.props(self.active).edits);
            edits.is_some_and(|e| e.steps.iter().any(|s| s.tied_to_picture()))
        });
        let commands: Vec<_> = pictures
            .into_iter()
            .map(|id| Command::ReplaceImage {
                id,
                asset: asset.clone(),
            })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
            if retouched {
                self.say(tr(
                    "Retouching made on the old photo was taken out. Adjustments stay.",
                ));
            }
        }
    }

    /// The selected layer, if a picture placed now would go into it: a single
    /// unlocked shape that shows in the active format and, when `at` is given
    /// (pixels of that format), has it inside its box.
    pub fn frame_for(&self, at: Option<(f32, f32)>) -> Option<LayerId> {
        let [id] = self.selection[..] else {
            return None;
        };
        let layer = self.doc.layer(id)?;
        let placed = layer.placements.get(&self.active)?;
        let shape = matches!(
            layer.kind,
            LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path
        );
        if !shape || layer.clipped || layer.locked || !layer.props(self.active).visible {
            return None;
        }
        if let Some((x, y)) = at {
            // The point as the unturned box sees it.
            let r = placed.rect;
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let (sin, cos) = (-placed.rotation).to_radians().sin_cos();
            let (dx, dy) = (x - cx, y - cy);
            let (u, v) = (dx * cos - dy * sin, dx * sin + dy * cos);
            if u.abs() > r.w / 2.0 || v.abs() > r.h / 2.0 {
                return None;
            }
        }
        Some(id)
    }

    /// Places an image inside a shape, which crops it in every format.
    pub fn fill_frame(
        &mut self,
        frame: LayerId,
        name: &str,
        data: Vec<u8>,
    ) -> Result<LayerId, String> {
        let asset = Arc::new(Asset::decode(name, data)?);
        let shape = self.doc.layer(frame).map(|l| l.name.clone());
        let title = Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        self.commit();
        let target = self.target();
        let created = self.change(|doc, _| {
            Command::FillShape {
                id: frame,
                asset,
                name: title,
            }
            .apply(doc, target)
        })?;
        self.commit();
        let id = *created.first().ok_or(tr("The image was not added"))?;
        self.selection = vec![id];
        if let Some(shape) = shape {
            self.say(trf!("Placed inside {shape}. Undo to take it out.", shape));
        }
        Ok(id)
    }

    /// Places an image in the active format, centred on `center` if given.
    pub fn add_image(
        &mut self,
        name: &str,
        data: Vec<u8>,
        center: Option<(f32, f32)>,
    ) -> Result<LayerId, String> {
        self.add_image_sized(name, data, center, None)
    }

    /// Like [`Self::add_image`], for a picture whose own size is not its number
    /// of pixels, such as a drawing painted large to stay sharp.
    pub fn add_image_sized(
        &mut self,
        name: &str,
        data: Vec<u8>,
        center: Option<(f32, f32)>,
        size: Option<(f32, f32)>,
    ) -> Result<LayerId, String> {
        let asset = Asset::decode(name, data)?;
        let (iw, ih) = size.unwrap_or((asset.width() as f32, asset.height() as f32));
        let Some(format) = self.doc.format(self.active) else {
            return Err(tr("No format selected").into());
        };
        let (fw, fh) = format.size();
        let fit = (fw * 0.8 / iw).min(fh * 0.8 / ih).min(1.0);
        let (w, h) = ((iw * fit).round().max(1.0), (ih * fit).round().max(1.0));
        let (cx, cy) = center.unwrap_or((fw / 2.0, fh / 2.0));
        let rect = Rect::new((cx - w / 2.0).round(), (cy - h / 2.0).round(), w, h);
        let title = Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        self.place_picture(asset, rect, title)
    }

    /// The layer whose mask the brush and eraser paint: the only one selected, an
    /// adjustment layer or the picture the mask is being brushed on.
    pub fn painted_mask(&self) -> Option<LayerId> {
        let [id] = self.selection[..] else {
            return None;
        };
        let paints = matches!(self.tool, Tool::Brush | Tool::Eraser);
        let layer = self.doc.layer(id).filter(|_| paints)?;
        let brushed = self.masking == Some(id) && layer.props(self.active).mask.is_some();
        ((layer.kind == LayerKind::Adjustment || brushed) && !layer.locked).then_some(id)
    }

    /// Adds a see-through picture that covers the active format, to paint on.
    pub fn add_paint_layer(&mut self) -> Option<LayerId> {
        match self.new_paint_layer() {
            Ok(id) => Some(id),
            Err(error) => {
                self.say(error);
                None
            }
        }
    }

    fn new_paint_layer(&mut self) -> Result<LayerId, String> {
        let format = self
            .doc
            .format(self.active)
            .ok_or(tr("No format selected"))?;
        let (width, height) = format.size();
        let data = see_through(width.round() as u32, height.round() as u32)?;
        let (before, after) = tr("Paint {number}")
            .split_once("{number}")
            .unwrap_or_default();
        let number = 1
            + (self.doc.layers.iter())
                .filter_map(|l| {
                    let rest = l.name.strip_prefix(before)?;
                    rest.strip_suffix(after)?.parse::<u32>().ok()
                })
                .max()
                .unwrap_or(0);
        let name = trf!("Paint {number}", number);
        self.place_picture(
            Asset::decode(&name, data)?,
            Rect::new(0.0, 0.0, width, height),
            Some(name),
        )
    }

    fn place_picture(
        &mut self,
        asset: Asset,
        rect: Rect,
        name: Option<String>,
    ) -> Result<LayerId, String> {
        self.commit();
        let target = self.target();
        let created = self.change(|doc, _| {
            Command::AddImage {
                asset: Arc::new(asset),
                rect,
                name,
            }
            .apply(doc, target)
        })?;
        self.commit();
        let id = *created.first().ok_or(tr("The image was not added"))?;
        self.selection = vec![id];
        Ok(id)
    }

    /// Sets a property on every selected layer, following the scope.
    pub fn set_selected(&mut self, value: Value) {
        if self.style_range(&value) {
            return;
        }
        for id in self.selection.clone() {
            self.run(Command::Set {
                id,
                value: value.clone(),
            });
        }
    }

    /// Switches an OpenType feature of the selected texts, all of them to the
    /// opposite of what the first one has.
    pub fn toggle_feature(&mut self, feature: Feature) {
        let format = self.active;
        let Some(mut features) = self.selection.iter().find_map(|id| {
            let layer = self.doc.layer(*id)?;
            (layer.kind == LayerKind::Text).then(|| layer.props(format).features)
        }) else {
            return;
        };
        match feature {
            Feature::SmallCaps => features.small_caps = !features.small_caps,
            Feature::Alternates => features.alternates = !features.alternates,
            Feature::Ligatures => features.no_ligatures = !features.no_ligatures,
        }
        self.set_selected(Value::Features(features));
        self.commit();
    }

    /// The selected texts and shapes that can be warped.
    pub(crate) fn bendable(&self) -> Vec<LayerId> {
        let format = self.active;
        let takes = |id: &&LayerId| {
            let layer = self.doc.layer(**id);
            layer.is_some_and(|l| match l.kind {
                LayerKind::Text => {
                    let props = l.props(format);
                    !props.is_on_path() && !props.is_in_area()
                }
                LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => true,
                LayerKind::Image | LayerKind::Adjustment => false,
            })
        };
        self.selection.iter().filter(takes).copied().collect()
    }

    pub(crate) fn is_bent(&self) -> bool {
        let format = self.active;
        self.bendable().into_iter().any(|id| {
            let layer = self.doc.layer(id);
            layer.is_some_and(|l| l.props(format).is_warped())
        })
    }

    /// Bends the selected texts and shapes in one step, keeping how far each
    /// was already bent, or straightens them.
    pub fn warp_selected(&mut self, shape: Option<Warp>) {
        let format = self.active;
        let commands: Vec<Command> = self
            .bendable()
            .into_iter()
            .filter_map(|id| {
                let mut warp = self.doc.layer(id)?.props(format).warp;
                match shape {
                    Some(shape) => {
                        warp.shape = shape;
                        if warp.bend == 0.0 {
                            warp.bend = self.warp.1;
                        }
                    }
                    None => warp.bend = 0.0,
                }
                let value = Value::Warp(warp);
                Some(Command::Set { id, value })
            })
            .collect();
        if !commands.is_empty() {
            self.commit();
            self.run_step(commands);
        }
    }

    /// Gives the selected texts and shapes depth and a turn, or flattens them.
    pub fn set_three_d(&mut self, on: bool) {
        let value = Value::ThreeD(if on { ThreeD::START } else { ThreeD::default() });
        let commands: Vec<Command> = self
            .selection
            .iter()
            .filter(|&&id| {
                self.doc
                    .layer(id)
                    .is_some_and(|l| tandem_core::threed::shows(ThreeD::START, l.kind))
            })
            .map(|&id| Command::Set {
                id,
                value: value.clone(),
            })
            .collect();
        if commands.is_empty() {
            return self.say(tr("Select a text or a shape first."));
        }
        self.run_step(commands);
    }

    /// Turns text wrap on or off for the selected objects.
    pub fn set_text_wrap(&mut self, on: bool) {
        let format = self.active;
        let commands: Vec<Command> = self
            .selection
            .iter()
            .filter_map(|&id| {
                let layer = self.doc.layer(id)?;
                let takes = !matches!(layer.kind, LayerKind::Text | LayerKind::Adjustment);
                let mut wrap = layer.props(format).wrap;
                wrap.on = on;
                takes.then_some(Command::Set {
                    id,
                    value: Value::Wrap(wrap),
                })
            })
            .collect();
        if commands.is_empty() {
            return self.say(tr("Select a shape or a picture first."));
        }
        self.run_step(commands);
    }

    /// Rewrites the selected texts, or the characters selected while typing,
    /// in `case`.
    pub fn change_case(&mut self, case: LetterCase) {
        let range = self.selected_characters();
        let commands: Vec<Command> = self
            .selection
            .iter()
            .filter(|id| {
                self.doc
                    .layer(**id)
                    .is_some_and(|l| l.kind == LayerKind::Text)
            })
            .map(|&id| Command::ChangeCase {
                id,
                case,
                range: range.as_ref().map(|(_, r)| [r.start, r.end]),
            })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    /// The characters selected on the canvas, when they are in the one layer
    /// that is selected.
    fn selected_characters(&self) -> Option<(LayerId, Range<usize>)> {
        self.text_range
            .clone()
            .filter(|(id, range)| self.selection == [*id] && !range.is_empty())
    }

    /// Applies a style to the selected characters only. False
    /// when none are selected or `value` is something else.
    fn style_range(&mut self, value: &Value) -> bool {
        let Some((id, range)) = self.selected_characters() else {
            return false;
        };
        let Some(props) = self.doc.layer(id).map(|l| l.props(self.active)) else {
            return false;
        };
        // What the layer has already needs no run.
        let changed = |run: bool, layer: bool| (run != layer).then_some(run);
        let runs = |change: &dyn Fn(&mut tandem_core::CharStyle)| {
            runs::restyled(&props.runs, &props.text, range.start, range.end, change)
        };
        let runs = match *value {
            Value::Bold(on) => runs(&|s| s.bold = changed(on, props.bold)),
            Value::Italic(on) => runs(&|s| s.italic = changed(on, props.italic)),
            Value::Underline(on) => runs(&|s| s.underline = changed(on, props.underline)),
            Value::Strikethrough(on) => {
                runs(&|s| s.strikethrough = changed(on, props.strikethrough))
            }
            Value::Fill(c) => runs(&|s| s.fill = (c != props.fill).then_some(c)),
            Value::FontFamily(ref font) => {
                runs(&|s| s.font = (*font != props.font_family).then(|| font.clone()))
            }
            // Kept as a multiple, so that it scales with each format.
            Value::FontSize(size) => {
                let k = size / props.font_size.max(0.01);
                runs(&|s| s.scale = ((k - 1.0).abs() > 0.001).then_some(k))
            }
            // Choosing a colour asks for a plain fill first; the layer's
            // gradient stays for the other words.
            Value::FillStyle(FillStyle::Solid) => return true,
            _ => return false,
        };
        if runs != props.runs {
            self.run(Command::Set {
                id,
                value: Value::Runs(runs),
            });
        }
        true
    }

    /// `props` with the style as the selected characters have it,
    /// for the controls that show and toggle them.
    pub fn shown_style(&self, mut props: Props) -> Props {
        let Some((_, range)) = self.selected_characters() else {
            return props;
        };
        let styles = runs::per_char(&props.runs, props.text.chars().count());
        let Some(styles) = styles.get(range).filter(|s| !s.is_empty()) else {
            return props;
        };
        props.bold = styles.iter().all(|s| s.bold.unwrap_or(props.bold));
        props.italic = styles.iter().all(|s| s.italic.unwrap_or(props.italic));
        props.underline = styles
            .iter()
            .all(|s| s.underline.unwrap_or(props.underline));
        props.strikethrough = styles
            .iter()
            .all(|s| s.strikethrough.unwrap_or(props.strikethrough));
        props.fill = styles[0].fill.unwrap_or(props.fill);
        if let Some(font) = &styles[0].font {
            props.font_family.clone_from(font);
        }
        props.font_size *= styles[0].scale.unwrap_or(1.0);
        props
    }

    /// Fills the selected shapes and text with a picture of the design,
    /// tiled, as part of the edit in progress.
    pub fn set_pattern(&mut self, asset: u64) {
        let format = self.active;
        for id in self.unlocked_selection() {
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            let Some(placed) = layer.placements.get(&format) else {
                continue;
            };
            if layer.kind == LayerKind::Image {
                continue;
            }
            // A picture that would not repeat is shrunk until it does.
            let across = placed.rect.w / placed.scale.max(0.001) / 4.0;
            let mut tile = PatternFill::new(asset);
            if let Some(picture) = self.doc.asset(asset) {
                let scale = across / picture.width().max(1) as f32;
                tile.scale = scale.clamp(*PatternFill::SCALES.start(), 1.0);
            }
            let value = Value::FillStyle(FillStyle::Pattern(tile));
            self.run(Command::Set { id, value });
        }
    }

    /// Brings a picture into the design, without placing it, and fills the
    /// selection with it.
    pub fn pattern_from_file(&mut self, name: &str, data: Vec<u8>) -> Result<(), String> {
        let picture = Asset::decode(name, data)?;
        self.commit();
        let asset = self.change(|doc, _| doc.add_asset(picture));
        self.set_pattern(asset);
        self.commit();
        Ok(())
    }

    /// The first selected layer that a freeform gradient fills in `format`.
    pub fn freeform(&mut self, format: FormatId) -> Option<Freeformed> {
        self.unlocked_selection().into_iter().find_map(|id| {
            let layer = self.doc.layer(id)?;
            let placed = layer.placements.get(&format)?;
            let rect = painted_rect(&mut self.text, layer, format)?;
            match layer.props(format).fill_style {
                FillStyle::Freeform(fill) if layer.kind != LayerKind::Image => Some(Freeformed {
                    id,
                    rect,
                    rotation: placed.rotation,
                    fill,
                }),
                _ => None,
            }
        })
    }

    /// The first selected layer with a gradient fill.
    pub fn gradient(&mut self, format: FormatId) -> Option<Gradiented> {
        self.unlocked_selection().into_iter().find_map(|id| {
            let layer = self.doc.layer(id)?;
            let placed = layer.placements.get(&format)?;
            let rect = painted_rect(&mut self.text, layer, format)?;
            match layer.props(format).fill_style {
                FillStyle::Gradient(gradient) if layer.kind != LayerKind::Image => {
                    Some(Gradiented {
                        id,
                        rect,
                        rotation: placed.rotation,
                        gradient,
                    })
                }
                _ => None,
            }
        })
    }

    /// Changes that gradient as part of the edit in progress.
    pub fn set_gradient(&mut self, format: FormatId, gradient: Gradient) {
        if let Some(id) = self.gradient(format).map(|g| g.id) {
            let value = Value::FillStyle(FillStyle::Gradient(gradient));
            self.run(Command::Set { id, value });
        }
    }

    /// Changes a freeform gradient as part of the edit in progress.
    pub fn set_freeform(&mut self, id: LayerId, fill: Freeform) {
        let value = Value::FillStyle(FillStyle::Freeform(fill));
        self.run(Command::Set { id, value });
    }

    /// The Gradient tool: runs the selected layers' gradients from `from` to
    /// `to`, both in pixels of the active format, as part of the edit in
    /// progress. A layer without one gets one from its colour.
    pub fn drag_gradient(&mut self, from: (f32, f32), to: (f32, f32)) {
        let format = self.active;
        for id in self.unlocked_selection() {
            let Some(layer) = self.doc.layer(id) else {
                continue;
            };
            let Some(placed) = layer.placements.get(&format) else {
                continue;
            };
            if layer.kind == LayerKind::Image {
                continue;
            }
            let props = layer.props(format);
            let rotation = placed.rotation;
            let Some(rect) = painted_rect(&mut self.text, layer, format) else {
                continue;
            };
            let gradient = gradient_along(&props, rect, rotation, from, to);
            let value = Value::FillStyle(FillStyle::Gradient(gradient));
            self.run(Command::Set { id, value });
        }
    }

    /// In "All" scope the layers are removed, otherwise hidden in this format.
    pub fn delete_selected(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.selection);
        self.run_step([Command::Delete { ids }]);
        if self.scope == Scope::Format {
            let name = self.format_name(self.active);
            self.say(trf!(
                "Hidden in {name} only. Switch to All formats to delete.",
                name
            ));
        }
    }

    /// Makes a symbol of the selected layers, named after the first of them.
    pub fn make_symbol(&mut self) {
        let ids = self.selection.clone();
        let name = (ids.first())
            .and_then(|&id| self.doc.layer(id))
            .map(|l| l.name.clone())
            .unwrap_or_default();
        if !self
            .run_step([Command::MakeSymbol { ids, name }])
            .is_empty()
        {
            self.say("Made a symbol. Its copies change together with Update all copies.");
        }
    }

    pub fn copy(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.clipboard = Some(self.doc.copy(&self.selection));
        true
    }

    pub fn paste(&mut self, in_place: bool) {
        let Some(clip) = self.clipboard.clone() else {
            return;
        };
        let offset = if in_place || !self.would_hide(&clip) {
            0.0
        } else {
            PASTE_OFFSET
        };
        self.selection = self.run_step([Command::Paste {
            clip: Box::new(clip),
            offset,
        }]);
    }

    /// Whether a paste in place would land a copy exactly on what it was
    /// copied from, or on an earlier paste of it. Only then is it moved aside:
    /// into another design it keeps its place.
    fn would_hide(&self, clip: &Clip) -> bool {
        let mut trial = self.doc.clone();
        let pasted = trial.paste(clip, 0.0);
        pasted.iter().any(|&id| {
            let Some(new) = trial.layer(id) else {
                return false;
            };
            (self.doc.layers.iter()).any(|old| {
                old.kind == new.kind
                    && old.name == new.name
                    && old.placements.get(&self.active).map(|p| p.rect)
                        == new.placements.get(&self.active).map(|p| p.rect)
            })
        })
    }

    /// Illustrator's Paste in Front and Paste in Back: pastes where the copy
    /// was, just above the topmost selected layer or just below the bottommost.
    /// A group or a clipped run is not split. With nothing selected the copy
    /// goes to the front or the back of everything.
    pub fn paste_beside(&mut self, front: bool) {
        let Some(clip) = self.clipboard.clone() else {
            return;
        };
        let mut beside = Vec::new();
        for &id in &self.selection {
            match self.doc.group_path(id).first() {
                Some(&group) => beside.extend(self.doc.group_members(group)),
                None => beside.push(id),
            }
        }
        let layers = &self.doc.layers;
        let mut indexes = (0..layers.len()).filter(|&i| beside.contains(&layers[i].id));
        let at = if front {
            let mut at = indexes.next_back().map_or(layers.len(), |top| top + 1);
            while layers.get(at).is_some_and(|l| l.clipped) {
                at += 1;
            }
            at
        } else {
            let mut at = indexes.next().unwrap_or(0);
            while at > 0 && layers.get(at).is_some_and(|l| l.clipped) {
                at -= 1;
            }
            at
        };
        self.commit();
        let made = self.run(Command::Paste {
            clip: Box::new(clip),
            offset: 0.0,
        });
        for (i, &id) in made.iter().enumerate() {
            self.run(Command::MoveLayer { id, to: at + i });
        }
        self.commit();
        self.selection = made;
    }

    /// Adds the layers of another design to the active format, centred, at
    /// their own size where that fits. Other formats get their own layout.
    pub fn paste_design(&mut self, design: &Document) {
        let (Some(into), Some(from)) = (
            self.doc.format(self.active).cloned(),
            design.formats.first(),
        ) else {
            return;
        };
        let ids: Vec<_> = design.layers.iter().map(|l| l.id).collect();
        let mut clip = design.copy(&ids);
        let ((fw, fh), (w, h)) = (into.size(), from.size());
        let k = (fw / w).min(fh / h).min(1.0);
        let (dx, dy) = ((fw - w * k) / 2.0, (fh - h * k) / 2.0);
        for layer in &mut clip.layers {
            let Some(mut placed) = layer.placements.remove(&from.id) else {
                continue;
            };
            let r = placed.rect;
            placed.rect = Rect::new(r.x * k + dx, r.y * k + dy, r.w * k, r.h * k);
            placed.scale *= k;
            placed.custom = false;
            layer.placements.clear();
            layer.placements.insert(into.id, placed);
            layer.home = into.id;
        }
        clip.formats = vec![into];
        self.selection = self.run_step([Command::Paste {
            clip: Box::new(clip),
            offset: 0.0,
        }]);
    }

    /// Turns layers together about a point of the active format, without
    /// finishing the undo step.
    pub(crate) fn turn_layers(&mut self, ids: &[LayerId], about: (f32, f32), degrees: f32) {
        if degrees == 0.0 {
            return;
        }
        let format = self.active;
        for &id in ids {
            let Some(rect) = self.rect(id, format) else {
                continue;
            };
            let at = rect.center();
            let to = turn(at, about, degrees);
            let turned = wrap_degrees(self.rotation(id, format) + degrees);
            self.run(Command::SetRotation {
                id,
                degrees: turned,
            });
            let (dx, dy) = (to.0 - at.0, to.1 - at.1);
            self.run(Command::Translate { id, dx, dy });
        }
    }

    /// Mirrors layers across a line through `about` at `axis` degrees, in the
    /// active format, without finishing the undo step. Shapes and paths are
    /// flipped; text and pictures move to the mirrored place and stay readable.
    pub(crate) fn reflect_layers(&mut self, ids: &[LayerId], about: (f32, f32), axis: f32) {
        let format = self.active;
        for &id in ids {
            let (Some(rect), Some(layer)) = (self.rect(id, format), self.doc.layer(id)) else {
                continue;
            };
            let kind = layer.kind;
            let at = rect.center();
            let across = turn((at.0, 2.0 * about.1 - at.1), about, 2.0 * axis);
            let degrees = self.rotation(id, format);
            let turned = match kind {
                LayerKind::Path | LayerKind::Rect | LayerKind::Ellipse => {
                    // Flipping top to bottom or side to side gives turns half a
                    // circle apart: take whichever leaves the shape more upright.
                    let by_top = wrap_degrees(2.0 * axis - degrees);
                    let sideways = by_top.abs() > 90.0;
                    if let Some(path) = self.placed_path(id, format)
                        && let Some(bounds) = path.bounds()
                    {
                        let middle = bounds.center().to_vec2();
                        let flip = if sideways {
                            Affine::scale_non_uniform(-1.0, 1.0)
                        } else {
                            Affine::scale_non_uniform(1.0, -1.0)
                        };
                        let about = Affine::translate(middle) * flip * Affine::translate(-middle);
                        self.run(Command::SetOutline {
                            id,
                            path: Box::new(path.transformed(about)),
                        });
                    }
                    if sideways {
                        wrap_degrees(by_top - 180.0)
                    } else {
                        by_top
                    }
                }
                _ => wrap_degrees(-degrees),
            };
            if turned != degrees {
                self.run(Command::SetRotation {
                    id,
                    degrees: turned,
                });
            }
            let (dx, dy) = (across.0 - at.0, across.1 - at.1);
            self.run(Command::Translate { id, dx, dy });
        }
    }

    /// Copies the selection. When the selection is a copy that has since been
    /// moved, turned or resized, the next one goes the same step further, as
    /// Illustrator's Transform Again does.
    pub fn duplicate(&mut self) {
        let ids = self.in_stack_order(&self.selection);
        if ids.is_empty() {
            return;
        }
        let steps = self.copy_steps(&ids);
        let offset = if steps.is_some() { 0.0 } else { PASTE_OFFSET };
        self.commit();
        let made = self.run(Command::Duplicate {
            ids: ids.clone(),
            offset,
        });
        for (&id, step) in made.iter().zip(steps.into_iter().flatten()) {
            // The step turns and shrinks with the object, which keeps copies
            // on their ring and a shrinking row in line.
            let (sx, sy) = step.factor;
            let by = (step.by.0 * sx, step.by.1 * sy);
            let (dx, dy) = turn(by, (0.0, 0.0), step.degrees);
            if step.factor != (1.0, 1.0) {
                self.run(Command::Scale {
                    ids: vec![id],
                    anchor: (0.5, 0.5),
                    factor: step.factor,
                });
            }
            self.run(Command::Translate { id, dx, dy });
            if step.degrees != 0.0 {
                let turned = wrap_degrees(self.rotation(id, self.active) + step.degrees);
                self.run(Command::SetRotation {
                    id,
                    degrees: turned,
                });
            }
        }
        self.commit();
        self.remember_copies(ids, made.clone());
        self.selection = made;
    }

    /// `ids` from the bottom of the stack to the top, as copying orders them.
    pub(crate) fn in_stack_order(&self, ids: &[LayerId]) -> Vec<LayerId> {
        let layers = self.doc.layers.iter().map(|l| l.id);
        layers.filter(|id| ids.contains(id)).collect()
    }

    /// Notes that `copies` were just made of `sources`, both in stack order.
    pub(crate) fn remember_copies(&mut self, sources: Vec<LayerId>, copies: Vec<LayerId>) {
        self.copied = Some((sources, copies));
    }

    /// Whether the selection is the last copy made of `sources`.
    pub(crate) fn selection_copies(&self, sources: &[LayerId]) -> bool {
        self.copied.as_ref().is_some_and(|(from, to)| {
            *from == self.in_stack_order(sources) && *to == self.selection
        })
    }

    /// What changed between each of `ids` and the layer it was copied from, if
    /// they are the last copies.
    fn copy_steps(&self, ids: &[LayerId]) -> Option<Vec<CopyStep>> {
        let (sources, copies) = self.copied.as_ref()?;
        if copies != ids || sources.len() != ids.len() {
            return None;
        }
        let at = |id: LayerId| Some(self.doc.layer(id)?.placements.get(&self.active)?.rect);
        // Rounding in a move is not a change of size.
        let grown = |from: f32, to: f32| {
            if (from - to).abs() < 0.5 || from <= 0.0 {
                1.0
            } else {
                to / from
            }
        };
        let steps: Vec<CopyStep> = sources
            .iter()
            .zip(copies)
            .map(|(&source, &copy)| {
                let (from, to) = (at(source)?, at(copy)?);
                let (a, b) = (from.center(), to.center());
                let turned = self.rotation(copy, self.active) - self.rotation(source, self.active);
                let (mut sx, mut sy) = (grown(from.w, to.w), grown(from.h, to.h));
                // A flat line has no height to measure; it grew as its length did.
                if from.h <= 1.5 {
                    sy = sx;
                } else if from.w <= 1.5 {
                    sx = sy;
                }
                Some(CopyStep {
                    by: (b.0 - a.0, b.1 - a.1),
                    degrees: wrap_degrees(turned),
                    factor: (sx, sy),
                })
            })
            .collect::<Option<_>>()?;
        let changed = steps.iter().any(|s| {
            s.by.0.abs() > 0.01
                || s.by.1.abs() > 0.01
                || s.degrees.abs() > 0.01
                || s.factor != (1.0, 1.0)
        });
        changed.then_some(steps)
    }

    pub fn select_all(&mut self) {
        let format = self.active;
        // Inside a group, all of that group, as in Figma and Illustrator.
        let inside = (self.entered)
            .map(|group| self.doc.group_members(group))
            .filter(|members| {
                !self.selection.is_empty() && self.selection.iter().all(|id| members.contains(id))
            });
        self.selection = self
            .doc
            .layers
            .iter()
            .filter(|l| {
                inside
                    .as_ref()
                    .is_none_or(|members| members.contains(&l.id))
            })
            .filter(|l| !l.locked && l.props(format).visible)
            .map(|l| l.id)
            .collect();
    }

    /// Adds every layer that looks like a selected one in the active format.
    pub fn select_same(&mut self, what: Same) {
        let format = self.active;
        let looks: Vec<(LayerId, LayerKind, Props, bool)> = self
            .doc
            .layers
            .iter()
            .map(|l| {
                let props = l.props(format);
                let open = !l.locked && props.visible;
                (l.id, l.kind, props, open)
            })
            .collect();
        let picked: Vec<_> = looks
            .iter()
            .filter(|l| self.selection.contains(&l.0))
            .collect();
        if picked.is_empty() {
            self.say("Select a layer to compare with first.");
            return;
        }
        self.selection = looks
            .iter()
            .filter(|l| {
                self.selection.contains(&l.0)
                    || l.3
                        && picked
                            .iter()
                            .any(|p| what.matches((p.1, &p.2), (l.1, &l.2)))
            })
            .map(|l| l.0)
            .collect();
    }

    fn unlocked_selection(&self) -> Vec<LayerId> {
        self.selection
            .iter()
            .copied()
            .filter(|id| self.doc.layer(*id).is_some_and(|l| !l.locked))
            .collect()
    }

    /// Moves the selection by a distance in pixels of the active format.
    pub fn nudge(&mut self, dx: f32, dy: f32) {
        let ids = self.unlocked_selection();
        if !ids.is_empty() {
            self.run(Command::MoveBy { ids, dx, dy });
        }
    }

    pub fn reorder(&mut self, up: bool, all_the_way: bool) {
        let ids = self.selection.clone();
        if ids.is_empty() {
            return;
        }
        self.note_shared_only("Layer order");
        self.run_step([Command::Reorder {
            ids,
            up,
            all_the_way,
        }]);
    }

    /// What is drawn while editing one format stays in it, but a pasted or
    /// duplicated layer is made in the others too, which nothing else says.
    fn note_new_layers(&mut self, target: Target, made: &[u64]) {
        let elsewhere = |layer: &tandem_core::Layer| {
            let formats = self.doc.formats.iter();
            let mut others = formats.filter(|f| f.id != target.format);
            others.any(|f| layer.props(f.id).visible)
        };
        let mut layers = made.iter().filter_map(|&id| self.doc.layer(id));
        if target.scope == Scope::Format && layers.any(elsewhere) {
            self.new_layers = Some((target.format, made.to_vec()));
            self.say(NEW_LAYERS);
        }
    }

    /// The new layers that can still be kept to the format they were made in:
    /// they are still what is selected there.
    pub fn new_layers_here(&self) -> Option<&[LayerId]> {
        let (format, made) = self.new_layers.as_ref()?;
        let here = *format == self.active && self.scope == Scope::Format;
        let selected =
            made.len() == self.selection.len() && made.iter().all(|id| self.selection.contains(id));
        (here && selected).then_some(made.as_slice())
    }

    /// Hides the new layers in every other format, as one step. They end up
    /// as if they had been drawn here, with nothing to mark elsewhere.
    pub fn keep_new_layers_here(&mut self) {
        let Some(made) = self.new_layers_here().map(<[_]>::to_vec) else {
            return;
        };
        self.new_layers = None;
        self.status = None;
        let format = self.active;
        let set = |id, scope, visible| {
            let value = Value::Visible(visible);
            (Target { format, scope }, Command::Set { id, value })
        };
        let batch: Vec<_> = (made.iter())
            .flat_map(|&id| [set(id, Scope::All, false), set(id, Scope::Format, true)])
            .collect();
        if let Err(error) = self.apply_batch(&batch) {
            self.say(error);
            return;
        }
        // A format that had its own say on showing them keeps it through an
        // edit of all formats, so it is told apart.
        self.amend(|doc, _| {
            let others: Vec<FormatId> = (doc.formats.iter().map(|f| f.id))
                .filter(|f| *f != format)
                .collect();
            for &id in &made {
                for &other in &others {
                    if doc.layer(id).is_some_and(|l| l.props(other).visible) {
                        let target = Target {
                            format: other,
                            scope: Scope::Format,
                        };
                        let value = Value::Visible(false);
                        let _ = Command::Set { id, value }.apply(doc, target);
                    }
                }
            }
        });
    }

    pub(crate) fn note_shared_only(&mut self, what: &str) {
        if self.scope == Scope::Format {
            self.say(trf!(
                "{what} is always shared by all formats.",
                what = tr(what)
            ));
        }
    }

    pub fn toggle_hidden(&mut self) {
        let format = self.active;
        let Some(visible) = self
            .selection
            .first()
            .and_then(|id| self.doc.layer(*id))
            .map(|l| l.props(format).visible)
        else {
            return;
        };
        self.set_selected(Value::Visible(!visible));
        self.commit();
    }

    pub fn toggle_locked(&mut self) {
        let ids = self.selection.clone();
        let Some(locked) = ids
            .first()
            .and_then(|id| self.doc.layer(*id))
            .map(|l| l.locked)
        else {
            return;
        };
        self.note_shared_only("Locking");
        self.run_step(ids.into_iter().map(|id| Command::SetLocked {
            id,
            locked: !locked,
        }));
    }

    pub fn any_locked(&self) -> bool {
        self.doc.layers.iter().any(|l| l.locked)
    }

    /// Whether the active format hides any layer.
    pub fn any_hidden(&self) -> bool {
        let format = self.active;
        self.doc.layers.iter().any(|l| !l.props(format).visible)
    }

    pub fn unlock_all(&mut self) {
        let locked: Vec<LayerId> = self
            .doc
            .layers
            .iter()
            .filter(|l| l.locked)
            .map(|l| l.id)
            .collect();
        self.run_step(
            locked
                .into_iter()
                .map(|id| Command::SetLocked { id, locked: false }),
        );
    }

    /// Shows what the active format hides, in the current scope.
    pub fn show_all(&mut self) {
        let format = self.active;
        let hidden: Vec<LayerId> = self
            .doc
            .layers
            .iter()
            .filter(|l| !l.props(format).visible)
            .map(|l| l.id)
            .collect();
        self.run_step(hidden.into_iter().map(|id| Command::Set {
            id,
            value: Value::Visible(true),
        }));
    }

    /// Makes the selected text larger or smaller, each layer from its own size.
    pub fn step_font_size(&mut self, step: f32) {
        let format = self.active;
        if let Some((id, _)) = self.selected_characters()
            && let Some(props) = self.doc.layer(id).map(|l| l.props(format))
        {
            let size = (self.shown_style(props).font_size + step).max(1.0);
            self.style_range(&Value::FontSize(size));
            self.commit();
            return;
        }
        let commands: Vec<Command> = self
            .selection
            .iter()
            .filter_map(|id| self.doc.layer(*id))
            .filter(|l| l.kind == LayerKind::Text && !l.locked)
            .map(|l| Command::Set {
                id: l.id,
                value: Value::FontSize((l.props(format).font_size + step).max(1.0)),
            })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    /// Moves the letter spacing of the selected text by `tracking` thousandths,
    /// or its line spacing by `leading` lines.
    pub fn step_spacing(&mut self, tracking: f32, leading: f32) {
        let format = self.active;
        let stepped = |props: Props| {
            if tracking != 0.0 {
                Value::Tracking((props.tracking + tracking).clamp(-200.0, 1000.0))
            } else {
                let lines = ((props.line_height + leading) * 100.0).round() / 100.0;
                Value::LineHeight(lines.clamp(0.5, 4.0))
            }
        };
        // Characters picked out while typing move together.
        if let Some((id, _)) = self.selected_characters()
            && let Some(props) = self.doc.layer(id).map(|l| l.props(format))
        {
            let value = stepped(self.shown_style(props));
            self.set_selected(value);
            self.commit();
            return;
        }
        // Several texts each move from where they are, as their sizes do.
        let commands: Vec<Command> = (self.selection.iter())
            .filter_map(|id| self.doc.layer(*id))
            .filter(|l| l.kind == LayerKind::Text && !l.locked)
            .map(|l| Command::Set {
                id: l.id,
                value: stepped(l.props(format)),
            })
            .collect();
        if !commands.is_empty() {
            self.run_step(commands);
        }
    }

    pub fn set_opacity(&mut self, opacity: f32) {
        self.change_opacity(opacity);
        self.commit();
    }

    /// Fades what is selected while a number is dragged: a whole group as one
    /// object, anything else layer by layer.
    pub fn change_opacity(&mut self, opacity: f32) {
        match self.selected_group() {
            Some(id) => {
                self.run(Command::SetGroupLook {
                    id,
                    opacity: Some(opacity),
                    blend: None,
                });
            }
            None => self.set_selected(Value::Opacity(opacity)),
        }
    }

    /// The formats in which a selected layer differs from the shared design.
    pub fn own_formats(&self) -> Vec<FormatId> {
        let layers: Vec<_> = (self.selection.iter())
            .filter_map(|id| self.doc.layer(*id))
            .collect();
        (self.doc.formats.iter())
            .map(|f| f.id)
            .filter(|f| layers.iter().any(|l| l.is_custom(*f)))
            .collect()
    }

    /// Whether `reset_selected` has anything to put back.
    pub fn can_reset(&self) -> bool {
        match self.scope {
            Scope::All => !self.own_formats().is_empty(),
            Scope::Format => self.own_formats().contains(&self.active),
        }
    }

    /// Gives the selected layers the shared design back: in every format while
    /// all are being edited, otherwise in the one being edited. A format with
    /// nothing of its own is left as it is.
    pub fn reset_selected(&mut self) {
        let mut formats = self.own_formats();
        if self.scope == Scope::Format {
            formats.retain(|f| *f == self.active);
        }
        let scope = self.scope;
        let mut batch = Vec::new();
        for format in formats {
            for &id in &self.selection {
                if self.doc.layer(id).is_some_and(|l| l.is_custom(format)) {
                    let target = Target { format, scope };
                    batch.push((target, Command::ResetToShared { id }));
                }
            }
        }
        if let Err(error) = self.apply_batch(&batch) {
            self.say(error);
        }
    }

    pub fn apply_selected_to_all(&mut self) {
        let ids = self.selection.clone();
        self.run_step(ids.into_iter().map(|id| Command::ApplyToAll { id }));
    }

    /// Near-black or white, whichever reads better over what the active format
    /// shows inside `area`.
    pub fn ink_for(&mut self, area: Rect) -> [u8; 4] {
        const DARK: [u8; 4] = [20, 20, 20, 255];
        const LIGHT: [u8; 4] = [255, 255, 255, 255];
        let Some(format) = self.doc.format(self.active) else {
            return DARK;
        };
        let (width, height) = format.size();
        // A small copy is enough to tell light from dark.
        let factor = (200.0 / width.max(height)).min(1.0);
        let Some(picture) =
            tandem_core::render::render_format(&self.doc, self.active, &mut self.text, factor)
        else {
            return DARK;
        };
        let span = |from: f32, to: f32, limit: u32| {
            let from = (from * factor).floor().clamp(0.0, limit as f32 - 1.0) as u32;
            let to = (to * factor).ceil().clamp(0.0, limit as f32) as u32;
            from..to.max(from + 1)
        };
        let mut total = 0.0;
        let mut count = 0.0;
        for y in span(area.y, area.bottom(), picture.height()) {
            for x in span(area.x, area.right(), picture.width()) {
                if let Some(p) = picture.pixel(x, y) {
                    // Premultiplied, so a see-through pixel counts as white.
                    let light = 0.2126 * f32::from(p.red())
                        + 0.7152 * f32::from(p.green())
                        + 0.0722 * f32::from(p.blue());
                    total += light + f32::from(255 - p.alpha());
                    count += 1.0;
                }
            }
        }
        // The level where white and near-black contrast about equally.
        if total < 115.0 * count { LIGHT } else { DARK }
    }

    /// Aligns to the format with one layer or group selected, else to the
    /// selection, in every format by that format's own size. A group moves as
    /// one, and locked layers stay where they are.
    pub fn align(&mut self, how: Align) {
        let movable = self.unlocked_selection();
        if movable.is_empty() {
            return;
        }
        let (horizontal, vertical) = match how {
            Align::Left => (Some(AlignX::Left), None),
            Align::HCenter => (Some(AlignX::Center), None),
            Align::Right => (Some(AlignX::Right), None),
            Align::Top => (None, Some(AlignY::Top)),
            Align::VCenter => (None, Some(AlignY::Middle)),
            Align::Bottom => (None, Some(AlignY::Bottom)),
        };
        // Locked layers are named only as something to line up with.
        let (ids, to) = if self.doc.units(&self.selection, self.entered).len() > 1 {
            (self.selection.clone(), AlignTo::Layers)
        } else {
            (movable, AlignTo::Frame)
        };
        self.run_step([Command::Align {
            ids,
            horizontal,
            vertical,
            to,
            margin: 0.0,
            together: false,
            within: self.entered,
        }]);
    }

    // ----- files ----------------------------------------------------------

    pub fn replace_document(&mut self, doc: Document, path: Option<PathBuf>) {
        self.active = doc.formats[0].id;
        self.doc = doc;
        self.seen = path.as_deref().and_then(stamp);
        self.path = path;
        self.name = None;
        self.selection.clear();
        self.new_layers = None;
        self.entered = None;
        self.history = History::default();
        self.pending = None;
        self.scope = Scope::All;
        self.tool = Tool::Move;
        self.revision += 1;
        self.generation += 1;
        self.dirty = false;
        self.blank = false;
    }

    /// The design the app starts with gives way to the first one opened,
    /// unless it is a file the person asked for.
    pub fn start_blank(&mut self) {
        self.blank = self.path.is_none();
    }

    /// Whether nothing would be lost if another design took this one's place.
    pub fn untouched(&self) -> bool {
        self.blank && !self.dirty && !self.can_undo() && !self.can_redo()
    }

    /// Puts the document away into `shelf` and takes out the one that was there.
    pub fn swap_shelf(&mut self, shelf: &mut Shelf) {
        use std::mem::swap;
        // Layer numbers start over in each design.
        self.new_layers = None;
        swap(&mut self.doc, &mut shelf.doc);
        swap(&mut self.active, &mut shelf.active);
        swap(&mut self.selection, &mut shelf.selection);
        swap(&mut self.entered, &mut shelf.entered);
        swap(&mut self.scope, &mut shelf.scope);
        swap(&mut self.area, &mut shelf.area);
        swap(&mut self.last_area, &mut shelf.last_area);
        swap(&mut self.masking, &mut shelf.masking);
        swap(&mut self.clone_from, &mut shelf.clone_from);
        swap(&mut self.copied, &mut shelf.copied);
        swap(&mut self.reveal, &mut shelf.reveal);
        swap(&mut self.path, &mut shelf.path);
        swap(&mut self.seen, &mut shelf.seen);
        swap(&mut self.name, &mut shelf.name);
        swap(&mut self.dirty, &mut shelf.dirty);
        swap(&mut self.history, &mut shelf.history);
        swap(&mut self.pending, &mut shelf.pending);
        swap(&mut self.was_dirty, &mut shelf.was_dirty);
        swap(&mut self.blank, &mut shelf.blank);
        self.text_range = None;
        // Never the same twice, so nothing drawn or said about the other
        // design is taken to be about this one.
        self.revision += 1;
        self.generation += 1;
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let doc = io::open(path)?;
        self.replace_document(doc, Some(path.to_path_buf()));
        Ok(())
    }

    /// Whether something else has written the design's file since it was
    /// opened or saved here, so that saving would undo that.
    pub fn changed_outside(&self) -> bool {
        let (Some(path), Some(seen)) = (&self.path, self.seen) else {
            return false;
        };
        stamp(path).is_some_and(|now| now != seen)
    }

    /// Takes the file as it is now, once the person chooses to replace it.
    pub fn accept_outside_change(&mut self) {
        self.seen = self.path.as_deref().and_then(stamp);
    }

    pub fn save_to(&mut self, path: &Path) -> Result<(), String> {
        self.commit();
        io::save(&self.doc, path)?;
        self.seen = stamp(path);
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        Ok(())
    }

    pub fn title(&self) -> String {
        title(self.path.as_deref(), self.name.as_deref())
    }

    pub fn stem(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned())
            .or_else(|| self.name.clone())
            .unwrap_or_else(|| "design".into())
    }
}

/// Whether a layer's own shape is under a point of a format.
fn covers(
    layer: &tandem_core::Layer,
    format: FormatId,
    text: &mut TextEngine,
    reach: f32,
    x: f32,
    y: f32,
) -> bool {
    let Some(r) = layer_rect(text, layer, format) else {
        return false;
    };
    // Test a turned layer in its own upright frame.
    let degrees = layer.placements.get(&format).map_or(0.0, |p| p.rotation);
    let (x, y) = turn((x, y), r.center(), -degrees);
    let scale = layer.placements.get(&format).map_or(1.0, |p| p.scale);
    let props = layer.props(format);
    // A warped shape is picked where it is drawn.
    let shown = layer
        .placements
        .get(&format)
        .and_then(|p| outline::bent(layer.kind, &props, p.rect, p.scale));
    let warped = shown.is_some();
    let (kind, props) = match shown {
        Some(bent) => (LayerKind::Path, bent),
        None => (layer.kind, props),
    };
    // Extra lines and fills can be picked where they stand out of the shape.
    if let Some(p) = layer.placements.get(&format) {
        let at = tandem_core::vector_tools::Point::new(f64::from(x), f64::from(y));
        let extras = appearance::extras(kind, &props, p.rect, p.scale, text);
        if extras.iter().any(|e| e.path.contains(at)) {
            return true;
        }
    }
    if brushed_at(kind, &props, scale, r, x, y) {
        return true;
    }
    // It may stand well outside its box, where only the shape itself counts.
    if warped {
        return path_hit(&props, scale, r, x, y, reach);
    }
    // The walls of a 3D layer stick out of its box.
    if let Some(p) = layer.placements.get(&format) {
        let three = layer.props(format).three_d;
        let seen = tandem_core::threed::reach(three, r, p.scale);
        if tandem_core::threed::shows(three, layer.kind) && seen.contains(x, y) {
            return true;
        }
    }
    if layer.kind == LayerKind::Path {
        let near = Rect::new(
            r.x - reach,
            r.y - reach,
            r.w + reach * 2.0,
            r.h + reach * 2.0,
        );
        return near.contains(x, y) && path_hit(&props, scale, r, x, y, reach);
    }
    if layer.kind == LayerKind::Text {
        let props = layer.props(format);
        if props.is_on_path() {
            // Letters stand outside the line's box.
            let size = props.font_size * layer.placements.get(&format).map_or(1.0, |p| p.scale);
            let around = Rect::new(r.x - size, r.y - size, r.w + size * 2.0, r.h + size * 2.0);
            return around.contains(x, y);
        }
    }
    if layer.kind == LayerKind::Text {
        let props = layer.props(format);
        // Warped letters can stand outside the box too.
        if props.is_warped()
            && let Some(p) = layer.placements.get(&format)
            && let Some(b) = text.ink(&props, props.font_size * p.scale, p.rect.w)
            && let Some(lines) = lines_rect(text, layer, format)
            && Rect::new(r.x + b.x(), lines.y + b.y(), b.width(), b.height()).contains(x, y)
        {
            return true;
        }
    }
    if !r.contains(x, y) {
        return false;
    }
    if layer.kind == LayerKind::Ellipse {
        let (cx, cy) = r.center();
        let dx = (x - cx) / (r.w / 2.0).max(0.5);
        let dy = (y - cy) / (r.h / 2.0).max(0.5);
        return dx * dx + dy * dy <= 1.0;
    }
    true
}

/// The rectangle a layer's fill is laid over, placed so that turning it about
/// its own middle puts it where the canvas draws it.
fn painted_rect(
    text: &mut TextEngine,
    layer: &tandem_core::Layer,
    format: FormatId,
) -> Option<Rect> {
    let upright = layer_rect(text, layer, format)?;
    let mut lines = lines_rect(text, layer, format)?;
    let degrees = layer.placements.get(&format)?.rotation;
    if degrees != 0.0 && lines != upright {
        let (x, y) = turn(lines.center(), upright.center(), degrees);
        (lines.x, lines.y) = (x - lines.w / 2.0, y - lines.h / 2.0);
    }
    Some(lines)
}

/// Whether a point falls on a part of a paint layer where nothing was painted.
fn unpainted(
    doc: &Document,
    layer: &tandem_core::Layer,
    format: FormatId,
    text: &mut TextEngine,
    x: f32,
    y: f32,
) -> bool {
    if layer.kind != LayerKind::Image {
        return false;
    }
    let props = layer.props(format);
    let Some(asset) = props.asset.and_then(|id| doc.asset(id)) else {
        return false;
    };
    if !asset.is_blank() {
        return false;
    }
    let Some(r) = layer_rect(text, layer, format) else {
        return false;
    };
    // A quarter of the size is plenty to tell where the strokes are.
    let Some(picture) = photo::picture(asset, &props, r.w / 4.0, r.h / 4.0) else {
        return true;
    };
    let degrees = layer.placements.get(&format).map_or(0.0, |p| p.rotation);
    let (x, y) = turn((x, y), r.center(), -degrees);
    let along = |at: f32, size: u32| ((at * size as f32) as u32).min(size - 1);
    picture
        .pixel(
            along((x - r.x) / r.w.max(1.0), picture.width()),
            along((y - r.y) / r.h.max(1.0), picture.height()),
        )
        .is_none_or(|p| p.alpha() == 0)
}

/// A PNG of the given size with nothing in it.
fn see_through(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let empty =
        tiny_skia::Pixmap::new(width.max(1), height.max(1)).ok_or(tr("Format too large"))?;
    empty.encode_png().map_err(|e| e.to_string())
}

/// Whether a point is on a line drawn with a brush.
fn brushed_at(kind: LayerKind, props: &Props, scale: f32, rect: Rect, x: f32, y: f32) -> bool {
    let width = props.stroke_width * scale;
    if props.line.brush == Brush::None || width <= 0.0 || props.stroke[3] == 0 {
        return false;
    }
    let line = match (kind, &props.outline) {
        (LayerKind::Path, Some(unit)) => outline::place(unit, rect),
        (LayerKind::Rect | LayerKind::Ellipse, _) => {
            outline::shape_in(kind, rect, props.corner_radius * scale)
        }
        _ => return false,
    };
    let at = Point::new(f64::from(x), f64::from(y));
    let covered = tandem_core::brush::area(&line, props.line.brush, width);
    tandem_core::vector_tools::kurbo::Shape::winding(&covered, at) != 0
}

/// Whether a point is on the fill or the line of a path.
fn path_hit(props: &Props, scale: f32, rect: Rect, x: f32, y: f32, reach: f32) -> bool {
    let Some(unit) = &props.outline else {
        return false;
    };
    let path = outline::place(unit, rect);
    let at = Point::new(f64::from(x), f64::from(y));
    if props.has_fill() && path.contains(at) {
        return true;
    }
    let grab = f64::from(reach.max(props.stroke_width * scale / 2.0));
    path.nearest(at).is_some_and(|n| n.distance <= grab)
}

pub const NEW_LAYERS: &str = noop("The new layers show in other formats too.");

/// What makes one layer look like another. Type goes only from text to text.
fn style_of(from: LayerKind, look: &Props, onto: LayerKind) -> impl Iterator<Item = Value> {
    let mut values = vec![
        Value::Fill(look.fill),
        Value::FillStyle(look.fill_style.clone()),
        Value::Stroke(look.stroke),
        Value::StrokeWidth(look.stroke_width),
        Value::Line(look.line),
        Value::Appearance(look.appearance.clone()),
        Value::Opacity(look.opacity),
        Value::BlendMode(look.blend),
    ];
    if from == LayerKind::Text && onto == LayerKind::Text {
        values.extend([
            Value::FontFamily(look.font_family.clone()),
            Value::FontSize(look.font_size),
            Value::Bold(look.bold),
            Value::Italic(look.italic),
            Value::Underline(look.underline),
            Value::Strikethrough(look.strikethrough),
            Value::LineHeight(look.line_height),
            Value::Tracking(look.tracking),
        ]);
    }
    values.into_iter()
}

/// The one format that shows the layers a step made or took away, if only one
/// does: where the person drew or deleted them.
fn lived_in(before: &Document, after: &Document) -> Option<FormatId> {
    if after.formats.len() < 2 {
        return None;
    }
    let only_in = |a: &Document, b: &Document| {
        (a.layers.iter())
            .filter(|l| b.layer(l.id).is_none())
            .flat_map(|l| {
                let formats = a.formats.iter().map(|f| f.id);
                formats.filter(|&f| l.props(f).visible).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let mut seen = only_in(before, after);
    seen.extend(only_in(after, before));
    seen.dedup();
    match seen[..] {
        [one] => Some(one),
        _ => None,
    }
}

fn adds_layers(command: &Command) -> bool {
    matches!(
        command,
        Command::AddLayer { .. }
            | Command::AddImage { .. }
            | Command::Paste { .. }
            | Command::Duplicate { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_are_offered_only_where_there_is_something_to_release() {
        let doc = Document::new_social();
        let mut editor = Editor::new(doc, TextEngine::bundled_only());
        editor.active = editor.doc.formats[0].id;
        let text = editor
            .add_layer(
                LayerKind::Text,
                Rect::new(10.0, 10.0, 300.0, 80.0),
                Props::default(),
            )
            .unwrap();
        editor.selection = vec![text];
        assert!(editor.has_text_selected());
        assert!(editor.on_a_path().is_empty());
        assert!(editor.in_a_shape().is_empty());
        assert!(editor.compound().is_empty());
    }

    #[test]
    fn a_paste_is_moved_aside_only_from_what_it_would_hide() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let id = editor
            .add_layer(
                LayerKind::Rect,
                Rect::new(0.0, 0.0, 90.0, 60.0),
                Props::default(),
            )
            .unwrap();
        editor.selection = vec![id];
        assert!(editor.copy());
        let x = |editor: &Editor| {
            editor.doc.layer(editor.selection[0]).unwrap().placements[&editor.active]
                .rect
                .x
        };

        editor.paste(false);
        assert_eq!(x(&editor), PASTE_OFFSET);

        editor.replace_document(Document::new_social(), None);
        editor.paste(false);
        assert_eq!(x(&editor), 0.0);
        editor.paste(false);
        assert_eq!(x(&editor), PASTE_OFFSET);
    }

    #[test]
    fn paste_in_front_and_back_sit_beside_the_selection_as_one_step() {
        let mut e = editor();
        let [a, b, c] = [(); 3].map(|()| rect(&mut e));
        let order = |e: &Editor| e.doc.layers.iter().map(|l| l.id).collect::<Vec<_>>();
        e.selection = vec![a];
        assert!(e.copy());
        e.selection = vec![b];
        e.paste_beside(true);
        let [front] = e.selection[..] else {
            panic!("one layer pasted");
        };
        assert_eq!(order(&e), vec![a, b, front, c]);
        // Where the original is, not moved over.
        let placed = |id| e.doc.layer(id).unwrap().placements[&e.active].rect;
        assert_eq!(placed(front), placed(a));
        e.undo();
        assert_eq!(order(&e), vec![a, b, c]);
        e.selection = vec![b];
        e.paste_beside(false);
        let back = e.selection[0];
        assert_eq!(order(&e), vec![a, back, b, c]);
    }

    #[test]
    fn the_selection_is_fitted_into_its_top_shape_in_one_step() {
        let mut e = editor();
        let [a, b] = [(); 2].map(|()| rect(&mut e));
        // The order of picking does not matter, only which is on top.
        e.selection = vec![b, a];
        e.fit_into_top_shape();
        assert_eq!(e.selection, vec![a]);
        assert!(e.doc.layer(b).is_none());
        e.undo();
        assert!(e.doc.layer(b).is_some());
    }

    #[test]
    fn a_blob_stroke_lets_go_of_a_selection_it_did_not_join() {
        let mut e = editor();
        let rect = Rect::new(20.0, 20.0, 80.0, 80.0);
        let button = e
            .add_layer(LayerKind::Rect, rect, Props::default())
            .unwrap();
        e.selection = vec![button];
        e.blob(vec![(300.0, 300.0), (400.0, 300.0)]);
        assert!(e.selection.is_empty());
        let painted = e.doc.layers.last().unwrap().id;
        assert_ne!(painted, button);
        // A stroke that runs into selected paint keeps it selected.
        e.selection = vec![painted];
        e.blob(vec![(380.0, 300.0), (480.0, 300.0)]);
        assert_eq!(e.selection, vec![painted]);
    }

    #[test]
    fn a_pasted_design_lands_centred_in_the_active_format() {
        let mut design = Document::new_social();
        design.formats.truncate(1);
        design.formats[0].id = 900;
        (design.formats[0].width, design.formats[0].height) = (200, 100);
        let mut from = Editor::new(design, TextEngine::bundled_only());
        let rect = Rect::new(20.0, 20.0, 40.0, 40.0);
        from.add_layer(LayerKind::Rect, rect, Props::default());

        let mut e = editor();
        e.paste_design(&from.doc);
        let [id] = e.selection[..] else {
            panic!("one layer pasted");
        };
        let layer = e.doc.layer(id).unwrap();
        let (w, h) = e.doc.format(e.active).unwrap().size();
        let placed = layer.placements[&e.active].rect;
        assert_eq!(
            (placed.x, placed.y),
            ((w - 200.0) / 2.0 + 20.0, (h - 100.0) / 2.0 + 20.0)
        );
        // Every format has it.
        assert_eq!(layer.placements.len(), e.doc.formats.len());
    }

    #[test]
    fn a_drawing_painted_large_is_placed_at_its_own_size() {
        let mut e = editor();
        let png = tiny_skia::Pixmap::new(40, 20)
            .unwrap()
            .encode_png()
            .unwrap();
        let size = Some((8.0, 4.0));
        let id = e.add_image_sized("logo.svg", png, None, size).unwrap();
        let rect = e.doc.layer(id).unwrap().placements[&e.active].rect;
        assert_eq!((rect.w, rect.h), (8.0, 4.0));
    }

    #[test]
    fn a_picture_placed_on_a_selected_shape_fills_it_in_every_format() {
        let mut e = editor();
        let shape = rect(&mut e);
        e.selection = vec![shape];
        let picture = || tiny_skia::Pixmap::new(4, 4).unwrap().encode_png().unwrap();
        let frame = e.frame_for(None).unwrap();
        let id = e.fill_frame(frame, "Photo.png", picture()).unwrap();
        let (shape_layer, filled) = (e.doc.layer(shape).unwrap(), e.doc.layer(id).unwrap());
        assert!(filled.clipped);
        for f in &e.doc.formats {
            assert_eq!(
                filled.placements[&f.id].rect,
                shape_layer.placements[&f.id].rect
            );
        }
        // Placing again on the same shape swaps the picture.
        e.selection = vec![shape];
        assert_eq!(e.fill_frame(shape, "Other.png", picture()).unwrap(), id);
        assert_eq!(e.doc.layers.len(), 2);
        // Elsewhere than on the shape, a dropped picture stands on its own.
        e.selection = vec![shape];
        assert_eq!(e.frame_for(Some((-500.0, -500.0))), None);
    }

    #[test]
    fn each_shelved_design_keeps_its_own_history_and_unsaved_work() {
        let mut editor = editor();
        editor.run_step([Command::SetBackground {
            color: [1, 2, 3, 255],
        }]);
        let (doc_revision, generation) = (editor.revision, editor.generation);
        let mut shelf = Shelf::blank();
        editor.swap_shelf(&mut shelf);
        assert!(editor.untouched() && !editor.dirty && !editor.can_undo());
        assert!(shelf.dirty());
        // Nothing drawn or said about the first design passes for this one.
        assert!(editor.revision > doc_revision && editor.generation > generation);
        editor.undo();
        editor.swap_shelf(&mut shelf);
        assert!(editor.dirty && !shelf.dirty());
        editor.undo();
        assert_ne!(editor.doc.background, [1, 2, 3, 255]);
    }

    #[test]
    fn only_a_design_with_no_file_gives_way_at_the_start() {
        let mut editor = editor();
        editor.start_blank();
        assert!(editor.untouched());
        // As after `tandem poster.tandem`, such as from a double click.
        editor.path = Some("poster.tandem".into());
        editor.start_blank();
        assert!(!editor.untouched());
    }

    fn editor() -> Editor {
        Editor::new(Document::new_social(), TextEngine::bundled_only())
    }

    fn rect(e: &mut Editor) -> LayerId {
        e.add_layer(
            LayerKind::Rect,
            Rect::new(100.0, 100.0, 200.0, 100.0),
            Props::default(),
        )
        .unwrap()
    }

    #[test]
    fn delete_in_one_format_only_hides_there() {
        let mut e = editor();
        let id = rect(&mut e);
        let story = e.doc.formats[1].id;
        e.active = story;
        e.scope = Scope::Format;
        e.delete_selected();
        let layer = e.doc.layer(id).expect("kept");
        assert!(!layer.props(story).visible);
        assert!(layer.props(e.doc.formats[0].id).visible);
    }

    #[test]
    fn a_layer_added_in_one_format_is_hidden_in_the_others() {
        let mut e = editor();
        e.scope = Scope::Format;
        let id = rect(&mut e);
        let layer = e.doc.layer(id).unwrap();
        assert!(layer.props(e.doc.formats[0].id).visible);
        assert!(!layer.props(e.doc.formats[1].id).visible);
    }

    #[test]
    fn flip_and_distribute_act_on_the_selection() {
        let mut e = editor();
        let line = vector_tools::Path::from_svg("M 100 100 L 300 200").unwrap();
        let id = e.add_path(&line, Props::default()).unwrap();
        e.flip(true);
        let path = e.placed_path(id, e.active).unwrap();
        assert_eq!(path.subpaths[0].anchors[0].pos.x.round(), 300.0);

        let ids: Vec<LayerId> = [0.0, 120.0, 600.0]
            .into_iter()
            .map(|x| {
                let at = Rect::new(x, 400.0, 100.0, 100.0);
                e.add_layer(LayerKind::Rect, at, Props::default()).unwrap()
            })
            .collect();
        e.selection = ids.clone();
        e.distribute(Axis::Horizontal);
        assert_eq!(e.rect(ids[1], e.active).unwrap().x, 300.0);
        e.combine_selected(BooleanOp::Unite);
        assert_eq!(e.selection, vec![ids[2]]);
        assert_eq!(e.doc.layers.len(), 2);
        e.undo();
        assert_eq!(e.doc.layers.len(), 4);
    }

    #[test]
    fn previewing_an_effect_replaces_the_preview_before_it() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        let feed = e.doc.formats[0].id;
        let plain = e.doc.outline_in(id, feed).unwrap();
        let ids = e.reshapable_selection();
        assert_eq!(ids, [id]);
        e.commit();

        e.preview_reshape(&ids, PathOp::Twirl { degrees: 30.0 });
        e.preview_reshape(&ids, PathOp::Twirl { degrees: 60.0 });
        let previewed = e.doc.outline_in(id, feed).unwrap();
        e.cancel();
        assert_eq!(e.doc.outline_in(id, feed).unwrap(), plain);

        e.preview_reshape(&ids, PathOp::Twirl { degrees: 60.0 });
        e.commit();
        assert_eq!(e.doc.outline_in(id, feed).unwrap(), previewed);
        e.undo();
        assert_eq!(e.doc.outline_in(id, feed).unwrap(), plain);
    }

    #[test]
    fn duplicating_a_moved_copy_repeats_the_step_in_every_format() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        e.commit();
        let [feed, story] = [e.doc.formats[0].id, e.doc.formats[1].id];
        e.active = feed;
        let at = |e: &Editor, format| {
            let r = e.doc.layer(e.selection[0]).unwrap().placements[&format].rect;
            (r.x, r.y)
        };
        e.duplicate();
        // Not moved by hand yet: the usual small offset, which then repeats.
        e.nudge(276.0, -24.0);
        e.commit();
        let (first, first_story) = (at(&e, feed), at(&e, story));
        e.duplicate();
        assert_eq!(at(&e, feed), (first.0 + 300.0, first.1));
        let step = at(&e, story).0 - first_story.0;
        e.duplicate();
        assert_eq!(at(&e, feed), (first.0 + 600.0, first.1));
        assert!((at(&e, story).0 - first_story.0 - 2.0 * step).abs() < 0.01);
        // One step of undo takes the copy and its move away together.
        e.undo();
        assert_eq!(e.doc.layers.len(), 3);
    }

    #[test]
    fn a_pattern_fill_shrinks_a_large_picture_and_travels_with_a_copy() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        e.commit();
        let feed = e.doc.formats[0].id;
        let picture = see_through(400, 400).unwrap();
        e.pattern_from_file("dots.png", picture).unwrap();
        let fill = e.doc.layer(id).unwrap().props(feed).fill_style;
        let FillStyle::Pattern(tile) = fill else {
            panic!("no pattern");
        };
        // The box is 200 wide, so four tiles of 50 go across it.
        assert!((tile.scale - 0.125).abs() < 0.001, "{}", tile.scale);
        let clip = e.doc.copy(&[id]);
        let mut other = Document::new_social();
        let pasted = other.paste(&clip, 0.0)[0];
        let copied = other.layer(pasted).unwrap().shared.fill_style.asset();
        let here = e.doc.layer(id).unwrap().shared.fill_style.asset();
        let picture = |doc: &Document, id: Option<u64>| doc.asset(id.unwrap()).unwrap().data.len();
        assert_eq!(picture(&other, copied), picture(&e.doc, here));
        // One step takes the picture and the fill away again.
        e.undo();
        assert!(e.doc.assets.is_empty());
    }

    #[test]
    fn a_gradient_drag_sets_the_direction_in_the_layers_own_box() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        e.commit();
        let feed = e.doc.formats[0].id;
        let fill = |e: &Editor| e.doc.layer(id).unwrap().props(feed).fill_style;
        // The box is 200 x 100 at (100, 100): drag down its middle.
        e.drag_gradient((200.0, 100.0), (200.0, 150.0));
        e.drag_gradient((200.0, 100.0), (200.0, 200.0));
        e.commit();
        let FillStyle::Gradient(g) = fill(&e) else {
            panic!("no gradient");
        };
        let GradientKind::Linear { from, to } = g.kind else {
            panic!("not linear");
        };
        assert_eq!((from.x, from.y), (0.5, 0.0));
        assert_eq!((to.x, to.y), (0.5, 1.0));
        // One drag is one step back.
        e.undo();
        assert_eq!(fill(&e), FillStyle::Solid);
    }

    #[test]
    fn select_same_picks_layers_that_look_alike() {
        let mut e = editor();
        let red = rect(&mut e);
        let also_red = rect(&mut e);
        let blue = rect(&mut e);
        for (id, fill) in [(red, [255, 0, 0, 255]), (also_red, [255, 0, 0, 255])] {
            e.doc.layer_mut(id).unwrap().shared.fill = fill;
        }
        e.doc.layer_mut(blue).unwrap().shared.fill = [0, 0, 255, 255];

        e.selection = vec![red];
        e.select_same(Same::Fill);
        assert_eq!(e.selection, [red, also_red]);
        // None of them has a line, so all are alike there.
        e.select_same(Same::LineColour);
        assert_eq!(e.selection, [red, also_red, blue]);
        // Shapes have no font to share.
        e.selection = vec![blue];
        e.select_same(Same::Font);
        assert_eq!(e.selection, [blue]);
    }

    #[test]
    fn path_operations_select_their_results() {
        let mut e = editor();
        let id = rect(&mut e);
        e.reshape_selected(PathOp::Offset { distance: 10.0 });
        assert_eq!(e.doc.layers.len(), 2);
        assert_ne!(e.selection, vec![id]);
        e.undo();
        assert_eq!(e.doc.layers.len(), 1);
    }

    #[test]
    fn blend_and_knife_act_on_the_selection() {
        let mut e = editor();
        let first = rect(&mut e);
        let at = Rect::new(600.0, 100.0, 200.0, 100.0);
        let second = e.add_layer(LayerKind::Rect, at, Props::default()).unwrap();
        e.selection = vec![second, first];
        assert_eq!(e.blend_ends(), Some((first, second)));
        e.blend_steps = 2;
        e.blend_selected();
        assert_eq!(e.doc.layers.len(), 4);
        e.undo();

        e.selection.clear();
        let blade = vector_tools::Path::from_svg("M 200 0 L 200 400").unwrap();
        e.knife(blade);
        assert_eq!(e.doc.layers.len(), 3);
    }

    #[test]
    fn a_clipped_layer_is_only_clickable_inside_its_mask() {
        let mut e = editor();
        let mask = e
            .add_layer(
                LayerKind::Ellipse,
                Rect::new(100.0, 100.0, 200.0, 200.0),
                Props::default(),
            )
            .unwrap();
        let photo = e
            .add_layer(
                LayerKind::Rect,
                Rect::new(200.0, 100.0, 300.0, 200.0),
                Props::default(),
            )
            .unwrap();
        let format = e.active;
        assert_eq!(e.hit(format, 450.0, 200.0), Some(photo));
        e.selection = vec![photo];
        e.toggle_clipped();
        assert_eq!(e.hit(format, 450.0, 200.0), None);
        assert_eq!(e.hit(format, 250.0, 200.0), Some(photo));
        assert_eq!(e.hit(format, 120.0, 200.0), Some(mask));
        e.toggle_clipped();
        assert_eq!(e.hit(format, 450.0, 200.0), Some(photo));
    }

    #[test]
    fn text_takes_over_the_selected_shape_and_stays_clickable() {
        let mut e = editor();
        let shape = e
            .add_layer(
                LayerKind::Ellipse,
                Rect::new(200.0, 300.0, 400.0, 400.0),
                Props::default(),
            )
            .unwrap();
        let words = e
            .add_layer(
                LayerKind::Text,
                Rect::new(0.0, 0.0, 300.0, 60.0),
                Props {
                    text: "Hello".into(),
                    font_size: 60.0,
                    ..Props::default()
                },
            )
            .unwrap();
        e.selection = vec![shape, words];
        e.put_text_on_path();
        assert_eq!(e.selection, vec![words]);
        assert_eq!(e.doc.layers.len(), 1);
        // Just above the circle's box, where the letters are.
        assert_eq!(e.hit(e.active, 400.0, 270.0), Some(words));
        e.release_text_from_path();
        assert!(!e.doc.layer(words).unwrap().props(e.active).is_on_path());
    }

    #[test]
    fn the_eyedropper_takes_a_colour_or_a_whole_style() {
        let mut e = editor();
        let red = e
            .add_layer(
                LayerKind::Rect,
                Rect::new(100.0, 100.0, 200.0, 200.0),
                Props {
                    fill: [200, 0, 0, 255],
                    stroke: [0, 0, 0, 255],
                    stroke_width: 8.0,
                    ..Props::default()
                },
            )
            .unwrap();
        let other = e
            .add_layer(
                LayerKind::Ellipse,
                Rect::new(500.0, 100.0, 200.0, 200.0),
                Props::default(),
            )
            .unwrap();
        e.selection = vec![other];
        let look = |e: &Editor| e.doc.layer(other).unwrap().props(e.active);

        e.eyedrop(e.active, 200.0, 200.0, false);
        assert_eq!(look(&e).fill, [200, 0, 0, 255]);
        assert_eq!(look(&e).stroke_width, 0.0);
        // The empty background is a colour too.
        e.eyedrop(e.active, 900.0, 900.0, false);
        assert_eq!(look(&e).fill, [255, 255, 255, 255]);

        e.eyedrop(e.active, 200.0, 200.0, true);
        let source = e.doc.layer(red).unwrap().props(e.active);
        assert_eq!(look(&e).fill, source.fill);
        assert_eq!(look(&e).stroke_width, source.stroke_width);
        e.undo();
        assert_eq!(look(&e).fill, [255, 255, 255, 255]);
    }

    #[test]
    fn colours_in_use_are_listed_and_swapped() {
        let mut e = editor();
        let props = Props {
            fill: [10, 20, 30, 255],
            ..Props::default()
        };
        let id = e
            .add_layer(LayerKind::Rect, Rect::new(0.0, 0.0, 50.0, 50.0), props)
            .unwrap();
        let colors = e.design_colors();
        assert!(colors.contains(&[10, 20, 30, 255]));
        assert!(colors.contains(&[255, 255, 255, 255]));

        e.selection = vec![id];
        e.swap_fill_and_line();
        let now = e.doc.layer(id).unwrap().props(e.active);
        assert_eq!((now.fill[3], now.stroke), (0, [10, 20, 30, 255]));
        assert_eq!(now.stroke_width, 4.0);
        e.swap_fill_and_line();
        let back = e.doc.layer(id).unwrap().props(e.active);
        assert_eq!((back.fill, back.stroke_width), ([10, 20, 30, 255], 0.0));
    }

    #[test]
    fn warped_text_stays_editable_and_bends_on_the_canvas() {
        let mut e = editor();
        let props = Props {
            text: "SUMMER SALE".into(),
            font_size: 100.0,
            fill: [0, 0, 0, 255],
            ..Props::default()
        };
        let id = e
            .add_layer(
                LayerKind::Text,
                Rect::new(100.0, 500.0, 800.0, 130.0),
                props,
            )
            .unwrap();
        e.commit();
        let straight = tandem_core::render::render_format(&e.doc, e.active, &mut e.text, 0.25);
        // A point above the box, where only the arch reaches.
        assert_eq!(e.hit(e.active, 500.0, 420.0), None);
        e.reshape_selected(PathOp::Warp {
            shape: Warp::Arc,
            bend: 0.6,
        });
        let layer = e.doc.layer(id).unwrap();
        assert_eq!(layer.kind, LayerKind::Text);
        assert_eq!(layer.props(e.active).text, "SUMMER SALE");
        assert!(layer.props(e.active).is_warped());
        let bent = tandem_core::render::render_format(&e.doc, e.active, &mut e.text, 0.25);
        assert_ne!(straight.unwrap().data(), bent.unwrap().data());
        assert_eq!(e.hit(e.active, 500.0, 420.0), Some(id));
        e.undo();
        assert!(!e.doc.layer(id).unwrap().props(e.active).is_warped());
    }

    #[test]
    fn a_gesture_undoes_as_one_step() {
        let mut e = editor();
        let id = rect(&mut e);
        e.commit();
        for _ in 0..5 {
            e.nudge(1.0, 0.0);
        }
        e.commit();
        assert_eq!(e.rect(id, e.active).unwrap().x, 105.0);
        e.undo();
        assert_eq!(e.rect(id, e.active).unwrap().x, 100.0);
        e.redo();
        assert_eq!(e.rect(id, e.active).unwrap().x, 105.0);
    }

    #[test]
    fn align_centres_in_every_following_format() {
        let mut e = editor();
        let id = rect(&mut e);
        e.align(Align::HCenter);
        let story = e.doc.formats[1].id;
        assert_eq!(e.rect(id, story).unwrap().center().0, 540.0);
    }

    #[test]
    fn align_right_reaches_the_edge_of_each_format() {
        let mut e = editor();
        let id = rect(&mut e);
        let wide = e.doc.formats[1].id;
        e.run_step([Command::ResizeFormat {
            id: wide,
            width: 1920,
            height: 1080,
        }]);
        e.selection = vec![id];
        e.align(Align::Right);
        for format in [e.active, wide] {
            let width = e.doc.format(format).unwrap().size().0;
            let right = e.rect(id, format).unwrap().right();
            assert!((right - width).abs() < 0.01, "{right} {width}");
        }
    }

    #[test]
    fn reset_with_all_formats_on_puts_back_only_the_formats_that_differ() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        let (feed, story) = (e.doc.formats[0].id, e.doc.formats[1].id);
        let shared = e.rect(id, story).unwrap();
        e.active = story;
        e.scope = Scope::Format;
        let moved = Rect::new(shared.x + 40.0, shared.y + 60.0, shared.w, shared.h);
        e.run_step([Command::SetRect { id, rect: moved }]);
        e.scope = Scope::All;
        e.active = feed;
        let before = e.rect(id, feed).unwrap();
        assert_eq!(e.own_formats(), [story]);
        let changed = e.doc.clone();
        e.reset_selected();
        let step = tandem_core::steps::describe(&changed, &e.doc);
        assert!(step.starts_with("Reset "), "{step}");
        assert!(e.own_formats().is_empty() && !e.can_reset());
        assert_eq!(e.rect(id, story).unwrap(), shared);
        assert_eq!(e.rect(id, feed).unwrap(), before);
    }

    #[test]
    fn unlock_all_and_show_all_bring_everything_back() {
        let mut e = editor();
        let id = rect(&mut e);
        e.selection = vec![id];
        e.toggle_hidden();
        e.toggle_locked();
        assert!(e.any_locked() && e.any_hidden());
        e.unlock_all();
        e.show_all();
        assert!(!e.any_locked() && !e.any_hidden());
        for format in &e.doc.formats {
            assert!(e.doc.layer(id).unwrap().props(format.id).visible);
        }
    }

    #[test]
    fn text_size_steps_from_each_layers_own_size() {
        let mut e = editor();
        let mut text = |size: f32| {
            let props = Props {
                text: "Sale".into(),
                font_size: size,
                ..Props::default()
            };
            e.add_layer(LayerKind::Text, Rect::new(0.0, 0.0, 300.0, 80.0), props)
                .unwrap()
        };
        let (a, b) = (text(40.0), text(90.0));
        e.commit();
        e.selection = vec![a, b];
        e.step_font_size(2.0);
        let size = |e: &Editor, id| e.doc.layer(id).unwrap().props(e.active).font_size;
        assert_eq!((size(&e, a), size(&e, b)), (42.0, 92.0));
        e.undo();
        assert_eq!((size(&e, a), size(&e, b)), (40.0, 90.0));
    }

    #[test]
    fn a_warped_shape_bends_where_it_is_drawn_and_straightens_again() {
        let mut e = editor();
        let at = Rect::new(100.0, 400.0, 600.0, 100.0);
        let id = e.add_layer(LayerKind::Rect, at, Props::default()).unwrap();
        e.selection = vec![id];
        assert!(!e.is_bent());
        let outline = e.doc.outline_in(id, e.active);
        let format = e.active;
        // Above the middle of the flat rectangle.
        let above = (400.0, 380.0);
        assert_ne!(e.hit(format, above.0, above.1), Some(id));
        e.warp_selected(Some(Warp::Arc));
        assert!(e.is_bent());
        assert_eq!(e.hit(format, above.0, above.1), Some(id));
        // The shape under the warp is as it was.
        assert_eq!(e.doc.outline_in(id, format), outline);
        e.warp_selected(None);
        assert!(!e.is_bent());
        assert_ne!(e.hit(format, above.0, above.1), Some(id));
    }

    #[test]
    fn hit_test_skips_the_corners_of_an_ellipse() {
        let mut e = editor();
        let id = e
            .add_layer(
                LayerKind::Ellipse,
                Rect::new(0.0, 0.0, 100.0, 100.0),
                Props::default(),
            )
            .unwrap();
        assert_eq!(e.hit(e.active, 50.0, 50.0), Some(id));
        assert_eq!(e.hit(e.active, 3.0, 3.0), None);
    }

    #[test]
    fn every_layer_under_a_point_is_listed_topmost_first() {
        let mut e = editor();
        let square = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut add = |rect| {
            e.add_layer(LayerKind::Rect, rect, Props::default())
                .unwrap()
        };
        let bottom = add(square);
        let top = add(square);
        add(Rect::new(500.0, 500.0, 10.0, 10.0));
        e.run_step([Command::SetLocked {
            id: top,
            locked: true,
        }]);
        // A locked layer is listed, though a click goes through it.
        assert_eq!(e.layers_under(e.active, 50.0, 50.0), [top, bottom]);
        assert_eq!(e.hit(e.active, 50.0, 50.0), Some(bottom));
        assert!(e.layers_under(e.active, 300.0, 300.0).is_empty());
    }

    #[test]
    fn a_file_written_elsewhere_is_noticed_before_saving_over_it() {
        let folder = std::env::temp_dir().join(format!("tandem-outside-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("design.kinwell");
        let mut e = editor();
        rect(&mut e);
        e.save_to(&file).unwrap();
        assert!(!e.changed_outside());
        // A colleague, or a synced folder.
        std::fs::write(&file, "something else").unwrap();
        assert!(e.changed_outside());
        e.accept_outside_change();
        assert!(!e.changed_outside());
        // A file that was removed is simply written again.
        std::fs::remove_file(&file).unwrap();
        assert!(!e.changed_outside());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn save_and_open_round_trip_with_an_image() {
        let mut e = editor();
        let mut png = Vec::new();
        let pixel = tandem_core::render::render_format(&e.doc, e.active, &mut e.text, 0.1).unwrap();
        png.extend(pixel.encode_png().unwrap());
        e.add_image("photo.png", png, None).unwrap();
        let dir = std::env::temp_dir().join(format!("tandem-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.tandem");
        e.save_to(&file).unwrap();
        let mut other = editor();
        other.open(&file).unwrap();
        assert_eq!(other.doc.layers, e.doc.layers);
        assert_eq!(other.doc.assets.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_turned_layer_is_picked_where_it_shows() {
        let mut e = editor();
        let id = e
            .add_layer(
                LayerKind::Rect,
                Rect::new(340.0, 600.0, 400.0, 100.0),
                Props::default(),
            )
            .unwrap();
        let f = e.active;
        e.run_step([Command::SetRotation { id, degrees: 90.0 }]);
        assert_eq!(e.hit(f, 540.0, 500.0), Some(id));
        assert_eq!(e.hit(f, 360.0, 650.0), None);
        let b = e.bounds(id, f).unwrap();
        assert!(
            (b.w - 100.0).abs() < 0.1 && (b.h - 400.0).abs() < 0.1,
            "{b:?}"
        );
    }

    #[test]
    fn a_paint_layer_covers_every_format_and_is_clicked_only_where_painted() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let below = editor.add_paint_layer().unwrap();
        let id = editor.add_paint_layer().unwrap();
        assert_eq!(editor.selection, [id]);
        assert_eq!(editor.doc.layer(id).unwrap().name, "Paint 2");
        let formats: Vec<_> = editor
            .doc
            .formats
            .iter()
            .map(|f| (f.id, f.size()))
            .collect();
        for &(format, (w, h)) in &formats {
            let r = editor.rect(id, format).unwrap();
            assert!(
                r.x <= 0.0 && r.y <= 0.0 && r.x + r.w >= w && r.y + r.h >= h,
                "{r:?}"
            );
        }

        let feed = editor.active;
        let (w, h) = editor.doc.format(feed).unwrap().size();
        let (cx, cy) = (w / 2.0, h / 2.0);
        assert_eq!(editor.hit(feed, cx, cy), None);
        assert_eq!(editor.hit_to_paint(feed, cx, cy), Some(id));

        editor.tool = Tool::Brush;
        let middle = tandem_core::raster_tools::Point::new(w / 2.0, h / 2.0);
        let stroke = editor.stroke_edit(vec![middle], 100.0).unwrap();
        editor.put_stroke(below, None, stroke).unwrap();
        editor.commit();
        assert_eq!(editor.hit(feed, cx, cy), Some(below));
        assert_eq!(editor.hit(feed, 5.0, 5.0), None);
    }

    #[test]
    fn new_text_contrasts_with_what_is_behind_it() {
        let mut e = editor();
        let spot = Rect::new(100.0, 100.0, 300.0, 100.0);
        assert_eq!(e.ink_for(spot), [20, 20, 20, 255]);
        let dark = Props {
            fill: [20, 60, 50, 255],
            ..Props::default()
        };
        e.add_layer(LayerKind::Rect, Rect::new(0.0, 0.0, 600.0, 600.0), dark)
            .unwrap();
        assert_eq!(e.ink_for(spot), [255, 255, 255, 255]);
        let below = Rect::new(100.0, 900.0, 300.0, 100.0);
        assert_eq!(e.ink_for(below), [20, 20, 20, 255]);
    }

    #[test]
    fn bold_and_fill_reach_only_the_selected_characters() {
        let mut e = editor();
        let props = Props {
            text: "Big sale".into(),
            fill: [0, 0, 0, 255],
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 800.0, 130.0);
        let id = e.add_layer(LayerKind::Text, area, props).unwrap();
        e.commit();
        let look = |e: &Editor| e.doc.layer(id).unwrap().props(e.active);

        e.text_range = Some((id, 4..8));
        e.set_selected(Value::Bold(true));
        e.set_selected(Value::FillStyle(FillStyle::Solid));
        e.set_selected(Value::Fill([255, 0, 0, 255]));
        assert!(!look(&e).bold);
        assert_eq!(look(&e).fill, [0, 0, 0, 255]);
        let shown = e.shown_style(look(&e));
        assert!(shown.bold);
        assert_eq!(shown.fill, [255, 0, 0, 255]);

        // Toggling off what the controls show leaves no run behind.
        e.set_selected(Value::Bold(!shown.bold));
        e.set_selected(Value::Fill([0, 0, 0, 255]));
        assert!(look(&e).runs.is_empty());

        // A single word can be struck through.
        e.set_selected(Value::Strikethrough(true));
        assert!(!look(&e).strikethrough && e.shown_style(look(&e)).strikethrough);
        e.set_selected(Value::Strikethrough(false));
        assert!(look(&e).runs.is_empty());

        // With nothing selected inside the text, the layer changes as before.
        e.text_range = None;
        e.set_selected(Value::Bold(true));
        assert!(look(&e).bold);
    }

    #[test]
    fn size_and_font_reach_only_the_selected_characters() {
        let mut e = editor();
        let props = Props {
            text: "50% off".into(),
            font_size: 100.0,
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 800.0, 130.0);
        let id = e.add_layer(LayerKind::Text, area, props).unwrap();
        e.commit();
        let look = |e: &Editor| e.doc.layer(id).unwrap().props(e.active);

        e.text_range = Some((id, 0..3));
        e.set_selected(Value::FontSize(180.0));
        e.set_selected(Value::FontFamily("Anton".into()));
        e.step_font_size(20.0);
        let shown = e.shown_style(look(&e));
        assert_eq!(
            (shown.font_size, shown.font_family.as_str()),
            (200.0, "Anton")
        );
        assert_eq!(look(&e).font_size, 100.0);
        assert_eq!(look(&e).runs[0].scale, Some(2.0));

        // A new size for the whole layer keeps the word twice as large, and a
        // new font for it takes over the word's.
        e.text_range = None;
        e.set_selected(Value::FontSize(50.0));
        e.set_selected(Value::FontFamily("Inter".into()));
        let run = &look(&e).runs[0];
        assert_eq!((run.scale, run.font.as_deref()), (Some(2.0), None));
    }

    #[test]
    fn spacing_steps_from_the_keyboard_stay_in_range() {
        let mut e = editor();
        let props = Props {
            text: "Sale".into(),
            line_height: 1.2,
            ..Props::default()
        };
        let area = Rect::new(100.0, 100.0, 800.0, 130.0);
        let id = e.add_layer(LayerKind::Text, area, props).unwrap();
        e.commit();
        let look = |e: &Editor| e.doc.layer(id).unwrap().props(e.active);

        e.step_spacing(20.0, 0.0);
        e.step_spacing(20.0, 0.0);
        e.step_spacing(0.0, -0.05);
        assert_eq!((look(&e).tracking, look(&e).line_height), (40.0, 1.15));
        e.step_spacing(-900.0, 0.0);
        e.step_spacing(0.0, 9.0);
        assert_eq!((look(&e).tracking, look(&e).line_height), (-200.0, 4.0));
    }

    #[test]
    fn a_copy_made_while_editing_one_format_says_it_shows_elsewhere() {
        let mut e = editor();
        let first = rect(&mut e);
        assert!(e.status.is_none());
        let [feed, story] = [0, 1].map(|at| e.doc.formats[at].id);
        e.scope = Scope::Format;
        e.selection = vec![first];
        e.copy();
        e.paste(false);
        let (said, _) = e.status.take().expect("pasting says so");
        assert_eq!(said, NEW_LAYERS);
        e.duplicate();
        assert!(e.status.take().is_some());

        // One click keeps the copy to the format it was made in.
        let made = e.selection[0];
        assert_eq!(e.new_layers_here(), Some(&[made][..]));
        e.keep_new_layers_here();
        let layer = e.doc.layer(made).unwrap();
        assert!(layer.props(feed).visible);
        assert!(!layer.props(story).visible);
        assert!(!layer.is_custom(story));
        assert!(e.new_layers_here().is_none());
        e.undo();
        assert!(e.doc.layer(made).unwrap().props(story).visible);

        // What is drawn here stays here, so there is nothing to say, and the
        // same for a copy of it.
        rect(&mut e);
        assert!(e.status.is_none());
        e.duplicate();
        assert!(e.status.is_none());
        // Nor where all the formats are being edited.
        e.scope = Scope::All;
        e.selection = vec![first];
        e.duplicate();
        assert!(e.status.is_none());
        assert!(e.new_layers_here().is_none());
    }

    #[test]
    fn a_copied_style_is_given_to_other_layers_in_one_step() {
        let mut e = editor();
        let [from, onto] = [(); 2].map(|()| rect(&mut e));
        e.selection = vec![from];
        e.set_selected(Value::Fill([10, 20, 30, 255]));
        e.set_selected(Value::Opacity(0.5));
        e.commit();
        e.copy_style();
        e.selection = vec![onto];
        e.paste_style();
        let format = e.active;
        let look = |e: &Editor| {
            let props = e.doc.layer(onto).unwrap().props(format);
            (props.fill, props.opacity)
        };
        assert_eq!(look(&e), ([10, 20, 30, 255], 0.5));
        e.undo();
        assert_eq!(look(&e).1, 1.0);
    }

    #[test]
    fn fading_a_whole_group_fades_it_as_one_object() {
        let mut e = editor();
        let first = rect(&mut e);
        let second = rect(&mut e);
        e.selection = vec![first, second];
        e.group_selected();
        let group = e.selected_group().unwrap();
        e.set_opacity(0.4);
        let format = e.active;
        let look = |e: &Editor| e.doc.group(group).unwrap().look_in(format).opacity;
        assert_eq!(look(&e), 0.4);
        assert_eq!(e.doc.layer(first).unwrap().props(format).opacity, 1.0);
        assert_eq!(e.history_steps().last().unwrap().0, "Change group opacity");
        e.undo();
        assert_eq!(look(&e), 1.0);

        // One layer of the group on its own is faded by itself.
        e.selection = vec![first];
        e.set_opacity(0.5);
        assert_eq!(e.doc.layer(first).unwrap().props(format).opacity, 0.5);
        assert_eq!(look(&e), 1.0);
    }

    #[test]
    fn setting_what_is_already_there_is_no_undo_step() {
        let mut e = editor();
        rect(&mut e);
        let blue = Value::Fill([10, 20, 30, 255]);
        e.set_selected(blue.clone());
        e.commit();
        let steps = e.history_steps().len();
        e.set_selected(blue);
        e.commit();
        assert_eq!(e.history_steps().len(), steps);

        // Nor does it throw away what could be redone.
        e.undo();
        let fill = e.doc.layers[0].props(e.active).fill;
        e.set_selected(Value::Fill(fill));
        e.commit();
        assert!(e.can_redo());
    }

    #[test]
    fn restoring_a_version_is_named_as_that_in_the_history() {
        let mut e = editor();
        let a = rect(&mut e);
        e.commit();
        e.save_version("First", 1);
        e.selection = vec![a];
        e.set_selected(Value::Opacity(0.5));
        e.commit();
        assert!(e.restore_version(0));
        let last = |e: &Editor| e.history_steps().pop().unwrap().0;
        assert_eq!(last(&e), "Restore version First");
        // The name stays with the step through undo and redo.
        e.undo();
        assert_eq!(last(&e), "Restore version First");
        e.redo();
        assert_eq!(last(&e), "Restore version First");
    }

    #[test]
    fn undo_and_redo_show_the_format_and_layer_that_changed() {
        let mut e = editor();
        let [a, b] = [(); 2].map(|()| rect(&mut e));
        let [feed, story] = [0, 1].map(|at| e.doc.formats[at].id);
        (e.active, e.scope) = (story, Scope::Format);
        e.selection = vec![a];
        e.set_selected(Value::Fill([1, 2, 3, 255]));
        e.commit();
        let only_story = e.doc.clone();

        (e.active, e.scope) = (feed, Scope::All);
        e.selection = vec![b];
        e.undo();
        assert_eq!((e.active, e.selection.clone()), (story, vec![a]));
        assert_eq!(e.bring.take(), Some(vec![a]));

        e.active = feed;
        e.redo();
        assert_eq!((e.active, e.selection.clone()), (story, vec![a]));
        assert!(e.doc == only_story);

        // A step in every format leaves the one being looked at.
        e.scope = Scope::All;
        e.selection = vec![b];
        e.set_selected(Value::Opacity(0.5));
        e.commit();
        (e.active, e.selection) = (feed, Vec::new());
        e.undo();
        assert_eq!((e.active, e.selection.clone()), (feed, vec![b]));
    }

    #[test]
    fn undoing_what_was_drawn_in_one_format_shows_that_format() {
        let mut e = editor();
        rect(&mut e);
        let [feed, story] = [0, 1].map(|at| e.doc.formats[at].id);
        (e.active, e.scope) = (story, Scope::Format);
        rect(&mut e);
        e.active = feed;
        e.undo();
        assert_eq!(e.active, story);
        e.active = feed;
        e.redo();
        assert_eq!(e.active, story);
        // The history marks the step with that format too.
        e.commit();
        assert_eq!(e.history_steps().pop().unwrap().1, Some(story));
    }
}
