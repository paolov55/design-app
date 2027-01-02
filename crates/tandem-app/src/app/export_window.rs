//! The export window: every format in every chosen file type, in one go.

use super::dialog;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use tandem_i18n::{noop, tr, trf};

use design_export::{
    Artboard, ColorProfile, Control, ExportReport, ExportRequest, ImageFormat, ImageSettings,
    OnExisting, Outcome, Output, OutputSpec, PdfSettings, Progress, PsdSettings, Raster, Scale,
    Severity, SvgSettings, TextMode, export, human_size, naming, plan, plan_for, slide_count,
};
use eframe::egui::{self, Color32, RichText, vec2};
use tandem_core::carousel::SLIDE_WIDTH;
use tandem_core::render::render_format;
use tandem_core::{Blend, Document, FormatId, TextEngine};

use super::export_again::LastExport;
use super::export_checks;
use super::export_layers;
use super::export_presets::{self, Presets};
use super::export_scene::{SceneBuilder, made_a_picture};
use super::export_sizes::{Sizes, Wanted};
use super::export_zip::zip_files;
use super::*;
use crate::theme;

const DANGER: Color32 = theme::ERROR;

/// Choices that are remembered while the app is open.
///
/// AI clients set the same ones, and read these comments to know what they do.
/// Fields marked `serde(skip)` are not theirs to choose.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ExportOptions {
    pub(super) png: bool,
    pub(super) jpg: bool,
    pub(super) webp: bool,
    /// Pictures for print, compressed without loss.
    pub(super) tiff: bool,
    /// Pixels per inch written into TIFF files, 36 to 1200.
    pub(super) tiff_dpi: f32,
    /// A still picture in 256 colors.
    pub(super) gif: bool,
    /// Smaller than JPG and WebP, but slower to make.
    pub(super) avif: bool,
    pub(super) pdf: bool,
    pub(super) svg: bool,
    /// PowerPoint files with editable text, pictures and shapes, one a format.
    /// Canva and Google Slides open them too.
    pub(super) pptx: bool,
    /// Photoshop files with separate layers, at the chosen sizes.
    pub(super) psd: bool,
    /// Keep plain text editable in PSD files; Photoshop needs the same fonts.
    pub(super) psd_editable_text: bool,
    /// Write adjustment layers Photoshop can edit, where it has the same ones,
    /// instead of pictures of the result. Colors can differ a little.
    pub(super) psd_editable_adjustments: bool,
    /// Write layer effects as layer styles Photoshop draws, instead of making
    /// them part of the pixels.
    pub(super) psd_editable_effects: bool,
    /// Write rectangles, ellipses and paths as shape layers Photoshop can
    /// reshape, instead of pixels alone.
    pub(super) psd_editable_shapes: bool,
    /// Also write pictures at half the size (PNG, JPG, WebP, PSD).
    pub(super) half_size: bool,
    pub(super) full_size: bool,
    pub(super) double_size: bool,
    /// JPG and lossy WebP quality, 1 to 100.
    pub(super) quality: u8,
    pub(super) webp_lossless: bool,
    /// Keep each picture under `limit_kb` kilobytes.
    pub(super) limit_size: bool,
    pub(super) limit_kb: u32,
    /// Let a picture get smaller in pixels to meet the limit.
    pub(super) allow_smaller: bool,
    /// Cut a format that is two or more `slide_width` wide into that many
    /// slides of a carousel: a file a slide for pictures, a page a slide in
    /// PDF.
    pub(super) slides: bool,
    /// Width of one slide in pixels of the design, 16 to 10000.
    pub(super) slide_width: u32,
    #[serde(skip)]
    pub(super) color: ColorProfile,
    /// All formats as pages of one PDF.
    pub(super) pdf_single_file: bool,
    /// Text in the PDF as shapes rather than editable text.
    pub(super) pdf_outlines: bool,
    /// Pixels per inch of the PDF page, 36 to 1200.
    pub(super) pdf_dpi: f32,
    /// Millimetres of bleed around each PDF page, 0 to 25.
    pub(super) pdf_bleed_mm: f32,
    /// Lines that show where to cut, outside the bleed.
    pub(super) pdf_crop_marks: bool,
    /// Text in the SVG as shapes.
    pub(super) svg_outlines: bool,
    pub(super) svg_embed_fonts: bool,
    #[serde(skip)]
    pub(super) pattern: String,
    #[serde(skip)]
    pub(super) on_existing: OnExisting,
    #[serde(skip)]
    pub(super) folder: Option<PathBuf>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            png: true,
            jpg: false,
            webp: false,
            tiff: false,
            tiff_dpi: 300.0,
            gif: false,
            avif: false,
            pdf: false,
            svg: false,
            pptx: false,
            psd: false,
            psd_editable_text: false,
            psd_editable_adjustments: false,
            psd_editable_effects: false,
            psd_editable_shapes: false,
            half_size: false,
            full_size: true,
            double_size: false,
            quality: 90,
            webp_lossless: false,
            limit_size: false,
            limit_kb: 500,
            allow_smaller: false,
            slides: false,
            slide_width: 1080,
            color: ColorProfile::Srgb,
            pdf_single_file: true,
            pdf_outlines: false,
            pdf_dpi: 72.0,
            pdf_bleed_mm: 0.0,
            pdf_crop_marks: false,
            svg_outlines: false,
            svg_embed_fonts: false,
            pattern: naming::DEFAULT_PATTERN.to_string(),
            on_existing: OnExisting::KeepBoth,
            folder: None,
        }
    }
}

/// The largest picture each place takes, in thousands of bytes, as its own help
/// pages said on 2026-12-25. They do change, so the number can be typed over.
/// LinkedIn is missing because its page could not be read.
const PLATFORM_LIMITS: [(&str, u32); 6] = [
    // developers.facebook.com, Instagram "IG User Media", read 2027-01-02
    (noop("Instagram post"), 8_000),
    // docs.x.com/x-api/media/quickstart/best-practices
    (noop("X post"), 5_000),
    // facebook.com/business/ads-guide/update/image
    (noop("Facebook and Instagram ads"), 30_000),
    // help.pinterest.com/en/article/review-pin-specs
    (noop("Pinterest Pin"), 20_000),
    // support.google.com/youtube/answer/72431
    (noop("YouTube thumbnail"), 50_000),
    // support.google.com/google-ads/answer/1722096
    (noop("Google Ads display"), 150),
];

/// How a platform's limit reads in the list.
fn platform_limit(name: &str, kb: u32) -> String {
    let size = match kb {
        kb if kb >= 1000 => format!("{} MB", kb / 1000),
        kb => format!("{kb} KB"),
    };
    format!("{}: {size}", tr(name))
}

fn is_cmyk(color: &ColorProfile) -> bool {
    // The data color space sits at bytes 16 to 20 of an ICC profile.
    matches!(color, ColorProfile::Custom { icc, .. } if icc.get(16..20) == Some(b"CMYK"))
}

impl ExportOptions {
    fn images(&self) -> bool {
        self.png || self.jpg || self.webp || self.tiff || self.gif || self.avif
    }

    fn outputs(&self) -> Vec<OutputSpec> {
        let scales: Vec<f32> = [
            (self.half_size, 0.5),
            (self.full_size, 1.0),
            (self.double_size, 2.0),
        ]
        .into_iter()
        .filter_map(|(on, scale)| on.then_some(scale))
        .collect();
        let mut outputs = Vec::new();
        for (on, format) in [
            (self.png, ImageFormat::Png),
            (self.jpg, ImageFormat::Jpeg),
            (self.webp, ImageFormat::WebP),
            (self.tiff, ImageFormat::Tiff),
            (self.gif, ImageFormat::Gif),
            (self.avif, ImageFormat::Avif),
        ] {
            if on && !scales.is_empty() {
                let settings = ImageSettings {
                    format,
                    quality: self.quality,
                    lossless: self.webp_lossless,
                    color: self.color.clone(),
                    max_bytes: self.limit_size.then_some(u64::from(self.limit_kb) * 1000),
                    allow_downscale: self.allow_smaller,
                    dpi: (format == ImageFormat::Tiff).then_some(self.tiff_dpi),
                    ..ImageSettings::default()
                };
                outputs.push(OutputSpec::image(settings, &scales));
            }
        }
        let text = |outlines| {
            if outlines {
                TextMode::Outlines
            } else {
                TextMode::Editable
            }
        };
        if self.pdf {
            outputs.push(OutputSpec::new(Output::Pdf(PdfSettings {
                color: self.color.clone(),
                text: text(self.pdf_outlines),
                dpi: self.pdf_dpi,
                combine: self.pdf_single_file,
                bleed_mm: self.pdf_bleed_mm,
                crop_marks: self.pdf_crop_marks,
            })));
        }
        if self.svg {
            outputs.push(OutputSpec::new(Output::Svg(SvgSettings {
                text: text(self.svg_outlines),
                embed_fonts: self.svg_embed_fonts,
            })));
        }
        if self.pptx {
            outputs.push(OutputSpec::new(Output::Pptx));
        }
        if self.psd && !scales.is_empty() {
            outputs.push(OutputSpec {
                output: Output::Psd(PsdSettings {
                    color: self.color.clone(),
                    editable_text: self.psd_editable_text,
                    editable_adjustments: self.psd_editable_adjustments,
                    editable_effects: self.psd_editable_effects,
                    editable_shapes: self.psd_editable_shapes,
                    ..PsdSettings::default()
                }),
                scales: scales.iter().map(|s| Scale::Factor(*s)).collect(),
            });
        }
        outputs
    }

    pub(super) fn request(&self, document_name: &str) -> ExportRequest {
        let mut request = ExportRequest::new(document_name, self.outputs());
        request.name_pattern = self.pattern.clone();
        request.on_existing = self.on_existing;
        request.date = today();
        request.slide_width = self.cut_width();
        request
    }

    /// Ticks the cutting for a design with a carousel, so that its slides come
    /// out one by one without being asked for. Not when some tall format, such
    /// as one to print, would be cut along with it.
    pub(crate) fn cut_carousels(&mut self, doc: &Document) {
        let carousel = doc.formats.iter().any(|f| f.slides() > 1);
        let caught = doc
            .formats
            .iter()
            .any(|f| !f.can_hold_slides() && slide_count(f.width, SLIDE_WIDTH) > 1);
        if carousel && !caught {
            (self.slides, self.slide_width) = (true, SLIDE_WIDTH);
        }
    }

    /// The width pictures are cut at, if they are.
    pub(super) fn cut_width(&self) -> Option<u32> {
        (self.slides && (self.images() || self.pdf || self.pptx)).then_some(self.slide_width)
    }
}

/// Today's date in UTC as `2026-12-31`, for `{date}`.
fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as i64);
    // Civil calendar from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) struct Finished {
    pub(super) report: ExportReport,
    /// What PDF, SVG and PowerPoint draw differently, layer by layer.
    pub(super) changed: Vec<String>,
    pub(super) folder: PathBuf,
}

struct Job {
    done: Arc<AtomicUsize>,
    total: usize,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<Result<Finished, String>>,
}

enum Stage {
    Choosing,
    Running(Job),
    Done(Result<Finished, String>),
}

pub(super) struct ExportWindow {
    /// Formats left out this time.
    skipped: Vec<FormatId>,
    stage: Stage,
    preset: PresetRow,
    sizes: Sizes,
    /// Things to look at, and the revision, formats and slide width they were
    /// found for.
    checked: Option<(u64, Vec<FormatId>, Option<u32>)>,
    warnings: Vec<String>,
    /// The ZIP made from the finished export, or why it could not be.
    zipped: Option<Result<PathBuf, String>>,
}

/// What the preset row of the window shows.
#[derive(Default)]
struct PresetRow {
    /// The preset last picked or saved here.
    picked: Option<String>,
    /// The name typed for saving.
    name: String,
}

impl ExportWindow {
    pub fn new(doc: &Document, only: Option<FormatId>) -> Self {
        let skipped = match only {
            Some(only) => doc
                .formats
                .iter()
                .map(|f| f.id)
                .filter(|id| *id != only)
                .collect(),
            None => Vec::new(),
        };
        ExportWindow {
            skipped,
            stage: Stage::Choosing,
            preset: PresetRow::default(),
            sizes: Sizes::default(),
            checked: None,
            warnings: Vec::new(),
            zipped: None,
        }
    }
}

/// Names and sizes only, for the list of files.
fn outlines_of(doc: &Document) -> Vec<Artboard<'static>> {
    doc.formats
        .iter()
        .map(|f| Artboard::new(f.name.clone(), f.width, f.height))
        .collect()
}

/// A text engine for each file being drawn at the same time, so that formats
/// don't wait for one another.
struct Engines {
    first: Mutex<TextEngine>,
    spare: Mutex<Vec<TextEngine>>,
}

impl Engines {
    fn new(first: TextEngine) -> Self {
        Engines {
            first: Mutex::new(first),
            spare: Mutex::default(),
        }
    }

    fn with<R>(&self, draw: impl FnOnce(&mut TextEngine) -> R) -> R {
        let spare = self
            .spare
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        let mut engine = spare.unwrap_or_else(|| {
            let first = self.first.lock().unwrap_or_else(PoisonError::into_inner);
            first.fork()
        });
        let drawn = draw(&mut engine);
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        spare.push(engine);
        drawn
    }
}

/// Draws and writes everything. Runs off the interface thread.
pub(super) fn run_export(
    doc: Document,
    request: ExportRequest,
    folder: PathBuf,
    control: Control<'_>,
) -> Result<Finished, String> {
    // Its own engine, so the canvas keeps drawing while files are made.
    let mut text = TextEngine::new();
    let vector = request
        .outputs
        .iter()
        .any(|o| matches!(o.output, Output::Pdf(_) | Output::Svg(_)));
    let mut builder = SceneBuilder::default();
    let scenes: Vec<_> = doc
        .formats
        .iter()
        .map(|f| vector.then(|| builder.scene(&doc, f, &mut text)))
        .collect();
    // PowerPoint can say less, so it has scenes of its own.
    let powerpoint = request
        .outputs
        .iter()
        .any(|o| matches!(o.output, Output::Pptx));
    let mut office = SceneBuilder::for_powerpoint();
    let slides: Vec<_> = doc
        .formats
        .iter()
        .map(|f| powerpoint.then(|| office.scene(&doc, f, &mut text)))
        .collect();
    for note in office.changed {
        if !builder.changed.contains(&note) {
            builder.changed.push(note);
        }
    }
    let layers = request.outputs.iter().find_map(|o| match &o.output {
        Output::Psd(psd) => Some(psd.clone()),
        _ => None,
    });
    let layers = &layers.unwrap_or_default();
    let text = &Engines::new(text);
    let doc = &doc;
    let boards: Vec<Artboard<'_>> = doc
        .formats
        .iter()
        .zip(scenes.into_iter().zip(slides))
        .map(|(format, (scene, slides))| {
            let board = Artboard::new(format.name.clone(), format.width, format.height)
                .with_renderer(move |size| {
                    let pixels = text
                        .with(|text| render_format(doc, format.id, text, size.scale))
                        .ok_or(tr("too large to draw"))?;
                    let (w, h) = (pixels.width(), pixels.height());
                    Raster::from_premultiplied_rgba8(w, h, pixels.take()).map_err(|e| e.to_string())
                });
            let board = board.with_layers(move |size| {
                text.with(|text| export_layers::layered(doc, format, text, size.scale, layers))
            });
            let board = match slides {
                Some(slides) => board.with_slides(slides),
                None => board,
            };
            match scene {
                Some(scene) => board.with_scene(scene),
                None => board,
            }
        })
        .collect();
    let report = export(&boards, &request, &folder, control).map_err(|e| e.to_string())?;
    Ok(Finished {
        report,
        changed: builder.changed,
        folder,
    })
}

/// What an export asked for by the AI made.
pub(crate) struct Exported {
    /// Paths inside the folder.
    pub files: Vec<String>,
    /// What the files do not keep, and what could not be written.
    pub notes: Vec<String>,
}

/// Numbers an assistant sends are held to what the export window offers.
pub(crate) fn check_ai_settings(options: &ExportOptions) -> Result<(), String> {
    let within = (1..=100).contains(&options.quality)
        && (10..=100_000).contains(&options.limit_kb)
        && (36.0..=1200.0).contains(&options.pdf_dpi)
        && (36.0..=1200.0).contains(&options.tiff_dpi)
        && (0.0..=25.0).contains(&options.pdf_bleed_mm)
        && (16..=10_000).contains(&options.slide_width);
    if !within {
        return Err(tr(
            "quality is 1 to 100, limit_kb 10 to 100000, pdf_dpi and tiff_dpi 36 to 1200, \
             pdf_bleed_mm 0 to 25 and slide_width 16 to 10000.",
        )
        .into());
    }
    Ok(())
}

/// The export window's work without the window, into a folder that is new.
pub(crate) fn export_for_ai(
    doc: Document,
    name: &str,
    options: &ExportOptions,
    folder: PathBuf,
) -> Result<Exported, String> {
    check_ai_settings(options)?;
    let request = options.request(name);
    if request.outputs.is_empty() {
        return Err(tr("No file type and size is chosen.").into());
    }
    let finished = run_export(doc, request, folder, Control::default())?;
    let mut exported = Exported {
        files: Vec::new(),
        notes: Vec::new(),
    };
    for file in &finished.report.files {
        match &file.outcome {
            Outcome::Written { .. } => exported.files.push(file.file.path.clone()),
            Outcome::Failed(why) => {
                exported
                    .notes
                    .push(trf!("{path}: {why}", path = file.file.path, why))
            }
            Outcome::Skipped | Outcome::Cancelled => {}
        }
    }
    for (note, paths) in finished.report.summary() {
        let layer = note.layer.map(|l| format!("{l}: ")).unwrap_or_default();
        exported.notes.push(trf!(
            "{layer}{message} ({join})",
            layer,
            message = note.message,
            join = tandem_i18n::join(&paths)
        ));
    }
    if !finished.changed.is_empty() {
        exported.notes.push(trf!(
            "Drawn differently in PDF, SVG or PowerPoint: {join}.",
            join = tandem_i18n::join(&finished.changed)
        ));
    }
    Ok(exported)
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(
        RichText::new(tr(title))
            .font(theme::semibold(11.0))
            .color(theme::DIM),
    );
}

fn dim(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(tr(&text.into())).color(theme::DIM).size(11.0));
}

/// Picking, saving and deleting presets.
fn preset_row(
    ui: &mut egui::Ui,
    presets: &mut Presets,
    row: &mut PresetRow,
    o: &mut ExportOptions,
) {
    section(ui, "PRESET");
    let names: Vec<String> = presets.offered().map(String::from).collect();
    ui.horizontal(|ui| {
        let shown = row.picked.as_deref().unwrap_or(tr("Choose…"));
        egui::ComboBox::from_id_salt("export-preset")
            .width(220.0)
            .selected_text(tr(shown))
            .show_ui(ui, |ui| {
                for name in &names {
                    let on = row.picked.as_deref() == Some(name.as_str());
                    if ui.selectable_label(on, tr(name)).clicked()
                        && let Some(saved) = presets.options(name, o)
                    {
                        *o = saved;
                        row.picked = Some(name.clone());
                        // Only one's own presets are there to be replaced.
                        row.name = if presets.has(name) {
                            name.clone()
                        } else {
                            String::new()
                        };
                    }
                }
            });
        if let Some(picked) = row.picked.clone()
            && presets.has(&picked)
            && ui.button(tr("Delete")).clicked()
        {
            presets.remove(&picked);
            row.picked = None;
        }
    });
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut row.name)
                .id(preset_name())
                .hint_text(tr("Name these settings"))
                .desired_width(220.0),
        );
        crate::panels::field_name(ui, &field, tr("Name these settings"));
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let name = export_presets::clean(&row.name);
        let label = if presets.has(&name) {
            tr("Replace")
        } else {
            tr("Save")
        };
        let pressed = ui
            .add_enabled(!name.is_empty(), egui::Button::new(label))
            .clicked();
        if pressed || (entered && !name.is_empty()) {
            presets.save(&name, o);
            row.picked = Some(name);
        }
    });
    if let Some(problem) = &presets.problem {
        ui.label(RichText::new(problem).color(DANGER));
    }
}

fn preset_name() -> egui::Id {
    egui::Id::unique("preset-name")
}

/// The options column.
fn options(ui: &mut egui::Ui, doc: &Document, o: &mut ExportOptions, skipped: &mut Vec<FormatId>) {
    section(ui, "FORMATS");
    for format in &doc.formats {
        let mut on = !skipped.contains(&format.id);
        // The mark keeps width before height after a right-to-left name.
        let label = format!(
            "{}  \u{200E}{} × {}",
            format.name, format.width, format.height
        );
        if crate::mirror::checkbox(ui, &mut on, label).changed() {
            if on {
                skipped.retain(|id| *id != format.id);
            } else {
                skipped.push(format.id);
            }
        }
    }

    section(ui, "FILE TYPES");
    ui.horizontal_wrapped(|ui| {
        crate::mirror::checkbox(ui, &mut o.png, "PNG");
        crate::mirror::checkbox(ui, &mut o.jpg, "JPG");
        crate::mirror::checkbox(ui, &mut o.webp, tr("WebP"));
        crate::mirror::checkbox(ui, &mut o.tiff, "TIFF");
        crate::mirror::checkbox(ui, &mut o.gif, "GIF");
        crate::mirror::checkbox(ui, &mut o.avif, "AVIF");
        crate::mirror::checkbox(ui, &mut o.pdf, "PDF");
        crate::mirror::checkbox(ui, &mut o.svg, "SVG");
        crate::mirror::checkbox(ui, &mut o.psd, "PSD");
        crate::mirror::checkbox(ui, &mut o.pptx, "PowerPoint");
    });

    if o.images() || o.psd {
        section(ui, "IMAGES");
        ui.horizontal(|ui| {
            ui.label(tr("Size"));
            crate::mirror::checkbox(ui, &mut o.half_size, "0.5x");
            crate::mirror::checkbox(ui, &mut o.full_size, "1x");
            crate::mirror::checkbox(ui, &mut o.double_size, "2x");
        });
        if o.webp {
            crate::mirror::checkbox(ui, &mut o.webp_lossless, tr("Lossless WebP"));
        }
        if o.jpg || (o.webp && !o.webp_lossless) {
            ui.add(egui::Slider::new(&mut o.quality, 1..=100).text(tr("Quality")));
        }
        if o.tiff {
            ui.horizontal(|ui| {
                ui.label(tr("TIFF print resolution"));
                ui.add(
                    crate::sums::drag(&mut o.tiff_dpi)
                        .range(36.0..=1200.0)
                        .suffix(" DPI"),
                );
            });
        }
        if o.psd {
            crate::mirror::checkbox(ui, &mut o.psd_editable_text, tr("Editable text in PSD"));
            crate::mirror::checkbox(
                ui,
                &mut o.psd_editable_adjustments,
                tr("Editable adjustment layers in PSD"),
            )
            .on_hover_text(tr(
                "Photoshop computes some adjustments its own way, so colors can differ a little. \
                 Ones it doesn't have become pictures.",
            ));
            crate::mirror::checkbox(
                ui,
                &mut o.psd_editable_effects,
                tr("Editable layer effects in PSD"),
            )
            .on_hover_text(tr(
                "Shadows, glows, strokes and overlays become Photoshop layer styles. It \
                     draws them its own way, so they can look a little different.",
            ));
            crate::mirror::checkbox(ui, &mut o.psd_editable_shapes, tr("Editable shapes in PSD"))
                .on_hover_text(tr(
                    "Rectangles, ellipses and paths with a plain color become shape layers. \
                     Gradients, patterns, arrows and see-through fills stay pixels.",
                ));
        }
        // A size limit is for pictures; a PSD keeps every layer as it is.
        if o.images() {
            ui.horizontal(|ui| {
                crate::mirror::checkbox(ui, &mut o.limit_size, tr("Keep each file under"));
                ui.add_enabled(
                    o.limit_size,
                    crate::sums::drag(&mut o.limit_kb)
                        .range(10..=100_000)
                        .suffix(" KB"),
                );
            });
            let used = PLATFORM_LIMITS
                .iter()
                .find(|(_, kb)| o.limit_size && *kb == o.limit_kb);
            egui::ComboBox::from_id_salt("export-platform-limit")
                .width(220.0)
                .selected_text(match used {
                    Some((name, kb)) => platform_limit(name, *kb),
                    None => tr("Limit of a platform…").to_string(),
                })
                .show_ui(ui, |ui| {
                    for (name, kb) in PLATFORM_LIMITS {
                        let on = used.is_some_and(|(chosen, _)| *chosen == name);
                        if ui.selectable_label(on, platform_limit(name, kb)).clicked() {
                            (o.limit_size, o.limit_kb) = (true, kb);
                        }
                    }
                });
            if o.limit_size {
                crate::mirror::checkbox(
                    ui,
                    &mut o.allow_smaller,
                    tr("Make the picture smaller if needed"),
                );
            }
        }
    }

    if o.images() || o.pdf || o.pptx {
        section(ui, "CAROUSEL");
        carousel(ui, doc, o, skipped);
    }

    if o.images() || o.pdf || o.psd {
        section(ui, "COLOR PROFILE");
        let current = match &o.color {
            ColorProfile::Srgb => "sRGB",
            ColorProfile::Untagged => tr("None"),
            ColorProfile::DisplayP3 => "Display P3",
            ColorProfile::AdobeRgb => "Adobe RGB (1998)",
            ColorProfile::Custom { name, .. } => name,
        }
        .to_string();
        let mut load = false;
        egui::ComboBox::from_id_salt("export-color")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (value, label) in [
                    (ColorProfile::Srgb, "sRGB"),
                    (ColorProfile::DisplayP3, "Display P3"),
                    (ColorProfile::AdobeRgb, "Adobe RGB (1998)"),
                    (ColorProfile::Untagged, tr("None")),
                ] {
                    ui.selectable_value(&mut o.color, value, label);
                }
                load = ui.selectable_label(false, tr("ICC file…")).clicked();
            });
        if load
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(tr("ICC profiles"), &["icc", "icm"])
                .pick_file()
            && let Ok(icc) = std::fs::read(&path)
        {
            o.color = ColorProfile::Custom {
                name: files::file_name(&path),
                icc,
            };
        }
        if is_cmyk(&o.color) && (o.png || o.webp) {
            ui.label(RichText::new(tr("PNG and WebP can't store CMYK.")).color(theme::LOCAL));
        }
    }

    if o.pdf {
        section(ui, "PDF");
        crate::mirror::checkbox(
            ui,
            &mut o.pdf_single_file,
            tr("One file with a page per format"),
        );
        crate::mirror::checkbox(ui, &mut o.pdf_outlines, tr("Turn text into shapes"));
        ui.horizontal(|ui| {
            ui.label(tr("Resolution"));
            ui.add(
                crate::sums::drag(&mut o.pdf_dpi)
                    .range(36.0..=1200.0)
                    .suffix(" DPI"),
            );
        });
        ui.horizontal(|ui| {
            ui.label(tr("Bleed"));
            ui.add(
                crate::sums::drag(&mut o.pdf_bleed_mm)
                    .range(0.0..=25.0)
                    .speed(0.1)
                    .suffix(" mm"),
            );
        });
        crate::mirror::checkbox(ui, &mut o.pdf_crop_marks, tr("Crop marks"));
    }
    if o.svg {
        section(ui, "SVG");
        crate::mirror::checkbox(ui, &mut o.svg_outlines, tr("Turn text into shapes"));
        ui.add_enabled_ui(!o.svg_outlines, |ui| {
            let label = tr("Put the fonts inside the file");
            crate::mirror::checkbox(ui, &mut o.svg_embed_fonts, label);
        });
    }

    section(ui, "FILE NAMES");
    let field = ui.add(egui::TextEdit::singleline(&mut o.pattern).desired_width(f32::INFINITY));
    crate::panels::field_name(ui, &field, tr("FILE NAMES"));
    dim(
        ui,
        "{name} {format} {w} {h} {at_scale} {n} {date}, and / for folders",
    );
}

/// What to do about files that are already there.
fn if_exists(ui: &mut egui::Ui, o: &mut ExportOptions) {
    ui.horizontal(|ui| {
        ui.label(tr("If a file exists"));
        egui::ComboBox::from_id_salt("export-existing")
            .selected_text(match o.on_existing {
                OnExisting::KeepBoth => tr("Keep both"),
                OnExisting::Replace => tr("Replace it"),
                OnExisting::Skip => tr("Skip it"),
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut o.on_existing, OnExisting::KeepBoth, tr("Keep both"));
                ui.selectable_value(&mut o.on_existing, OnExisting::Replace, tr("Replace it"));
                ui.selectable_value(&mut o.on_existing, OnExisting::Skip, tr("Skip it"));
            });
    });
}

/// Where the files go, kept in sight beside the button that writes them.
fn save_to(ui: &mut egui::Ui, o: &mut ExportOptions) {
    ui.horizontal(|ui| {
        ui.label(tr("Save to"));
        if ui.button(tr("Choose folder…")).clicked()
            && let Some(folder) = pick_folder(o.folder.as_deref())
        {
            o.folder = Some(folder);
        }
        match &o.folder {
            Some(folder) => {
                let folder = folder.display().to_string();
                let text = RichText::new(&folder).color(theme::DIM).size(11.0);
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(folder);
            }
            None => dim(ui, "Asked when you export"),
        }
    });
}

/// What happens to what is already in the folder, for the file that will be
/// written as `name` where it was planned as `planned`.
fn existing_note(
    folder: &Path,
    planned: &str,
    name: &str,
    on_existing: OnExisting,
) -> Option<(&'static str, Color32)> {
    if name != planned {
        return Some((noop("new name, the old file is kept"), theme::LOCAL));
    }
    if !folder.join(name).exists() {
        return None;
    }
    match on_existing {
        OnExisting::Replace => Some((noop("replaces the old file"), DANGER)),
        OnExisting::Skip => Some((noop("already there, skipped"), theme::LOCAL)),
        OnExisting::KeepBoth => None,
    }
}

fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_title(tr("Export to"));
    match start {
        Some(start) => dialog.set_directory(start),
        None => dialog,
    }
    .pick_folder()
}

/// What each chosen type can't keep, said before exporting.
fn limits(ui: &mut egui::Ui, doc: &Document, o: &ExportOptions) {
    let mut line = |on: bool, kind: &str, text: &str| {
        if on {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tr(kind)).font(theme::semibold(11.0)));
                dim(ui, text);
            });
        }
    };
    line(
        o.png,
        "PNG",
        tr("one flat picture: no layers or editable text."),
    );
    line(
        o.jpg,
        "JPG",
        tr("one flat picture: no layers, editable text or transparency."),
    );
    line(
        o.webp,
        tr("WebP"),
        tr("one flat picture: no layers or editable text."),
    );
    line(
        o.tiff,
        "TIFF",
        tr("one flat picture: no layers or editable text."),
    );
    line(o.gif, "GIF", tr("256 colors, and no partial transparency."));
    line(
        o.avif,
        "AVIF",
        tr("slow to make, and some apps can't open it."),
    );
    line(o.pdf, "PDF", tr("layer names are not kept."));
    line(
        o.psd,
        "PSD",
        if o.psd_editable_text {
            tr("plain text stays editable if Photoshop has the fonts; styled text becomes pixels.")
        } else {
            tr("keeps layers, blend modes and masks; text and shapes become pixels.")
        },
    );
    let blended = doc.layers.iter().any(|l| l.shared.blend != Blend::Normal);
    line(
        o.svg,
        "SVG",
        match (blended, o.svg_embed_fonts || o.svg_outlines) {
            (true, true) => tr("some design apps ignore its blend modes."),
            (true, false) => {
                tr("needs your fonts installed; some design apps ignore its blend modes.")
            }
            (false, false) => tr("needs your fonts installed to show the text as designed."),
            (false, true) => tr("keeps layers, shapes and text."),
        },
    );
    line(
        o.pptx,
        "PowerPoint",
        tr(
            "text, pictures and shapes stay editable, in Canva and Google Slides too. Blending, clipping and effects can turn layers into pictures, and fonts are not put inside.",
        ),
    );
    let pictured =
        |powerpoint| (doc.formats.iter()).find_map(|f| made_a_picture(doc, f, powerpoint));
    let mut warn = |text: String| {
        ui.label(RichText::new(text).size(11.0).color(theme::LOCAL));
    };
    if (o.pdf || o.svg)
        && let Some(layer) = pictured(false)
    {
        warn(trf!(
            "In PDF and SVG, {layer} and everything under it become one picture: text there can't be edited.",
            layer
        ));
    }
    if o.pptx
        && let Some(layer) = pictured(true)
    {
        warn(trf!(
            "In PowerPoint, {layer} and everything under it become one picture: text there can't be edited.",
            layer
        ));
    }
    let in_3d = doc.layers.iter().any(|l| {
        (doc.formats.iter()).any(|f| tandem_core::threed::shows(l.props(f.id).three_d, l.kind))
    });
    if in_3d && (o.pdf || o.psd || o.svg || o.pptx) {
        dim(
            ui,
            tr("3D text and shapes go out as pictures in PSD, SVG, PDF and PowerPoint.")
                .to_string(),
        );
    }
}

/// The choice to cut wide formats into slides, and which ones that cuts.
fn carousel(ui: &mut egui::Ui, doc: &Document, o: &mut ExportOptions, skipped: &[FormatId]) {
    ui.horizontal(|ui| {
        crate::mirror::checkbox(ui, &mut o.slides, tr("Cut into carousel slides"));
        ui.add_enabled(
            o.slides,
            crate::sums::drag(&mut o.slide_width)
                .range(16..=10_000)
                .suffix(tr(" px wide")),
        );
    });
    if !o.slides {
        return;
    }
    let cuts: Vec<String> = doc
        .formats
        .iter()
        .filter(|f| !skipped.contains(&f.id))
        .filter_map(|f| {
            let count = slide_count(f.width, o.slide_width);
            (count > 1).then(|| trf!("{name}: {count} slides", name = f.name, count))
        })
        .collect();
    if cuts.is_empty() {
        dim(
            ui,
            trf!(
                "Nothing to cut: no format is {slide_width} or {slide_width2} px wide, or more.",
                slide_width = o.slide_width * 2,
                slide_width2 = o.slide_width * 3
            ),
        );
    } else {
        dim(ui, tandem_i18n::join(&cuts));
    }
    if o.pdf {
        dim(ui, "In PDF, each slide is a page.".to_string());
    }
    if o.pptx {
        dim(
            ui,
            "A PowerPoint file has all the slides of its format.".to_string(),
        );
    }
    if o.svg || o.psd {
        dim(ui, "SVG and PSD files keep the whole format.".to_string());
    }
}

/// The most warnings listed one by one.
const WARNINGS_SHOWN: usize = 4;

/// Roughly the room `warning_list` takes.
fn warning_height(warnings: &[String]) -> f32 {
    match warnings.len() {
        0 => 0.0,
        n => 30.0 + 18.0 * n.min(WARNINGS_SHOWN + 1) as f32,
    }
}

/// Things worth a second look. They never stop an export.
fn warning_list(ui: &mut egui::Ui, warnings: &[String]) {
    if warnings.is_empty() {
        return;
    }
    section(ui, "WORTH A SECOND LOOK");
    for line in warnings.iter().take(WARNINGS_SHOWN) {
        ui.label(RichText::new(line).size(11.0).color(theme::LOCAL));
    }
    if warnings.len() > WARNINGS_SHOWN {
        dim(
            ui,
            trf!(
                "and {warnings} more",
                warnings = warnings.len() - WARNINGS_SHOWN
            ),
        );
    }
}

/// What a file in the list will weigh.
fn file_size(ui: &mut egui::Ui, sizes: &Sizes, path: &str) {
    let Some(size) = sizes.of(path) else {
        if sizes.working() {
            dim(ui, tr("sizing…"));
        }
        return;
    };
    let mut text = human_size(size.bytes);
    if let Some(quality) = size.quality {
        text += &trf!(" at quality {quality}", quality);
    }
    if size.over_limit {
        ui.label(
            RichText::new(trf!("{text}, over the limit", text))
                .size(11.0)
                .color(DANGER),
        );
    } else {
        ui.label(RichText::new(text).size(11.0));
    }
}

/// The result of an export.
fn results(ui: &mut egui::Ui, finished: &Finished) {
    let report = &finished.report;
    let skipped = report
        .files
        .iter()
        .filter(|f| matches!(f.outcome, Outcome::Skipped))
        .count();
    let cancelled = report
        .files
        .iter()
        .filter(|f| matches!(f.outcome, Outcome::Cancelled))
        .count();
    let written = report.written();
    let mut headline = if written == 1 {
        tr("1 file saved").to_string()
    } else {
        trf!("{written} files saved", written)
    };
    if skipped > 0 {
        headline += &trf!(", {skipped} skipped", skipped);
    }
    if cancelled > 0 {
        headline += &trf!(", {cancelled} cancelled", cancelled);
    }
    let failed = report.failures().count();
    if failed > 0 {
        headline += &trf!(", {failed} not saved", failed);
    }
    ui.label(RichText::new(headline).font(theme::semibold(13.0)));
    dim(ui, finished.folder.display().to_string());

    egui::ScrollArea::vertical()
        .id_salt("export-results")
        .max_height((ui.ctx().content_rect().height() - 260.0).max(160.0))
        .show(ui, |ui| {
            for (why, paths) in reasons(report) {
                let path = tandem_i18n::join(&paths);
                ui.label(RichText::new(trf!("{path}: {why}", path, why)).color(DANGER));
            }
            let summary = report.summary();
            if !summary.is_empty() || !finished.changed.is_empty() {
                section(ui, "WHAT THE FILES DON'T KEEP, AND OTHER NOTES");
            }
            for (note, paths) in summary {
                let (color, word) = match note.severity {
                    Severity::Lost => (DANGER, tr("Lost")),
                    Severity::Changed => (theme::LOCAL, tr("Changed")),
                    Severity::Info => (theme::DIM, tr("Note")),
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(word).font(theme::semibold(11.0)).color(color));
                    let layer = note.layer.map(|l| format!("{l}: ")).unwrap_or_default();
                    ui.label(format!("{layer}{}", note.message));
                    let count = paths.len();
                    let files = if count == 1 {
                        tr("(1 file)").to_string()
                    } else {
                        trf!("({count} files)", count)
                    };
                    dim(ui, files)
                });
            }
            for change in &finished.changed {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(tr("Changed"))
                            .font(theme::semibold(11.0))
                            .color(theme::LOCAL),
                    );
                    ui.label(change);
                });
            }
        });
}

/// Why files failed, each reason once with the files it stopped: a full disk
/// stops them all.
fn reasons(report: &ExportReport) -> Vec<(&str, Vec<&str>)> {
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for file in report.failures() {
        if let Outcome::Failed(why) = &file.outcome {
            match reasons.iter_mut().find(|(said, _)| said == why) {
                Some((_, paths)) => paths.push(&file.file.path),
                None => reasons.push((why, vec![&file.file.path])),
            }
        }
    }
    reasons
}

/// Packs the files the export wrote into one ZIP beside them.
fn zip_of(finished: &Finished, stem: &str) -> Result<PathBuf, String> {
    let written: Vec<(&str, &Path)> = finished
        .report
        .files
        .iter()
        .filter(|f| matches!(f.outcome, Outcome::Written { .. }))
        .map(|f| (f.file.path.as_str(), f.location.as_path()))
        .collect();
    zip_files(&finished.folder, stem, &written)
}

/// Opens a folder in Explorer, Finder or the file manager.
fn show_folder(folder: &Path) {
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // Nothing useful to do if the file manager can't be started.
    let _ = std::process::Command::new(program).arg(folder).spawn();
}

impl TandemApp {
    /// Exports every format with a saved preset, straight away. The folder is
    /// asked for only if the preset has none that is still there.
    pub(super) fn export_preset(&mut self, ctx: &egui::Context, at: usize) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let Some(name) = self.export_presets.offered().nth(at).map(String::from) else {
            return;
        };
        // The ready-made presets cut as this says; saved ones keep their own.
        self.export_options.cut_carousels(&self.editor.doc);
        let Some(mut options) = self.export_presets.options(&name, &self.export_options) else {
            return;
        };
        if !options.folder.as_ref().is_some_and(|f| f.is_dir()) {
            options.folder = pick_folder(None);
        }
        let Some(folder) = options.folder.clone() else {
            return;
        };
        let request = options.request(&self.editor.stem());
        let mut window = ExportWindow::new(&self.editor.doc, None);
        window.stage = start_export(ctx, self.editor.doc.clone(), request, folder);
        window.preset.name = name.clone();
        window.preset.picked = Some(name);
        self.export_options = options;
        self.export_window = Some(window);
        self.remember_export(&[]);
    }

    /// Runs the last export once more with what the design holds now: the same
    /// choices and formats, into the same folder. Opens the window instead if
    /// nothing was exported yet, or nothing is left to export.
    pub(super) fn export_again(&mut self, ctx: &egui::Context) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        let Some(last) = &self.last_export else {
            self.open_export(None);
            return;
        };
        let mut options = last.options.clone();
        let skipped = last.skipped_in(&self.editor.doc, self.editor.path.as_deref());
        let mut doc = self.editor.doc.clone();
        doc.formats.retain(|f| !skipped.contains(&f.id));
        let request = options.request(&self.editor.stem());
        if doc.formats.is_empty() || request.outputs.is_empty() {
            self.open_export(None);
            return;
        }
        // After a restart the folder is chosen as the window chooses it.
        if options.folder.is_none() {
            let beside = self.editor.path.as_ref().and_then(|p| p.parent());
            options.folder = beside
                .map(Path::to_path_buf)
                .or_else(|| self.export_folder_before.clone());
        }
        if !options.folder.as_ref().is_some_and(|f| f.is_dir()) {
            options.folder = pick_folder(None);
        }
        let Some(folder) = options.folder.clone() else {
            return;
        };
        let mut window = ExportWindow::new(&self.editor.doc, None);
        window.skipped.clone_from(&skipped);
        window.stage = start_export(ctx, doc, request, folder);
        self.export_options = options;
        self.export_window = Some(window);
        self.remember_export(&skipped);
    }

    /// Keeps the choices just exported with, to export again and for the next
    /// run.
    fn remember_export(&mut self, skipped: &[FormatId]) {
        self.last_export = Some(LastExport::new(
            &self.export_options,
            &self.editor.doc,
            self.editor.path.as_deref(),
            skipped,
        ));
        if let Some(path) = export_presets::last_path() {
            export_presets::remember(&path, &self.export_options);
        }
    }

    pub(super) fn open_export(&mut self, only: Option<FormatId>) {
        self.canvas.finish_text_editing(&mut self.editor);
        self.editor.commit();
        if self.export_options.folder.is_none() {
            let beside = self.editor.path.as_ref().and_then(|p| p.parent());
            self.export_options.folder = beside
                .map(Path::to_path_buf)
                .or_else(|| self.export_folder_before.clone());
        }
        self.export_options.cut_carousels(&self.editor.doc);
        self.export_window = Some(ExportWindow::new(&self.editor.doc, only));
    }

    pub(super) fn export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut window) = self.export_window.take() else {
            return;
        };
        window.stage = match window.stage {
            Stage::Running(job) if job.thread.is_finished() => Stage::Done(
                job.thread
                    .join()
                    .unwrap_or_else(|_| Err(tr("The export stopped unexpectedly.").into())),
            ),
            stage => stage,
        };

        let mut close = false;
        let mut start = false;
        let mut back = false;
        let stem = self.editor.stem();
        let doc = &self.editor.doc;
        let revision = self.editor.revision;
        let cut = self.export_options.cut_width();
        let checked = Some((revision, window.skipped.clone(), cut));
        if window.checked != checked {
            window.warnings = export_checks::warnings(
                &self.editor.doc,
                &window.skipped,
                cut,
                &mut self.editor.text,
            );
            window.checked = checked;
        }
        let chosen = &mut self.export_options;
        let presets = &mut self.export_presets;
        let naming = ctx.memory(|m| m.has_focus(preset_name()));
        let enter = super::default_button::entered(ctx, "export") && !naming;
        let modal = dialog::modal("export").show(ctx, |ui| {
            dialog::title(ui, tr("Export"));
            match &window.stage {
                Stage::Choosing => {
                    ui.set_width(760.0);
                    let height = (ctx.content_rect().height() - 230.0).max(200.0);
                    let mut count = 0;
                    let mut problem = None;
                    ui.horizontal_top(|ui| {
                        // Without this the line between the columns takes the
                        // whole screen and pushes the buttons out of sight.
                        ui.set_max_height(height);
                        crate::mirror::vertical(ui, |ui| {
                            ui.set_width(380.0);
                            egui::ScrollArea::vertical()
                                .id_salt("export-options")
                                .max_height(height)
                                .show(ui, |ui| {
                                    preset_row(ui, presets, &mut window.preset, chosen);
                                    options(ui, doc, chosen, &mut window.skipped);
                                });
                        });
                        ui.separator();
                        crate::mirror::vertical(ui, |ui| {
                            ui.set_width(ui.available_width());
                            // Scrolls rather than push the dialog off a small screen.
                            egui::ScrollArea::vertical()
                                .id_salt("export-plan")
                                .max_height(height)
                                .show(ui, |ui| {
                                    let mut chosen_doc = doc.clone();
                                    chosen_doc
                                        .formats
                                        .retain(|f| !window.skipped.contains(&f.id));
                                    let request = chosen.request(&stem);
                                    let files = if chosen_doc.formats.is_empty() {
                                        Err(tr("Choose at least one format.").to_string())
                                    } else if request.outputs.is_empty() {
                                        Err(tr("Choose a file type and a size.").to_string())
                                    } else {
                                        plan(&outlines_of(&chosen_doc), &request)
                                            .map_err(|e| e.to_string())
                                    };
                                    match files {
                                        Ok(files) => {
                                            count = files.len();
                                            // Neither changes what is in the files.
                                            let mut options = chosen.clone();
                                            options.folder = None;
                                            options.on_existing = OnExisting::default();
                                            let wanted = Wanted {
                                                options,
                                                skipped: window.skipped.clone(),
                                                revision,
                                            };
                                            window.sizes.update(ctx, wanted, || {
                                                let mut request = request.clone();
                                                request.on_existing = OnExisting::KeepBoth;
                                                (chosen_doc.clone(), request)
                                            });
                                            // The names as they will be, past what is there.
                                            let names = chosen.folder.as_ref().and_then(|folder| {
                                                plan_for(
                                                    &outlines_of(&chosen_doc),
                                                    &request,
                                                    folder,
                                                )
                                                .ok()
                                            });
                                            let total = match window.sizes.total(count) {
                                                Some(bytes) => format!(", {}", human_size(bytes)),
                                                None => String::new(),
                                            };
                                            warning_list(ui, &window.warnings);
                                            section(
                                                ui,
                                                &trf!("FILES ({count}{total})", count, total),
                                            );
                                            // The list gives way to what is said below it,
                                            // which grows with the file types chosen.
                                            let below_id = egui::Id::unique("export-below-files");
                                            let below: f32 =
                                                ui.data(|d| d.get_temp(below_id)).unwrap_or(80.0);
                                            let list = height
                                                - below
                                                - 40.0
                                                - warning_height(&window.warnings);
                                            egui::ScrollArea::vertical()
                                                .id_salt("export-files")
                                                .max_height(list.max(90.0))
                                                .show(ui, |ui| {
                                                    for (at, file) in files.iter().enumerate() {
                                                        let name = (names.as_ref())
                                                            .and_then(|n| n.get(at))
                                                            .map_or(&file.path, |n| &n.path);
                                                        ui.horizontal_wrapped(|ui| {
                                                            ui.label(name);
                                                            dim(
                                                                ui,
                                                                format!(
                                                                    "{} × {}",
                                                                    file.width, file.height
                                                                ),
                                                            );
                                                            file_size(
                                                                ui,
                                                                &window.sizes,
                                                                &file.path,
                                                            );
                                                            let note = chosen
                                                                .folder
                                                                .as_ref()
                                                                .and_then(|folder| {
                                                                    existing_note(
                                                                        folder,
                                                                        &file.path,
                                                                        name,
                                                                        chosen.on_existing,
                                                                    )
                                                                });
                                                            if let Some((note, color)) = note {
                                                                ui.label(
                                                                    RichText::new(tr(note))
                                                                        .size(11.0)
                                                                        .color(color),
                                                                );
                                                            }
                                                        });
                                                    }
                                                });
                                            let top = ui.cursor().top();
                                            section(ui, "WHAT WON'T BE KEPT");
                                            limits(ui, doc, chosen);
                                            let used = ui.cursor().top() - top;
                                            if (used - below).abs() > 0.5 {
                                                ui.data_mut(|d| d.insert_temp(below_id, used));
                                                ui.ctx().request_repaint();
                                            }
                                        }
                                        Err(why) => problem = Some(why),
                                    }
                                });
                        });
                    });
                    if let Some(why) = problem {
                        ui.label(RichText::new(why).color(theme::LOCAL));
                    }
                    ui.add_space(8.0);
                    save_to(ui, chosen);
                    ui.horizontal(|ui| {
                        let label = if count == 1 {
                            tr("Export 1 file").to_string()
                        } else {
                            trf!("Export {count} files", count)
                        };
                        let button = dialog::primary(label).min_size(vec2(140.0, 32.0));
                        start = ui.add_enabled(count > 0, button).clicked() || (enter && count > 0);
                        close = ui.add(dialog::secondary(tr("Cancel"))).clicked();
                        ui.add_space(16.0);
                        if_exists(ui, chosen);
                    });
                }
                Stage::Running(job) => {
                    ui.set_width(420.0);
                    let done = job.done.load(Ordering::Relaxed);
                    ui.add(
                        egui::ProgressBar::new(done as f32 / job.total.max(1) as f32).text(trf!(
                            "{done} of {total}",
                            done,
                            total = job.total
                        )),
                    );
                    let stopping = job.cancel.load(Ordering::Relaxed);
                    let label = if stopping {
                        tr("Stopping…")
                    } else {
                        tr("Cancel")
                    };
                    if ui
                        .add_enabled(!stopping, dialog::secondary(label))
                        .clicked()
                    {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                Stage::Done(finished) => {
                    ui.set_width(560.0);
                    match finished {
                        Ok(finished) => {
                            results(ui, finished);
                            warning_list(ui, &window.warnings);
                        }
                        Err(why) => {
                            ui.label(RichText::new(why).color(DANGER));
                        }
                    }
                    match &window.zipped {
                        Some(Ok(path)) => {
                            let name = path.file_name().unwrap_or_default();
                            dim(
                                ui,
                                trf!(
                                    "Packed into {to_string_lossy}",
                                    to_string_lossy = name.to_string_lossy()
                                ),
                            );
                        }
                        Some(Err(why)) => {
                            let why = trf!("The ZIP could not be made: {why}", why);
                            ui.label(RichText::new(why).color(DANGER));
                        }
                        None => {}
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        close = ui.add(dialog::primary(tr("Done"))).clicked() || enter;
                        let short = finished
                            .as_ref()
                            .map_or(true, |f| f.report.written() < f.report.files.len());
                        if short {
                            back = ui.add(dialog::secondary(tr("Back to export"))).clicked();
                        }
                        if let Ok(finished) = finished {
                            if ui.add(dialog::secondary(tr("Show folder"))).clicked() {
                                show_folder(&finished.folder);
                            }
                            let made = matches!(window.zipped, Some(Ok(_)));
                            if finished.report.written() > 1
                                && ui
                                    .add_enabled(!made, dialog::secondary(tr("Save as ZIP")))
                                    .clicked()
                            {
                                window.zipped = Some(zip_of(finished, &stem));
                            }
                        }
                    });
                }
            }
        });
        // A running export is left to finish; its own button stops it.
        if modal.should_close() && !matches!(window.stage, Stage::Running(_)) {
            close = true;
        }

        if back {
            window.stage = Stage::Choosing;
            window.zipped = None;
        }
        if start {
            if self.export_options.folder.is_none() {
                self.export_options.folder = pick_folder(None);
            }
            if let Some(folder) = self.export_options.folder.clone() {
                let mut doc = self.editor.doc.clone();
                doc.formats.retain(|f| !window.skipped.contains(&f.id));
                window.stage = start_export(ctx, doc, self.export_options.request(&stem), folder);
                self.remember_export(&window.skipped);
            }
        }
        if !close {
            self.export_window = Some(window);
        }
    }
}

fn start_export(
    ctx: &egui::Context,
    doc: Document,
    request: ExportRequest,
    folder: PathBuf,
) -> Stage {
    let total = plan(&outlines_of(&doc), &request).map_or(0, |files| files.len());
    let done = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    let thread = std::thread::Builder::new().name("export".into()).spawn({
        let (ctx, done, cancel) = (ctx.clone(), done.clone(), cancel.clone());
        move || {
            let progress = |p: Progress| {
                done.store(p.done, Ordering::Relaxed);
                ctx.request_repaint();
            };
            let control = Control {
                cancel: Some(&cancel),
                progress: Some(&progress),
            };
            let finished = run_export(doc, request, folder, control);
            ctx.request_repaint();
            finished
        }
    });
    match thread {
        Ok(thread) => Stage::Running(Job {
            done,
            total,
            cancel,
            thread,
        }),
        Err(e) => Stage::Done(Err(trf!("Could not start the export: {e}", e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn the_slides_of_a_carousel_are_written_in_order() {
        let mut doc = Document::new_social();
        let feed = doc.formats[0].id;
        doc.add_slide(feed, tandem_core::Scope::All, None).unwrap();
        doc.add_slide(feed, tandem_core::Scope::All, None).unwrap();
        let mut options = ExportOptions::default();
        options.cut_carousels(&doc);
        assert!(options.slides);
        let folder = std::env::temp_dir().join(format!("tandem-slides-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let finished = run_export(
            doc.clone(),
            options.request("Post"),
            folder.clone(),
            Control::default(),
        )
        .unwrap();
        let names: Vec<String> = (finished.report.files.iter())
            .map(|f| f.file.path.clone())
            .collect();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(names.len(), 6, "{names:?}");
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(
            names.iter().filter(|n| n.contains("Feed")).count(),
            3,
            "{names:?}"
        );
        // Listing the folder by name gives the slides in their order.
        for format in ["Feed", "Story"] {
            let of = |list: &[String]| -> Vec<String> {
                list.iter()
                    .filter(|n| n.contains(format))
                    .cloned()
                    .collect()
            };
            assert_eq!(of(&names), of(&sorted));
        }

        // A tall format to print would be cut too, so nothing is ticked.
        doc.add_format("Poster", 2160, 3000);
        let mut options = ExportOptions::default();
        options.cut_carousels(&doc);
        assert!(!options.slides);
    }

    #[test]
    fn every_file_type_of_the_sample_is_written() {
        let folder = std::env::temp_dir().join(format!("tandem-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let options = ExportOptions {
            jpg: true,
            webp: true,
            pdf: true,
            svg: true,
            psd: true,
            pptx: true,
            tiff: true,
            gif: true,
            avif: true,
            pdf_bleed_mm: 3.0,
            pdf_crop_marks: true,
            double_size: true,
            ..ExportOptions::default()
        };
        let doc = sample::document();
        let formats = doc.formats.len();
        let finished = run_export(
            doc,
            options.request("Sample"),
            folder.clone(),
            Control::default(),
        )
        .unwrap();
        // Six image types and PSD at two sizes, one SVG and one PowerPoint file
        // per format, and one PDF.
        assert_eq!(finished.report.written(), formats * 16 + 1);
        assert!(!finished.report.lost_anything());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_psd_keeps_adjustment_layers_editable_when_asked() {
        use tandem_core::command::{Command, Target};
        use tandem_core::raster_tools::{Adjustment, Op, Step};
        use tandem_core::{LayerKind, Props, Rect, Scope};

        let mut doc = sample::document();
        let format = doc.formats[0].id;
        doc.formats.truncate(1);
        let id = doc.add_layer(
            LayerKind::Adjustment,
            format,
            Rect::new(0.0, 0.0, 1080.0, 1350.0),
            Props::default(),
        );
        let step = Box::new(Step::new(Op::Adjust(Adjustment::Invert)));
        let target = Target {
            format,
            scope: Scope::All,
        };
        Command::AddEdit { id, step }
            .apply(&mut doc, target)
            .unwrap();

        for editable in [false, true] {
            let folder = std::env::temp_dir().join(format!(
                "tandem-export-adjustments-{editable}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&folder);
            let options = ExportOptions {
                png: false,
                psd: true,
                psd_editable_adjustments: editable,
                ..ExportOptions::default()
            };
            run_export(
                doc.clone(),
                options.request("Sample"),
                folder.clone(),
                Control::default(),
            )
            .unwrap();
            let file = std::fs::read_dir(&folder).unwrap().next().unwrap();
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            let invert = bytes.windows(8).any(|w| w == b"8BIMnvrt");
            assert_eq!(invert, editable);
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn dates_are_calendar_dates() {
        let today = today();
        assert_eq!(today.len(), 10);
        assert!(today.as_str() > "2025-01-01", "{today}");
    }

    #[test]
    fn platform_limits_fit_what_the_field_takes() {
        for (name, kb) in PLATFORM_LIMITS {
            assert!((10..=100_000).contains(&kb), "{name}");
        }
        assert_eq!(platform_limit("X post", 5_000), "X post: 5 MB");
        assert_eq!(
            platform_limit("Google Ads display", 150),
            "Google Ads display: 150 KB"
        );
    }
}
