//! Text styles saved by name in a design. A layer that follows one takes its
//! look, and redefining the style changes every layer that follows it.
//!
//! The values are written into the layers' own properties, so drawing and export
//! know nothing of styles. Only what a redefinition changes is rewritten, so a
//! layer keeps what was changed on it by hand, and a format that has its own
//! value keeps that.

use serde::{Deserialize, Serialize};
use tandem_i18n::{tr, trf};

use crate::model::{Document, FormatId, LayerId, LayerKind, Scope, keep_runs};
use crate::props::{FillStyle, Prop, Props, Rgba, Value};
use crate::swatches::cleaned;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub id: u64,
    pub name: String,
    pub font_family: String,
    /// Design units, so each format sizes it as it sizes other text.
    pub font_size: f32,
    pub bold: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub weight: u16,
    #[serde(default = "unstretched", skip_serializing_if = "is_unstretched")]
    pub stretch: f32,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub line_height: f32,
    pub tracking: f32,
    pub color: Rgba,
}

fn is_zero(weight: &u16) -> bool {
    *weight == 0
}

fn unstretched() -> f32 {
    1.0
}

fn is_unstretched(stretch: &f32) -> bool {
    *stretch == 1.0
}

/// The properties a text style holds.
pub const STYLE_PROPS: [Prop; 11] = [
    Prop::FontFamily,
    Prop::FontSize,
    Prop::Bold,
    Prop::Weight,
    Prop::Stretch,
    Prop::Italic,
    Prop::Underline,
    Prop::Strikethrough,
    Prop::LineHeight,
    Prop::Tracking,
    Prop::Fill,
];

impl TextStyle {
    fn of(id: u64, name: String, props: &Props) -> Self {
        Self {
            id,
            name,
            font_family: props.font_family.clone(),
            font_size: props.font_size,
            bold: props.bold,
            weight: props.weight,
            stretch: props.stretch,
            italic: props.italic,
            underline: props.underline,
            strikethrough: props.strikethrough,
            line_height: props.line_height,
            tracking: props.tracking,
            color: props.fill,
        }
    }

    /// The values a layer takes from the style.
    pub fn values(&self) -> [Value; 11] {
        [
            Value::FontFamily(self.font_family.clone()),
            Value::FontSize(self.font_size),
            Value::Bold(self.bold),
            Value::Weight(self.weight),
            Value::Stretch(self.stretch),
            Value::Italic(self.italic),
            Value::Underline(self.underline),
            Value::Strikethrough(self.strikethrough),
            Value::LineHeight(self.line_height),
            Value::Tracking(self.tracking),
            Value::Fill(self.color),
        ]
    }

    /// Whether a layer with these properties looks as the style says.
    pub fn matches(&self, props: &Props) -> bool {
        props.fill_style == FillStyle::Solid
            && self.values().iter().all(|v| props.get(v.prop()) == *v)
    }

    fn set(&mut self, value: &Value) -> Result<(), String> {
        match value {
            Value::FontFamily(v) if !v.trim().is_empty() => self.font_family = v.clone(),
            Value::FontSize(v) if v.is_finite() && *v > 0.0 => self.font_size = v.min(10_000.0),
            Value::Bold(v) => self.bold = *v,
            Value::Weight(v) => self.weight = (*v).min(1000),
            Value::Stretch(v) if v.is_finite() => self.stretch = v.clamp(0.5, 2.0),
            Value::Italic(v) => self.italic = *v,
            Value::Underline(v) => self.underline = *v,
            Value::Strikethrough(v) => self.strikethrough = *v,
            Value::LineHeight(v) if v.is_finite() && *v > 0.0 => self.line_height = v.min(100.0),
            Value::Tracking(v) if v.is_finite() => self.tracking = v.clamp(-1000.0, 10_000.0),
            Value::Fill(v) => self.color = *v,
            other => {
                return Err(trf!(
                    "A text style cannot hold that value of {property}.",
                    property = format!("{:?}", other.prop())
                ));
            }
        }
        Ok(())
    }

    /// Everything but the number and the name.
    fn same_look(&self, other: &Self) -> bool {
        self.values() == other.values()
    }
}

fn missing_style(id: u64) -> String {
    trf!("There is no text style {id}.", id)
}

impl Document {
    pub fn text_style(&self, id: u64) -> Option<&TextStyle> {
        self.text_styles.iter().find(|s| s.id == id)
    }

    fn text_layer(&self, id: LayerId, format: FormatId) -> Result<Props, String> {
        let layer = self.layer(id).ok_or(trf!("There is no layer {id}.", id))?;
        if layer.kind != LayerKind::Text {
            return Err(tr("Only text takes a text style.").into());
        }
        Ok(layer.props(format))
    }

    /// `name`, or "Text style", numbered if another style has it.
    fn free_style_name(&self, name: &str, but: u64) -> String {
        let name = cleaned(name);
        let base = if name.is_empty() {
            tr("Text style").to_string()
        } else {
            name
        };
        let taken = |n: &str| {
            self.text_styles
                .iter()
                .any(|s| s.id != but && s.name.eq_ignore_ascii_case(n))
        };
        if !taken(&base) {
            return base;
        }
        (2..)
            .map(|i| format!("{base} {i}"))
            .find(|n| !taken(n))
            .expect("some number is free")
    }

    /// Saves the look a text layer has in `format` as a new style, which the
    /// layer then follows, and returns the style's id.
    pub fn save_text_style(
        &mut self,
        layer: LayerId,
        format: FormatId,
        name: &str,
    ) -> Result<u64, String> {
        let props = self.text_layer(layer, format)?;
        let name = self.free_style_name(name, 0);
        let id = self.take_id();
        self.text_styles.push(TextStyle::of(id, name, &props));
        self.set_prop(layer, format, Scope::All, Value::TextStyle(id));
        Ok(id)
    }

    /// Gives a text layer the look of a style and makes it follow it. Style 0
    /// lets go of the style and keeps the look.
    pub fn apply_text_style(
        &mut self,
        layer: LayerId,
        style: u64,
        format: FormatId,
        scope: Scope,
    ) -> Result<(), String> {
        self.text_layer(layer, format)?;
        if style != 0 {
            let style = self.text_style(style).ok_or_else(|| missing_style(style))?;
            for value in style.values() {
                self.set_prop(layer, format, scope, value);
            }
        }
        self.set_prop(layer, format, scope, Value::TextStyle(style));
        Ok(())
    }

    /// Changes a style: its name, and its look, taken from a layer as `format`
    /// shows it or given value by value. Layers that follow it take what changed.
    pub fn set_text_style(
        &mut self,
        id: u64,
        name: Option<&str>,
        from: Option<LayerId>,
        values: &[Value],
        format: FormatId,
    ) -> Result<(), String> {
        let old = self
            .text_style(id)
            .ok_or_else(|| missing_style(id))?
            .clone();
        let mut new = old.clone();
        if let Some(layer) = from {
            let props = self.text_layer(layer, format)?;
            new = TextStyle::of(id, old.name.clone(), &props);
        }
        for value in values {
            new.set(value)?;
        }
        if let Some(name) = name
            && !cleaned(name).is_empty()
        {
            new.name = self.free_style_name(name, id);
        }
        let changed: Vec<Value> = new
            .values()
            .into_iter()
            .zip(old.values())
            .filter_map(|(new, old)| (new != old).then_some(new))
            .collect();
        for s in &mut self.text_styles {
            if s.id == id {
                *s = new.clone();
            }
        }
        for layer in self.layers.iter_mut().filter(|l| !l.locked) {
            if layer.shared.text_style == id {
                for value in &changed {
                    keep_runs(layer, layer.home, Scope::All, value);
                    if matches!(value, Value::Fill(_)) {
                        layer.shared.fill_style = FillStyle::Solid;
                    }
                    layer.shared.set(value.clone());
                }
            }
            // Formats that were given this style on their own.
            for placement in layer.placements.values_mut() {
                if placement.overrides.text_style == Some(id) {
                    for value in &changed {
                        if matches!(value, Value::Fill(_)) {
                            placement.overrides.fill_style = Some(FillStyle::Solid);
                        }
                        placement.overrides.set(value.clone());
                    }
                }
            }
        }
        // The layer the look came from follows the style in every way again.
        if let Some(layer) = from {
            self.set_prop(layer, format, Scope::All, Value::TextStyle(id));
        }
        Ok(())
    }

    /// Forgets a style. Layers that followed it keep their look.
    pub fn delete_text_style(&mut self, id: u64) -> Result<(), String> {
        if self.text_style(id).is_none() {
            return Err(missing_style(id));
        }
        self.text_styles.retain(|s| s.id != id);
        for layer in &mut self.layers {
            if layer.shared.text_style == id {
                layer.shared.text_style = 0;
            }
            for placement in layer.placements.values_mut() {
                if placement.overrides.text_style == Some(id) {
                    placement.overrides.text_style = Some(0);
                }
            }
        }
        Ok(())
    }

    /// Takes in the styles that pasted layers follow and returns, for each of
    /// them, the style to follow here: the same one if this design has it, a
    /// copy if the name is free, and none if the name means something else here.
    pub(crate) fn adopt_text_styles(&mut self, styles: &[TextStyle]) -> Vec<(u64, u64)> {
        styles
            .iter()
            .map(|style| {
                let same_name = self
                    .text_styles
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(&style.name));
                let here = match same_name {
                    Some(s) if s.same_look(style) => s.id,
                    Some(_) => 0,
                    None => {
                        // An id of its own: the other design's may be taken.
                        let id = self
                            .text_style(style.id)
                            .filter(|s| s.same_look(style))
                            .map(|s| s.id);
                        id.unwrap_or_else(|| {
                            let id = self.take_id();
                            self.text_styles.push(TextStyle {
                                id,
                                ..style.clone()
                            });
                            id
                        })
                    }
                };
                (style.id, here)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::geom::Rect;

    fn design() -> (Document, FormatId, FormatId, [LayerId; 2]) {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let text = |doc: &mut Document, size| {
            doc.add_layer(
                LayerKind::Text,
                feed,
                Rect::new(0.0, 0.0, 500.0, 100.0),
                Props {
                    text: "Winter Blend".into(),
                    font_size: size,
                    fill: [10, 20, 30, 255],
                    ..Props::default()
                },
            )
        };
        let a = text(&mut doc, 80.0);
        let b = text(&mut doc, 40.0);
        (doc, feed, story, [a, b])
    }

    fn run(doc: &mut Document, format: FormatId, scope: Scope, command: Command) -> Vec<u64> {
        command
            .apply(doc, Target { format, scope })
            .expect("a command that works")
    }

    fn props(doc: &Document, layer: LayerId, format: FormatId) -> Props {
        doc.layer(layer).unwrap().props(format)
    }

    #[test]
    fn redefining_a_style_changes_every_text_that_follows_it() {
        let (mut doc, feed, story, [a, b]) = design();
        let save = Command::SaveTextStyle {
            layer: a,
            name: "Headline".into(),
        };
        let style = run(&mut doc, feed, Scope::All, save)[0];
        let apply = Command::ApplyTextStyle {
            ids: vec![b],
            style,
        };
        run(&mut doc, feed, Scope::All, apply);
        assert_eq!(props(&doc, b, story).font_size, 80.0);
        assert!(
            doc.text_style(style)
                .unwrap()
                .matches(&props(&doc, b, feed))
        );

        // The story sets its own size for one of them, and by hand the other
        // gets more space between its letters.
        doc.set_prop(a, story, Scope::Format, Value::FontSize(120.0));
        doc.set_prop(b, feed, Scope::All, Value::Tracking(50.0));
        let redefine = Command::SetTextStyle {
            style,
            name: None,
            from: None,
            values: vec![Value::FontSize(96.0), Value::Fill([200, 0, 0, 255])],
        };
        run(&mut doc, feed, Scope::Format, redefine);
        assert_eq!(props(&doc, a, feed).font_size, 96.0);
        assert_eq!(props(&doc, a, story).font_size, 120.0);
        assert_eq!(props(&doc, a, story).fill, [200, 0, 0, 255]);
        assert_eq!(props(&doc, b, story).font_size, 96.0);
        // Spacing did not change in the style, so the hand's work stays.
        assert_eq!(props(&doc, b, feed).tracking, 50.0);

        let delete = Command::DeleteTextStyle { style };
        run(&mut doc, feed, Scope::All, delete);
        assert_eq!(props(&doc, b, story).text_style, 0);
        assert_eq!(props(&doc, b, story).font_size, 96.0);
    }

    #[test]
    fn a_style_given_in_one_format_is_redefined_there_only() {
        let (mut doc, feed, story, [a, b]) = design();
        let style = doc.save_text_style(a, feed, "").unwrap();
        assert_eq!(doc.text_style(style).unwrap().name, "Text style");
        let apply = Command::ApplyTextStyle {
            ids: vec![b],
            style,
        };
        run(&mut doc, story, Scope::Format, apply);
        assert_eq!(props(&doc, b, feed).font_size, 40.0);
        assert_eq!(props(&doc, b, story).font_size, 80.0);
        let from_b = Command::SetTextStyle {
            style,
            name: Some("Lead".into()),
            from: Some(b),
            values: vec![Value::Bold(true)],
        };
        run(&mut doc, story, Scope::All, from_b);
        assert!(props(&doc, a, feed).bold);
        assert!(props(&doc, b, story).bold);
        assert!(!props(&doc, b, feed).bold);
        assert_eq!(doc.text_style(style).unwrap().name, "Lead");
    }

    #[test]
    fn pasted_text_brings_its_style_unless_the_name_means_something_else() {
        let (mut doc, feed, _, [a, _]) = design();
        let style = doc.save_text_style(a, feed, "Headline").unwrap();
        let clip = doc.copy(&[a]);

        let mut other = Document::new_social();
        let there = other.paste(&clip, 0.0)[0];
        let format = other.formats[0].id;
        let followed = props(&other, there, format).text_style;
        assert_eq!(other.text_style(followed).unwrap().name, "Headline");

        // Pasting again, and in the design it came from, makes no second copy.
        other.paste(&clip, 0.0);
        doc.paste(&clip, 0.0);
        assert_eq!((other.text_styles.len(), doc.text_styles.len()), (1, 1));

        other
            .set_text_style(followed, None, None, &[Value::FontSize(12.0)], format)
            .unwrap();
        let clash = other.paste(&doc.copy(&[a]), 0.0)[0];
        assert_eq!(props(&other, clash, format).text_style, 0);
        assert_eq!(props(&other, clash, format).font_size, 80.0);
        assert_eq!(props(&doc, a, feed).text_style, style);
    }
}
