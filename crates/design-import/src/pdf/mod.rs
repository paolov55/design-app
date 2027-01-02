//! PDF, and Illustrator files saved with PDF content.
//!
//! Each page (an Illustrator artboard) becomes an artboard. Illustrator and
//! other layers (PDF "optional content") become named groups. One PDF unit is
//! one pixel, as in Illustrator.

mod device;
mod layers;
mod paint;
mod probe;
mod text;
mod widgets;

use hayro_interpret::hayro_syntax::object::{Dict, Name, Object};
use hayro_interpret::hayro_syntax::page::Page;
use hayro_interpret::hayro_syntax::{LoadPdfError, Pdf};
use hayro_interpret::kurbo::{Affine, Rect as KRect};
use hayro_interpret::util::TransformExt;
use hayro_interpret::{
    Context, InterpreterCache, InterpreterSettings, InterpreterWarning, RenderContent,
    interpret_page,
};
use tandem_i18n::{tr, trf};

use std::sync::{Arc, Mutex};

use crate::error::{ImportError, Result};
use crate::report::Report;
use crate::types::{
    Artboard, BlendMode, Group, ImportedDocument, Layer, LayerKind, Rect, SourceFormat, Transform,
};
use crate::{ImportOptions, types};

/// Space between pages placed side by side.
const PAGE_GAP: f64 = 100.0;
const MAX_PAGES: usize = 100;
/// Pages become formats of one design, and every format keeps its own place for
/// every layer. Pages are left out once layers times pages passes this, before
/// the design takes gigabytes and minutes to open.
const MAX_PLACES: usize = 150_000;
/// Deeply nested forms recurse, so the work runs on a thread with room.
const STACK: usize = 32 << 20;

pub(crate) fn import(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, || read(data, options))?
            .join()
            // A damaged file must not take the program down with it.
            .unwrap_or_else(|_| {
                Err(ImportError::Malformed(
                    tr("the PDF could not be read").into(),
                ))
            })
    })
}

fn load(data: Vec<u8>) -> Result<Pdf> {
    Pdf::new(data).map_err(|error| match error {
        LoadPdfError::Decryption(_) => {
            ImportError::Unsupported(tr("the file is protected by a password").into())
        }
        LoadPdfError::Invalid => ImportError::Malformed(tr("this is not a readable PDF").into()),
    })
}

/// The size of a picture far larger than any that is imported, if the file
/// claims to hold one.
fn oversized_picture(pdf: &Pdf, max_pixels: u64) -> Option<(u64, u64)> {
    let most = max_pixels.saturating_mul(4);
    pdf.objects().into_iter().find_map(|object| {
        let Object::Stream(stream) = object else {
            return None;
        };
        let dict = stream.dict();
        if dict.get::<Name<'_>>(&b"Subtype"[..])?.as_ref() != b"Image" {
            return None;
        }
        let side = |long: &[u8], short: &[u8]| {
            let side = dict.get::<f64>(long).or_else(|| dict.get::<f64>(short))?;
            Some(side.abs() as u64)
        };
        let (width, height) = (side(b"Width", b"W")?, side(b"Height", b"H")?);
        (width.saturating_mul(height) > most).then_some((width, height))
    })
}

fn leaves(layers: &[Layer]) -> usize {
    layers
        .iter()
        .map(|layer| match &layer.kind {
            LayerKind::Group(group) => leaves(&group.children),
            _ => 1,
        })
        .sum()
}

fn read(data: &[u8], options: &ImportOptions) -> Result<ImportedDocument> {
    let mut pdf = load(data.to_vec())?;
    let mut report = Report::default();

    // Hidden layers are not drawn at all, so turn them on to read them and mark
    // them as hidden afterwards.
    let hidden = layers::hidden(&pdf);
    if !hidden.is_empty() {
        match layers::reveal(data, &pdf) {
            Some(shown) => pdf = shown,
            None => report.dropped(
                "pdf.hidden-layers",
                None,
                trf!(
                    "Hidden layers were not imported: {names}.",
                    names = hidden.join(", ")
                ),
            ),
        }
    }

    // The reader makes room for a picture and its mask by the size they say
    // they are, before anything can look at them.
    if let Some((width, height)) = oversized_picture(&pdf, options.max_pixels) {
        return Err(ImportError::TooLarge(trf!(
            "{width} × {height} pixels",
            width,
            height
        )));
    }

    let pages: Vec<&Page<'_>> = pdf.pages().iter().take(MAX_PAGES).collect();
    if pages.is_empty() {
        return Err(ImportError::Malformed(tr("the file has no pages").into()));
    }
    if pdf.pages().len() > MAX_PAGES {
        report.dropped(
            "pdf.pages",
            None,
            trf!(
                "Only the first {count} pages were imported.",
                count = MAX_PAGES
            ),
        );
    }
    let format = if is_illustrator(&pdf) {
        SourceFormat::Ai
    } else {
        SourceFormat::Pdf
    };

    let font_problems = Arc::new(Mutex::new((false, false)));
    let seen = font_problems.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            if let Ok(mut seen) = seen.lock() {
                match warning {
                    InterpreterWarning::UnsupportedFont => seen.0 = true,
                    InterpreterWarning::ImageDecodeFailure => seen.1 = true,
                    _ => {}
                }
            }
        }),
        // Comments are not part of the artwork. Form fields are drawn below.
        render_content: RenderContent::PAGE,
        ..InterpreterSettings::default()
    };

    let mut shared = device::Shared::new(options, &hidden);
    shared.faces.names = probe::names(data, &pdf, pages.len());
    let mut boards = Vec::new();
    let (mut x, mut height) = (0.0, 0.0f64);
    let mut total = 0;
    for (number, page) in pages.iter().enumerate() {
        let (w, h) = page.render_dimensions();
        let (w, h) = (f64::from(w), f64::from(h));
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(ImportError::Malformed(tr("a page has no size").into()));
        }
        let place = Affine::translate((x, 0.0)) * page.initial_transform(true).to_kurbo();
        let area = KRect::new(x, 0.0, x + w, h);
        let cache = InterpreterCache::new();
        let mut context = Context::new(place, area, &cache, page.xref(), settings.clone());
        let mut builder = device::Builder::new(&mut shared, &mut report, area);
        interpret_page(page, &mut context, &mut builder);
        let missed = widgets::draw(page, place, area, &cache, &settings, &mut builder);
        let layers = builder.finish();
        if missed {
            report.dropped(
                "pdf.fields",
                None,
                tr("Some form fields could not be drawn."),
            );
        }
        total += leaves(&layers);
        if !boards.is_empty() && total.saturating_mul(boards.len() + 1) > MAX_PLACES {
            report.dropped(
                "pdf.pages",
                None,
                trf!(
                    "Only the first {count} pages were imported.",
                    count = boards.len()
                ),
            );
            break;
        }
        boards.push((
            trf!("Page {number}", number = number + 1),
            Rect::new(x, 0.0, w, h),
            layers,
        ));
        x += w + PAGE_GAP;
        height = height.max(h);
        if has_comments(page) {
            report.dropped("pdf.annotations", None, tr("Comments were not imported."));
        }
    }

    if shared.placeholder {
        return Err(ImportError::Unsupported(
            tr(
                "this Illustrator file was saved without PDF content. Save it again in \
                 Illustrator with \"Create PDF Compatible File\" turned on",
            )
            .into(),
        ));
    }
    if let Ok(problems) = font_problems.lock() {
        if problems.0 {
            report.dropped(
                "pdf.font",
                None,
                tr("Some text uses a font that could not be read and is missing."),
            );
        }
        if problems.1 {
            report.dropped("pdf.image-data", None, tr("Some images could not be read."));
        }
    }

    let width = x - PAGE_GAP;
    let layers = if boards.len() == 1 {
        boards.pop().map(|b| b.2).unwrap_or_default()
    } else {
        boards
            .into_iter()
            .map(|(name, rect, children)| Layer {
                id: shared.next_id(),
                name,
                visible: true,
                opacity: 1.0,
                blend_mode: BlendMode::Normal,
                locked: false,
                clipped: false,
                transform: Transform::IDENTITY,
                bounds: Some(rect),
                mask: None,
                soft_mask: None,
                blur: 0.0,
                clip: None,
                preview: None,
                style: None,
                kind: LayerKind::Group(Group {
                    children,
                    artboard: Some(Artboard {
                        rect,
                        background: None,
                    }),
                    pass_through: false,
                    solid: false,
                }),
            })
            .collect()
    };

    Ok(types::ImportedDocument {
        format,
        width,
        height,
        dpi: Some(72.0),
        layers,
        composite: None,
        guides: Vec::new(),
        warnings: report.finish(),
    })
}

fn is_illustrator(pdf: &Pdf) -> bool {
    let creator = pdf.metadata().creator.as_deref().unwrap_or_default();
    let text = layers::text_string(creator);
    text.contains("Adobe Illustrator")
        || pdf.pages().iter().take(1).any(|page| {
            page.raw()
                .get::<Dict<'_>>(&b"PieceInfo"[..])
                .is_some_and(|info| info.contains_key(&b"Illustrator"[..]))
        })
}

fn has_comments(page: &Page<'_>) -> bool {
    use hayro_interpret::hayro_syntax::object::{Array, Name};
    page.raw()
        .get::<Array<'_>>(&b"Annots"[..])
        .is_some_and(|list| {
            list.iter::<Dict<'_>>().any(|annotation| {
                annotation
                    .get::<Name<'_>>(&b"Subtype"[..])
                    .is_some_and(|kind| !matches!(kind.as_ref(), b"Link" | b"Widget"))
            })
        })
}
