//! Colours saved by name in a design. Changing one changes it wherever the
//! design uses it.

use serde::{Deserialize, Serialize};

use crate::model::{Document, FormatId, Scope};
use crate::props::Rgba;

/// Longer than any name someone would type, short enough for a panel.
pub const MAX_NAME_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swatch {
    pub id: u64,
    pub name: String,
    /// Always opaque: each use keeps its own opacity.
    pub color: Rgba,
}

fn solid([r, g, b, _]: Rgba) -> Rgba {
    [r, g, b, 255]
}

/// The name of a colour nobody has named.
fn hex([r, g, b, _]: Rgba) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(crate) fn cleaned(name: &str) -> String {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    name.trim_end().to_string()
}

impl Document {
    pub fn swatch(&self, id: u64) -> Option<&Swatch> {
        self.swatches.iter().find(|s| s.id == id)
    }

    /// The saved colour that is `color`, whatever its opacity.
    pub fn swatch_of(&self, color: Rgba) -> Option<&Swatch> {
        self.swatches.iter().find(|s| s.color == solid(color))
    }

    /// Saves a colour and returns its id. A colour already saved is not saved
    /// twice; it takes the new name, if one is given.
    pub fn add_swatch(&mut self, name: &str, color: Rgba) -> u64 {
        let name = cleaned(name);
        if let Some(s) = self.swatches.iter_mut().find(|s| s.color == solid(color)) {
            if !name.is_empty() {
                s.name = name;
            }
            return s.id;
        }
        let id = self.take_id();
        let name = if name.is_empty() { hex(color) } else { name };
        self.swatches.push(Swatch {
            id,
            name,
            color: solid(color),
        });
        id
    }

    pub fn rename_swatch(&mut self, id: u64, name: &str) -> bool {
        let name = cleaned(name);
        let Some(s) = self.swatches.iter_mut().find(|s| s.id == id) else {
            return false;
        };
        if !name.is_empty() {
            s.name = name;
        }
        true
    }

    /// Gives a saved colour a new value, here and in every format that uses it.
    pub fn set_swatch_color(&mut self, id: u64, color: Rgba, format: FormatId) -> bool {
        let Some(from) = self.swatch(id).map(|s| s.color) else {
            return false;
        };
        let to = solid(color);
        if from != to {
            self.replace_color(from, to, format, Scope::All);
            for s in &mut self.swatches {
                if s.id == id {
                    s.color = to;
                    if s.name == hex(from) {
                        s.name = hex(to);
                    }
                }
            }
        }
        true
    }

    /// Forgets a saved colour. What is drawn in it stays as it is.
    pub fn delete_swatch(&mut self, id: u64) -> bool {
        let before = self.swatches.len();
        self.swatches.retain(|s| s.id != id);
        self.swatches.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};
    use crate::geom::Rect;
    use crate::model::LayerKind;
    use crate::props::Props;

    #[test]
    fn changing_a_saved_colour_changes_it_in_every_format() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let green = [0x17, 0x3C, 0x36, 255];
        let blue = [0, 0, 255, 255];
        let layer = doc.add_layer(
            LayerKind::Rect,
            feed,
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Props {
                fill: [0x17, 0x3C, 0x36, 128],
                ..Props::default()
            },
        );
        let target = Target {
            format: story,
            scope: Scope::Format,
        };
        let add = Command::AddSwatch {
            name: " Brand green ".into(),
            color: green,
        };
        let id = add.apply(&mut doc, target).unwrap()[0];
        assert_eq!(doc.swatch(id).unwrap().name, "Brand green");
        assert_eq!(add.apply(&mut doc, target).unwrap(), [id]);
        assert_eq!(doc.swatches.len(), 1);

        // Even while editing one format only: the colour is the design's.
        let change = Command::SetSwatch {
            id,
            name: None,
            color: Some(blue),
        };
        change.apply(&mut doc, target).unwrap();
        assert_eq!(doc.swatch(id).unwrap().color, blue);
        assert_eq!(doc.swatch(id).unwrap().name, "Brand green");
        let unnamed = doc.add_swatch("", green);
        assert_eq!(doc.swatch(unnamed).unwrap().name, "#173C36");
        doc.set_swatch_color(unnamed, [255, 0, 0, 255], feed);
        assert_eq!(doc.swatch(unnamed).unwrap().name, "#FF0000");
        doc.delete_swatch(unnamed);
        for format in [feed, story] {
            let props = doc.layer(layer).unwrap().props(format);
            assert_eq!(props.fill, [0, 0, 255, 128]);
        }

        Command::DeleteSwatch { id }
            .apply(&mut doc, target)
            .unwrap();
        assert!(doc.swatches.is_empty());
        assert_eq!(doc.layer(layer).unwrap().props(feed).fill, [0, 0, 255, 128]);
        assert!(
            Command::DeleteSwatch { id }
                .apply(&mut doc, target)
                .is_err()
        );
    }
}
