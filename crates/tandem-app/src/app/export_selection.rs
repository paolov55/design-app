//! The selected layers on their own, as a picture with a transparent
//! background: a logo or a button to use somewhere else.

use std::collections::BTreeSet;

use design_export::{ImageSettings, Raster, encode_image};
use eframe::egui;
use tandem_core::render::render_format;
use tandem_core::{Document, FormatId, LayerId, TextEngine};

use super::TandemApp;

/// The selected layers as they look in `format`, cut to the pixels they
/// cover. Nothing if none of them shows there.
fn picture(
    doc: &Document,
    format: FormatId,
    selection: &[LayerId],
    text: &mut TextEngine,
    factor: f32,
) -> Option<Raster> {
    let mut keep: BTreeSet<LayerId> = selection.iter().copied().collect();
    // A layer clipped to one below needs it, to have the same outline.
    for (at, layer) in doc.layers.iter().enumerate() {
        if layer.clipped && keep.contains(&layer.id) {
            let base = doc.layers[..at].iter().rev().find(|l| !l.clipped);
            keep.extend(base.map(|l| l.id));
        }
    }
    let mut alone = doc.clone();
    alone.layers.retain(|l| keep.contains(&l.id));
    alone
        .formats
        .iter_mut()
        .find(|f| f.id == format)?
        .background = Some([0, 0, 0, 0]);
    let drawn = render_format(&alone, format, text, factor)?;

    let (width, data) = (drawn.width() as usize, drawn.data());
    let mut covered = data
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, p)| p[3] != 0)
        .map(|(i, _)| (i % width, i / width));
    let (x, y) = covered.next()?;
    let (left, right, top, bottom) = covered.fold((x, x, y, y), |(l, r, t, b), (x, y)| {
        (l.min(x), r.max(x), t.min(y), b.max(y))
    });
    let cut: Vec<u8> = data
        .chunks_exact(width * 4)
        .skip(top)
        .take(bottom - top + 1)
        .flat_map(|row| &row[left * 4..(right + 1) * 4])
        .copied()
        .collect();
    let size = ((right - left + 1) as u32, (bottom - top + 1) as u32);
    Raster::from_premultiplied_rgba8(size.0, size.1, cut).ok()
}

/// A file name for the picture: the layer's own when there is one.
fn file_name(doc: &Document, selection: &[LayerId], stem: &str, factor: f32) -> String {
    let name = match selection {
        [one] => doc.layer(*one).map(|l| l.name.clone()),
        _ => None,
    };
    let name: String = name
        .unwrap_or_else(|| format!("{stem} selection"))
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    if factor == 1.0 {
        format!("{name}.png")
    } else {
        format!("{name}@{factor}x.png")
    }
}

impl TandemApp {
    /// Asks where to, then saves the selected layers as a transparent PNG.
    pub(super) fn export_selection(&mut self, ctx: &egui::Context, factor: f32) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let editor = &mut self.editor;
        let Some(format) = editor.doc.format(editor.active) else {
            return;
        };
        let (id, format) = (format.id, format.name.clone());
        let selection = editor.selection.clone();
        let Some(raster) = picture(&editor.doc, id, &selection, &mut editor.text, factor) else {
            editor.say(format!("Nothing of the selection shows in {format}."));
            return;
        };
        let name = file_name(&editor.doc, &selection, &editor.stem(), factor);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG picture", &["png"])
            .set_file_name(&name)
            .save_file()
        else {
            return;
        };
        let written = encode_image(&raster, &ImageSettings::png())
            .map_err(|e| e.to_string())
            .and_then(|png| std::fs::write(&path, png.bytes).map_err(|e| e.to_string()));
        self.editor.say(match written {
            Ok(()) => format!(
                "Saved the selection, {} × {}.",
                raster.width(),
                raster.height()
            ),
            Err(why) => format!("Could not save the selection: {why}"),
        });
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn the_selection_comes_out_alone_and_cut_to_size() {
        let doc = sample::document();
        let mut text = TextEngine::bundled_only();
        let feed = doc.formats[0].id;
        let button = doc.layers.iter().find(|l| l.name == "Button").unwrap();
        let rect = button.placements[&feed].rect;

        let one = picture(&doc, feed, &[button.id], &mut text, 1.0).unwrap();
        assert!(
            (one.width() as f32 - rect.w).abs() <= 2.0,
            "{}",
            one.width()
        );
        assert!((one.height() as f32 - rect.h).abs() <= 2.0);
        // Its corners are round, so the background there is clear.
        assert_eq!(one.data()[3], 0);
        let twice = picture(&doc, feed, &[button.id], &mut text, 2.0).unwrap();
        assert!(twice.width().abs_diff(one.width() * 2) <= 2);

        assert!(picture(&doc, feed, &[], &mut text, 1.0).is_none());
        assert_eq!(file_name(&doc, &[button.id], "Sale", 2.0), "Button@2x.png");
        assert_eq!(file_name(&doc, &[], "Sale", 1.0), "Sale selection.png");
    }
}
