//! Export every format of a design in one go.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tandem_i18n::{tr, trf};

use crate::error::ExportError;
use crate::image_export::{ImageSettings, encode_image};
use crate::naming::{self, NameValues, Taken};
use crate::pdf::{Page, PdfSettings, pages_to_pdf};
use crate::pptx::pages_to_pptx;
use crate::psd::{LayeredImage, PsdSettings, to_psd};
use crate::raster::{Raster, check_size};
use crate::report::{Note, NoteKind, Notes, Severity};
use crate::scene::Scene;
use crate::svg::{SvgSettings, to_svg};

/// The size an artboard should be drawn at.
#[derive(Clone, Copy, Debug)]
pub struct RenderSize {
    pub scale: f32,
    pub width: u32,
    pub height: u32,
}

type Renderer<'a> = dyn Fn(RenderSize) -> Result<Raster, String> + Send + Sync + 'a;
type LayerRenderer<'a> = dyn Fn(RenderSize) -> Result<LayeredImage, String> + Send + Sync + 'a;

/// Where an artboard's pixels come from, for PNG, JPG and WebP.
#[derive(Clone)]
pub enum PixelSource<'a> {
    /// Pixels drawn earlier. Other scales are resampled from them.
    Ready(Arc<Raster>),
    /// Draws at whatever size is asked for, which keeps every scale sharp.
    Render(Arc<Renderer<'a>>),
}

/// One format of the design.
#[derive(Clone)]
pub struct Artboard<'a> {
    pub name: String,
    /// Size at 1x, in pixels.
    pub width: u32,
    pub height: u32,
    pub pixels: Option<PixelSource<'a>>,
    /// The vector description, for PDF and SVG.
    pub scene: Option<Arc<Scene>>,
    /// A description of its own for PowerPoint, which can say less than the
    /// other two; `scene` is used without it.
    pub slides: Option<Arc<Scene>>,
    /// Draws the layers one by one, for PSD.
    pub layers: Option<Arc<LayerRenderer<'a>>>,
}

impl<'a> Artboard<'a> {
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            pixels: None,
            scene: None,
            slides: None,
            layers: None,
        }
    }

    pub fn with_pixels(mut self, raster: Raster) -> Self {
        self.pixels = Some(PixelSource::Ready(Arc::new(raster)));
        self
    }

    pub fn with_renderer(
        mut self,
        render: impl Fn(RenderSize) -> Result<Raster, String> + Send + Sync + 'a,
    ) -> Self {
        self.pixels = Some(PixelSource::Render(Arc::new(render)));
        self
    }

    pub fn with_layers(
        mut self,
        render: impl Fn(RenderSize) -> Result<LayeredImage, String> + Send + Sync + 'a,
    ) -> Self {
        self.layers = Some(Arc::new(render));
        self
    }

    pub fn with_slides(mut self, scene: Scene) -> Self {
        self.slides = Some(Arc::new(scene));
        self
    }

    pub fn with_scene(mut self, scene: Scene) -> Self {
        self.scene = Some(Arc::new(scene));
        self
    }
}

/// An output size for image files.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Scale {
    /// 1.0, 2.0, 0.5, …
    Factor(f32),
    /// This many pixels wide, height following.
    Width(u32),
    /// This many pixels tall, width following.
    Height(u32),
}

impl Scale {
    pub fn size_for(self, width: u32, height: u32) -> Result<RenderSize, ExportError> {
        let scale = match self {
            Self::Factor(f) => f,
            Self::Width(w) => w as f32 / width.max(1) as f32,
            Self::Height(h) => h as f32 / height.max(1) as f32,
        };
        if !(scale.is_finite() && scale > 0.0) {
            return Err(ExportError::Invalid(
                tr("the scale must be more than zero").into(),
            ));
        }
        let round = |v: u32| (f64::from(v) * f64::from(scale)).round().max(1.0) as u32;
        let size = RenderSize {
            scale,
            width: match self {
                Self::Width(w) => w,
                _ => round(width),
            },
            height: match self {
                Self::Height(h) => h,
                _ => round(height),
            },
        };
        check_size(size.width, size.height)?;
        Ok(size)
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Output {
    Image(ImageSettings),
    Pdf(PdfSettings),
    Svg(SvgSettings),
    Psd(PsdSettings),
    /// PowerPoint, with a slide for each carousel slide of a format.
    Pptx,
}

impl Output {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Image(s) => s.format.extension(),
            Self::Pdf(_) => "pdf",
            Self::Svg(_) => "svg",
            Self::Psd(_) => "psd",
            Self::Pptx => "pptx",
        }
    }
}

/// A file type to produce for every artboard.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OutputSpec {
    pub output: Output,
    /// Sizes for image and PSD files; empty means 1x. PDF and SVG have one size.
    #[cfg_attr(feature = "serde", serde(default))]
    pub scales: Vec<Scale>,
}

impl OutputSpec {
    pub fn new(output: Output) -> Self {
        Self {
            output,
            scales: Vec::new(),
        }
    }

    pub fn image(settings: ImageSettings, scales: &[f32]) -> Self {
        Self {
            output: Output::Image(settings),
            scales: scales.iter().map(|s| Scale::Factor(*s)).collect(),
        }
    }
}

/// What to do when a file is already there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum OnExisting {
    /// Write beside it as "name 2".
    #[default]
    KeepBoth,
    Replace,
    Skip,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ExportRequest {
    /// The design's name, for `{name}`.
    pub document_name: String,
    pub outputs: Vec<OutputSpec>,
    /// See [`naming`](crate::naming).
    #[cfg_attr(feature = "serde", serde(default = "default_pattern"))]
    pub name_pattern: String,
    #[cfg_attr(feature = "serde", serde(default))]
    pub on_existing: OnExisting,
    /// Text for `{date}`; the caller chooses the form and time zone.
    #[cfg_attr(feature = "serde", serde(default))]
    pub date: String,
    /// Cuts formats that are a whole number of these wide (two or more) into
    /// that many slides of a carousel, side by side. In pixels of the design,
    /// so scales cut in the same places. Pictures become one file a slide and
    /// PDF files get one page a slide; SVG and PSD keep the whole format.
    #[cfg_attr(feature = "serde", serde(default))]
    pub slide_width: Option<u32>,
}

#[cfg(feature = "serde")]
fn default_pattern() -> String {
    naming::DEFAULT_PATTERN.into()
}

impl ExportRequest {
    pub fn new(document_name: impl Into<String>, outputs: Vec<OutputSpec>) -> Self {
        Self {
            document_name: document_name.into(),
            outputs,
            name_pattern: naming::DEFAULT_PATTERN.into(),
            on_existing: OnExisting::KeepBoth,
            date: String::new(),
            slide_width: None,
        }
    }
}

/// One file that an export will produce.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedFile {
    /// Path inside the destination folder, `/` separated.
    pub path: String,
    /// Indices into the artboard list; more than one only for a combined PDF.
    pub artboards: Vec<usize>,
    /// Index into the request's outputs.
    pub output: usize,
    /// Pixel size; for PDF and SVG the artboard's size.
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// Set when the file is one slide of a wider format.
    pub slide: Option<Slide>,
}

/// Which part of a wider picture a file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slide {
    /// Counted from zero, left to right.
    pub index: u32,
    pub count: u32,
    /// Width in pixels of the whole picture this is cut from.
    pub full_width: u32,
}

/// How many slides a format `width` pixels wide is cut into.
pub fn slide_count(width: u32, slide_width: u32) -> u32 {
    match width.checked_div(slide_width) {
        Some(count) if count >= 2 && width.is_multiple_of(slide_width) => count,
        _ => 1,
    }
}

/// The first column of a slide and the one after its last.
fn slide_edges(width: u32, index: u32, count: u32) -> (u32, u32) {
    let edge = |i: u32| (u64::from(width) * u64::from(i) / u64::from(count)) as u32;
    (edge(index), edge(index + 1))
}

/// The files a request would produce, for the export dialog. Names that clash
/// within the batch are numbered; files already on disk are not considered.
pub fn plan(
    artboards: &[Artboard<'_>],
    request: &ExportRequest,
) -> Result<Vec<PlannedFile>, ExportError> {
    plan_in(artboards, request, |_| false)
}

/// The files `export` would write into `folder`, under the names it would give
/// them. In the same order as `plan`.
pub fn plan_for(
    artboards: &[Artboard<'_>],
    request: &ExportRequest,
    folder: &Path,
) -> Result<Vec<PlannedFile>, ExportError> {
    let keep_both = request.on_existing == OnExisting::KeepBoth;
    plan_in(artboards, request, |name| {
        keep_both && folder.join(name).exists()
    })
}

fn plan_in(
    artboards: &[Artboard<'_>],
    request: &ExportRequest,
    exists: impl Fn(&str) -> bool,
) -> Result<Vec<PlannedFile>, ExportError> {
    if artboards.is_empty() {
        return Err(ExportError::Invalid(
            tr("there are no formats to export").into(),
        ));
    }
    if request.outputs.is_empty() {
        return Err(ExportError::Invalid(
            tr("choose at least one file type").into(),
        ));
    }
    let mut taken = Taken::default();
    let mut files = Vec::new();
    let mut claim = |spec: &OutputSpec, values: NameValues<'_>| -> Result<String, ExportError> {
        let stem = naming::expand(&request.name_pattern, &values)?;
        Ok(taken.claim(&stem, spec.output.extension(), &exists))
    };
    for (o, spec) in request.outputs.iter().enumerate() {
        let extension = spec.output.extension();
        let values = |format, width, height, scale, index| NameValues {
            document: &request.document_name,
            format,
            width,
            height,
            scale,
            index,
            date: &request.date,
            extension,
        };
        // The width of a format's PDF page.
        let page_width = |board: &Artboard<'_>| {
            board.width
                / request
                    .slide_width
                    .map_or(1, |s| slide_count(board.width, s))
        };
        if let Output::Pdf(PdfSettings { combine: true, .. }) = spec.output {
            let first = &artboards[0];
            let width = page_width(first);
            let path = claim(spec, values("all", width, first.height, 1.0, 1))?;
            files.push(PlannedFile {
                path,
                artboards: (0..artboards.len()).collect(),
                output: o,
                width,
                height: first.height,
                scale: 1.0,
                slide: None,
            });
            continue;
        }
        let scales: &[Scale] = match &spec.output {
            Output::Image(_) | Output::Psd(_) if !spec.scales.is_empty() => &spec.scales,
            _ => &[Scale::Factor(1.0)],
        };
        for (i, board) in artboards.iter().enumerate() {
            let count = match (&spec.output, request.slide_width) {
                (Output::Image(_), Some(slide)) => slide_count(board.width, slide),
                _ => 1,
            };
            for scale in scales {
                let size = scale.size_for(board.width, board.height)?;
                for index in 0..count {
                    let (left, mut right) = slide_edges(size.width, index, count);
                    // A PDF or PowerPoint file holds all the slides of its
                    // format, and is as wide as one.
                    if let Output::Pdf(_) | Output::Pptx = spec.output {
                        right = page_width(board);
                    }
                    let slide = (count > 1).then_some(Slide {
                        index,
                        count,
                        full_width: size.width,
                    });
                    let name = match slide {
                        Some(_) => format!("{} {}", board.name, index + 1),
                        None => board.name.clone(),
                    };
                    // A slide's name is made here, so it does not live as long
                    // as the other names.
                    let named = NameValues {
                        format: &name,
                        ..values("", right - left, size.height, size.scale, i + 1)
                    };
                    let path = claim(spec, named)?;
                    files.push(PlannedFile {
                        path,
                        artboards: vec![i],
                        output: o,
                        width: right - left,
                        height: size.height,
                        scale: size.scale,
                        slide,
                    });
                }
            }
        }
    }
    Ok(files)
}

#[derive(Debug)]
pub enum Outcome {
    Written {
        bytes: u64,
        /// Quality used, for lossy images.
        quality: Option<u8>,
    },
    /// A file was already there and the request says to leave it.
    Skipped,
    /// The export was cancelled before this file was made.
    Cancelled,
    Failed(String),
}

#[derive(Debug)]
pub struct FileResult {
    pub file: PlannedFile,
    /// Where the file is (or would have been).
    pub location: PathBuf,
    pub outcome: Outcome,
    pub notes: Vec<Note>,
}

#[derive(Debug)]
pub struct ExportReport {
    pub files: Vec<FileResult>,
}

impl ExportReport {
    pub fn written(&self) -> usize {
        self.files
            .iter()
            .filter(|f| matches!(f.outcome, Outcome::Written { .. }))
            .count()
    }

    pub fn failures(&self) -> impl Iterator<Item = &FileResult> {
        self.files
            .iter()
            .filter(|f| matches!(f.outcome, Outcome::Failed(_)))
    }

    /// Notes across all files, each listed once with the files it applies to,
    /// most serious first.
    pub fn summary(&self) -> Vec<(Note, Vec<String>)> {
        let mut out: Vec<(Note, Vec<String>)> = Vec::new();
        for file in &self.files {
            for note in &file.notes {
                match out.iter_mut().find(|(n, _)| n == note) {
                    Some((_, paths)) => paths.push(file.file.path.clone()),
                    None => out.push((note.clone(), vec![file.file.path.clone()])),
                }
            }
        }
        out.sort_by_key(|(note, _)| std::cmp::Reverse(note.severity));
        out
    }

    /// True when some file lacks something that is in the design.
    pub fn lost_anything(&self) -> bool {
        self.files
            .iter()
            .flat_map(|f| &f.notes)
            .any(|n| n.severity == Severity::Lost)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    /// Files finished, in any way.
    pub done: usize,
    pub total: usize,
}

/// Optional progress reporting and cancelling.
#[derive(Default, Clone, Copy)]
pub struct Control<'a> {
    pub cancel: Option<&'a AtomicBool>,
    pub progress: Option<&'a (dyn Fn(Progress) + Sync)>,
}

struct Made {
    bytes: Vec<u8>,
    quality: Option<u8>,
    notes: Vec<Note>,
}

fn make(
    artboards: &[Artboard<'_>],
    request: &ExportRequest,
    file: &PlannedFile,
) -> Result<Made, ExportError> {
    let board = &artboards[file.artboards[0]];
    let scene_of = |board: &Artboard<'_>| {
        board.scene.clone().ok_or_else(|| {
            ExportError::Invalid(trf!(
                "\"{name}\" has no vector description for PDF or SVG",
                name = board.name
            ))
        })
    };
    match &request.outputs[file.output].output {
        Output::Image(settings) => {
            let mut notes = Notes::default();
            // A slide is cut from the whole picture, drawn at this scale.
            let width = file.slide.map_or(file.width, |s| s.full_width);
            let raster = match &board.pixels {
                None => {
                    return Err(ExportError::Invalid(trf!(
                        "\"{name}\" has no pixels to export",
                        name = board.name
                    )));
                }
                Some(PixelSource::Render(render)) => {
                    let size = RenderSize {
                        scale: file.scale,
                        width,
                        height: file.height,
                    };
                    let raster = render(size).map_err(ExportError::Render)?;
                    // Renderers round differently; a pixel either way is left alone.
                    if raster.width().abs_diff(size.width) > 1
                        || raster.height().abs_diff(size.height) > 1
                    {
                        notes.changed(
                            NoteKind::Resolution,
                            None,
                            tr("resampled to the requested size"),
                        );
                        raster.resized(size.width, size.height)?
                    } else {
                        raster
                    }
                }
                Some(PixelSource::Ready(raster)) => {
                    if width > raster.width() + 1 || file.height > raster.height() + 1 {
                        notes.changed(
                            NoteKind::Resolution,
                            None,
                            trf!(
                                "enlarged from {width} x {height} px, so it looks softer than a fresh render",
                                width = raster.width(),
                                height = raster.height()
                            ),
                        );
                    }
                    raster.resized(width, file.height)?
                }
            };
            let raster = match file.slide {
                Some(slide) => {
                    let (left, right) = slide_edges(width, slide.index, slide.count);
                    raster.columns(left, right - left)?
                }
                None => raster,
            };
            let encoded = encode_image(&raster, settings)?;
            notes.0.extend(encoded.notes);
            notes.info(
                NoteKind::Layers,
                None,
                tr("image files are flat: layers and text can't be edited"),
            );
            Ok(Made {
                bytes: encoded.bytes,
                quality: encoded.quality,
                notes: notes.0,
            })
        }
        Output::Pdf(settings) => {
            let scenes = file
                .artboards
                .iter()
                .map(|i| scene_of(&artboards[*i]))
                .collect::<Result<Vec<_>, _>>()?;
            let mut pages = Vec::new();
            for (scene, &i) in scenes.iter().zip(&file.artboards) {
                let count = request
                    .slide_width
                    .map_or(1, |s| slide_count(artboards[i].width, s));
                let width = scene.width / count as f32;
                pages.extend((0..count).map(|slide| Page {
                    scene: scene.as_ref(),
                    left: slide as f32 * width,
                    width,
                }));
            }
            let pdf = pages_to_pdf(&pages, &request.document_name, settings)?;
            Ok(Made {
                bytes: pdf.bytes,
                quality: None,
                notes: pdf.notes,
            })
        }
        Output::Psd(settings) => {
            let render = board.layers.as_ref().ok_or_else(|| {
                ExportError::Invalid(trf!("\"{name}\" has no layers for PSD", name = board.name))
            })?;
            let size = RenderSize {
                scale: file.scale,
                width: file.width,
                height: file.height,
            };
            let image = render(size).map_err(ExportError::Render)?;
            let psd = to_psd(&image, settings)?;
            Ok(Made {
                bytes: psd.bytes,
                quality: None,
                notes: psd.notes,
            })
        }
        Output::Pptx => {
            let scene = match &board.slides {
                Some(scene) => scene.clone(),
                None => scene_of(board)?,
            };
            let count = request
                .slide_width
                .map_or(1, |s| slide_count(board.width, s));
            let width = scene.width / count as f32;
            let pages: Vec<Page<'_>> = (0..count)
                .map(|slide| Page {
                    scene: scene.as_ref(),
                    left: slide as f32 * width,
                    width,
                })
                .collect();
            let pptx = pages_to_pptx(&pages)?;
            Ok(Made {
                bytes: pptx.bytes,
                quality: None,
                notes: pptx.notes,
            })
        }
        Output::Svg(settings) => {
            let svg = to_svg(scene_of(board)?.as_ref(), settings)?;
            Ok(Made {
                bytes: svg.text.into_bytes(),
                quality: None,
                notes: svg.notes,
            })
        }
    }
}

/// Write through a temporary file so a failure never leaves half a file, or
/// destroys the one being replaced.
fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let temporary = folder.join(format!(
        ".export-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let result = std::fs::write(&temporary, bytes).and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Make and write every file, using all processor cores. A file that fails
/// does not stop the others; the report says what happened to each.
///
/// Errors are returned only when the request itself is unusable.
pub fn export(
    artboards: &[Artboard<'_>],
    request: &ExportRequest,
    folder: &Path,
    control: Control<'_>,
) -> Result<ExportReport, ExportError> {
    let files = plan_for(artboards, request, folder)?;
    let total = files.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<FileResult>>> = files.iter().map(|_| Mutex::new(None)).collect();
    // Big rasters are memory hungry, so don't run more than a few at once.
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(total)
        .min(6);

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(i) else { break };
                    let location = folder.join(&file.path);
                    let mut notes = Vec::new();
                    let outcome = if control.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                        Outcome::Cancelled
                    } else if request.on_existing == OnExisting::Skip && location.exists() {
                        Outcome::Skipped
                    } else {
                        // A panic in the caller's renderer must not take the
                        // other files down with it.
                        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            make(artboards, request, file)
                        }))
                        .unwrap_or_else(|_| {
                            Err(ExportError::Encode(tr("unexpected internal error").into()))
                        });
                        match made {
                            Ok(made) => {
                                notes = made.notes;
                                match write_file(&location, &made.bytes) {
                                    Ok(()) => Outcome::Written {
                                        bytes: made.bytes.len() as u64,
                                        quality: made.quality,
                                    },
                                    Err(e) => Outcome::Failed(ExportError::Io(e).to_string()),
                                }
                            }
                            Err(e) => Outcome::Failed(e.to_string()),
                        }
                    };
                    if let Ok(mut slot) = results[i].lock() {
                        *slot = Some(FileResult {
                            file: file.clone(),
                            location,
                            outcome,
                            notes,
                        });
                    }
                    if let Some(progress) = control.progress {
                        progress(Progress {
                            done: done.fetch_add(1, Ordering::Relaxed) + 1,
                            total,
                        });
                    }
                }
            });
        }
    });

    Ok(ExportReport {
        files: results
            .into_iter()
            .filter_map(|r| r.into_inner().ok().flatten())
            .collect(),
    })
}
