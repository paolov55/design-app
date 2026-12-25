//! Words that keep clear of a picture or a shape, as Text Wrap does in
//! Illustrator and InDesign.
//!
//! An object with `Props::wrap` on pushes aside the lines of every text it
//! lies over. What it covers is worked out from the design after each change,
//! kept with each text's placement and never saved.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Weak};

use tiny_skia::{Pixmap, Transform};

use crate::asset::Asset;
use crate::geom::Rect;
use crate::model::{Document, FormatId, Layer, LayerId, LayerKind};
use crate::photo;
use crate::props::Props;
use crate::render::{Part, render_layer};
use crate::text::TextEngine;

/// The longest side of the picture an outline is read from.
const DETAIL: f32 = 640.0;

/// A stretch of a text's box that an object takes up, in pixels from the top
/// left corner of the box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hole {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

/// What the lines of a text keep clear of.
#[derive(Clone, Debug, Default)]
pub struct Around(pub(crate) Arc<[Hole]>);

/// It follows from the rest of the design, so it is no change to it: two
/// designs do not differ by it.
impl PartialEq for Around {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Around {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The same holes for letters set narrower by `k`, to be widened after.
    pub(crate) fn narrowed(&self, k: f32) -> Around {
        let narrow = |hole: &Hole| Hole {
            left: hole.left / k,
            right: hole.right / k,
            ..*hole
        };
        Around(self.0.iter().map(narrow).collect())
    }
}

/// What one row of an object covers, in pixels of the format.
struct Outline {
    /// The place of its layer in the stack.
    index: usize,
    rows: Arc<[Hole]>,
}

/// The picture something was drawn with. A weak hold keeps its address from
/// being given to another one.
struct Picture(Weak<Asset>);

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// Everything about a layer that its outline is drawn from.
#[derive(PartialEq)]
struct Drawn {
    kind: LayerKind,
    props: Props,
    rect: Rect,
    rotation: f32,
    scale: f32,
    pictures: [Option<Picture>; 2],
}

/// The same again gives the same rows.
#[derive(PartialEq)]
struct Source {
    format: (f32, f32),
    object: Drawn,
    mask: Option<Drawn>,
}

/// The most outlines remembered, far more than the objects and formats of a design.
const REMEMBERED: usize = 1024;

/// Each outline last drawn, with what it was drawn from.
type Memory = HashMap<(LayerId, FormatId), (Source, Arc<[Hole]>)>;

thread_local! {
    // Wrapping is worked out after every change, so only what changed is drawn.
    static OUTLINES: RefCell<Memory> = RefCell::default();
}

fn drawn(doc: &Document, layer: &Layer, format: FormatId) -> Option<Drawn> {
    let placement = layer.placements.get(&format)?;
    let props = layer.props(format);
    let picture = |id: Option<u64>| {
        let asset = id.and_then(|id| doc.asset(id))?;
        Some(Picture(Arc::downgrade(asset)))
    };
    let pictures = [picture(props.asset), picture(props.fill_style.asset())];
    Some(Drawn {
        kind: layer.kind,
        rect: placement.rect,
        rotation: placement.rotation,
        scale: placement.scale,
        pictures,
        props,
    })
}

fn pushes(layer: &Layer) -> bool {
    !matches!(layer.kind, LayerKind::Text | LayerKind::Adjustment)
        && (layer.shared.wrap.on
            || layer
                .placements
                .values()
                .any(|p| p.overrides.wrap.is_some_and(|w| w.on)))
}

/// Works out again what every text keeps clear of. It costs next to nothing
/// while no object has text wrap on.
pub fn refresh(doc: &mut Document) {
    if !doc.layers.iter().any(pushes) {
        for layer in &mut doc.layers {
            for placement in layer.placements.values_mut() {
                placement.around = Around::default();
            }
        }
        return;
    }
    // Only texts are left out of the pictures, so no fonts are needed.
    let mut text = TextEngine::without_fonts();
    let formats: Vec<FormatId> = doc.formats.iter().map(|f| f.id).collect();
    for format in formats {
        let outlines = outlines(doc, format, &mut text);
        for index in 0..doc.layers.len() {
            if doc.layers[index].kind != LayerKind::Text {
                continue;
            }
            // The words of a table or chart sit where it puts them.
            let layer = &doc.layers[index];
            let placed = layer.table_part.is_some() || layer.chart_part.is_some();
            let around = if placed {
                Around::default()
            } else {
                around(doc, index, format, &outlines)
            };
            if let Some(placement) = doc.layers[index].placements.get_mut(&format) {
                placement.around = around;
            }
        }
    }
}

/// The outline of each object of `format` that text flows round.
fn outlines(doc: &Document, format: FormatId, text: &mut TextEngine) -> Vec<Outline> {
    let Some((width, height)) = doc.format(format).map(|f| f.size()) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (index, layer) in doc.layers.iter().enumerate() {
        if !pushes(layer) {
            continue;
        }
        let Some(object) = drawn(doc, layer, format) else {
            continue;
        };
        let wrap = object.props.wrap;
        if !wrap.on {
            continue;
        }
        // A clipped object covers only what its mask lets show.
        let mask = (index > 0 && layer.clipped)
            .then(|| (0..index).rev().find(|&i| !doc.layers[i].clipped))
            .flatten();
        let source = Source {
            format: (width, height),
            mask: mask.and_then(|i| drawn(doc, &doc.layers[i], format)),
            object,
        };
        let key = (layer.id, format);
        let known = OUTLINES.with_borrow(|known| {
            known
                .get(&key)
                .filter(|(from, _)| *from == source)
                .map(|(_, rows)| rows.clone())
        });
        let rows = match known {
            Some(rows) => rows,
            None => {
                let Some(rows) = read_outline(doc, layer, mask, format, (width, height), text)
                else {
                    continue;
                };
                // A picture still being edited in the background shows as it was.
                if !photo::is_deferred() {
                    OUTLINES.with_borrow_mut(|known| {
                        if known.len() >= REMEMBERED {
                            known.clear();
                        }
                        known.insert(key, (source, rows.clone()));
                    });
                }
                rows
            }
        };
        found.push(Outline { index, rows });
    }
    found
}

/// Draws `layer` by itself and reads what each row of it covers.
fn read_outline(
    doc: &Document,
    layer: &Layer,
    mask: Option<usize>,
    format: FormatId,
    (width, height): (f32, f32),
    text: &mut TextEngine,
) -> Option<Arc<[Hole]>> {
    let placement = layer.placements.get(&format)?;
    let wrap = layer.props(format).wrap;
    let k = (DETAIL / width.max(height)).min(1.0);
    let (w, h) = ((width * k).ceil() as u32, (height * k).ceil() as u32);
    let mut alone = Pixmap::new(w.max(1), h.max(1))?;
    render_layer(
        doc,
        layer,
        format,
        Part::Shape,
        text,
        &mut alone.as_mut(),
        Transform::from_scale(k, k),
    );
    if let Some(mask) = mask {
        let mut shape = Pixmap::new(alone.width(), alone.height())?;
        render_layer(
            doc,
            &doc.layers[mask],
            format,
            Part::Shape,
            text,
            &mut shape.as_mut(),
            Transform::from_scale(k, k),
        );
        let inside = shape.data().chunks_exact(4);
        for (pixel, inside) in alone.data_mut().chunks_exact_mut(4).zip(inside) {
            if inside[3] <= 8 {
                pixel.fill(0);
            }
        }
    }
    let gap = (wrap.gap * placement.scale).clamp(0.0, 2000.0);
    let rows: Vec<Hole> = alone
        .data()
        .chunks_exact(alone.width() as usize * 4)
        .enumerate()
        .filter_map(|(y, row)| {
            let covered = |p: &[u8]| p[3] > 8;
            let left = row.chunks_exact(4).position(covered)?;
            let right = row.chunks_exact(4).rposition(covered)?;
            Some(Hole {
                top: y as f32 / k - gap,
                bottom: (y + 1) as f32 / k + gap,
                left: left as f32 / k - gap,
                right: (right + 1) as f32 / k + gap,
            })
        })
        .collect();
    Some(rows.into())
}

/// The holes in the box of the text at `index`.
fn around(doc: &Document, index: usize, format: FormatId, outlines: &[Outline]) -> Around {
    let layer = &doc.layers[index];
    let Some(placement) = layer.placements.get(&format) else {
        return Around::default();
    };
    let props = layer.props(format);
    // Lines along a path or bent have no rows to move, and a turned box would
    // need its holes turned with it.
    if props.is_on_path() || props.is_warped() || placement.rotation != 0.0 {
        return Around::default();
    }
    // A text clipped to an object lives inside it.
    let mask = (index > 0 && layer.clipped)
        .then(|| (0..index).rev().find(|&i| !doc.layers[i].clipped))
        .flatten();
    let rect = placement.rect;
    let holes: Vec<Hole> = outlines
        .iter()
        .filter(|o| Some(o.index) != mask)
        .flat_map(|o| o.rows.iter())
        .map(|hole| Hole {
            top: hole.top - rect.y,
            bottom: hole.bottom - rect.y,
            left: hole.left - rect.x,
            right: hole.right - rect.x,
        })
        .filter(|hole| hole.bottom > 0.0 && hole.right > 0.0 && hole.left < rect.w)
        .collect();
    Around(holes.into())
}

/// `free` stretches of a line without what the holes beside it take.
pub(crate) fn clear(
    mut free: Vec<(f32, f32)>,
    holes: &Around,
    top: f32,
    height: f32,
) -> Vec<(f32, f32)> {
    let beside = holes
        .0
        .iter()
        .filter(|h| h.top < top + height && h.bottom > top);
    let taken = beside.fold(None::<(f32, f32)>, |taken, h| match taken {
        // Rows of one object run on from each other, so most widen the same
        // stretch instead of cutting the line again.
        Some((a, b)) if h.left <= b && h.right >= a => Some((a.min(h.left), b.max(h.right))),
        Some(done) => {
            cut(&mut free, done);
            Some((h.left, h.right))
        }
        None => Some((h.left, h.right)),
    });
    if let Some(last) = taken {
        cut(&mut free, last);
    }
    free
}

/// Takes the stretch from `a` to `b` out of every stretch of `free`.
fn cut(free: &mut Vec<(f32, f32)>, (a, b): (f32, f32)) {
    *free = free
        .iter()
        .flat_map(|&(from, to)| [(from, to.min(a)), (from.max(b), to)])
        .filter(|(from, to)| to > from)
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::Scope;
    use crate::props::{TextWrap, Value};

    fn design() -> (Document, Target, u64, u64) {
        let mut doc = Document::default();
        let format = doc.add_format("Post", 1000, 1000);
        let at = Target {
            format,
            scope: Scope::All,
        };
        let text = Command::AddLayer {
            kind: LayerKind::Text,
            rect: Rect::new(100.0, 100.0, 800.0, 100.0),
            props: Default::default(),
            name: None,
        };
        let text = text.apply(&mut doc, at).unwrap()[0];
        let shape = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(500.0, 0.0, 500.0, 400.0),
            props: Default::default(),
            name: None,
        };
        let shape = shape.apply(&mut doc, at).unwrap()[0];
        let value = Value::Text("word ".repeat(60).trim().to_string());
        Command::Set { id: text, value }
            .apply(&mut doc, at)
            .unwrap();
        (doc, at, text, shape)
    }

    fn wrap(doc: &mut Document, at: Target, id: u64, on: bool) {
        let value = Value::Wrap(TextWrap { on, gap: 20.0 });
        Command::Set { id, value }.apply(doc, at).unwrap();
    }

    fn right_edge(doc: &Document, at: Target, id: u64) -> (f32, f32) {
        let layer = doc.layer(id).unwrap();
        let placement = &layer.placements[&at.format];
        let props = layer.props(at.format);
        let size = props.font_size * placement.scale;
        let mut engine = TextEngine::bundled_only();
        let lines = engine.caret_lines(&props, size, placement.rect.w);
        let first = lines[0].stops.iter().map(|s| s.1).fold(0.0, f32::max);
        (first, engine.height(&props, size, placement.rect.w))
    }

    #[test]
    fn a_remembered_outline_is_drawn_again_once_the_object_changes() {
        let (mut doc, at, text, shape) = design();
        wrap(&mut doc, at, shape, true);
        let near = right_edge(&doc, at, text);
        let mut moved_to = |x: f32| {
            let layer = doc.layer_mut(shape).unwrap();
            layer.placements.get_mut(&at.format).unwrap().rect.x = x;
            refresh(&mut doc);
            right_edge(&doc, at, text)
        };
        let farther = moved_to(700.0);
        assert!(farther.0 > near.0 + 100.0, "{near:?} {farther:?}");
        assert_eq!(moved_to(500.0), near);
    }

    #[test]
    fn words_keep_clear_of_an_object_with_wrap_on() {
        let (mut doc, at, text, shape) = design();
        let (wide, short) = right_edge(&doc, at, text);
        wrap(&mut doc, at, shape, true);
        let (narrow, tall) = right_edge(&doc, at, text);
        // The object starts 400 pixels into the box, and words stop 20 short.
        assert!(wide > 500.0 && narrow <= 381.0, "{wide} {narrow}");
        assert!(tall > short, "{short} {tall}");

        wrap(&mut doc, at, shape, false);
        assert_eq!(right_edge(&doc, at, text), (wide, short));
    }

    #[test]
    fn moving_the_object_away_frees_the_lines() {
        let (mut doc, at, text, shape) = design();
        wrap(&mut doc, at, shape, true);
        let (narrow, _) = right_edge(&doc, at, text);
        let rect = Rect::new(500.0, 800.0, 500.0, 200.0);
        Command::SetRect { id: shape, rect }
            .apply(&mut doc, at)
            .unwrap();
        assert!(right_edge(&doc, at, text).0 > narrow);
    }

    #[test]
    fn what_is_worked_out_is_saved_nowhere_and_read_back() {
        let (mut doc, at, text, shape) = design();
        let before = doc.clone();
        wrap(&mut doc, at, shape, true);
        let json = crate::io::to_json(&doc).unwrap();
        assert!(!json.contains("around") && json.contains("\"version\":7"));
        let read = crate::io::from_json(&json).unwrap();
        assert_eq!(right_edge(&read, at, text), right_edge(&doc, at, text));
        // Turned off, the design is as it was and can be read by older builds.
        wrap(&mut doc, at, shape, false);
        assert_eq!(doc.layer(text), before.layer(text));
        assert!(!crate::io::to_json(&doc).unwrap().contains("\"version\":7"));
    }

    #[test]
    fn a_clipped_object_pushes_words_only_where_it_shows() {
        let (mut doc, at, text, shape) = design();
        wrap(&mut doc, at, shape, true);
        let (narrow, _) = right_edge(&doc, at, text);
        // Clipped to a mask that lets only its far right show.
        let mask = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(900.0, 0.0, 100.0, 400.0),
            props: Default::default(),
            name: None,
        };
        let mask = mask.apply(&mut doc, at).unwrap()[0];
        let from = doc.layers.iter().position(|l| l.id == mask).unwrap();
        let moved = doc.layers.remove(from);
        let to = doc.layers.iter().position(|l| l.id == shape).unwrap();
        doc.layers.insert(to, moved);
        doc.layer_mut(shape).unwrap().clipped = true;
        refresh(&mut doc);
        assert!(right_edge(&doc, at, text).0 > narrow);
    }

    #[test]
    fn a_line_is_cut_by_what_stands_beside_it() {
        let hole = |left, right| Hole {
            top: 0.0,
            bottom: 10.0,
            left,
            right,
        };
        let holes = Around(vec![hole(20.0, 30.0), hole(25.0, 40.0), hole(70.0, 80.0)].into());
        let free = clear(vec![(0.0, 100.0)], &holes, 5.0, 10.0);
        assert_eq!(free, [(0.0, 20.0), (40.0, 70.0), (80.0, 100.0)]);
        assert_eq!(
            clear(vec![(0.0, 100.0)], &holes, 10.0, 10.0),
            [(0.0, 100.0)]
        );
    }

    #[test]
    fn the_words_of_a_table_stay_in_their_cells() {
        let (mut doc, at, text, shape) = design();
        let table = crate::table::Table {
            rows: crate::table::parse("Torra | Média\nPreço | 42"),
            header: false,
            style: crate::table::TableStyle::Lines,
            fit: crate::table::TableFit::AsTyped,
            color: None,
            text_color: None,
        };
        let rect = Rect::new(500.0, 100.0, 400.0, 200.0);
        let add = Command::AddTable { table, rect };
        let cells = add.apply(&mut doc, at).unwrap();
        wrap(&mut doc, at, shape, true);
        for id in cells {
            let layer = doc.layer(id).unwrap();
            assert!(layer.props(at.format).around.is_empty(), "{}", layer.name);
        }
        let other = doc.layer(text).unwrap().props(at.format);
        assert!(!other.around.is_empty());
    }

    #[test]
    fn widened_letters_still_keep_clear() {
        let (mut doc, at, text, shape) = design();
        // Few enough words that every line lies beside the shape, which reaches
        // to the foot of the canvas.
        let rect = Rect::new(500.0, 0.0, 500.0, 1000.0);
        let tall = Command::SetRect { id: shape, rect };
        tall.apply(&mut doc, at).unwrap();
        let value = Value::Text("word ".repeat(15).trim().to_string());
        Command::Set { id: text, value }
            .apply(&mut doc, at)
            .unwrap();
        wrap(&mut doc, at, shape, true);
        let props = doc.layer(text).unwrap().props(at.format);
        assert!(!props.around.is_empty());
        let mut engine = TextEngine::bundled_only();
        let widest = |engine: &mut TextEngine, props: &Props| {
            let path = engine.path(props, 40.0, 800.0).unwrap();
            path.bounds()
        };
        let plain = engine.height(&props, 40.0, 800.0);
        let wide = Props {
            stretch: 1.5,
            ..props.clone()
        };
        // Wider letters take more lines, and stop where the others do: at the
        // shape, 400 along the box less the gap.
        assert!(engine.height(&wide, 40.0, 800.0) > plain);
        assert!(widest(&mut engine, &wide).right() <= 385.0);
    }
}
