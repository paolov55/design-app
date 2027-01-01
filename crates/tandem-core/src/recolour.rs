//! Changing one colour wherever a design uses it, such as to try another
//! brand colour.

use crate::model::{Document, FormatId, Layer, Scope};
use crate::props::{Color, FillStyle, Props, Rgba, Value};

/// `color` as `to`, keeping its opacity, if it is `from` and can be seen.
fn swapped(color: Rgba, from: Rgba, to: Rgba) -> Option<Rgba> {
    (color[3] > 0 && color[..3] == from[..3]).then_some([to[0], to[1], to[2], color[3]])
}

fn swapped_fill(style: &FillStyle, from: Rgba, to: Rgba) -> Option<FillStyle> {
    let mut changed = style.clone();
    let swap = |color: &mut Color| {
        if let Some(c) = swapped(color.0, from, to) {
            *color = Color(c);
        }
    };
    match &mut changed {
        FillStyle::Gradient(g) => g.stops.iter_mut().for_each(|s| swap(&mut s.color)),
        FillStyle::Freeform(f) => f.points.iter_mut().for_each(|p| swap(&mut p.color)),
        FillStyle::Solid | FillStyle::Pattern(_) => {}
    }
    (changed != *style).then_some(changed)
}

/// The properties of `props` that the change touches, with their new values.
fn changes(props: &Props, from: Rgba, to: Rgba) -> impl Iterator<Item = Value> + use<> {
    let fill = swapped(props.fill, from, to);
    let mut runs = props.runs.clone();
    for run in &mut runs {
        run.fill = run.fill.map(|c| swapped(c, from, to).unwrap_or(c));
    }
    // Setting the fill clears the colours of single words, so they follow it.
    let runs = (runs != props.runs || fill.is_some() && !runs.is_empty()).then_some(runs);
    let mut appearance = props.appearance.clone();
    for extra in &mut appearance {
        extra.color = swapped(extra.color, from, to).unwrap_or(extra.color);
    }
    let appearance = (appearance != props.appearance).then_some(appearance);
    [
        fill.map(Value::Fill),
        swapped(props.stroke, from, to).map(Value::Stroke),
        swapped_fill(&props.fill_style, from, to).map(Value::FillStyle),
        runs.map(Value::Runs),
        appearance.map(Value::Appearance),
    ]
    .into_iter()
    .flatten()
}

impl Document {
    /// Replaces `from` with `to` in fills, lines, gradients and backgrounds,
    /// comparing colours without their opacity. `Scope::Format` changes only
    /// what `format` shows. Locked layers are left alone.
    pub fn replace_color(&mut self, from: Rgba, to: Rgba, format: FormatId, scope: Scope) -> usize {
        let mut changed = 0;
        if scope == Scope::Format {
            if let Some(c) = swapped(self.background_of(format), from, to)
                && let Some(f) = self.format_mut(format)
            {
                f.background = Some(c);
                changed += 1;
            }
            let edits: Vec<_> = self
                .layers
                .iter()
                .filter(|l| !l.locked && l.placements.contains_key(&format))
                .flat_map(|l| changes(&l.props(format), from, to).map(|v| (l.id, v)))
                .collect();
            changed += edits.len();
            for (id, value) in edits {
                self.set_prop(id, format, Scope::Format, value);
            }
            return changed;
        }

        if let Some(c) = swapped(self.background, from, to) {
            self.background = c;
            changed += 1;
        }
        for f in &mut self.formats {
            if let Some(c) = f.background.and_then(|c| swapped(c, from, to)) {
                f.background = Some(c);
                changed += 1;
            }
        }
        for layer in self.layers.iter_mut().filter(|l| !l.locked) {
            changed += recolour(layer, from, to);
        }
        // Symbols too, or a variant would bring the old colour back.
        for symbol in &mut self.symbols {
            for layer in &mut symbol.layers {
                recolour(layer, from, to);
            }
            for variant in &mut symbol.variants {
                for value in variant.parts.values_mut().flatten() {
                    let mut only = Props::default();
                    only.set(value.clone());
                    if let Some(new) =
                        changes(&only, from, to).find(|new| new.prop() == value.prop())
                    {
                        *value = new;
                    }
                }
            }
        }
        changed
    }
}

/// Replaces the colour in all a layer shows, and says in how many places.
fn recolour(layer: &mut Layer, from: Rgba, to: Rgba) -> usize {
    let shared: Vec<_> = changes(&layer.shared, from, to).collect();
    let mut changed = shared.len();
    // What a format changed for itself is replaced there too.
    for placement in layer.placements.values_mut() {
        let own = layer.shared.with(&placement.overrides);
        for value in changes(&own, from, to) {
            if placement.overrides.has(value.prop()) {
                placement.overrides.set(value);
                changed += 1;
            }
        }
    }
    for value in shared {
        layer.shared.set(value);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::{LayerId, LayerKind};
    use crate::props::Gradient;

    const RED: Rgba = [255, 0, 0, 255];
    const BLUE: Rgba = [0, 0, 255, 255];
    const GREEN: Rgba = [0, 255, 0, 255];

    fn design() -> (Document, LayerId) {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        doc.background = RED;
        let id = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Props {
                fill: [255, 0, 0, 128],
                stroke: RED,
                fill_style: FillStyle::Gradient(Gradient::linear(0.0, Color(RED), Color(BLUE))),
                ..Props::default()
            },
        );
        (doc, id)
    }

    fn replace(doc: &mut Document, format: usize, scope: Scope) {
        let target = Target {
            format: doc.formats[format].id,
            scope,
        };
        Command::ReplaceColor {
            from: RED,
            to: GREEN,
        }
        .apply(doc, target)
        .unwrap();
    }

    #[test]
    fn a_colour_changes_everywhere_and_keeps_its_opacity() {
        let (mut doc, id) = design();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        doc.set_prop(id, story, Scope::Format, Value::Stroke(RED));
        replace(&mut doc, 0, Scope::All);
        assert_eq!(doc.background, GREEN);
        for format in [feed, story] {
            let props = doc.layer(id).unwrap().props(format);
            assert_eq!(props.fill, [0, 255, 0, 128]);
            assert_eq!(props.stroke, GREEN);
            let FillStyle::Gradient(g) = props.fill_style else {
                panic!("still a gradient");
            };
            assert_eq!((g.stops[0].color.0, g.stops[1].color.0), (GREEN, BLUE));
        }
    }

    #[test]
    fn in_one_format_the_others_keep_their_colours() {
        let (mut doc, id) = design();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        replace(&mut doc, 1, Scope::Format);
        assert_eq!(doc.background_of(story), GREEN);
        assert_eq!(doc.background_of(feed), RED);
        assert_eq!(doc.layer(id).unwrap().props(story).stroke, GREEN);
        assert_eq!(doc.layer(id).unwrap().props(feed).stroke, RED);
    }
}
