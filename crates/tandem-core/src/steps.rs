//! A name for the change between two states of a document, such as "Move
//! Headline", for the history list. Worked out from the states themselves, so
//! that no command has to name itself.

use crate::model::{Document, Layer};
use crate::props::Prop;

/// What changed going from `before` to `after`.
pub fn describe(before: &Document, after: &Document) -> String {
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
        ([one], []) => return format!("Add format {}", one.name),
        ([], [one]) => return format!("Delete format {}", one.name),
        _ => return "Change formats".into(),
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
        (some, []) => return format!("Add {}", named(some)),
        ([], some) => return format!("Delete {}", named(some)),
        _ => return "Replace layers".into(),
    }

    match after.groups.len().cmp(&before.groups.len()) {
        std::cmp::Ordering::Greater => return "Group".into(),
        std::cmp::Ordering::Less => return "Ungroup".into(),
        std::cmp::Ordering::Equal => {}
    }
    let order = |doc: &Document| doc.layers.iter().map(|l| l.id).collect::<Vec<_>>();
    if order(before) != order(after) {
        return "Reorder layers".into();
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
            return format!("Rename {}", was.name);
        }
        return format!("{} {}", verb(was, now), named(&layers));
    }

    for (was, now) in before.formats.iter().zip(&after.formats) {
        if (was.width, was.height) != (now.width, now.height) {
            return format!("Resize format {}", now.name);
        }
        if was.name != now.name {
            return format!("Rename format {}", was.name);
        }
        if was.background != now.background {
            return format!("Change background of {}", now.name);
        }
    }
    let other = [
        (before.background != after.background, "Change background"),
        (before.guides.len() < after.guides.len(), "Add guide"),
        (before.guides.len() > after.guides.len(), "Delete guide"),
        (before.guides != after.guides, "Move guide"),
        (before.grid != after.grid, "Change layout grid"),
        (before.swatches != after.swatches, "Change saved colours"),
        (
            before.text_styles != after.text_styles,
            "Change text styles",
        ),
        (
            before.symbols.len() != after.symbols.len(),
            "Change symbols",
        ),
        (before.brand != after.brand, "Change brand"),
    ];
    let found = other.iter().find(|(changed, _)| *changed);
    found.map_or("Change", |(_, name)| name).into()
}

fn named(layers: &[&Layer]) -> String {
    match layers {
        [one] => one.name.clone(),
        many => format!("{} layers", many.len()),
    }
}

/// What happened to a layer that is there both before and after.
fn verb(was: &Layer, now: &Layer) -> &'static str {
    if was.locked != now.locked {
        return if now.locked { "Lock" } else { "Unlock" };
    }
    if was.clipped != now.clipped {
        return if now.clipped { "Clip" } else { "Release" };
    }
    // What it looks like, in the shared layer or in one format.
    for (&format, place) in &now.placements {
        let Some(old) = was.placements.get(&format) else {
            continue;
        };
        let (a, b) = (was.props(format), now.props(format));
        if let Some(&prop) = Prop::ALL.iter().find(|&&p| a.get(p) != b.get(p)) {
            return match prop {
                Prop::Visible if b.visible => "Show",
                Prop::Visible => "Hide",
                other => changing(other),
            };
        }
        if old.rotation != place.rotation {
            return "Rotate";
        }
        if (old.rect.w, old.rect.h, old.scale) != (place.rect.w, place.rect.h, place.scale) {
            return "Resize";
        }
        if old.rect != place.rect {
            return "Move";
        }
    }
    "Change"
}

fn changing(prop: Prop) -> &'static str {
    match prop {
        Prop::Text | Prop::Runs => "Edit text of",
        Prop::Fill | Prop::FillStyle => "Change fill of",
        Prop::Stroke | Prop::StrokeWidth | Prop::Line => "Change stroke of",
        Prop::CornerRadius => "Round corners of",
        Prop::Opacity => "Change opacity of",
        Prop::BlendMode => "Change blend of",
        Prop::FontFamily => "Change font of",
        Prop::FontSize => "Change text size of",
        Prop::Bold | Prop::Italic | Prop::Underline | Prop::Strikethrough => "Style",
        Prop::TextStyle => "Change text style of",
        Prop::Align => "Align text of",
        Prop::LineHeight | Prop::Tracking => "Change spacing of",
        Prop::Outline => "Reshape",
        Prop::Edits => "Adjust",
        Prop::Framing | Prop::Focus => "Frame",
        Prop::Mask => "Mask",
        Prop::Effects => "Change effects of",
        Prop::Appearance => "Change fills and lines of",
        Prop::OnPath => "Set text path of",
        Prop::AreaText => "Set text shape of",
        Prop::Warp => "Warp",
        Prop::Asset => "Replace picture of",
        Prop::Visible => "Change",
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
