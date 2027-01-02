use raster_tools::*;

/// Brick-like periodic texture under a brightness ramp.
fn textured(w: u32, h: u32) -> Image {
    let mut img = Image::new(w, h);
    img.for_each_pixel(|x, y, p| {
        let row = y / 12;
        let bx = (x + (row % 2) * 12) % 24;
        let mortar = y % 12 < 2 || bx < 2;
        let ramp = x as f32 * 60.0 / w as f32;
        let c = if mortar {
            [190.0, 185.0, 170.0]
        } else {
            [140.0, 80.0, 60.0]
        };
        p.copy_from_slice(&[
            (c[0] + ramp) as u8,
            (c[1] + ramp) as u8,
            (c[2] + ramp) as u8,
            255,
        ]);
    });
    img
}

fn blemish(img: &mut Image, cx: f32, cy: f32, r: f32) {
    img.for_each_pixel(|x, y, p| {
        if (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) < r {
            p.copy_from_slice(&[20, 230, 40, 255]);
        }
    });
}

fn error_inside(a: &Image, b: &Image, cx: f32, cy: f32, r: f32) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0);
    for y in 0..a.height {
        for x in 0..a.width {
            if (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) < r {
                for c in 0..3 {
                    sum += a.pixel(x, y)[c].abs_diff(b.pixel(x, y)[c]) as f32;
                    n += 1.0;
                }
            }
        }
    }
    sum / n
}

fn dot(x: f32, y: f32, size: f32) -> Stroke {
    Stroke::new(
        Brush {
            size,
            hardness: 1.0,
            ..Default::default()
        },
        [(x, y)],
    )
}

fn run(r: &Retouch, img: &Image, scale: f32) -> Image {
    r.apply(img, img, scale)
}

fn tools(stroke: Stroke, offset: Point) -> Vec<Retouch> {
    vec![
        Retouch::CloneStamp {
            stroke: stroke.clone(),
            offset,
        },
        Retouch::Healing {
            stroke: stroke.clone(),
            offset,
        },
        Retouch::SpotHealing {
            stroke: stroke.clone(),
        },
        Retouch::Smudge {
            stroke,
            strength: 0.7,
        },
    ]
}

#[test]
fn clone_copies_exactly_and_only_under_the_brush() {
    let img = textured(200, 160);
    let tool = Retouch::CloneStamp {
        stroke: dot(60.0, 60.0, 30.0),
        offset: Point::new(80.0, 40.0),
    };
    let out = run(&tool, &img, 1.0);
    assert_eq!(out.pixel(60, 60), img.pixel(140, 100));
    assert_eq!(out.pixel(100, 60), img.pixel(100, 60));
    // Half size uses the same full-resolution numbers.
    let half = transform::resize(&img, 100, 80);
    assert_eq!(run(&tool, &half, 0.5).pixel(30, 30), half.pixel(70, 50));
}

#[test]
fn healing_matches_the_surrounding_tone() {
    let clean = textured(240, 180);
    let mut dirty = clean.clone();
    blemish(&mut dirty, 60.0, 60.0, 9.0);
    // Source 96 px to the right: same bricks, noticeably brighter.
    let offset = Point::new(96.0, 0.0);
    let healed = run(
        &Retouch::Healing {
            stroke: dot(60.0, 60.0, 26.0),
            offset,
        },
        &dirty,
        1.0,
    );
    let cloned = run(
        &Retouch::CloneStamp {
            stroke: dot(60.0, 60.0, 26.0),
            offset,
        },
        &dirty,
        1.0,
    );
    let (h, c) = (
        error_inside(&healed, &clean, 60.0, 60.0, 13.0),
        error_inside(&cloned, &clean, 60.0, 60.0, 13.0),
    );
    assert!(h < 3.0 && c > 15.0, "healed {h}, cloned {c}");
}

#[test]
fn spot_healing_and_content_aware_fill_rebuild_texture() {
    let clean = textured(320, 240);
    let mut dirty = clean.clone();
    blemish(&mut dirty, 150.0, 120.0, 14.0);
    let spot = run(
        &Retouch::SpotHealing {
            stroke: dot(150.0, 120.0, 34.0),
        },
        &dirty,
        1.0,
    );
    let e = error_inside(&spot, &clean, 150.0, 120.0, 17.0);
    assert!(e < 8.0, "spot healing error {e}");
    let region = MaskSpec::new(MaskShape::Ellipse {
        rect: Rect::new(132.0, 102.0, 36.0, 36.0),
    });
    let tool = Retouch::ContentAwareFill { region };
    let filled = run(&tool, &dirty, 1.0);
    let e = error_inside(&filled, &clean, 150.0, 120.0, 18.0);
    assert!(e < 14.0, "fill error {e}");
    assert!(
        filled == run(&tool, &dirty, 1.0),
        "fill must be deterministic"
    );
    assert_eq!(filled.pixel(10, 10), dirty.pixel(10, 10));
}

#[test]
fn smudge_drags_colour_and_red_eye_darkens_only_red() {
    let mut img = Image::filled(100, 60, [255, 255, 255, 255]);
    img.for_each_pixel(|x, _, p| {
        if x < 40 {
            p.copy_from_slice(&[0, 0, 0, 255]);
        }
    });
    let stroke = Stroke::new(
        Brush {
            size: 20.0,
            ..Default::default()
        },
        [(30.0, 30.0), (70.0, 30.0)],
    );
    let out = run(
        &Retouch::Smudge {
            stroke,
            strength: 0.9,
        },
        &img,
        1.0,
    );
    assert!(out.pixel(45, 30)[0] < 200, "{:?}", out.pixel(45, 30));
    assert_eq!(out.pixel(45, 5), [255; 4]);

    let mut eye = Image::filled(40, 40, [200, 150, 130, 255]);
    blemish(&mut eye, 20.0, 20.0, 8.0);
    eye.for_each_pixel(|_, _, p| {
        if p[1] == 230 {
            p.copy_from_slice(&[210, 30, 40, 255]);
        }
    });
    eye.set_pixel(22, 18, [255, 250, 250, 255]);
    let out = run(
        &Retouch::RedEye {
            center: Point::new(20.0, 20.0),
            radius: 14.0,
        },
        &eye,
        1.0,
    );
    assert!(out.pixel(20, 20)[0] < 60);
    assert_eq!(out.pixel(22, 18), [255, 250, 250, 255]);
    assert_eq!(out.pixel(8, 20), eye.pixel(8, 20));
}

#[test]
fn hostile_input_is_harmless() {
    let img = textured(64, 48);
    let strokes = [
        Stroke::default(),
        dot(-500.0, -500.0, 20.0),
        dot(f32::NAN, 3.0, 20.0),
        dot(1e30, 1e30, 20.0),
        dot(10.0, 10.0, f32::INFINITY),
        dot(10.0, 10.0, f32::NAN),
        dot(10.0, 10.0, 1e9),
        dot(0.0, 0.0, 0.0),
        Stroke::new(
            Brush {
                size: 1.0,
                ..Default::default()
            },
            [(-1e38, 5.0), (1e38, 5.0)],
        ),
    ];
    let offsets = [
        Point::new(5.0, 5.0),
        Point::new(f32::NAN, 0.0),
        Point::new(1e30, -1e30),
    ];
    for stroke in &strokes {
        for offset in offsets {
            for tool in tools(stroke.clone(), offset) {
                for scale in [1.0, 0.25, f32::NAN, 0.0] {
                    let out = run(&tool, &img, scale);
                    assert_eq!((out.width, out.height), (64, 48));
                }
            }
        }
    }
    for (x, y, r) in [
        (f32::NAN, 0.0, 5.0),
        (0.0, 0.0, -1.0),
        (1e30, 0.0, 5.0),
        (10.0, 10.0, 1e30),
    ] {
        run(
            &Retouch::RedEye {
                center: Point::new(x, y),
                radius: r,
            },
            &img,
            1.0,
        );
    }
    for tool in [
        Retouch::ContentAwareFill {
            region: MaskSpec::default(),
        },
        Retouch::ContentAwareFill {
            region: MaskSpec::new(MaskShape::All),
        },
        Retouch::ContentAwareFill {
            region: MaskSpec {
                feather: f32::INFINITY,
                grow: f32::NAN,
                ..MaskSpec::new(MaskShape::Rect {
                    rect: Rect::new(-10.0, -10.0, 70.0, 50.0),
                })
            },
        },
    ] {
        run(&tool, &img, 1.0);
    }
    for tiny in [
        Image::new(0, 0),
        Image::filled(1, 1, [9; 4]),
        Image::filled(3, 9, [9; 4]),
    ] {
        for tool in tools(dot(0.0, 0.0, 5.0), Point::new(1.0, 1.0)) {
            run(&tool, &tiny, 1.0);
        }
        run(
            &Retouch::ContentAwareFill {
                region: MaskSpec::new(MaskShape::Rect {
                    rect: Rect::new(0.0, 0.0, 1.0, 1.0),
                }),
            },
            &tiny,
            1.0,
        );
    }
}

#[test]
fn steps_serialize() {
    let step: Step = serde_json::from_str(
        r#"{"op":"retouch","type":"smudge","stroke":{"points":[{"x":1,"y":2}]},"opacity":0.5}"#,
    )
    .unwrap();
    let back: Step = serde_json::from_str(&serde_json::to_string(&step).unwrap()).unwrap();
    assert_eq!(step, back);
    for tool in tools(dot(1.0, 1.0, 4.0), Point::new(2.0, 3.0)) {
        let step = Step::from(tool);
        assert_eq!(
            step,
            serde_json::from_str(&serde_json::to_string(&step).unwrap()).unwrap()
        );
    }
}

#[test]
fn dodge_burn_and_sponge_change_only_what_the_stroke_covers() {
    let mut picture = Image::new(40, 10);
    picture.for_each_pixel(|_, _, p| p.copy_from_slice(&[160, 100, 60, 255]));
    let stroke = || {
        let mut stroke = Stroke::new(Brush::default(), [(5.0, 5.0)]);
        stroke.brush.size = 8.0;
        stroke.brush.hardness = 1.0;
        stroke
    };
    let after = |tool: Retouch| {
        let out = tool.apply(&picture, &picture, 1.0);
        assert_eq!(out.pixel(30, 5), picture.pixel(30, 5));
        out.pixel(5, 5)
    };
    let [r, g, b, a] = after(Retouch::Dodge { stroke: stroke() });
    assert!(r > 160 && g > 100 && b > 60 && a == 255);
    let [r, g, b, _] = after(Retouch::Burn { stroke: stroke() });
    assert!(r < 160 && g < 100 && b < 60);
    let [r, g, b, _] = after(Retouch::Sponge {
        stroke: stroke(),
        saturate: false,
    });
    assert!(r == g && g == b, "{r} {g} {b}");
    let [r, _, b, _] = after(Retouch::Sponge {
        stroke: stroke(),
        saturate: true,
    });
    assert!(r > 160 && b < 60);
}

#[test]
fn the_blur_and_sharpen_tools_work_on_detail_under_the_stroke() {
    // A hard step from dark to light, halfway across.
    let mut picture = Image::new(40, 30);
    picture.for_each_pixel(|x, _, p| {
        let v = if x < 20 { 80 } else { 180 };
        p.copy_from_slice(&[v, v, v, 255]);
    });
    let stroke = || {
        let mut stroke = Stroke::new(Brush::default(), [(20.0, 8.0)]);
        stroke.brush.size = 12.0;
        stroke.brush.hardness = 1.0;
        stroke
    };
    let soft = Retouch::BlurBrush { stroke: stroke() }.apply(&picture, &picture, 1.0);
    assert!(soft.pixel(19, 8)[0] > 80 && soft.pixel(20, 8)[0] < 180);
    let crisp = Retouch::SharpenBrush { stroke: stroke() }.apply(&picture, &picture, 1.0);
    assert!(crisp.pixel(19, 8)[0] < 80 && crisp.pixel(20, 8)[0] > 180);
    for out in [soft, crisp] {
        assert_eq!(out.pixel(19, 25), picture.pixel(19, 25));
    }
}

#[test]
fn liquify_pushes_the_picture_the_way_the_brush_moves() {
    // A dark left half and a light right half.
    let mut picture = Image::new(60, 40);
    picture.for_each_pixel(|x, _, p| {
        let v = if x < 30 { 0 } else { 255 };
        p.copy_from_slice(&[v, v, v, 255]);
    });
    let mut stroke = Stroke::new(Brush::default(), [(24.0, 20.0), (40.0, 20.0)]);
    stroke.brush.size = 24.0;
    let mode = LiquifyMode::Push;
    let out = Retouch::Liquify { stroke, mode }.apply(&picture, &picture, 1.0);
    // The dark side has been dragged over the edge, along the stroke only.
    assert!(out.pixel(33, 20)[0] < 128, "{}", out.pixel(33, 20)[0]);
    assert_eq!(out.pixel(33, 2), picture.pixel(33, 2));
    assert_eq!(out.pixel(5, 20), picture.pixel(5, 20));
}

#[test]
fn liquify_swells_draws_in_and_turns_under_one_click() {
    // A light square in the middle of a dark picture.
    let mut picture = Image::new(60, 60);
    picture.for_each_pixel(|x, y, p| {
        let v = if (22..38).contains(&x) && (22..38).contains(&y) {
            255
        } else {
            0
        };
        p.copy_from_slice(&[v, v, v, 255]);
    });
    let light = |mode| {
        let mut stroke = Stroke::new(Brush::default(), [(30.0, 30.0)]);
        stroke.brush.size = 40.0;
        let out = Retouch::Liquify { stroke, mode }.apply(&picture, &picture, 1.0);
        let count = (0..60)
            .flat_map(|x| (0..60).map(move |y| (x, y)))
            .filter(|&(x, y)| out.pixel(x, y)[0] > 127)
            .count();
        (count, out)
    };
    let square = 16 * 16;
    assert!(light(LiquifyMode::Bloat).0 > square);
    assert!(light(LiquifyMode::Pucker).0 < square);
    assert_eq!(
        light(LiquifyMode::Push).1.pixel(38, 30),
        picture.pixel(38, 30)
    );
    let (right, left) = (
        light(LiquifyMode::TwirlRight).1,
        light(LiquifyMode::TwirlLeft).1,
    );
    assert_ne!(right.pixel(37, 23), left.pixel(37, 23));
}

#[test]
fn a_redrawn_region_is_laid_back_where_it_came_from() {
    let source = textured(320, 240);
    let region = MaskSpec::new(MaskShape::Ellipse {
        rect: Rect::new(100.0, 80.0, 60.0, 40.0),
    });
    let redraw = redraw_input(&source, &source, &region, 64).expect("something is picked");
    assert_eq!(redraw.rgb.len(), 64 * 64);
    assert!(redraw.hole.iter().any(|&h| h) && !redraw.hole.iter().all(|&h| h));
    // A model that paints everything green.
    let step = redraw.step(&vec![[0, 200, 0]; 64 * 64]).unwrap();
    let out = run(&step, &source, 1.0);
    assert_eq!(out.pixel(130, 100), [0, 200, 0, 255]);
    assert_eq!(out.pixel(10, 10), source.pixel(10, 10));
    assert_eq!(out.pixel(200, 100), source.pixel(200, 100));
    // It lands in the same place at preview size, and survives being saved.
    let text = serde_json::to_string(&step).unwrap();
    let read: Retouch = serde_json::from_str(&text).unwrap();
    assert_eq!(read, step);
    let half = textured(160, 120);
    assert_eq!(run(&read, &half, 0.5).pixel(65, 50), [0, 200, 0, 255]);
}

#[test]
fn a_patch_that_is_not_one_changes_nothing() {
    let source = textured(64, 64);
    for png in ["", "not base64 !", "AAAA"] {
        let step = Retouch::Patch {
            region: MaskSpec::new(MaskShape::All),
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            png: std::sync::Arc::<str>::from(png).into(),
            from_fill: false,
        };
        assert!(run(&step, &source, 1.0) == source);
    }
    assert!(redraw_input(&source, &source, &MaskSpec::new(MaskShape::All), 32).is_none());
}

/// The mean difference between two pictures over a square.
fn apart(a: &Image, b: &Image, at: u32, side: u32) -> f32 {
    let mut sum = 0;
    for y in at..at + side {
        for x in at..at + side {
            let (p, q) = (a.pixel(x, y), b.pixel(x, y));
            sum += (0..3).map(|c| u32::from(p[c].abs_diff(q[c]))).sum::<u32>();
        }
    }
    sum as f32 / (side * side * 3) as f32
}

#[test]
fn a_baked_fill_is_the_fill_and_follows_later_colour_changes() {
    let source = textured(160, 120);
    let region = MaskSpec::new(MaskShape::Rect {
        rect: Rect::new(60.0, 40.0, 30.0, 30.0),
    });
    let recipe = Retouch::ContentAwareFill {
        region: region.clone(),
    };
    let baked = bake_fill(&source, &source, &region).unwrap();
    let filled = run(&recipe, &source, 1.0);
    assert!(run(&baked, &source, 1.0) == filled);

    // The picture is made darker and warmer afterwards, by an edit before this one.
    let warmer = |image: &Image| {
        let mut out = image.clone();
        out.for_each_pixel(|_, _, p| {
            p[0] = (u16::from(p[0]) * 3 / 4 + 40).min(255) as u8;
            p[1] = (u16::from(p[1]) * 3 / 4) as u8;
            p[2] /= 2;
        });
        out
    };
    let expected = warmer(&filled);
    let out = run(&baked, &warmer(&source), 1.0);
    let off = apart(&out, &expected, 60, 30);
    assert!(off < 4.0, "{off}");
    assert!(apart(&filled, &expected, 60, 30) > 20.0);
    let nothing = MaskSpec::new(MaskShape::Rect {
        rect: Rect::new(10.0, 10.0, 0.0, 0.0),
    });
    assert!(bake_fill(&source, &source, &nothing).is_none());
}

#[test]
fn liquify_pushes_as_far_on_a_preview_as_on_the_full_picture() {
    // Red tells how far across a pixel came from, green how far down.
    let ramp = |w: u32, h: u32| {
        let data = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 255 / w) as u8, (y * 255 / h) as u8, 0, 255]
            })
            .collect();
        Image::from_rgba8(w, h, data).unwrap()
    };
    let brush = Brush {
        size: 120.0,
        hardness: 0.6,
        ..Brush::default()
    };
    let stroke = Stroke::new(brush, [(200.0, 220.0), (600.0, 380.0)]);
    let mode = LiquifyMode::Push;
    let push = Retouch::Liquify { stroke, mode };
    let full = push.apply(&ramp(800, 600), &ramp(800, 600), 1.0);
    let small = push.apply(&ramp(100, 75), &ramp(100, 75), 0.125);

    // Along the stroke, each small pixel shows what its 8x8 block of the export does.
    let (mut apart, mut count) = (0, 0);
    for step in 0..=40 {
        let (x, y) = (30 + step, 30 + step * 2 / 5);
        let block = (0..64).map(|i| full.pixel(x * 8 + i % 8, y * 8 + i / 8));
        for c in 0..2 {
            let seen = block.clone().map(|p| p[c] as i32).sum::<i32>() / 64;
            apart += (seen - small.pixel(x, y)[c] as i32).abs();
            count += 1;
        }
    }
    assert!(apart <= count * 2, "{apart} over {count}");
}
