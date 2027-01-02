mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::*;
use design_export::naming::{self, NameValues};
use design_export::*;

fn boards<'a>() -> Vec<Artboard<'a>> {
    [("Feed", 108, 135), ("Story", 108, 192)]
        .into_iter()
        .map(|(name, w, h)| {
            Artboard::new(name, w, h)
                .with_renderer(|s| Ok(solid(s.width, s.height, [10, 20, 30, 255])))
                .with_scene(scene())
        })
        .collect()
}

fn values<'a>(document: &'a str, format: &'a str) -> NameValues<'a> {
    NameValues {
        document,
        format,
        width: 1080,
        height: 1920,
        scale: 2.0,
        index: 3,
        date: "2026-12-23",
        extension: "png",
    }
}

#[test]
fn name_patterns_expand_and_stay_safe() {
    let v = values("Summer: Sale?", "Story / Reel");
    assert_eq!(
        naming::expand(
            "{type}/{date}_{name:slug}_{format:upper}_{w}x{h}{at_scale}_{n:03}",
            &v
        )
        .unwrap(),
        "png/2026-12-23_summer-sale_STORY - REEL_1080x1920@2x_003"
    );
    // Dot folders are dropped, so a pattern can not leave the chosen folder.
    assert_eq!(naming::expand("../../{name}", &v).unwrap(), "Summer- Sale-");
    assert_eq!(
        naming::expand("{name}", &values("con", "")).unwrap(),
        "_con"
    );
    assert_eq!(
        naming::expand("{name}", &values("..", "")).unwrap(),
        "Untitled"
    );
    assert!(naming::expand(&"é".repeat(300), &v).unwrap().len() <= 180);
    assert!(naming::expand("{nope}", &v).is_err());
    assert!(naming::expand("{name", &v).is_err());
}

#[test]
fn plan_lists_every_format_size_and_type() {
    let request = ExportRequest::new(
        "Ad",
        vec![
            OutputSpec::image(ImageSettings::png(), &[1.0, 2.0]),
            OutputSpec::new(Output::Pdf(PdfSettings {
                combine: true,
                ..Default::default()
            })),
            OutputSpec {
                output: Output::Image(ImageSettings::jpeg(80)),
                scales: vec![Scale::Width(540)],
            },
        ],
    );
    let files = plan(&boards(), &request).unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Ad-Feed.png",
            "Ad-Feed@2x.png",
            "Ad-Story.png",
            "Ad-Story@2x.png",
            "Ad-all.pdf",
            "Ad-Feed@5x.jpg",
            "Ad-Story@5x.jpg"
        ]
    );
    assert_eq!((files[5].width, files[5].height), (540, 675));
}

#[test]
fn clashing_names_are_numbered_ignoring_case() {
    let mut boards = boards();
    boards[1].name = "FEED".into();
    let request = ExportRequest::new(
        "Ad",
        vec![OutputSpec::new(Output::Image(ImageSettings::png()))],
    );
    let files = plan(&boards, &request).unwrap();
    assert_eq!(files[1].path, "Ad-FEED (2).png");
}

#[test]
fn exports_everything_and_respects_existing_files() {
    let dir = temp_dir("existing");
    let mut request = ExportRequest::new(
        "Ad",
        vec![
            OutputSpec::image(ImageSettings::png(), &[1.0]),
            OutputSpec::new(Output::Svg(SvgSettings::default())),
            OutputSpec::new(Output::Pdf(PdfSettings::default())),
        ],
    );
    let calls = AtomicUsize::new(0);
    let progress = |p: Progress| {
        assert!(p.done <= p.total);
        calls.fetch_add(1, Ordering::Relaxed);
    };
    let control = Control {
        cancel: None,
        progress: Some(&progress),
    };
    let first = export(&boards(), &request, &dir, control).unwrap();
    assert_eq!((first.written(), calls.load(Ordering::Relaxed)), (6, 6));

    // The names shown beforehand are the ones written.
    let shown = plan_for(&boards(), &request, &dir).unwrap();
    let second = export(&boards(), &request, &dir, Control::default()).unwrap();
    assert_eq!(second.files[0].file.path, "Ad-Feed (2).png");
    assert!(
        shown
            .iter()
            .zip(&second.files)
            .all(|(planned, made)| *planned == made.file)
    );

    request.on_existing = OnExisting::Skip;
    let third = export(&boards(), &request, &dir, Control::default()).unwrap();
    assert_eq!(third.written(), 0);
    assert!(
        third
            .files
            .iter()
            .all(|f| matches!(f.outcome, Outcome::Skipped))
    );

    request.on_existing = OnExisting::Replace;
    std::fs::write(dir.join("Ad-Feed.png"), b"old").unwrap();
    let fourth = export(&boards(), &request, &dir, Control::default()).unwrap();
    assert_eq!(fourth.written(), 6);
    assert!(
        std::fs::read(dir.join("Ad-Feed.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        })
        .count();
    assert_eq!(leftovers, 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_failing_format_does_not_stop_the_rest() {
    let dir = temp_dir("failing");
    let mut boards = boards();
    boards[0].pixels = Some(PixelSource::Render(std::sync::Arc::new(|_| {
        panic!("renderer bug")
    })));
    boards.push(Artboard::new("Empty", 10, 10));
    let request = ExportRequest::new(
        "Ad",
        vec![OutputSpec::new(Output::Image(ImageSettings::png()))],
    );
    let report = export(&boards, &request, &dir, Control::default()).unwrap();
    assert_eq!(report.written(), 1);
    assert_eq!(report.failures().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cancel_writes_nothing() {
    let dir = temp_dir("cancel");
    let cancel = AtomicBool::new(true);
    let request = ExportRequest::new(
        "Ad",
        vec![OutputSpec::new(Output::Image(ImageSettings::png()))],
    );
    let report = export(
        &boards(),
        &request,
        &dir,
        Control {
            cancel: Some(&cancel),
            progress: None,
        },
    )
    .unwrap();
    assert!(
        report
            .files
            .iter()
            .all(|f| matches!(f.outcome, Outcome::Cancelled))
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn enlarging_ready_pixels_is_reported() {
    let dir = temp_dir("upscale");
    let boards = vec![Artboard::new("Feed", 20, 20).with_pixels(solid(20, 20, [1, 1, 1, 255]))];
    let request = ExportRequest::new("Ad", vec![OutputSpec::image(ImageSettings::png(), &[3.0])]);
    let report = export(&boards, &request, &dir, Control::default()).unwrap();
    assert!(
        report.files[0]
            .notes
            .iter()
            .any(|n| n.kind == NoteKind::Resolution)
    );
    assert!(!report.lost_anything());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_request_can_arrive_as_json() {
    let json = r#"{
        "document_name": "Ad",
        "outputs": [
            {"output": {"Image": {"format": "Jpeg", "quality": 80, "max_bytes": 100000}}, "scales": [{"Factor": 2.0}]},
            {"output": {"Pdf": {"combine": true}}},
            {"output": {"Svg": {"embed_fonts": true}}}
        ]
    }"#;
    let request: ExportRequest = serde_json::from_str(json).unwrap();
    assert_eq!(request.name_pattern, naming::DEFAULT_PATTERN);
    assert_eq!(plan(&boards(), &request).unwrap().len(), 5);
}

#[test]
fn a_wide_format_is_cut_into_slides() {
    assert_eq!(slide_count(3240, 1080), 3);
    assert_eq!(slide_count(1080, 1080), 1);
    assert_eq!(slide_count(1920, 1080), 1);
    assert_eq!(slide_count(1080, 0), 1);

    // Each third of the picture is a different color.
    let wide = Artboard::new("Carousel", 300, 100).with_renderer(|s| {
        let data = (0..s.width * s.height)
            .flat_map(|i| {
                let third = (i % s.width) * 3 / s.width;
                [third as u8 * 100, 0, 0, 255]
            })
            .collect();
        Raster::from_rgba8(s.width, s.height, data).map_err(|e| e.to_string())
    });
    let boards = [wide.with_scene(scene()), boards().remove(0)];
    let mut request = ExportRequest::new(
        "Sale",
        vec![
            OutputSpec::image(ImageSettings::png(), &[1.0, 2.0]),
            OutputSpec::new(Output::Svg(Default::default())),
        ],
    );
    request.slide_width = Some(100);

    let folder = temp_dir("slides");
    let report = export(&boards, &request, &folder, Control::default()).unwrap();
    assert_eq!(report.failures().count(), 0);
    let paths: Vec<_> = report.files.iter().map(|f| f.file.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "Sale-Carousel 1.png",
            "Sale-Carousel 2.png",
            "Sale-Carousel 3.png",
            "Sale-Carousel 1@2x.png",
            "Sale-Carousel 2@2x.png",
            "Sale-Carousel 3@2x.png",
            "Sale-Feed.png",
            "Sale-Feed@2x.png",
            // Vector files keep the whole format.
            "Sale-Carousel.svg",
            "Sale-Feed.svg",
        ]
    );
    for (name, size, red) in [
        ("Sale-Carousel 1.png", 100, 0),
        ("Sale-Carousel 2.png", 100, 100),
        ("Sale-Carousel 3@2x.png", 200, 200),
    ] {
        let picture = image::open(folder.join(name)).unwrap().to_rgba8();
        assert_eq!(picture.dimensions(), (size, size));
        assert!(picture.pixels().all(|p| p.0 == [red, 0, 0, 255]), "{name}");
    }
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_carousel_pdf_has_a_page_for_each_slide() {
    let board = |name: &str, width: u32| {
        let mut scene = scene();
        (scene.width, scene.height) = (width as f32, 100.0);
        Artboard::new(name, width, 100).with_scene(scene)
    };
    // The second is not a whole number of slides wide, so it stays whole.
    let boards = [board("Carousel", 300), board("Banner", 150)];
    // The pages of each file, and how many of them are one slide wide.
    for (combine, files) in [
        (true, vec![("Sale-all.pdf", 4, 3)]),
        (
            false,
            vec![("Sale-Carousel.pdf", 3, 3), ("Sale-Banner.pdf", 1, 0)],
        ),
    ] {
        let settings = PdfSettings {
            combine,
            ..PdfSettings::default()
        };
        let mut request = ExportRequest::new("Sale", vec![OutputSpec::new(Output::Pdf(settings))]);
        request.slide_width = Some(100);
        let planned = plan(&boards, &request).unwrap();
        assert_eq!(planned[0].width, 100);

        let folder = temp_dir("pdf-slides");
        let report = export(&boards, &request, &folder, Control::default()).unwrap();
        assert_eq!(report.failures().count(), 0);
        for (name, pages, slides) in files {
            let bytes = std::fs::read(folder.join(name)).unwrap();
            let count = |what: &[u8]| bytes.windows(what.len()).filter(|w| *w == what).count();
            assert_eq!(count(b"/MediaBox"), pages, "{name}");
            // 100 px at the usual 72 pixels per inch is 100 points.
            assert_eq!(count(b"/MediaBox[0 0 100 100]"), slides, "{name}");
        }
        let _ = std::fs::remove_dir_all(folder);
    }
}
