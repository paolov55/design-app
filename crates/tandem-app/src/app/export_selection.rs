//! The selected layers on their own, with a transparent background: a logo or
//! a button to use somewhere else, as pixels (PNG) or shapes (SVG).

use std::collections::BTreeSet;
use tandem_i18n::{tr, trf};

use design_export::{ImageSettings, Raster, SvgSettings, TextMode, encode_image, to_svg};
use eframe::egui;
use tandem_core::render::render_format;
use tandem_core::{Document, FormatId, LayerId, TextEngine};

use super::TandemApp;
use super::export_scene::SceneBuilder;
use crate::panels::SelectionFile;

/// What the selection looks like on its own.
struct Alone {
    /// The design with only the layers to export, and no background.
    doc: Document,
    /// Their pixels, cut to what they cover.
    pixels: Raster,
    /// Where that cut starts in the format, in pixels of the picture.
    left: usize,
    top: usize,
}

/// The selected layers as they look in `format`. Nothing if none of them
/// shows there.
fn alone(
    doc: &Document,
    format: FormatId,
    selection: &[LayerId],
    text: &mut TextEngine,
    factor: f32,
) -> Option<Alone> {
    let mut keep: BTreeSet<LayerId> = selection.iter().copied().collect();
    // A layer clipped to one below needs it, to have the same outline.
    for (at, layer) in doc.layers.iter().enumerate() {
        if layer.clipped && keep.contains(&layer.id) {
            let base = doc.layers[..at].iter().rev().find(|l| !l.clipped);
            keep.extend(base.map(|l| l.id));
        }
    }
    let mut doc = doc.clone();
    doc.layers.retain(|l| keep.contains(&l.id));
    doc.formats.iter_mut().find(|f| f.id == format)?.background = Some([0, 0, 0, 0]);
    let drawn = render_format(&doc, format, text, factor)?;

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
    let pixels = Raster::from_premultiplied_rgba8(size.0, size.1, cut).ok()?;
    Some(Alone {
        doc,
        pixels,
        left,
        top,
    })
}

/// The same as shapes. Text becomes outlines, so that a logo looks right on a
/// computer without its font.
fn svg(alone: &Alone, format: FormatId, text: &mut TextEngine) -> Result<String, String> {
    let format = alone
        .doc
        .format(format)
        .ok_or(tr("there is no such format"))?;
    let mut scene = SceneBuilder::default().scene(&alone.doc, format, text);
    scene.width = alone.pixels.width() as f32;
    scene.height = alone.pixels.height() as f32;
    scene.background = None;
    for node in &mut scene.nodes {
        node.transform.0[4] -= alone.left as f32;
        node.transform.0[5] -= alone.top as f32;
    }
    let settings = SvgSettings {
        text: TextMode::Outlines,
        embed_fonts: false,
    };
    to_svg(&scene, &settings)
        .map(|svg| svg.text)
        .map_err(|e| e.to_string())
}

/// A file name for the export: the layer's own when there is one.
fn file_name(doc: &Document, selection: &[LayerId], stem: &str, file: SelectionFile) -> String {
    let name = match selection {
        [one] => doc.layer(*one).map(|l| l.name.clone()),
        _ => None,
    };
    let name: String = name
        .unwrap_or_else(|| trf!("{stem} selection", stem))
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    match file {
        SelectionFile::Svg => format!("{name}.svg"),
        SelectionFile::Png(1) => format!("{name}.png"),
        SelectionFile::Png(times) => format!("{name}@{times}x.png"),
    }
}

impl TandemApp {
    /// Asks where to, then saves the selected layers on their own.
    pub(super) fn export_selection(&mut self, ctx: &egui::Context, file: SelectionFile) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let editor = &mut self.editor;
        let Some(format) = editor.doc.format(editor.active) else {
            return;
        };
        let (id, format) = (format.id, format.name.clone());
        let selection = editor.selection.clone();
        let (factor, kind, extension) = match file {
            SelectionFile::Png(times) => (f32::from(times), tr("PNG picture"), "png"),
            SelectionFile::Svg => (1.0, tr("SVG drawing"), "svg"),
        };
        let Some(alone) = alone(&editor.doc, id, &selection, &mut editor.text, factor) else {
            editor.say(trf!("Nothing of the selection shows in {format}.", format));
            return;
        };
        let name = file_name(&editor.doc, &selection, &editor.stem(), file);
        let Some(path) = rfd::FileDialog::new()
            .add_filter(kind, &[extension])
            .set_file_name(&name)
            .save_file()
        else {
            return;
        };
        let bytes = match file {
            SelectionFile::Png(_) => encode_image(&alone.pixels, &ImageSettings::png())
                .map(|png| png.bytes)
                .map_err(|e| e.to_string()),
            SelectionFile::Svg => svg(&alone, id, &mut self.editor.text).map(String::into_bytes),
        };
        let written =
            bytes.and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        self.editor.say(match written {
            Ok(()) => trf!(
                "Saved the selection, {width} × {height}.",
                width = alone.pixels.width(),
                height = alone.pixels.height()
            ),
            Err(why) => trf!("Could not save the selection: {why}", why),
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

        let one = alone(&doc, feed, &[button.id], &mut text, 1.0).unwrap();
        let (width, height) = (one.pixels.width(), one.pixels.height());
        assert!((width as f32 - rect.w).abs() <= 2.0, "{width}");
        assert!((height as f32 - rect.h).abs() <= 2.0);
        // Its corners are round, so the background there is clear.
        assert_eq!(one.pixels.data()[3], 0);
        let twice = alone(&doc, feed, &[button.id], &mut text, 2.0).unwrap();
        assert!(twice.pixels.width().abs_diff(width * 2) <= 2);
        assert!(alone(&doc, feed, &[], &mut text, 1.0).is_none());

        let svg = svg(&one, feed, &mut text).unwrap();
        assert!(
            svg.contains(&format!("viewBox=\"0 0 {width} {height}\"")),
            "{svg}"
        );
        assert!(!svg.contains("Background"));
        assert!(svg.contains("Button") && !svg.contains("Headline"));
        if let Some(folder) = std::env::var_os("TANDEM_TEST_OUT") {
            let folder = std::path::PathBuf::from(folder);
            let label = doc
                .layers
                .iter()
                .find(|l| l.name == "Button label")
                .unwrap();
            let glow = doc.layers.iter().find(|l| l.name == "Glow").unwrap();
            let all = [button.id, label.id, glow.id];
            let many = alone(&doc, feed, &all, &mut text, 1.0).unwrap();
            let png = encode_image(&many.pixels, &ImageSettings::png()).unwrap();
            std::fs::write(folder.join("many.png"), png.bytes).unwrap();
            std::fs::write(
                folder.join("many.svg"),
                super::svg(&many, feed, &mut text).unwrap(),
            )
            .unwrap();
        }

        let name = |selection: &[LayerId], file| file_name(&doc, selection, "Sale", file);
        assert_eq!(name(&[button.id], SelectionFile::Png(2)), "Button@2x.png");
        assert_eq!(name(&[button.id], SelectionFile::Svg), "Button.svg");
        assert_eq!(name(&[], SelectionFile::Png(1)), "Sale selection.png");
    }
}
