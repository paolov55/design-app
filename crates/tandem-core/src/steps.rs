//! A name for the change between two states of a document, such as "Move
//! Headline", for the history list. Worked out from the states themselves, so
//! that no command has to name itself. The names are read by the person, so
//! they are in the language in use.

use tandem_i18n::{fill, noop, tr, trf};

use std::collections::BTreeSet;

use raster_tools::{Filter, Op, Retouch, catalog};

use crate::model::{Document, FormatId, Layer};
use crate::props::Prop;

/// What changed going from `before` to `after`.
pub fn describe(before: &Document, after: &Document) -> String {
    // A step that only touched the comments. An assistant marks one done in the
    // same step as the change it asked for, which is what gets the name.
    let only_comments = before.formats == after.formats && before.layers == after.layers;
    if before.comments != after.comments && only_comments {
        let (was, is) = (before.comments.len(), after.comments.len());
        return match is.cmp(&was) {
            std::cmp::Ordering::Greater => tr("Add comment").into(),
            std::cmp::Ordering::Less => tr("Delete comment").into(),
            std::cmp::Ordering::Equal => tr("Change comment").into(),
        };
    }
    let formats = |doc: &Document| doc.formats.iter().map(|f| f.id).collect::<Vec<_>>();
    let added: Vec<_> = after
        .formats
        .iter()
        .filter(|f| !formats(before).contains(&f.id))
        .collect();
    let removed: Vec<_> = before
        .formats
        .iter()
        .filter(|f| !formats(after).contains(&f.id))
        .collect();
    match (added.as_slice(), removed.as_slice()) {
        ([], []) => {}
        ([one], []) => return trf!("Add format {name}", name = one.name),
        ([], [one]) => return trf!("Delete format {name}", name = one.name),
        _ => return tr("Change formats").into(),
    }

    // A carousel longer or shorter, whatever else moved with it.
    let slides = before
        .formats
        .iter()
        .zip(&after.formats)
        .find(|(was, now)| {
            was.height == now.height
                && was.can_hold_slides()
                && now.can_hold_slides()
                && was.width != now.width
        });
    if let Some((was, now)) = slides {
        return match now.slides().cmp(&was.slides()) {
            std::cmp::Ordering::Greater => tr("Add slide").into(),
            _ => tr("Delete slide").into(),
        };
    }

    let arranged: Vec<_> = after
        .formats
        .iter()
        .filter(|f| {
            before
                .format(f.id)
                .is_some_and(|was| was.arrangement != f.arrangement)
        })
        .collect();
    match arranged.as_slice() {
        [] => {}
        [one] => return trf!("Change layout of {name}", name = one.name),
        _ => return tr("Change layout of several formats").into(),
    }

    // Putting words on a path or in a shape uses the shape up: the step is
    // about the words.
    for now in &after.layers {
        let Some(was) = before.layer(now.id) else {
            continue;
        };
        let prop = if was.shared.on_path.path.subpaths.is_empty()
            && !now.shared.on_path.path.subpaths.is_empty()
        {
            Prop::OnPath
        } else if !was.shared.is_in_area() && now.shared.is_in_area() {
            Prop::AreaText
        } else {
            continue;
        };
        return fill(tr(changing(prop)), &[("what", now.name.clone())]);
    }

    let added: Vec<_> = after
        .layers
        .iter()
        .filter(|l| before.layer(l.id).is_none())
        .collect();
    let removed: Vec<_> = before
        .layers
        .iter()
        .filter(|l| after.layer(l.id).is_none())
        .collect();
    match (added.as_slice(), removed.as_slice()) {
        ([], []) => {}
        (some, []) => return trf!("Add {what}", what = named(some)),
        ([], some) => return trf!("Delete {what}", what = named(some)),
        _ => return tr("Replace layers").into(),
    }

    match after.groups.len().cmp(&before.groups.len()) {
        std::cmp::Ordering::Greater => return tr("Group").into(),
        std::cmp::Ordering::Less => return tr("Ungroup").into(),
        std::cmp::Ordering::Equal => {}
    }
    let looks = |doc: &Document| {
        let look = |g: &crate::groups::Group| (g.look, g.own_look.clone());
        doc.groups.iter().map(look).collect::<Vec<_>>()
    };
    if looks(before) != looks(after) {
        let faded = (before.groups.iter().zip(&after.groups)).any(|(was, now)| {
            (was.look.opacity != now.look.opacity)
                || (after.formats.iter())
                    .any(|f| was.look_in(f.id).opacity != now.look_in(f.id).opacity)
        });
        return if faded {
            tr("Change group opacity").into()
        } else {
            tr("Change group blending").into()
        };
    }
    let stacks = |doc: &Document| {
        let auto = |g: &crate::groups::Group| g.auto.clone();
        doc.groups.iter().map(auto).collect::<Vec<_>>()
    };
    if stacks(before) != stacks(after) {
        return tr("Change auto layout").into();
    }
    let order = |doc: &Document| doc.layers.iter().map(|l| l.id).collect::<Vec<_>>();
    if order(before) != order(after) {
        return tr("Reorder layers").into();
    }

    let changed: Vec<(&Layer, &Layer)> = after
        .layers
        .iter()
        .filter_map(|now| before.layer(now.id).map(|was| (was, now)))
        .filter(|(was, now)| was != now)
        .collect();
    if let Some(&(was, now)) = changed.first() {
        let layers: Vec<_> = changed.iter().map(|(_, now)| *now).collect();
        if was.name != now.name {
            return trf!("Rename {what}", what = was.name);
        }
        if changed.iter().all(|(was, now)| given_back(was, now)) {
            return trf!("Reset {what}", what = named(&layers));
        }
        let verb = verb(was, now);
        if verb == changing(Prop::Edits)
            && layers.len() == 1
            && let Some(edit) = one_edit(was, now)
        {
            return trf!("{edit}: {what}", edit = edit, what = now.name);
        }
        return fill(tr(verb), &[("what", named(&layers))]);
    }

    for (was, now) in before.formats.iter().zip(&after.formats) {
        if (was.width, was.height) != (now.width, now.height) {
            return trf!("Resize format {name}", name = now.name);
        }
        if was.name != now.name {
            return trf!("Rename format {name}", name = was.name);
        }
        if was.background != now.background {
            return trf!("Change background of {name}", name = now.name);
        }
    }
    let other = [
        (
            before.background != after.background,
            noop("Change background"),
        ),
        (before.guides.len() < after.guides.len(), noop("Add guide")),
        (
            before.guides.len() > after.guides.len(),
            noop("Delete guide"),
        ),
        (before.guides != after.guides, noop("Move guide")),
        (before.grid != after.grid, noop("Change layout grid")),
        (
            before.swatches != after.swatches,
            noop("Change saved colours"),
        ),
        (
            before.text_styles != after.text_styles,
            noop("Change text styles"),
        ),
        (
            before.symbols.len() != after.symbols.len(),
            noop("Change symbols"),
        ),
        (
            (before.symbols.iter().map(|s| &s.variants))
                .ne(after.symbols.iter().map(|s| &s.variants)),
            noop("Change variants"),
        ),
        (before.brand != after.brand, noop("Change brand")),
    ];
    let found = other.iter().find(|(changed, _)| *changed);
    tr(found.map_or(noop("Change"), |(_, name)| name)).into()
}

/// The one format a change stayed in: a layer adjusted for it alone, or its
/// background. `None` when the change reaches every format, or there is only one.
pub fn reach(before: &Document, after: &Document) -> Option<FormatId> {
    if after.formats.len() < 2
        || before.formats.len() != after.formats.len()
        || before.layers.len() != after.layers.len()
        || before.background != after.background
        || !same_groups(before, after)
        || before.guides != after.guides
        || before.grid != after.grid
        || before.swatches != after.swatches
        || before.text_styles != after.text_styles
        || before.symbols.len() != after.symbols.len()
        || before.brand != after.brand
    {
        return None;
    }
    let mut touched = BTreeSet::new();
    for (was, now) in before.groups.iter().zip(&after.groups) {
        let formats = was.own_look.keys().chain(now.own_look.keys());
        touched.extend(formats.filter(|f| was.own_look.get(f) != now.own_look.get(f)));
    }
    for (was, now) in before.formats.iter().zip(&after.formats) {
        let mut same = was.clone();
        same.background = now.background;
        if same != *now {
            return None;
        }
        if was.background != now.background {
            touched.insert(now.id);
        }
    }
    for (was, now) in before.layers.iter().zip(&after.layers) {
        if was == now {
            continue;
        }
        let shared = was.id == now.id
            && was.name == now.name
            && was.locked == now.locked
            && was.clipped == now.clipped
            && was.group == now.group
            && was.link == now.link
            && was.chart_part == now.chart_part
            && was.table_part == now.table_part
            && was.shared == now.shared
            && was.home == now.home;
        if !shared {
            return None;
        }
        let formats = now.placements.keys().chain(was.placements.keys());
        for format in formats {
            if was.placements.get(format) != now.placements.get(format) {
                touched.insert(*format);
            }
        }
    }
    match touched.len() {
        1 => touched.first().copied(),
        _ => None,
    }
}

/// Whether the groups are the same but for what single formats change.
fn same_groups(before: &Document, after: &Document) -> bool {
    before.groups.len() == after.groups.len()
        && (before.groups.iter().zip(&after.groups)).all(|(was, now)| {
            let mut was = was.clone();
            was.own_look.clone_from(&now.own_look);
            was == *now
        })
}

/// Whether all that happened to a layer is that formats with their own version
/// went back to the shared one.
fn given_back(was: &Layer, now: &Layer) -> bool {
    let formats = now.placements.keys();
    let mut moved = formats.filter(|f| was.placements.get(f) != now.placements.get(f));
    let back = |f: &FormatId| was.is_custom(*f) && !now.is_custom(*f);
    was.shared == now.shared && moved.next().is_some_and(back) && moved.all(back)
}

fn named(layers: &[&Layer]) -> String {
    match layers {
        [one] => one.name.clone(),
        many => trf!("{count} layers", count = many.len()),
    }
}

/// The name of the one photo edit added to a layer or changed in it, such as
/// "Liquify". `None` when edits were removed or several changed at once.
fn one_edit(was: &Layer, now: &Layer) -> Option<String> {
    let (a, b) = now
        .placements
        .keys()
        .map(|&format| (was.props(format).edits, now.props(format).edits))
        .find(|(a, b)| a != b)?;
    if a.steps
        .iter()
        .any(|old| !b.steps.iter().any(|s| s.id == old.id))
    {
        return None;
    }
    let mut touched = b.steps.iter().filter(|s| !a.steps.contains(s));
    let first = touched.next()?;
    touched.next().is_none().then(|| edit_name(&first.op))
}

/// What an edit is called in the list of edits.
pub fn edit_name(op: &Op) -> String {
    if matches!(op, Op::Filter(Filter::Perspective { .. })) {
        return tr("Distort").to_string();
    }
    if let Op::Retouch(Retouch::Patch { from_fill, .. }) = op {
        return if *from_fill {
            tr("Content-aware fill").to_string()
        } else {
            tr("Removed object").to_string()
        };
    }
    let (kind, fallback) = match op {
        Op::Adjust(a) => (serde_kind(a), tr("Adjustment")),
        Op::Filter(f) => (serde_kind(f), tr("Filter")),
        Op::Retouch(r) => (serde_kind(r), tr("Retouch")),
        Op::Fill { .. } => (None, tr("Colour fill")),
        Op::Gradient { .. } => (None, tr("Gradient")),
        Op::Paint { .. } => (None, tr("Brush")),
        Op::Erase { .. } => (None, tr("Eraser")),
    };
    kind.and_then(|k| {
        catalog()
            .into_iter()
            .find(|t| t.id == k)
            .map(|t| tr(t.label).to_string())
    })
    .unwrap_or_else(|| fallback.to_string())
}

/// The `type` tag an edit is saved with.
fn serde_kind<T: serde::Serialize>(value: &T) -> Option<String> {
    Some(
        serde_json::to_value(value)
            .ok()?
            .get("type")?
            .as_str()?
            .to_string(),
    )
}

/// What happened to a layer that is there both before and after.
fn verb(was: &Layer, now: &Layer) -> &'static str {
    if was.locked != now.locked {
        return if now.locked {
            noop("Lock {what}")
        } else {
            noop("Unlock {what}")
        };
    }
    if was.clipped != now.clipped {
        return if now.clipped {
            noop("Clip {what}")
        } else {
            noop("Release {what}")
        };
    }
    // What it looks like, in the shared layer or in one format.
    for (&format, place) in &now.placements {
        let Some(old) = was.placements.get(&format) else {
            continue;
        };
        let (a, b) = (was.props(format), now.props(format));
        if let Some(&prop) = Prop::ALL.iter().find(|&&p| a.get(p) != b.get(p)) {
            return match prop {
                Prop::Visible if b.visible => noop("Show {what}"),
                Prop::Visible => noop("Hide {what}"),
                other => changing(other),
            };
        }
        if old.rotation != place.rotation {
            return noop("Rotate {what}");
        }
        if (old.rect.w, old.rect.h, old.scale) != (place.rect.w, place.rect.h, place.scale) {
            return noop("Resize {what}");
        }
        if old.rect != place.rect {
            return noop("Move {what}");
        }
    }
    noop("Change {what}")
}

fn changing(prop: Prop) -> &'static str {
    match prop {
        Prop::Text | Prop::Runs | Prop::Qr => noop("Edit text of {what}"),
        Prop::Fill | Prop::FillStyle => noop("Change fill of {what}"),
        Prop::Stroke | Prop::StrokeWidth | Prop::Line => noop("Change stroke of {what}"),
        Prop::CornerRadius => noop("Round corners of {what}"),
        Prop::Opacity => noop("Change opacity of {what}"),
        Prop::BlendMode => noop("Change blend of {what}"),
        Prop::FontFamily => noop("Change font of {what}"),
        Prop::FontSize => noop("Change text size of {what}"),
        Prop::Bold
        | Prop::Weight
        | Prop::Stretch
        | Prop::Italic
        | Prop::Underline
        | Prop::Strikethrough => noop("Style {what}"),
        Prop::TextStyle => noop("Change text style of {what}"),
        Prop::Align | Prop::Valign => noop("Align text of {what}"),
        Prop::LineHeight | Prop::Tracking => noop("Change spacing of {what}"),
        Prop::Outline => noop("Reshape {what}"),
        Prop::Edits => noop("Adjust {what}"),
        Prop::Framing | Prop::Focus => noop("Frame {what}"),
        Prop::Mask => noop("Mask {what}"),
        Prop::Effects => noop("Change effects of {what}"),
        Prop::Appearance => noop("Change fills and lines of {what}"),
        Prop::OnPath => noop("Set text path of {what}"),
        Prop::Features => noop("Change the type features of {what}"),
        Prop::List => noop("Change the list of {what}"),
        Prop::Wrap => noop("Change text wrap of {what}"),
        Prop::ThreeD => noop("Change 3D of {what}"),
        Prop::AreaText => noop("Set text shape of {what}"),
        Prop::Warp => noop("Warp {what}"),
        Prop::Asset => noop("Replace picture of {what}"),
        Prop::Visible => noop("Change {what}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, History, LayerKind, Rect, Scope, Target};

    fn step(doc: &mut Document, command: Command) -> String {
        let before = doc.clone();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        command.apply(doc, target).unwrap();
        describe(&before, doc)
    }

    #[test]
    fn a_change_made_for_a_comment_is_named_after_the_change() {
        let mut doc = Document::new_social();
        let format = doc.formats[0].id;
        let comment = Command::AddComment {
            format,
            x: 1.0,
            y: 1.0,
            text: "A box".into(),
        };
        assert_eq!(step(&mut doc, comment), "Add comment");
        let id = doc.comments[0].id;
        let before = doc.clone();
        let target = Target {
            format,
            scope: Scope::All,
        };
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            props: Default::default(),
            name: Some("Box".into()),
        };
        add.apply(&mut doc, target).unwrap();
        Command::ResolveComment { id, done: true }
            .apply(&mut doc, target)
            .unwrap();
        assert_eq!(describe(&before, &doc), "Add Box");
    }

    #[test]
    fn a_photo_edit_is_named_after_its_tool() {
        use raster_tools::Step;
        let mut doc = Document::new_social();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 2)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let asset = crate::Asset::decode("a.png", png.into_inner()).unwrap();
        let add = Command::AddImage {
            asset: std::sync::Arc::new(asset),
            rect: Rect::new(10.0, 10.0, 100.0, 100.0),
            name: Some("Box".into()),
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        let tool = |name: &str| {
            let op = raster_tools::create_step(name, &serde_json::Value::Null)
                .unwrap()
                .op;
            Box::new(Step::new(op))
        };
        let add = Command::AddEdit {
            id,
            step: tool("exposure"),
        };
        assert_eq!(step(&mut doc, add), "Exposure: Box");

        // Several at once say no more than that the picture was adjusted.
        let before = doc.clone();
        for name in ["invert", "vignette"] {
            let step = tool(name);
            Command::AddEdit { id, step }
                .apply(&mut doc, target)
                .unwrap();
        }
        assert_eq!(describe(&before, &doc), "Adjust Box");
    }

    #[test]
    fn steps_are_named_after_what_changed() {
        let mut doc = Document::new_social();
        let before = doc.clone();
        let target = Target {
            format: doc.formats[0].id,
            scope: Scope::All,
        };
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(10.0, 10.0, 100.0, 100.0),
            props: Default::default(),
            name: Some("Box".into()),
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        assert_eq!(describe(&before, &doc), "Add Box");

        let mut moved = doc.clone();
        let format = moved.formats[0].id;
        let layer = moved.layer_mut(id).unwrap();
        layer.placements.get_mut(&format).unwrap().rect.x += 5.0;
        assert_eq!(describe(&doc, &moved), "Move Box");

        let mut hidden = doc.clone();
        hidden.layer_mut(id).unwrap().shared.visible = false;
        assert_eq!(describe(&doc, &hidden), "Hide Box");

        let added = step(
            &mut doc,
            Command::AddFormat {
                name: "Pin".into(),
                width: 1000,
                height: 1500,
            },
        );
        assert_eq!(added, "Add format Pin");
    }

    #[test]
    fn a_step_knows_whether_it_stayed_in_one_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let add = Command::AddLayer {
            kind: LayerKind::Rect,
            rect: Rect::new(10.0, 10.0, 100.0, 100.0),
            props: Default::default(),
            name: None,
        };
        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let empty = doc.clone();
        let id = add.apply(&mut doc, target).unwrap()[0];
        assert_eq!(reach(&empty, &doc), None);

        let mut moved = doc.clone();
        let layer = moved.layer_mut(id).unwrap();
        layer.placements.get_mut(&story).unwrap().rect.x += 5.0;
        assert_eq!(reach(&doc, &moved), Some(story));

        let layer = moved.layer_mut(id).unwrap();
        layer.placements.get_mut(&feed).unwrap().rect.x += 5.0;
        assert_eq!(reach(&doc, &moved), None);
    }

    #[test]
    fn history_can_jump_to_any_step() {
        let mut current = Document::new_social();
        let mut history = History::default();
        for name in ["One", "Two", "Three"] {
            history.push(current.clone());
            current.formats[0].name = name.into();
        }
        let names = |h: &History, c: &Document| -> Vec<String> {
            h.states(c).map(|d| d.formats[0].name.clone()).collect()
        };
        assert_eq!(names(&history, &current), ["Feed", "One", "Two", "Three"]);
        assert!(history.go_to(&mut current, 1));
        assert_eq!(current.formats[0].name, "One");
        assert_eq!(history.position(), 1);
        // The later steps are still listed, to go forward to.
        assert_eq!(names(&history, &current), ["Feed", "One", "Two", "Three"]);
        assert!(history.go_to(&mut current, 3));
        assert_eq!(current.formats[0].name, "Three");
        assert!(!history.go_to(&mut current, 9));
    }
}
