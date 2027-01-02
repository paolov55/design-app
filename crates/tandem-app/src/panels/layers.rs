//! The list of layers.

use std::collections::HashMap;
use tandem_i18n::{noop, tr, trf};

use eframe::egui::{self, Align2, Color32, Key, Rect, RichText, Sense, Stroke, pos2, vec2};
use tandem_core::{Command, GroupId, LayerColor, LayerId, LayerKind, Scope, Value};

use crate::editor::Editor;
use crate::icons::{Icon, Icons};
use crate::mirror;
use crate::theme;

use super::thumbs;
use super::*;

fn kind_icon(kind: LayerKind) -> Icon {
    match kind {
        LayerKind::Rect => Icon::Rectangle,
        LayerKind::Ellipse => Icon::Ellipse,
        LayerKind::Text => Icon::Text,
        LayerKind::Path => Icon::Pen,
        LayerKind::Image => Icon::Image,
        LayerKind::Adjustment => Icon::Opacity,
    }
}

/// One line of the list: a layer, or the header of a group.
#[derive(Clone)]
enum Item {
    Layer {
        id: LayerId,
        name: String,
        kind: LayerKind,
        visible: bool,
        locked: bool,
        clipped: bool,
        label: Option<LayerColor>,
    },
    Group {
        id: GroupId,
        name: String,
        members: Vec<LayerId>,
        open: bool,
    },
}

struct Line {
    item: Item,
    /// The groups around it, outermost first.
    path: Vec<GroupId>,
}

/// The colours a layer can be marked with, as the menus name them. Their
/// orange and green stay away from the two hues that mean shared and own.
pub(super) const LABELS: [(LayerColor, &str, Color32); 7] = [
    (
        LayerColor::Red,
        noop("Red"),
        Color32::from_rgb(0xE0, 0x52, 0x52),
    ),
    (
        LayerColor::Orange,
        noop("Orange"),
        Color32::from_rgb(0xB8, 0x5C, 0x1E),
    ),
    (
        LayerColor::Yellow,
        noop("Yellow"),
        Color32::from_rgb(0xE5, 0xC5, 0x3B),
    ),
    (
        LayerColor::Green,
        noop("Green"),
        Color32::from_rgb(0x58, 0xA8, 0x4A),
    ),
    (
        LayerColor::Blue,
        noop("Blue"),
        Color32::from_rgb(0x4C, 0x7F, 0xE8),
    ),
    (
        LayerColor::Violet,
        noop("Violet"),
        Color32::from_rgb(0x9B, 0x6F, 0xE0),
    ),
    (
        LayerColor::Gray,
        noop("Gray"),
        Color32::from_rgb(0x8A, 0x91, 0x99),
    ),
];

/// The tick for a colour in a menu: every selected layer has it.
pub(super) fn label_tick(editor: &Editor, label: Option<LayerColor>) -> &'static str {
    let has = |id: &LayerId| editor.doc.layer(*id).is_some_and(|l| l.label == label);
    let all = !editor.selection.is_empty() && editor.selection.iter().all(has);
    if all { "✔" } else { "" }
}

fn label_color(label: LayerColor) -> Color32 {
    let found = LABELS.iter().find(|(l, ..)| *l == label);
    found.map_or(theme::DIM, |(.., color)| *color)
}

/// The sorts of layer the list can be narrowed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sort {
    Shapes,
    Text,
    Pictures,
    Paths,
    Adjustments,
}

const SORTS: [(Sort, &str); 5] = [
    (Sort::Shapes, noop("Shapes")),
    (Sort::Text, noop("Text")),
    (Sort::Pictures, noop("Pictures")),
    (Sort::Paths, noop("Paths")),
    (Sort::Adjustments, noop("Adjustments")),
];

impl Sort {
    fn holds(self, kind: LayerKind) -> bool {
        match self {
            Sort::Shapes => matches!(kind, LayerKind::Rect | LayerKind::Ellipse),
            Sort::Text => kind == LayerKind::Text,
            Sort::Pictures => kind == LayerKind::Image,
            Sort::Paths => kind == LayerKind::Path,
            Sort::Adjustments => kind == LayerKind::Adjustment,
        }
    }
}

/// What the list is narrowed to.
#[derive(Default)]
pub(super) struct Filter {
    /// Part of a layer's name, or of the name of a group around it.
    name: String,
    sort: Option<Sort>,
    label: Option<LayerColor>,
    /// Only layers that differ from the shared design in some format.
    own: bool,
    /// The name box had the keyboard when it was last drawn.
    typing: bool,
}

impl Filter {
    /// What Escape does to the name box. egui has taken the focus from it by
    /// the time the app reads keys, so the box says whether it had it.
    pub(super) fn escape(&mut self) -> bool {
        let typing = std::mem::take(&mut self.typing);
        if typing {
            self.name.clear();
        }
        typing
    }

    fn on(&self) -> bool {
        !self.name.trim().is_empty() || self.sort.is_some() || self.label.is_some() || self.own
    }

    fn holds(&self, doc: &tandem_core::Document, layer: &tandem_core::Layer) -> bool {
        let wanted = folded(self.name.trim());
        let named = |name: &str| folded(name).contains(&wanted);
        let groups = || doc.group_chain(layer.group).into_iter();
        (wanted.is_empty()
            || named(&layer.name)
            || groups().any(|g| doc.group(g).is_some_and(|g| named(&g.name))))
            && self.sort.is_none_or(|sort| sort.holds(layer.kind))
            && self.label.is_none_or(|label| layer.label == Some(label))
            && (!self.own || doc.formats.iter().any(|f| layer.is_custom(f.id)))
    }
}

/// The list from the top of the stack down, leaving out what closed groups hold.
/// A filter leaves out what does not match, and opens every group to show what
/// does.
fn lines(editor: &Editor, state: &PanelState) -> Vec<Line> {
    let doc = &editor.doc;
    let format = editor.active;
    let mut out = Vec::new();
    let mut inside: Vec<GroupId> = Vec::new();
    // Gathered in one pass: asking the document group by group would look through
    // every layer for each of them, on every frame.
    let chains: Vec<Vec<GroupId>> = (doc.layers.iter())
        .map(|l| doc.group_chain(l.group))
        .collect();
    let mut members: HashMap<GroupId, Vec<LayerId>> = HashMap::new();
    for (l, chain) in doc.layers.iter().zip(&chains) {
        for group in chain {
            members.entry(*group).or_default().push(l.id);
        }
    }
    let filtered = state.filter.on();
    for (l, path) in doc.layers.iter().zip(chains).rev() {
        if filtered && !state.filter.holds(doc, l) {
            continue;
        }
        let shared = inside.iter().zip(&path).take_while(|(a, b)| a == b).count();
        let closed = |g: &GroupId| !filtered && state.collapsed.contains(g);
        let hidden = |depth: usize| path[..depth].iter().any(closed);
        for depth in shared..path.len() {
            let Some(group) = doc.group(path[depth]) else {
                continue;
            };
            if !hidden(depth) {
                out.push(Line {
                    item: Item::Group {
                        id: group.id,
                        name: group.name.clone(),
                        members: members.get(&group.id).cloned().unwrap_or_default(),
                        open: !closed(&group.id),
                    },
                    path: path[..depth].to_vec(),
                });
            }
        }
        if !hidden(path.len()) {
            out.push(Line {
                item: Item::Layer {
                    id: l.id,
                    name: l.name.clone(),
                    kind: l.kind,
                    visible: l.props(format).visible,
                    locked: l.locked,
                    clipped: l.clipped,
                    label: l.label,
                },
                path: path.clone(),
            });
        }
        inside = path;
    }
    out
}

fn links(doc: &tandem_core::Document, layer: &tandem_core::Layer) -> Vec<Link> {
    let formats = doc.formats.iter();
    formats
        .map(|f| {
            if !layer.props(f.id).visible {
                Link::Hidden
            } else if layer.is_custom(f.id) {
                Link::Own
            } else {
                Link::Shared
            }
        })
        .collect()
}

/// How far each level of grouping is indented.
const INDENT: f32 = 14.0;
/// How tall a row is.
const ROW: f32 = 36.0;
/// How wide the column of one format is.
const CELL: f32 = 16.0;
/// The least a name keeps beside the columns; a longer one ends in an ellipsis.
/// Small enough for three formats in the narrowest window.
const NAME: f32 = 40.0;
/// Room at the right of a row for the lock and the eye.
const BUTTONS: f32 = 48.0;

/// Whether rows of this width have room for a column per format beside the
/// name. A design with one format has nothing to compare.
fn shows_links(width: f32, formats: usize) -> bool {
    formats > 1 && width - 40.0 - BUTTONS - formats as f32 * CELL >= NAME
}

/// Where the column of a format is in `row`.
fn cell_x(rtl: bool, row: Rect, at: usize, formats: usize) -> f32 {
    let x = row.right() - BUTTONS - (formats - at) as f32 * CELL + CELL * 0.5;
    mirror::flip_x(rtl, row, x)
}

/// The title of the list and, over the columns, the shape of each format.
fn title(ui: &mut egui::Ui, editor: &Editor) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let rtl = mirror::rtl();
    ui.painter().text(
        pos2(mirror::flip_x(rtl, rect, rect.left()), rect.center().y),
        mirror::align(rtl, Align2::LEFT_CENTER),
        tr("Layers"),
        theme::semibold(13.0),
        theme::TEXT,
    );
    let formats = &editor.doc.formats;
    if !shows_links(rect.width(), formats.len()) {
        return;
    }
    for (at, format) in formats.iter().enumerate() {
        let x = cell_x(rtl, rect, at, formats.len());
        let (w, h) = (format.width as f32, format.height as f32);
        let size = vec2(w, h) * (13.0 / w.max(h));
        let shape = Rect::from_center_size(pos2(x, rect.center().y), size.max(vec2(6.0, 6.0)));
        let here = editor.scope == Scope::Format && editor.active == format.id;
        let color = if here { theme::LOCAL } else { theme::DIM };
        let stroke = Stroke::new(1.5, color);
        ui.painter()
            .rect_stroke(shape, 2.0, stroke, egui::StrokeKind::Inside);
        let area = Rect::from_center_size(pos2(x, rect.center().y), vec2(CELL, 20.0));
        ui.interact(
            area,
            ui.scope_id().with(("format-column", format.id)),
            Sense::hover(),
        )
        .on_hover_text(&format.name);
    }
}

/// The name to look for, and a menu to pick a sort of layer or a colour.
fn search_row(ui: &mut egui::Ui, filter: &mut Filter) {
    ui.horizontal(|ui| {
        ui.with_layout(crate::mirror::far(crate::mirror::rtl()), |ui| {
            let picked = filter.sort.is_some() || filter.label.is_some() || filter.own;
            let text = RichText::new(tr("Filter"));
            let text = if picked {
                text.color(theme::SHARED)
            } else {
                text
            };
            crate::mirror::menu_button(ui, text, |ui| filter_menu(ui, filter));
            let field = egui::TextEdit::singleline(&mut filter.name)
                .hint_text(tr("Search layers"))
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(10, 4));
            let field = ui.add(field);
            ui.ctx().accesskit_node_builder(field.id, |node| {
                node.set_label(tr("Search layers"));
            });
            filter.typing = field.has_focus();
        });
    });
    ui.add_space(2.0);
}

fn filter_menu(ui: &mut egui::Ui, filter: &mut Filter) {
    if crate::mirror::radio(ui, filter.sort.is_none(), tr("All kinds")).clicked() {
        filter.sort = None;
    }
    for (sort, name) in SORTS {
        if crate::mirror::radio(ui, filter.sort == Some(sort), tr(name)).clicked() {
            filter.sort = Some(sort);
        }
    }
    ui.separator();
    if crate::mirror::radio(ui, filter.label.is_none(), tr("Any colour")).clicked() {
        filter.label = None;
    }
    for (label, name, color) in LABELS {
        ui.horizontal(|ui| {
            if crate::mirror::radio(ui, filter.label == Some(label), tr(name)).clicked() {
                filter.label = Some(label);
            }
            let (at, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().rect_filled(at, 3.0, color);
        });
    }
    ui.separator();
    ui.checkbox(&mut filter.own, tr("With own changes"));
    ui.separator();
    if ui.button(tr("Clear filter")).clicked() {
        *filter = Filter::default();
        ui.close();
    }
}

/// What the three marks mean.
fn legend(ui: &mut egui::Ui) {
    // Low rows, so that two of them fit where the list leaves room.
    ui.spacing_mut().interact_size.y = 16.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (link, name) in [
            (Link::Shared, noop("Linked")),
            (Link::Own, noop("Own change")),
            (Link::Hidden, noop("Hidden")),
        ] {
            let said = RichText::new(tr(name)).small().color(theme::DIM);
            let said = egui::WidgetText::from(said).into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Small,
            );
            // A mark and its name go to the next line together.
            if ui.available_size_before_wrap().x < 14.0 + said.size().x {
                ui.end_row();
            }
            let (at, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
            mark(ui.painter(), at.center(), link);
            ui.label(said);
            ui.add_space(6.0);
        }
    });
}

fn fill_of(editor: &Editor, selected: bool) -> Color32 {
    match (selected, editor.scope) {
        (false, _) => Color32::TRANSPARENT,
        (true, Scope::All) => theme::SELECTED_ALL,
        (true, Scope::Format) => theme::SELECTED_THIS,
    }
}

/// Whether this row's name is being typed, so that it must stay drawn.
fn is_renaming(state: &PanelState, item: &Item) -> bool {
    let what = match item {
        Item::Layer { id, .. } => Renamed::Layer(*id),
        Item::Group { id, .. } => Renamed::Group(*id),
    };
    (state.renaming.as_ref()).is_some_and(|(target, ..)| *target == what)
}

/// The layers a row stands for.
fn holds(line: &Line) -> &[LayerId] {
    match &line.item {
        Item::Layer { id, .. } => std::slice::from_ref(id),
        Item::Group { members, .. } => members,
    }
}

/// Every layer from the row of `anchor` to the row that stands for `ids`.
fn range(list: &[Line], anchor: LayerId, ids: &[LayerId]) -> Option<Vec<LayerId>> {
    let from = list
        .iter()
        .position(|line| matches!(&line.item, Item::Layer { id, .. } if *id == anchor))
        .or_else(|| list.iter().position(|line| holds(line).contains(&anchor)))?;
    let to = list.iter().position(|line| holds(line) == ids)?;
    let mut out = Vec::new();
    for line in &list[from.min(to)..=from.max(to)] {
        // An open group's header is followed by its rows, so only those of
        // them inside the range are taken. A closed group is taken whole.
        if matches!(line.item, Item::Group { open: true, .. }) {
            continue;
        }
        for id in holds(line) {
            if !out.contains(id) {
                out.push(*id);
            }
        }
    }
    Some(out)
}

/// A click on a row. Shift selects every row from the one clicked before it,
/// and Ctrl adds or takes away a row, as in other editors.
fn select(
    ui: &egui::Ui,
    editor: &mut Editor,
    list: &[Line],
    anchor: &mut Option<LayerId>,
    ids: &[LayerId],
) {
    let (shift, toggle) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
    if shift && let Some(found) = anchor.and_then(|from| range(list, from, ids)) {
        if !toggle {
            editor.selection.clear();
        }
        editor.selection.retain(|id| !found.contains(id));
        editor.selection.extend(found);
        return;
    }
    *anchor = ids.first().copied();
    if !(shift || toggle) {
        editor.selection = ids.to_vec();
        return;
    }
    let held = ids.iter().all(|id| editor.selection.contains(id));
    editor.selection.retain(|s| !ids.contains(s));
    if !held {
        editor.selection.extend_from_slice(ids);
    }
}

pub(super) fn layers(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    icons: &mut Icons,
    state: &mut PanelState,
    actions: &mut Vec<Action>,
) {
    title(ui, editor);
    if editor.doc.layers.is_empty() {
        state.filter = Filter::default();
        ui.label(RichText::new(tr("No layers yet")).color(theme::DIM));
        return;
    }
    search_row(ui, &mut state.filter);
    // A selection made elsewhere, as by a click on the canvas, is brought
    // into sight, opening the groups around it.
    let reveal = editor.selection != state.seen && !editor.selection.is_empty();
    let mut list = lines(editor, state);
    if reveal && !state.filter.on() && !list.iter().any(|line| stands_for(line, &editor.selection))
    {
        for group in editor.doc.group_path(editor.selection[0]) {
            state.collapsed.remove(&group);
        }
        list = lines(editor, state);
    }
    let wanted = reveal
        .then(|| {
            list.iter()
                .position(|line| stands_for(line, &editor.selection))
        })
        .flatten();
    if list.is_empty() {
        ui.label(RichText::new(tr("No layer matches")).color(theme::DIM));
        if ui.button(tr("Clear filter")).clicked() {
            state.filter = Filter::default();
        }
        return;
    }
    let mut rows: Vec<Rect> = Vec::new();
    // The legend stays under the list, which scrolls.
    let marked = shows_links(ui.available_width(), editor.doc.formats.len());
    let below = if marked { 44.0 } else { 0.0 };
    egui::ScrollArea::vertical()
        .id_salt("layers")
        .max_height((ui.available_height() - below).max(ROW))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            // The row to rename next, when Tab left the one being typed.
            let mut next = None;
            for (number, line) in list.iter().enumerate() {
                // A row scrolled out of sight only keeps its room: a design with
                // hundreds of layers would otherwise draw them all on every frame.
                let room = vec2(ui.available_width(), ROW);
                let here = Rect::from_min_size(ui.cursor().min, room);
                // Unless the keyboard is going through the panel, which has
                // to find every row.
                let seen = ui.is_rect_visible(here) || crate::app::focus::walking(ui.ctx());
                let typing = is_renaming(state, &line.item);
                if !seen && !typing {
                    rows.push(ui.allocate_space(room).1);
                    continue;
                }
                let inset = line.path.len() as f32 * INDENT;
                let rect = match line.item.clone() {
                    Item::Layer {
                        id,
                        name,
                        kind,
                        visible,
                        locked,
                        clipped,
                        label,
                    } => {
                        let fill = fill_of(editor, editor.selection.contains(&id));
                        let (rect, response) = tall_row(ui, fill, ROW);
                        // The row is laid out from left to right and turned
                        // where reading starts at the right.
                        let rtl = mirror::rtl();
                        let x = |at: f32| mirror::flip_x(rtl, rect, at);
                        let turned = |part: Rect| mirror::flipped(rtl, rect, part);
                        if let Some(label) = label {
                            let strip = Rect::from_min_size(
                                rect.left_top() + vec2(0.0, 3.0),
                                vec2(3.0, rect.height() - 6.0),
                            );
                            ui.painter()
                                .rect_filled(turned(strip), 1.5, label_color(label));
                        }
                        let cell = |from_right: f32| {
                            Rect::from_center_size(
                                pos2(x(rect.right() - from_right), rect.center().y),
                                vec2(20.0, 20.0),
                            )
                        };
                        let eye = ui.interact(cell(14.0), response.id.with("eye"), Sense::click());
                        let lock =
                            ui.interact(cell(36.0), response.id.with("lock"), Sense::click());
                        named(&response, editor.selection.contains(&id), &name);
                        named_switch(&eye, visible, &trf!("Show {name}", name));
                        named_switch(&lock, locked, &trf!("Lock {name}", name));
                        let color = if visible { theme::TEXT } else { theme::DIM };
                        // Clipped layers sit indented, with an arrow down to their mask.
                        let indent = inset + if clipped { 14.0 } else { 0.0 };
                        if clipped {
                            let at = pos2(x(rect.left() + 9.0 + inset), rect.center().y);
                            let line = Stroke::new(1.0, theme::DIM);
                            for from in [vec2(0.0, -6.0), vec2(-3.0, 0.0), vec2(3.0, 0.0)] {
                                ui.painter()
                                    .line_segment([at + from, at + vec2(0.0, 3.0)], line);
                            }
                        }
                        let picture_at = Rect::from_center_size(
                            pos2(x(rect.left() + 15.0 + indent), rect.center().y),
                            vec2(26.0, 26.0),
                        );
                        let format = editor.active;
                        let pictured = thumbs::has_picture(kind)
                            && ui.is_rect_visible(picture_at)
                            && state.thumbs.paint(ui, picture_at, editor, id, format);
                        if !pictured {
                            let icon_at = picture_at.shrink(3.0);
                            icons.paint(ui.painter(), icon_at, kind_icon(kind), 15.0, theme::DIM);
                        }
                        let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
                        icons.paint(ui.painter(), eye.rect, eye_icon, 15.0, theme::DIM);
                        if locked || response.hovered() || lock.hovered() {
                            let lock_icon = if locked { Icon::Lock } else { Icon::Unlock };
                            icons.paint(ui.painter(), lock.rect, lock_icon, 14.0, theme::DIM);
                        }
                        // Only for rows in sight: it looks at every format.
                        let links = (editor.doc.layer(id))
                            .map(|l| links(&editor.doc, l))
                            .unwrap_or_default();
                        let formats = editor.doc.formats.len();
                        let marked = shows_links(rect.width(), formats);
                        let mut name_end = rect.right() - 62.0;
                        let mut to_format = None;
                        if marked {
                            name_end = rect.right() - BUTTONS - formats as f32 * CELL - 4.0;
                            for (at, link) in links.iter().enumerate() {
                                let along = cell_x(rtl, rect, at, formats);
                                let center = pos2(along, rect.center().y);
                                mark(ui.painter(), center, *link);
                                let area = Rect::from_center_size(center, vec2(CELL, ROW - 8.0));
                                let of = &editor.doc.formats[at];
                                let how = match link {
                                    Link::Shared => noop("linked"),
                                    Link::Own => noop("own change"),
                                    Link::Hidden => noop("hidden"),
                                };
                                let what = trf!(
                                    "{name} in {format}: {how}",
                                    name,
                                    format = of.name,
                                    how = tr(how)
                                );
                                let cell =
                                    ui.interact(area, response.id.with(of.id), Sense::click());
                                if called(cell, &what).on_hover_text(what).clicked() {
                                    to_format = Some(of.id);
                                }
                            }
                        } else {
                            // No room for a column each: one dot says that
                            // some format has its own version.
                            let own: Vec<_> = (editor.doc.formats.iter().zip(&links))
                                .filter(|(_, link)| **link == Link::Own)
                                .map(|(f, _)| f)
                                .collect();
                            if let Some(first) = own.first() {
                                let at = pos2(x(rect.right() - 54.0), rect.center().y);
                                ui.painter().circle_filled(at, 3.5, theme::LOCAL);
                                let formats: Vec<&str> =
                                    own.iter().map(|f| f.name.as_str()).collect();
                                let what = trf!(
                                    "{name} in {format}: {how}",
                                    name,
                                    format = tandem_i18n::join(&formats),
                                    how = tr("own change")
                                );
                                let area = Rect::from_center_size(at, vec2(CELL, ROW - 8.0));
                                let dot =
                                    ui.interact(area, response.id.with("own"), Sense::click());
                                if called(dot, &what).on_hover_text(what).clicked() {
                                    let here = own.iter().find(|f| f.id == format);
                                    to_format = Some(here.unwrap_or(first).id);
                                }
                            }
                        }
                        // The name is one line in the middle of the row.
                        let name_rect = turned(Rect::from_min_max(
                            pos2(rect.left() + 34.0 + indent, rect.center().y - 11.0),
                            pos2(name_end, rect.center().y + 11.0),
                        ));
                        if let Some(new) =
                            name_field(ui, state, Renamed::Layer(id), name_rect, &name, color)
                        {
                            editor.run_step([Command::Rename { id, name: new }]);
                        }

                        if eye.clicked() && ui.input(|i| i.modifiers.alt) {
                            solo(editor, &mut state.solo, id);
                        } else if eye.clicked() {
                            let target = editor.target();
                            editor.change(|doc, _| {
                                let _ = Command::Set {
                                    id,
                                    value: Value::Visible(!visible),
                                }
                                .apply(doc, target);
                            });
                            editor.commit();
                        } else if lock.clicked() {
                            editor.run_step([Command::SetLocked {
                                id,
                                locked: !locked,
                            }]);
                        } else if let Some(to) = to_format {
                            // A mark takes you to the layer in that format.
                            editor.commit();
                            editor.active = to;
                            editor.scope = Scope::Format;
                            editor.status = None;
                            editor.entered = line.path.last().copied();
                            editor.selection = vec![id];
                        } else if response.clicked() {
                            editor.entered = line.path.last().copied();
                            select(ui, editor, &list, &mut state.anchor, &[id]);
                        }
                        if response.double_clicked() {
                            state.renaming = Some((Renamed::Layer(id), name.clone(), true));
                        }
                        if response.secondary_clicked() && !editor.selection.contains(&id) {
                            editor.entered = line.path.last().copied();
                            editor.selection = vec![id];
                        }
                        response.context_menu(|ui| {
                            mirror::menu(ui, |ui| {
                                if ui.button(tr("Rename")).clicked() {
                                    state.renaming = Some((Renamed::Layer(id), name.clone(), true));
                                    ui.close();
                                }
                                if editor.selection.len() > 1
                                    && ui.button(tr("Rename layers…")).clicked()
                                {
                                    actions.push(Action::RenameLayers);
                                    ui.close();
                                }
                                ui.separator();
                                context_menu(ui, editor, &[], actions);
                            });
                        });
                        if response.drag_started() {
                            // Dragging a row outside the selection selects it,
                            // as in Photoshop.
                            if !editor.selection.contains(&id) {
                                editor.entered = line.path.last().copied();
                                editor.selection = vec![id];
                                state.anchor = Some(id);
                            }
                            state.dragged_layer = Some(id);
                        }
                        rect
                    }
                    Item::Group {
                        id,
                        name,
                        members,
                        open,
                    } => {
                        let selected = members.iter().all(|m| editor.selection.contains(m));
                        let (rect, response) = row(ui, fill_of(editor, selected));
                        let rtl = mirror::rtl();
                        let cell = |along: f32| {
                            let x = mirror::flip_x(rtl, rect, along);
                            Rect::from_center_size(pos2(x, rect.center().y), vec2(20.0, 20.0))
                        };
                        let arrow = ui.interact(
                            cell(rect.left() + 8.0 + inset),
                            response.id.with("open"),
                            Sense::click(),
                        );
                        let eye = ui.interact(
                            cell(rect.right() - 14.0),
                            response.id.with("eye"),
                            Sense::click(),
                        );
                        let lock = ui.interact(
                            cell(rect.right() - 36.0),
                            response.id.with("lock"),
                            Sense::click(),
                        );
                        let format = editor.active;
                        let all = |test: &dyn Fn(&tandem_core::Layer) -> bool| {
                            members
                                .iter()
                                .filter_map(|m| editor.doc.layer(*m))
                                .all(test)
                        };
                        let visible = !all(&|l| !l.props(format).visible);
                        let locked = all(&|l| l.locked);
                        named(&response, selected, &name);
                        named_switch(&arrow, open, &trf!("Open {name}", name));
                        named_switch(&eye, visible, &trf!("Show {name}", name));
                        named_switch(&lock, locked, &trf!("Lock {name}", name));
                        let color = if visible { theme::TEXT } else { theme::DIM };
                        // A closed group points to where its layers would be read.
                        let chevron = match (open, rtl) {
                            (true, _) => Icon::ChevronDown,
                            (false, false) => Icon::ChevronRight,
                            (false, true) => Icon::ChevronLeft,
                        };
                        icons.paint(ui.painter(), arrow.rect, chevron, 14.0, theme::DIM);
                        let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
                        icons.paint(ui.painter(), eye.rect, eye_icon, 15.0, theme::DIM);
                        if locked || response.hovered() || lock.hovered() {
                            let lock_icon = if locked { Icon::Lock } else { Icon::Unlock };
                            icons.paint(ui.painter(), lock.rect, lock_icon, 14.0, theme::DIM);
                        }
                        let name_rect = Rect::from_min_max(
                            pos2(rect.left() + 22.0 + inset, rect.top() + 3.0),
                            pos2(rect.right() - 62.0, rect.bottom() - 3.0),
                        );
                        let name_rect = mirror::flipped(rtl, rect, name_rect);
                        if let Some(new) =
                            name_field(ui, state, Renamed::Group(id), name_rect, &name, color)
                        {
                            editor.run_step([Command::RenameGroup { id, name: new }]);
                        }

                        if arrow.clicked() {
                            // With Alt, the groups inside follow.
                            let mut turned = vec![id];
                            if ui.input(|i| i.modifiers.alt) {
                                let inner = editor.doc.groups.iter().map(|g| g.id);
                                turned.extend(inner.filter(|g| {
                                    *g != id && editor.doc.group_chain(Some(*g)).contains(&id)
                                }));
                            }
                            for group in turned {
                                if open {
                                    state.collapsed.insert(group);
                                } else {
                                    state.collapsed.remove(&group);
                                }
                            }
                        } else if eye.clicked() {
                            group_eye(editor, state, id, &members, !visible);
                        } else if lock.clicked() {
                            group_lock(editor, state, id, &members, !locked);
                        } else if response.clicked() {
                            editor.entered = line.path.last().copied();
                            select(ui, editor, &list, &mut state.anchor, &members);
                        }
                        if response.double_clicked() {
                            state.renaming = Some((Renamed::Group(id), name.clone(), true));
                        }
                        if response.secondary_clicked() && !selected {
                            editor.entered = line.path.last().copied();
                            editor.selection = members.clone();
                        }
                        response.context_menu(|ui| {
                            mirror::menu(ui, |ui| {
                                if ui.button(tr("Rename")).clicked() {
                                    state.renaming = Some((Renamed::Group(id), name.clone(), true));
                                    ui.close();
                                }
                                ui.separator();
                                context_menu(ui, editor, &[], actions);
                            });
                        });
                        if response.drag_started() {
                            if !selected {
                                editor.entered = line.path.last().copied();
                                editor.selection = members.clone();
                                state.anchor = members.first().copied();
                            }
                            state.dragged_group = Some(id);
                        }
                        rect
                    }
                };
                rows.push(rect);
                if typing && state.renaming.is_none() {
                    let (tab, back) = ui.input(|i| (i.key_pressed(Key::Tab), i.modifiers.shift));
                    if tab {
                        next = if back {
                            number.checked_sub(1)
                        } else {
                            Some(number + 1)
                        };
                    }
                }
            }
            if let Some(line) = next.and_then(|at| list.get(at)) {
                let (what, name) = match &line.item {
                    Item::Layer { id, name, .. } => (Renamed::Layer(*id), name),
                    Item::Group { id, name, .. } => (Renamed::Group(*id), name),
                };
                editor.selection = holds(line).to_vec();
                state.renaming = Some((what, name.clone(), true));
                if let Some(&row) = next.and_then(|at| rows.get(at)) {
                    ui.scroll_to_rect(row, None);
                }
                ui.ctx().request_repaint();
            }
            if let Some(&rect) = wanted.and_then(|at| rows.get(at)) {
                // A selected row already in sight stays where it is.
                let view = ui.clip_rect();
                let in_sight = list.iter().zip(&rows).any(|(line, row)| {
                    view.y_range().contains(row.center().y) && stands_for(line, &editor.selection)
                });
                if !in_sight {
                    ui.scroll_to_rect(rect, Some(egui::Align::Center));
                }
            }
            if state.dragged_layer.is_some() || state.dragged_group.is_some() {
                scroll_at_edges(ui);
            }
            crate::app::focus::follow(ui);
        });
    if marked {
        ui.scope(legend);
    }
    drop_row(ui, editor, state, &list, &rows);
    state.seen.clone_from(&editor.selection);
}

/// Whether every layer a row stands for is selected.
fn stands_for(line: &Line, selection: &[LayerId]) -> bool {
    let ids = holds(line);
    !ids.is_empty() && ids.iter().all(|id| selection.contains(id))
}

/// A row dragged to the top or bottom of the list scrolls it, faster the
/// further out the pointer is.
fn scroll_at_edges(ui: &mut egui::Ui) {
    let view = ui.clip_rect();
    let Some(p) = ui.input(|i| i.pointer.interact_pos()) else {
        return;
    };
    let above = (view.top() + ROW - p.y).clamp(0.0, ROW);
    let below = (p.y - (view.bottom() - ROW)).clamp(0.0, ROW);
    if above != below {
        let by = vec2(0.0, (above - below) * 0.4);
        ui.scroll_with_delta_animation(by, egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

/// What a drag of these rows carries: layers on their own, and whole groups.
/// A row that is part of a larger selection carries all of it.
fn carried(
    editor: &Editor,
    layer: Option<LayerId>,
    group: Option<GroupId>,
) -> (Vec<LayerId>, Vec<GroupId>) {
    let row = match (group, layer) {
        (Some(group), _) => editor.doc.group_members(group),
        (None, Some(layer)) => vec![layer],
        (None, None) => Vec::new(),
    };
    let selection = &editor.selection;
    if selection.len() > row.len() && row.iter().all(|id| selection.contains(id)) {
        let groups = editor.doc.whole_groups(selection);
        let within: Vec<LayerId> = (groups.iter())
            .flat_map(|g| editor.doc.group_members(*g))
            .collect();
        let layers = selection.iter().filter(|id| !within.contains(id));
        return (layers.copied().collect(), groups);
    }
    match group {
        Some(group) => (Vec::new(), vec![group]),
        None => (row, Vec::new()),
    }
}

/// Dragging a row changes the stacking order. Where the pointer is across the
/// row says how many groups deep a layer lands.
fn drop_row(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    state: &mut PanelState,
    list: &[Line],
    rows: &[Rect],
) {
    // A narrowed list leaves out rows, so a place between two of them does not
    // say where in the stack a layer would land.
    if state.filter.on() {
        state.dragged_layer = None;
        state.dragged_group = None;
    }
    if state.dragged_layer.is_none() && state.dragged_group.is_none() {
        return;
    }
    let (pointer, down) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_down()));
    let (ids, groups) = carried(editor, state.dragged_layer, state.dragged_group);
    let mut moving: Vec<LayerId> = ids.clone();
    moving.extend(groups.iter().flat_map(|g| editor.doc.group_members(*g)));
    if let (Some(p), Some(first)) = (pointer, rows.first()) {
        let others: Vec<LayerId> = (editor.doc.layers.iter().map(|l| l.id))
            .filter(|id| !moving.contains(id))
            .collect();
        // Just above this layer of those that stay.
        let above = |id: &LayerId| others.iter().position(|o| o == id).map(|i| i + 1);
        // The middle of a closed group takes what is dropped on it.
        let onto = list
            .iter()
            .zip(rows)
            .find_map(|(line, row)| match &line.item {
                Item::Group {
                    id,
                    open: false,
                    members,
                    ..
                } if row.shrink2(vec2(0.0, row.height() * 0.25)).contains(p)
                    && !line.path.iter().chain([id]).any(|g| groups.contains(g)) =>
                {
                    Some((*id, members, *row))
                }
                _ => None,
            });
        let (into, to) = if let Some((id, members, row)) = onto {
            let stroke = Stroke::new(2.0, theme::SHARED);
            ui.painter()
                .rect_stroke(row, 4.0, stroke, egui::StrokeKind::Inside);
            (Some(id), members.iter().rev().find_map(above))
        } else {
            let slot = rows.iter().filter(|r| r.center().y < p.y).count();
            let y = match rows.get(slot) {
                Some(r) => r.top(),
                None => rows[rows.len() - 1].bottom(),
            };
            // The deepest a drop here can go: into the open group or beside
            // the row above. The shallowest: beside the row below.
            let before = slot.checked_sub(1).map(|i| &list[i]);
            let mut deepest: Vec<GroupId> = match before {
                Some(Line {
                    item: Item::Group { id, open: true, .. },
                    path,
                }) => path.iter().copied().chain([*id]).collect(),
                Some(line) => line.path.clone(),
                None => Vec::new(),
            };
            // Nothing goes inside a group that is being moved.
            if let Some(at) = deepest.iter().position(|g| groups.contains(g)) {
                deepest.truncate(at);
            }
            let shallowest = list.get(slot).map_or(0, |l| l.path.len());
            let rtl = mirror::rtl();
            let in_from = mirror::flip_x(rtl, *first, p.x) - first.left();
            let across = (in_from / INDENT).floor().max(0.0) as usize;
            let depth = across.clamp(shallowest.min(deepest.len()), deepest.len());
            let inset = depth as f32 * INDENT;
            let from = mirror::flip_x(rtl, *first, first.left() + inset);
            let end = mirror::flip_x(rtl, *first, first.right());
            let line = egui::Rangef::new(from.min(end), from.max(end));
            ui.painter().hline(line, y, Stroke::new(2.0, theme::SHARED));
            // Land just above the topmost layer of the rows below the line.
            let under = list[slot..].iter().find_map(|line| match &line.item {
                Item::Layer { id, .. } => above(id),
                Item::Group { members, .. } => members.iter().rev().find_map(above),
            });
            (depth.checked_sub(1).map(|i| deepest[i]), under)
        };
        if !down {
            // Dropping rows where they were changes nothing, and so makes no
            // step to undo.
            editor.run_step([Command::MoveInto {
                ids,
                groups,
                into,
                to: to.unwrap_or(0),
            }]);
        }
    }
    if !down {
        state.dragged_layer = None;
        state.dragged_group = None;
    }
}

/// The eye of a group. Showing it again leaves hidden what was hidden before.
fn group_eye(
    editor: &mut Editor,
    state: &mut PanelState,
    group: GroupId,
    members: &[LayerId],
    show: bool,
) {
    let format = editor.active;
    let hidden = |id: &LayerId| (editor.doc.layer(*id)).is_some_and(|l| !l.props(format).visible);
    let kept = if show {
        state.group_hidden.remove(&(group, format))
    } else {
        let before = members.iter().copied().filter(|id| hidden(id)).collect();
        state.group_hidden.insert((group, format), before);
        None
    };
    let mut kept = kept.unwrap_or_default();
    // With nothing else to show, everything shows.
    if members.iter().all(|m| kept.contains(m)) {
        kept.clear();
    }
    let set = members.iter().filter(|m| !kept.contains(m));
    let commands: Vec<_> = set
        .map(|m| Command::Set {
            id: *m,
            value: Value::Visible(show),
        })
        .collect();
    editor.run_step(commands);
}

/// The lock of a group. Unlocking leaves locked what was locked before.
fn group_lock(
    editor: &mut Editor,
    state: &mut PanelState,
    group: GroupId,
    members: &[LayerId],
    lock: bool,
) {
    let locked = |id: &LayerId| editor.doc.layer(*id).is_some_and(|l| l.locked);
    let kept = if lock {
        let before = members.iter().copied().filter(|id| locked(id)).collect();
        state.group_locked.insert(group, before);
        None
    } else {
        state.group_locked.remove(&group)
    };
    let mut kept = kept.unwrap_or_default();
    if members.iter().all(|m| kept.contains(m)) {
        kept.clear();
    }
    let set = members.iter().filter(|m| !kept.contains(m));
    let commands: Vec<_> = set
        .map(|m| Command::SetLocked {
            id: *m,
            locked: lock,
        })
        .collect();
    editor.run_step(commands);
}

/// Shows only this layer, and the same again brings back what that hid, as
/// Alt+click on an eye does in Photoshop.
fn solo(editor: &mut Editor, state: &mut Option<(LayerId, Vec<LayerId>)>, id: LayerId) {
    let format = editor.active;
    let shows = |l: &tandem_core::Layer| l.props(format).visible;
    let others = |visible_only: bool| -> Vec<LayerId> {
        let layers = editor.doc.layers.iter();
        layers
            .filter(|l| l.id != id && (!visible_only || shows(l)))
            .map(|l| l.id)
            .collect()
    };
    let showing = others(true);
    let alone = showing.is_empty() && editor.doc.layer(id).is_some_and(shows);
    let (changed, visible) = if alone {
        let back = match state.take() {
            Some((from, hidden)) if from == id => hidden,
            _ => others(false),
        };
        (back, true)
    } else {
        *state = Some((id, showing.clone()));
        (showing, false)
    };
    let set = |id, on| Command::Set {
        id,
        value: Value::Visible(on),
    };
    let mut commands: Vec<_> = changed.into_iter().map(|o| set(o, visible)).collect();
    commands.push(set(id, true));
    editor.run_step(commands);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tandem_core::{Document, Props, Rect as DocRect, TextEngine};

    #[test]
    fn shift_takes_every_row_between_two_clicks() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let ids: Vec<LayerId> = (0..5)
            .map(|i| {
                let rect = DocRect::new(10.0 * i as f32, 10.0, 50.0, 50.0);
                editor
                    .add_layer(LayerKind::Rect, rect, Props::default())
                    .unwrap()
            })
            .collect();
        editor.selection = vec![ids[1], ids[2]];
        editor.run_step([Command::Group {
            ids: editor.selection.clone(),
        }]);
        let mut state = PanelState::default();
        let list = lines(&editor, &state);
        // Topmost first: 4, 3, the group of 2 and 1, then 0.
        let got = range(&list, ids[3], &[ids[1]]).unwrap();
        assert_eq!(got, [ids[3], ids[2], ids[1]]);
        // Either end can be clicked first.
        let back = range(&list, ids[0], &[ids[4]]).unwrap();
        assert_eq!(back, [ids[4], ids[3], ids[2], ids[1], ids[0]]);

        // Closed, the group is taken whole.
        let group = editor.doc.layer(ids[1]).unwrap().group.unwrap();
        state.collapsed.insert(group);
        let list = lines(&editor, &state);
        let got = range(&list, ids[3], &editor.doc.group_members(group)).unwrap();
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn alt_click_on_an_eye_shows_one_layer_and_then_the_rest_again() {
        let mut editor = Editor::new(
            tandem_core::Document::new_social(),
            tandem_core::TextEngine::bundled_only(),
        );
        let ids: Vec<LayerId> = (0..3)
            .map(|_| {
                let rect = tandem_core::Rect::new(0.0, 0.0, 10.0, 10.0);
                editor
                    .add_layer(tandem_core::LayerKind::Rect, rect, Default::default())
                    .unwrap()
            })
            .collect();
        editor.commit();
        let format = editor.active;
        let visible = |editor: &Editor| -> Vec<bool> {
            let layers = editor.doc.layers.iter();
            layers.map(|l| l.props(format).visible).collect()
        };
        // One is hidden to begin with, and stays so.
        editor.run_step([Command::Set {
            id: ids[2],
            value: Value::Visible(false),
        }]);
        let mut state = None;
        solo(&mut editor, &mut state, ids[0]);
        assert_eq!(visible(&editor), [true, false, false]);
        solo(&mut editor, &mut state, ids[0]);
        assert_eq!(visible(&editor), [true, true, false]);
    }

    #[test]
    fn a_drag_of_a_selected_row_carries_the_selection_and_whole_groups() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let rect = DocRect::new(10.0, 10.0, 50.0, 50.0);
        let ids: Vec<LayerId> = (0..4)
            .map(|_| {
                editor
                    .add_layer(LayerKind::Rect, rect, Props::default())
                    .unwrap()
            })
            .collect();
        editor.run_step([Command::Group {
            ids: ids[..2].to_vec(),
        }]);
        let group = editor.doc.layer(ids[0]).unwrap().group.unwrap();
        // The group and one layer beside it.
        editor.selection = vec![ids[0], ids[1], ids[3]];
        assert_eq!(
            carried(&editor, Some(ids[3]), None),
            (vec![ids[3]], vec![group])
        );
        assert_eq!(
            carried(&editor, None, Some(group)),
            (vec![ids[3]], vec![group])
        );
        // A row outside the selection moves on its own.
        assert_eq!(carried(&editor, Some(ids[2]), None), (vec![ids[2]], vec![]));
    }

    #[test]
    fn a_group_shown_or_unlocked_again_keeps_what_was_hidden_or_locked_inside() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let rect = DocRect::new(10.0, 10.0, 50.0, 50.0);
        let ids: Vec<LayerId> = (0..3)
            .map(|_| {
                editor
                    .add_layer(LayerKind::Rect, rect, Props::default())
                    .unwrap()
            })
            .collect();
        editor.run_step([Command::Group { ids: ids.clone() }]);
        let group = editor.doc.layer(ids[0]).unwrap().group.unwrap();
        editor.run_step([
            Command::Set {
                id: ids[1],
                value: Value::Visible(false),
            },
            Command::SetLocked {
                id: ids[2],
                locked: true,
            },
        ]);
        let format = editor.active;
        let shown = |e: &Editor| -> Vec<bool> {
            let layers = ids.iter().map(|id| e.doc.layer(*id).unwrap());
            layers.map(|l| l.props(format).visible).collect()
        };
        let locked = |e: &Editor| -> Vec<bool> {
            let layers = ids.iter().map(|id| e.doc.layer(*id).unwrap());
            layers.map(|l| l.locked).collect()
        };
        let mut state = PanelState::default();
        group_eye(&mut editor, &mut state, group, &ids, false);
        assert_eq!(shown(&editor), [false; 3]);
        group_eye(&mut editor, &mut state, group, &ids, true);
        assert_eq!(shown(&editor), [true, false, true]);
        group_lock(&mut editor, &mut state, group, &ids, true);
        assert_eq!(locked(&editor), [true; 3]);
        group_lock(&mut editor, &mut state, group, &ids, false);
        assert_eq!(locked(&editor), [false, false, true]);
    }

    #[test]
    fn a_narrowed_list_shows_what_matches_even_in_closed_groups() {
        let mut editor = Editor::new(Document::new_social(), TextEngine::bundled_only());
        let rect = DocRect::new(10.0, 10.0, 50.0, 50.0);
        let ids: Vec<LayerId> = [LayerKind::Rect, LayerKind::Ellipse, LayerKind::Text]
            .into_iter()
            .map(|kind| editor.add_layer(kind, rect, Props::default()).unwrap())
            .collect();
        editor.run_step([Command::Rename {
            id: ids[0],
            name: "Coffee cup".into(),
        }]);
        editor.run_step([Command::Group {
            ids: ids[..2].to_vec(),
        }]);
        editor.run_step([Command::SetLabel {
            ids: vec![ids[1], ids[2]],
            label: Some(LayerColor::Blue),
        }]);
        let group = editor.doc.layer(ids[0]).unwrap().group.unwrap();
        let mut state = PanelState::default();
        state.collapsed.insert(group);
        let shown = |editor: &Editor, state: &PanelState| -> Vec<LayerId> {
            lines(editor, state)
                .iter()
                .filter_map(|line| match &line.item {
                    Item::Layer { id, .. } => Some(*id),
                    Item::Group { .. } => None,
                })
                .collect()
        };
        assert_eq!(shown(&editor, &state), [ids[2]]);

        state.filter.name = " COFFEE ".into();
        assert_eq!(shown(&editor, &state), [ids[0]]);
        // The group around it stays in the list, open.
        assert_eq!(lines(&editor, &state).len(), 2);

        state.filter = Filter::default();
        state.filter.label = Some(LayerColor::Blue);
        assert_eq!(shown(&editor, &state), [ids[2], ids[1]]);
        state.filter.sort = Some(Sort::Shapes);
        assert_eq!(shown(&editor, &state), [ids[1]]);

        // A group's name brings all it holds.
        let name = editor.doc.group(group).unwrap().name.clone();
        state.filter = Filter::default();
        state.filter.name = name;
        assert_eq!(shown(&editor, &state), [ids[1], ids[0]]);
    }
}
