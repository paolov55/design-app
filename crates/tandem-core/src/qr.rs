//! QR codes: the squares of a code drawn as one path, which keeps the words it
//! was made from so that they can be typed again.

use qrcodegen::{QrCode, QrCodeEcc};
use tandem_i18n::{tr, trf};
use vector_tools::Path;
use vector_tools::kurbo::{BezPath, Rect as KRect, Shape};

use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerId, LayerKind, Scope};
use crate::props::{Props, Value};

/// The most letters a code is made from. More would be too fine to scan.
pub const MAX_TEXT: usize = 1000;

/// The clear squares a scanner wants round a code.
const QUIET: f32 = 4.0;

/// The code of `text`.
fn encode(text: &str) -> Result<QrCode, String> {
    if text.trim().is_empty() {
        return Err(tr("Type a link or some words for the code.").into());
    }
    if text.chars().count() > MAX_TEXT {
        return Err(trf!(
            "A QR code can hold at most {max} letters here.",
            max = MAX_TEXT
        ));
    }
    // A quarter of it can be covered and still be read, as by a logo.
    QrCode::encode_text(text, QrCodeEcc::Quartile)
        .map_err(|_| tr("Those words are too long for a QR code.").into())
}

/// The dark squares of the code of `text`, in a unit box.
pub fn outline(text: &str) -> Result<Path, String> {
    let code = encode(text)?;
    let n = code.size();
    let step = 1.0 / f64::from(n);
    let mut path = BezPath::new();
    for y in 0..n {
        let mut x = 0;
        while x < n {
            if !code.get_module(x, y) {
                x += 1;
                continue;
            }
            let from = x;
            while x < n && code.get_module(x, y) {
                x += 1;
            }
            let run = KRect::new(
                f64::from(from) * step,
                f64::from(y) * step,
                f64::from(x) * step,
                f64::from(y + 1) * step,
            );
            path.extend(run.path_elements(0.1));
        }
    }
    Ok(Path::from_bez(&path))
}

/// Where the squares go inside the white one behind them.
fn inside(back: Rect, squares: i32) -> Rect {
    let margin = back.w.min(back.h) * QUIET / (squares as f32 + 2.0 * QUIET);
    Rect::new(
        back.x + margin,
        back.y + margin,
        back.w - 2.0 * margin,
        back.h - 2.0 * margin,
    )
}

impl Document {
    /// Draws the code of `text` on a white square filling the middle of
    /// `rect`, and the same in every other format. Returns the two layers,
    /// which make one group.
    pub fn add_qr(
        &mut self,
        text: &str,
        rect: Rect,
        format: FormatId,
        scope: Scope,
    ) -> Result<Vec<LayerId>, String> {
        let squares = encode(text)?.size();
        let side = rect.w.min(rect.h);
        let finite = [rect.x, rect.y, rect.w, rect.h]
            .iter()
            .all(|v| v.is_finite());
        if !finite || side < 20.0 {
            return Err(tr("The code needs a box of at least 20 by 20.").into());
        }
        let square = Rect::new(
            rect.x + (rect.w - side) / 2.0,
            rect.y + (rect.h - side) / 2.0,
            side,
            side,
        );
        let white = Props {
            fill: [255, 255, 255, 255],
            ..Props::default()
        };
        let dark = Props {
            fill: [0, 0, 0, 255],
            qr: text.to_string(),
            outline: Some(outline(text)?),
            ..Props::default()
        };
        let back = self.add_layer_here(LayerKind::Rect, format, square, white);
        let code = self.add_layer_here(LayerKind::Path, format, inside(square, squares), dark);
        // The code stays in the middle of its square in every format.
        let behind = self
            .layer(back)
            .map(|l| l.placements.clone())
            .unwrap_or_default();
        if let Some(layer) = self.layer_mut(code) {
            layer.name = tr("QR code").into();
            for (f, p) in layer.placements.iter_mut() {
                if let Some(there) = behind.get(f) {
                    p.rect = inside(there.rect, squares);
                    p.scale = there.scale;
                }
            }
        }
        if let Some(layer) = self.layer_mut(back) {
            layer.name = tr("QR background").into();
        }
        let made = vec![back, code];
        if scope == Scope::Format {
            for &id in &made {
                self.set_prop(id, format, Scope::All, Value::Visible(false));
                self.set_prop(id, format, Scope::Format, Value::Visible(true));
            }
        }
        let group = self.group_layers(&made)?;
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == group) {
            group.name = tr("QR code").into();
        }
        Ok(made)
    }

    /// The words of a code and the squares that say them, set together.
    pub(crate) fn set_qr(
        &mut self,
        id: LayerId,
        format: FormatId,
        scope: Scope,
        text: &str,
    ) -> Result<(), String> {
        let layer = self.layer(id).ok_or(tr("The layer disappeared"))?;
        if layer.kind != LayerKind::Path {
            return Err(tr("Only a QR code can be given new words.").into());
        }
        let squares = outline(text)?;
        self.set_prop(id, format, scope, Value::Qr(text.to_string()));
        self.set_prop(id, format, scope, Value::Outline(Some(squares)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, Target};

    fn run(doc: &mut Document, format: FormatId, command: Command) -> Vec<LayerId> {
        let target = Target {
            format,
            scope: Scope::All,
        };
        command.apply(doc, target).unwrap()
    }

    #[test]
    fn a_code_is_drawn_on_white_and_can_be_typed_again() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let made = run(
            &mut doc,
            feed,
            Command::AddQr {
                text: "https://example.com".into(),
                rect: Rect::new(300.0, 600.0, 400.0, 500.0),
            },
        );
        let [back, code] = made[..] else {
            panic!("two layers")
        };
        assert_eq!(
            doc.layer(code).unwrap().group,
            doc.layer(back).unwrap().group
        );
        for format in [feed, story] {
            let around = doc.layer(back).unwrap().placements[&format].rect;
            let squares = doc.layer(code).unwrap().placements[&format].rect;
            assert!((around.w - around.h).abs() < 0.01);
            let (a, b) = (around.center(), squares.center());
            assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01);
            assert!(squares.w < around.w && squares.w > around.w * 0.7);
        }
        let was = doc.layer(code).unwrap().shared.outline.clone().unwrap();
        // The three big squares in the corners reach the sides of the box.
        let bounds = was.bounds().unwrap();
        assert!((bounds.width() - 1.0).abs() < 1e-9 && (bounds.height() - 1.0).abs() < 1e-9);

        let value = Value::Qr("Another, much longer set of words to say".into());
        run(&mut doc, feed, Command::Set { id: code, value });
        let layer = doc.layer(code).unwrap();
        assert!(layer.shared.qr.starts_with("Another"));
        assert_ne!(layer.shared.outline, Some(was));

        let target = Target {
            format: feed,
            scope: Scope::All,
        };
        let empty = Command::Set {
            id: code,
            value: Value::Qr(String::new()),
        };
        assert!(empty.apply(&mut doc, target).is_err());
        assert!(outline(&"x".repeat(MAX_TEXT + 1)).is_err());
    }

    /// What a scanner reads in the picture of one format.
    fn scanned(doc: &Document, format: FormatId) -> Vec<String> {
        let mut text = crate::text::TextEngine::new();
        let picture = crate::render::render_format(doc, format, &mut text, 0.5).unwrap();
        let width = picture.width() as usize;
        let pixels = picture.pixels();
        let mut grey = rqrr::PreparedImage::prepare_from_greyscale(
            width,
            picture.height() as usize,
            |x, y| pixels[y * width + x].green(),
        );
        grey.detect_grids()
            .into_iter()
            .filter_map(|g| g.decode().ok())
            .map(|(_, words)| words)
            .collect()
    }

    #[test]
    fn the_picture_of_a_code_scans_in_every_format_and_shape() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        let link = "https://example.com/promo?card=Natal&ano=2026";
        doc.add_qr(
            link,
            Rect::new(300.0, 400.0, 420.0, 420.0),
            feed,
            Scope::All,
        )
        .unwrap();
        run(
            &mut doc,
            feed,
            Command::AddFormat {
                name: "Banner".into(),
                width: 1920,
                height: 600,
            },
        );
        for format in doc.formats.clone() {
            assert_eq!(scanned(&doc, format.id), [link], "{}", format.name);
        }
    }

    #[test]
    fn words_and_squares_stay_together_in_formats_with_their_own() {
        let mut doc = Document::new_social();
        let (feed, story) = (doc.formats[0].id, doc.formats[1].id);
        let made = doc
            .add_qr(
                "everywhere",
                Rect::new(0.0, 0.0, 300.0, 300.0),
                feed,
                Scope::All,
            )
            .unwrap();
        let code = made[1];
        let agrees = |doc: &Document, format| {
            let props = doc.layer(code).unwrap().props(format);
            assert_eq!(props.outline, Some(outline(&props.qr).unwrap()));
            props.qr
        };
        doc.set_qr(code, story, Scope::Format, "only the story")
            .unwrap();
        assert_eq!(agrees(&doc, story), "only the story");
        assert_eq!(agrees(&doc, feed), "everywhere");

        doc.reset_prop(code, story, crate::props::Prop::Qr);
        assert_eq!(agrees(&doc, story), "everywhere");

        doc.set_qr(code, story, Scope::Format, "story again")
            .unwrap();
        doc.reset_prop(code, story, crate::props::Prop::Outline);
        assert_eq!(agrees(&doc, story), "everywhere");

        doc.set_qr(code, story, Scope::Format, "story wins")
            .unwrap();
        doc.apply_to_all(code, story);
        assert_eq!(agrees(&doc, feed), "story wins");
        assert_eq!(agrees(&doc, story), "story wins");
    }
}
