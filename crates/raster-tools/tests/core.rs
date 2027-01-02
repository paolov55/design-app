use std::sync::Arc;

use raster_tools::*;

fn gradient(w: u32, h: u32) -> Image {
    let mut img = Image::new(w, h);
    img.for_each_pixel(|x, y, p| {
        p.copy_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 128, 255]);
    });
    img
}

fn close(a: &Image, b: &Image, tolerance: u8) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.data
            .iter()
            .zip(&b.data)
            .all(|(x, y)| x.abs_diff(*y) <= tolerance)
}

#[test]
fn every_adjustment_round_trips_json_and_is_neutral_by_default() {
    let img = gradient(64, 48);
    for name in [
        "brightness_contrast",
        "exposure",
        "hue_saturation",
        "vibrance",
        "temperature",
        "levels",
        "curves",
        "color_balance",
        "channel_mixer",
    ] {
        let a: Adjustment = serde_json::from_str(&format!(r#"{{"type":"{name}"}}"#)).unwrap();
        assert!(
            close(&a.apply(&img), &img, 2),
            "{name} changes the picture at its defaults"
        );
        let back: Adjustment = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a, back);
    }
}

#[test]
fn steps_serialize_flat_and_keep_their_mask() {
    let json = r#"{"op":"adjust","type":"exposure","exposure":1,"opacity":0.5,"blend":"soft_light",
        "mask":{"parts":[{"type":"all"},{"combine":"subtract","type":"ellipse","rect":{"x":0,"y":0,"w":10,"h":10}}],"feather":2}}"#;
    let step: Step = serde_json::from_str(json).unwrap();
    assert_eq!(step.blend, BlendMode::SoftLight);
    assert_eq!(step.mask.as_ref().unwrap().parts.len(), 2);
    let back: Step = serde_json::from_str(&serde_json::to_string(&step).unwrap()).unwrap();
    assert_eq!(step, back);
    let filter: Step =
        serde_json::from_str(r#"{"op":"filter","type":"gaussian_blur","radius":3}"#).unwrap();
    assert_eq!(filter.op, Op::Filter(Filter::GaussianBlur { radius: 3.0 }));
}

#[test]
fn blend_modes_match_known_values() {
    let base = [0.5, 0.25, 1.0];
    let src = [0.5, 0.5, 0.5];
    assert_eq!(BlendMode::Multiply.blend(base, src), [0.25, 0.125, 0.5]);
    assert_eq!(BlendMode::Screen.blend(base, src), [0.75, 0.625, 1.0]);
    assert_eq!(BlendMode::Difference.blend(base, src), [0.0, 0.25, 0.5]);
    for mode in BlendMode::ALL {
        for c in [[0.0; 3], [1.0; 3], base, src] {
            for d in [[0.0; 3], [1.0; 3], base] {
                let out = mode.blend(c, d);
                assert!(
                    out.iter().all(|v| (-0.001..=1.001).contains(v)),
                    "{mode:?} {out:?}"
                );
            }
        }
    }
}

#[test]
fn framing_covers_each_format_from_one_photo() {
    let photo = Arc::new(gradient(1600, 1200));
    let empty = EditStack::default();
    let mut renderer = Renderer::default();
    for (w, h) in [(1080, 1350), (1080, 1920), (1920, 1080)] {
        let framing = Framing::cover(1600, 1200, w, h, Point::new(0.8, 0.5));
        let crop = framing.crop.unwrap();
        assert!(
            crop.x >= 0.0
                && crop.x + crop.w <= 1600.01
                && (crop.w / crop.h - w as f32 / h as f32).abs() < 1e-3
        );
        let view = FormatView {
            shared: &empty,
            framing: &framing,
            local: &empty,
            width: w,
            height: h,
            local_scale: 1.0,
        };
        let out = renderer.render_format(1, &photo, view);
        assert_eq!((out.width, out.height), (w, h));
        assert!(
            out.data.chunks_exact(4).all(|p| p[3] == 255),
            "cover must leave no gaps"
        );
    }
}

#[test]
fn straighten_crop_leaves_no_empty_corners() {
    let photo = gradient(800, 600);
    for angle in [-30.0, -5.0, 3.0, 45.0] {
        let crop = straighten_crop(800, 600, angle, 0.8);
        let framing = Framing {
            crop: Some(crop),
            angle,
            ..Default::default()
        };
        let out = transform::render_framing(&photo, &framing, 1.0, 160, 200);
        assert!(
            out.data.chunks_exact(4).all(|p| p[3] >= 250),
            "gap at {angle} degrees"
        );
    }
}

#[test]
fn renderer_reuses_work_and_matches_uncached_render() {
    let photo = Arc::new(gradient(300, 200));
    let mut stack = EditStack::default();
    stack.push(Adjustment::Invert);
    let blur = stack.push(Filter::GaussianBlur { radius: 4.0 });
    stack.push(Adjustment::Posterize { levels: 5 });
    let mut renderer = Renderer::default();
    let first = renderer.render(1, &photo, &stack, 1.0);
    assert!(Arc::ptr_eq(
        &first,
        &renderer.render(1, &photo, &stack, 1.0)
    ));
    assert_eq!(*first, render(&photo, &stack, 1.0));
    stack.get_mut(blur).unwrap().enabled = false;
    assert_eq!(
        *renderer.render(1, &photo, &stack, 1.0),
        render(&photo, &stack, 1.0)
    );
    let mut tiny = Renderer::new(300 * 200 * 4);
    tiny.render(1, &photo, &stack, 1.0);
    assert!(tiny.cached_bytes() <= 300 * 200 * 4);
}

#[test]
fn selections_combine() {
    let mut m = select::rect(100, 100, Rect::new(10.0, 10.0, 40.0, 40.0));
    assert_eq!(m.bounds(), Some((10, 10, 40, 40)));
    select::combine(
        &mut m,
        &select::rect(100, 100, Rect::new(30.0, 10.0, 40.0, 40.0)),
        Combine::Subtract,
    );
    assert_eq!(m.bounds(), Some((10, 10, 20, 40)));
    assert_eq!(select::grow(&m, 5.0).bounds(), Some((5, 5, 30, 50)));
    assert_eq!(select::grow(&m, -5.0).bounds(), Some((15, 15, 10, 30)));
    let e = select::ellipse(100, 100, Rect::new(0.0, 0.0, 100.0, 100.0));
    assert_eq!((e.get(50, 50), e.get(1, 1)), (255, 0));
    let p = select::polygon(
        100,
        100,
        &[
            Point::new(0.0, 0.0),
            Point::new(100.0, 0.0),
            Point::new(0.0, 100.0),
        ],
    );
    assert_eq!((p.get(10, 10), p.get(90, 90)), (255, 0));
}

#[test]
fn magic_wand_and_bitmap_masks() {
    let mut img = Image::filled(50, 50, [255, 255, 255, 255]);
    for y in 10..20 {
        for x in 10..20 {
            img.set_pixel(x, y, [0, 0, 0, 255]);
            img.set_pixel(x + 20, y, [0, 0, 0, 255]);
        }
    }
    let one = select::magic_wand(&img, 12, 12, 10, true);
    assert_eq!(one.bounds(), Some((10, 10, 10, 10)));
    let both = select::magic_wand(&img, 12, 12, 10, false);
    assert_eq!(both.bounds(), Some((10, 10, 30, 10)));
    let spec = MaskSpec::new(MaskShape::bitmap(&both));
    assert_eq!(spec.render(&img, 1.0), both);
    assert_eq!(
        spec.render(&Image::new(100, 100), 2.0).bounds(),
        Some((20, 20, 60, 20))
    );
}

#[test]
fn masked_adjustment_touches_only_the_mask() {
    let img = gradient(100, 100);
    let mut stack = EditStack::default();
    stack.push(
        Step::from(Adjustment::Invert).masked(MaskSpec::new(MaskShape::Rect {
            rect: Rect::new(0.0, 0.0, 50.0, 100.0),
        })),
    );
    let out = render(&img, &stack, 1.0);
    assert_eq!(out.pixel(80, 50), img.pixel(80, 50));
    assert_eq!(out.pixel(20, 50)[0], 255 - img.pixel(20, 50)[0]);
    // The same mask covers the same part of the picture at half size.
    let half = transform::resize(&img, 50, 50);
    let small = render(&half, &stack, 0.5);
    assert_eq!(small.pixel(40, 25), half.pixel(40, 25));
    assert_ne!(small.pixel(10, 25), half.pixel(10, 25));
}

#[test]
fn filters_keep_size_and_flat_images_stay_flat() {
    let flat = Image::filled(40, 30, [100, 150, 200, 255]);
    for name in [
        "gaussian_blur",
        "box_blur",
        "motion_blur",
        "sharpen",
        "unsharp_mask",
        "median",
        "pixelate",
        "vignette",
        "shadows_highlights",
        "clarity",
    ] {
        let f: Filter = serde_json::from_str(&format!(r#"{{"type":"{name}"}}"#)).unwrap();
        let out = f.apply(&flat, 1.0);
        assert!(close(&out, &flat, 1), "{name}");
    }
    for name in ["high_pass", "add_noise", "find_edges", "emboss"] {
        let f: Filter = serde_json::from_str(&format!(r#"{{"type":"{name}"}}"#)).unwrap();
        let out = f.apply(&gradient(40, 30), 1.0);
        assert_eq!((out.width, out.height), (40, 30), "{name}");
    }
}

#[test]
fn blur_does_not_bleed_hidden_colour() {
    let mut img = Image::filled(40, 40, [255, 0, 0, 0]);
    for y in 10..30 {
        for x in 10..30 {
            img.set_pixel(x, y, [0, 0, 255, 255]);
        }
    }
    let out = Filter::GaussianBlur { radius: 4.0 }.apply(&img, 1.0);
    assert!(
        out.data
            .chunks_exact(4)
            .all(|p| p[3] < 8 || (p[0] <= 2 && p[2] >= 250))
    );
}

#[test]
fn brush_paints_and_erases() {
    let white = Image::filled(100, 100, [255; 4]);
    let brush = Brush {
        size: 20.0,
        hardness: 1.0,
        ..Default::default()
    };
    let stroke = Stroke::new(brush, [(10.0, 50.0), (90.0, 50.0)]);
    let mut stack = EditStack::default();
    let id = stack.push(Step::new(Op::Paint {
        stroke: stroke.clone(),
        color: [255, 0, 0],
    }));
    let out = render(&white, &stack, 1.0);
    assert_eq!(out.pixel(50, 50), [255, 0, 0, 255]);
    assert_eq!(out.pixel(50, 80), [255; 4]);
    stack.remove(id);
    stack.push(Step::new(Op::Erase { stroke }));
    let out = render(&white, &stack, 1.0);
    assert_eq!(out.pixel(50, 50)[3], 0);
    assert_eq!(out.pixel(50, 80)[3], 255);
}

#[test]
fn perspective_identity_is_lossless() {
    let img = gradient(60, 40);
    let corners = [
        Point::new(0.0, 0.0),
        Point::new(60.0, 0.0),
        Point::new(60.0, 40.0),
        Point::new(0.0, 40.0),
    ];
    assert!(close(
        &transform::warp_perspective(&img, corners, 60, 40).unwrap(),
        &img,
        3
    ));
    assert!(transform::warp_perspective(&img, [Point::new(0.0, 0.0); 4], 10, 10).is_none());
}

#[test]
fn cube_lut_parses() {
    let mut text = String::from("TITLE \"identity\"\nLUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                text += &format!("{r}.0 {g}.0 {b}.0\n");
            }
        }
    }
    let lut = parse_cube(&text).unwrap();
    let img = gradient(16, 16);
    assert!(close(&lut.apply(&img), &img, 1));
    assert!(parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
}

#[test]
fn auto_tone_stretches_range() {
    let mut img = gradient(64, 64);
    img.for_each_pixel(|_, _, p| {
        for c in &mut p[..3] {
            *c = 64 + *c / 2;
        }
    });
    let out = auto_tone(&img).apply(&img);
    let h = histogram(&out);
    assert!(h.red[0..8].iter().sum::<u32>() > 0 && h.red[248..].iter().sum::<u32>() > 0);
}

/// Smallest parameters each tool needs beyond its defaults.
fn sample_params(id: &str) -> serde_json::Value {
    match id {
        "gradient_map" => serde_json::json!({"stops": [[0.0, [0, 0, 0]], [1.0, [255, 255, 255]]]}),
        "color_lookup" => serde_json::json!({"size": 2, "table": vec![[0.0; 3]; 8]}),
        "red_eye" => serde_json::json!({"center": {"x": 4, "y": 4}}),
        "spot_healing" | "smudge" | "erase" | "dodge" | "burn" | "sponge" | "blur_brush"
        | "sharpen_brush" | "liquify" => {
            serde_json::json!({"stroke": {}})
        }
        "clone_stamp" | "healing" => serde_json::json!({"stroke": {}, "offset": {"x": 1, "y": 0}}),
        "content_aware_fill" => serde_json::json!({"region": {}}),
        "paint" => serde_json::json!({"stroke": {}}),
        "fill" => serde_json::json!({"color": [0, 0, 0, 255]}),
        "gradient" => {
            serde_json::json!({"from": {"x": 0, "y": 0}, "to": {"x": 1, "y": 1}, "stops": []})
        }
        _ => serde_json::Value::Null,
    }
}

#[test]
fn catalog_tools_all_build_and_reject_bad_input() {
    for tool in catalog() {
        let params = sample_params(tool.id);
        let step = create_step(tool.id, &params).unwrap_or_else(|e| panic!("{}: {e}", tool.id));
        let back: Step = serde_json::from_str(&serde_json::to_string(&step).unwrap()).unwrap();
        assert_eq!(step, back, "{}", tool.id);
    }
    assert!(create_step("posterize", &serde_json::json!({"levels": 6.0})).is_ok());
    assert!(
        create_step("exposure", &serde_json::json!({"exposure": 99}))
            .unwrap_err()
            .contains("between")
    );
    assert!(
        create_step("exposure", &serde_json::json!({"exposur": 1}))
            .unwrap_err()
            .contains("no parameter")
    );
    assert!(create_step("nope", &serde_json::Value::Null).is_err());
}

#[test]
fn hostile_numbers_neither_panic_nor_hang() {
    let started = std::time::Instant::now();
    let pictures = [
        Image::new(0, 0),
        Image::new(0, 7),
        Image::filled(1, 1, [9, 8, 7, 255]),
        gradient(7, 5),
    ];
    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e30,
        -1e30,
        -1.0,
        0.0,
    ];
    for tool in catalog() {
        let mut params = sample_params(tool.id);
        if tool.id == "color_lookup" {
            params = serde_json::json!({"size": 4294967295u32, "table": []});
        }
        let template = serde_json::to_value(create_step(tool.id, &params).unwrap()).unwrap();
        // Poison one numeric field at a time, bypassing the catalog's range checks as a
        // hand-edited document would.
        for (name, value) in template.as_object().unwrap() {
            if !value.is_number() || name == "id" {
                continue;
            }
            for huge in [1e39, -1e39, -5.0, 0.0, 4e9] {
                let mut poisoned = template.clone();
                poisoned[name] = serde_json::json!(huge);
                let Ok(step) = serde_json::from_value::<Step>(poisoned) else {
                    continue;
                };
                for img in &pictures {
                    for scale in [1.0, f32::NAN, 0.0] {
                        let out = apply_step(img, img, &step, scale);
                        assert_eq!(
                            (out.width, out.height),
                            (img.width, img.height),
                            "{} {name}={huge}",
                            tool.id
                        );
                    }
                }
            }
        }
    }
    for v in bad {
        let brush = Brush {
            size: v,
            hardness: v,
            opacity: v,
            flow: v,
            spacing: v,
            ..Default::default()
        };
        let stroke = Stroke::new(brush, [(v, 1.0), (2.0, v), (3.0, 3.0), (1e30, -1e30)]);
        let mask = MaskSpec {
            grow: v,
            feather: v,
            density: v,
            ..MaskSpec::new(MaskShape::Brush {
                stroke: stroke.clone(),
            })
            .with(
                Combine::Add,
                MaskShape::Rect {
                    rect: Rect::new(v, v, v, v),
                },
            )
            .with(
                Combine::Add,
                MaskShape::Ellipse {
                    rect: Rect::new(v, 0.0, v, 3.0),
                },
            )
            .with(
                Combine::Add,
                MaskShape::Polygon {
                    points: vec![Point::new(v, v), Point::new(3.0, v), Point::new(v, 3.0)],
                },
            )
            .with(
                Combine::Add,
                MaskShape::MagicWand {
                    x: v,
                    y: v,
                    tolerance: 1,
                    contiguous: true,
                },
            )
            .with(
                Combine::Add,
                MaskShape::RadialGradient {
                    center: Point::new(v, v),
                    radius: v,
                    hardness: v,
                },
            )
        };
        for img in &pictures {
            let mut stack = EditStack::default();
            stack.push(
                Step::new(Op::Paint {
                    stroke: stroke.clone(),
                    color: [1, 2, 3],
                })
                .masked(mask.clone()),
            );
            stack.push(Step::new(Op::Gradient {
                from: Point::new(v, 0.0),
                to: Point::new(1.0, v),
                stops: vec![(v, [1; 4])],
            }));
            stack.push(Step::from(Adjustment::Invert).blended(BlendMode::Multiply, v));
            let arc = Arc::new(img.clone());
            let framing = Framing {
                crop: Some(Rect::new(v, 0.0, v, v)),
                angle: v,
                ..Default::default()
            };
            let view = FormatView {
                shared: &stack,
                framing: &framing,
                local: &stack,
                width: 3,
                height: 4,
                local_scale: v,
            };
            let out = Renderer::default().render_format(1, &arc, view);
            assert_eq!((out.width, out.height), (3, 4));
            transform::render_framing(img, &framing, v, 3, 3);
            transform::warp_perspective(img, [Point::new(v, v); 4], 3, 3);
            cover_crop(img.width, img.height, v, Point::new(v, v));
            straighten_crop(img.width, img.height, v, v);
            img.sample(v, v);
            select::grow(&Mask::new(img.width, img.height), v);
            composite(
                &mut img.clone(),
                img,
                i64::MIN,
                i64::MAX,
                BlendMode::Normal,
                v,
                None,
            );
            suggest_focus(img);
        }
    }
    assert!(
        started.elapsed().as_secs() < 60,
        "something is looping over absurd sizes"
    );
}

#[test]
fn nan_opacity_changes_nothing() {
    let img = gradient(8, 8);
    let mut base = img.clone();
    composite(
        &mut base,
        &Image::filled(8, 8, [1, 2, 3, 255]),
        0,
        0,
        BlendMode::Normal,
        f32::NAN,
        None,
    );
    assert_eq!(base, img);
    let step = Step::from(Adjustment::Invert).blended(BlendMode::Normal, f32::NAN);
    assert_eq!(apply_step(&img, &img, &step, 1.0), img);
}

#[test]
fn renderer_tells_non_finite_values_and_sizes_apart() {
    let photo = Arc::new(gradient(16, 16));
    let mut renderer = Renderer::default();
    let with = |opacity: f32| EditStack {
        steps: vec![
            Step::from(Adjustment::Invert)
                .blended(BlendMode::Normal, opacity)
                .into(),
        ],
    };
    // Both would be `null` in JSON, but one means "fully on" and the other "off".
    let on = renderer.render(1, &photo, &with(f32::INFINITY), 1.0);
    let off = renderer.render(1, &photo, &with(f32::NEG_INFINITY), 1.0);
    assert_ne!(*on, *off);
    let other = Arc::new(gradient(9, 9));
    assert_eq!(renderer.render(1, &other, &with(1.0), 1.0).width, 9);
}

#[test]
fn small_radius_blur_and_sharpen_do_something() {
    let mut img = Image::filled(20, 20, [100, 100, 100, 255]);
    for y in 0..20 {
        for x in 10..20 {
            img.set_pixel(x, y, [160, 160, 160, 255]);
        }
    }
    let soft = Filter::GaussianBlur { radius: 0.5 }.apply(&img, 1.0);
    assert!(soft.pixel(9, 5)[0] > 100 && soft.pixel(10, 5)[0] < 160);
    let sharp = Filter::UnsharpMask {
        amount: 200.0,
        radius: 0.6,
        threshold: 0.0,
    }
    .apply(&img, 1.0);
    assert!(sharp.pixel(9, 5)[0] < 100 && sharp.pixel(10, 5)[0] > 160);
}

#[test]
fn large_blurs_stay_flat_and_reach_the_edges() {
    for (w, h) in [(33, 9), (1, 40), (300, 201)] {
        let flat = Image::filled(w, h, [10, 200, 90, 255]);
        for radius in [1.0, 3.0, 40.0, 1e9] {
            assert!(
                close(&blur::gaussian(&flat, radius), &flat, 1),
                "{w}x{h} {radius}"
            );
        }
        for name in ["clarity", "shadows_highlights"] {
            let f: Filter = serde_json::from_str(&format!(r#"{{"type":"{name}"}}"#)).unwrap();
            assert!(close(&f.apply(&flat, 1.0), &flat, 1), "{name}");
        }
    }
    // A box blur of a single bright column spreads it evenly, proving the passes line up.
    let mut img = Image::filled(41, 3, [0, 0, 0, 255]);
    for y in 0..3 {
        img.set_pixel(20, y, [255, 255, 255, 255]);
    }
    let out = blur::boxed(&img, 2);
    assert_eq!(
        [17, 18, 20, 22, 23].map(|x| out.pixel(x, 1)[0]),
        [0, 51, 51, 51, 0]
    );
}

#[test]
fn median_removes_specks_and_keeps_edges() {
    let mut img = Image::filled(30, 30, [40, 40, 40, 255]);
    for y in 0..30 {
        for x in 15..30 {
            img.set_pixel(x, y, [210, 210, 210, 255]);
        }
    }
    let clean = img.clone();
    img.set_pixel(5, 5, [255, 255, 255, 255]);
    img.set_pixel(22, 17, [0, 0, 0, 255]);
    assert_eq!(Filter::Median { radius: 1.0 }.apply(&img, 1.0), clean);
}

#[test]
fn reduced_renders_keep_an_opaque_edge() {
    // Sizes that do not divide evenly when halved.
    for (w, h) in [(1001, 667), (1024, 768), (803, 1203)] {
        let photo = Arc::new(Image::filled(w, h, [50, 60, 70, 255]));
        let none = EditStack::default();
        let framing = Framing::default();
        let mut renderer = Renderer::default();
        for div in [2, 3, 4, 8] {
            let view = FormatView {
                shared: &none,
                framing: &framing,
                local: &none,
                width: w / div,
                height: h / div,
                local_scale: 1.0,
            };
            let out = renderer.render_format(1, &photo, view);
            assert!(
                out.data.chunks_exact(4).all(|p| p[3] >= 250),
                "{w}x{h} / {div}"
            );
        }
    }
}

#[test]
fn cached_colour_adjustments_match_the_direct_maths() {
    let img = gradient(400, 300);
    let adjustment = Adjustment::HueSaturation {
        hue: 47.0,
        saturation: 30.0,
        lightness: -5.0,
        colorize: false,
        ranges: Default::default(),
    };
    let out = adjustment.apply(&img);
    let direct = adjustment.compile();
    for (a, b) in img.data.chunks_exact(4).zip(out.data.chunks_exact(4)) {
        assert_eq!(direct.apply([a[0], a[1], a[2]]), [b[0], b[1], b[2]]);
    }
}

#[test]
fn preview_brush_builds_up_like_the_export() {
    let brush = Brush {
        size: 8.0,
        hardness: 0.0,
        flow: 0.15,
        spacing: 0.1,
        ..Default::default()
    };
    let stroke = Stroke::new(brush, [(20.0, 100.0), (380.0, 100.0)]);
    let full = stroke.coverage(400, 200, 1.0);
    let quarter = stroke.coverage(100, 50, 0.25);
    let (a, b) = (full.get(200, 100) as i32, quarter.get(50, 25) as i32);
    assert!((a - b).abs() < 40, "export {a}, preview {b}");
}

#[test]
fn filter_spreading_into_transparency_does_not_blend_with_hidden_black() {
    let mut img = Image::new(30, 30);
    for y in 10..20 {
        for x in 10..20 {
            img.set_pixel(x, y, [200, 100, 50, 255]);
        }
    }
    let step = Step::from(Filter::GaussianBlur { radius: 2.0 }).blended(BlendMode::Multiply, 1.0);
    let out = apply_step(&img, &img, &step, 1.0);
    let edge = out.pixel(8, 15);
    assert!(edge[3] > 0 && edge[0] > 150, "{edge:?}");
}

#[test]
fn a_plain_background_goes_and_the_subject_stays() {
    // Grey all round, with a red block that runs off the bottom edge.
    let mut image = Image::filled(20, 20, [200, 200, 200, 255]);
    for y in 8..20 {
        for x in 6..14 {
            let i = (y * 20 + x) * 4;
            image.data[i..i + 4].copy_from_slice(&[200, 20, 20, 255]);
        }
    }
    let mask = MaskSpec::new(MaskShape::NotBackground {
        tolerance: 30,
        keep_subject: false,
    })
    .render(&image, 1.0);
    assert_eq!(mask.get(0, 0), 0);
    assert_eq!(mask.get(2, 19), 0);
    assert_eq!(mask.get(10, 10), 255);
    assert_eq!(mask.get(10, 19), 255);
}

#[test]
fn quick_selection_takes_the_painted_colours_and_no_others() {
    // A subject of two colours, side by side, on a light backdrop.
    let mut picture = Image::new(90, 60);
    picture.for_each_pixel(|x, y, p| {
        let inside = (20..60).contains(&x) && (15..45).contains(&y);
        let [r, g, b] = match (inside, x < 40) {
            (true, true) => [30, 60, 160],
            (true, false) => [230, 170, 30],
            _ => [225, 222, 218],
        };
        p.copy_from_slice(&[r, g, b, 255]);
    });
    let select = |points: &[(f32, f32)]| {
        let mut stroke = Stroke::new(Brush::default(), points.iter().copied());
        stroke.brush.size = 8.0;
        let quick = MaskShape::Quick {
            stroke,
            tolerance: 24,
        };
        quick.render(&picture, 1.0)
    };
    // A dab on one colour takes all of that colour, and only it.
    let blue = select(&[(30.0, 30.0)]);
    assert_eq!((blue.get(21, 16), blue.get(39, 44)), (255, 255));
    assert_eq!((blue.get(45, 30), blue.get(5, 5)), (0, 0));
    // A stroke over both takes both, stopping at the backdrop.
    let both = select(&[(30.0, 30.0), (50.0, 30.0)]);
    assert_eq!((both.get(21, 16), both.get(59, 44)), (255, 255));
    assert_eq!((both.get(5, 5), both.get(70, 30)), (0, 0));
}

#[test]
fn quick_selection_leaves_the_backdrop_even_when_the_subject_shares_a_little_of_it() {
    // A brown subject on black, with a one-pixel black shadow down it.
    let mut picture = Image::new(90, 60);
    picture.for_each_pixel(|x, y, p| {
        let inside = (20..70).contains(&x) && (15..45).contains(&y) && x != 40;
        let v = if inside { [90, 60, 40] } else { [0, 0, 0] };
        p.copy_from_slice(&[v[0], v[1], v[2], 255]);
    });
    let mut stroke = Stroke::new(Brush::default(), [(28.0, 30.0), (62.0, 30.0)]);
    stroke.brush.size = 8.0;
    let quick = MaskShape::Quick {
        stroke,
        tolerance: 16,
    };
    let mask = quick.render(&picture, 1.0);
    assert_eq!((mask.get(21, 16), mask.get(68, 43)), (255, 255));
    assert_eq!(mask.get(40, 30), 255);
    assert_eq!((mask.get(5, 5), mask.get(80, 30)), (0, 0));
}

#[test]
fn thin_dark_gaps_do_not_let_the_backdrop_eat_into_a_subject() {
    // A subject on black whose left side is striped with thin black gaps.
    let mut picture = Image::new(90, 60);
    picture.for_each_pixel(|x, y, p| {
        let stripe = x < 45 && y % 6 < 2;
        let inside = (20..70).contains(&x) && (15..45).contains(&y) && !stripe;
        let v = if inside { [90, 60, 40] } else { [0, 0, 0] };
        p.copy_from_slice(&[v[0], v[1], v[2], 255]);
    });
    let mask = MaskSpec::new(MaskShape::NotBackground {
        tolerance: 24,
        keep_subject: false,
    })
    .render(&picture, 1.0);
    assert_eq!((mask.get(30, 24), mask.get(30, 30)), (255, 255));
    assert_eq!(
        (mask.get(5, 5), mask.get(80, 30), mask.get(10, 30)),
        (0, 0, 0)
    );
}

#[test]
fn colour_range_follows_a_colour_through_shade_but_not_to_another_hue() {
    // A leaf green, the same green in shadow, and the grey-brown of fur.
    let mut picture = Image::new(3, 1);
    picture.set_pixel(0, 0, [133, 150, 76, 255]);
    picture.set_pixel(1, 0, [112, 127, 64, 255]);
    picture.set_pixel(2, 0, [137, 118, 112, 255]);
    let range = MaskShape::ColorRange {
        color: [133, 150, 76],
        fuzziness: 40.0,
    };
    let mask = range.render(&picture, 1.0);
    assert_eq!(mask.get(0, 0), 255);
    assert!(mask.get(1, 0) > 200, "{}", mask.get(1, 0));
    assert_eq!(mask.get(2, 0), 0);
}

#[test]
fn the_sharp_subject_is_told_from_a_soft_backdrop() {
    // A finely checked disc in front of a smooth green ramp.
    let mut picture = Image::new(600, 400);
    picture.for_each_pixel(|x, y, p| {
        let inside = (x as f32 - 300.0).hypot(y as f32 - 220.0) < 120.0;
        let checked = (x / 6 + y / 6) % 2 == 0;
        let [r, g, b] = match (inside, checked) {
            (true, true) => [190, 150, 110],
            (true, false) => [110, 80, 60],
            _ => [60, 110 + (x / 12) as u8, 40],
        };
        p.copy_from_slice(&[r, g, b, 255]);
    });
    let mask = MaskSpec::new(MaskShape::Subject).render(&picture, 1.0);
    for (x, y) in [(300, 220), (210, 220), (300, 120), (300, 320)] {
        assert_eq!(mask.get(x, y), 255, "{x} {y}");
    }
    for (x, y) in [(20, 20), (580, 380), (140, 220), (300, 60)] {
        assert_eq!(mask.get(x, y), 0, "{x} {y}");
    }
    // A flat picture has no subject.
    let flat = Image::filled(100, 100, [90, 90, 90, 255]);
    let none = MaskSpec::new(MaskShape::Subject).render(&flat, 1.0);
    assert_eq!(none.get(50, 50), 0);
}

#[test]
fn a_moved_selection_keeps_its_shape_somewhere_else() {
    let picture = Image::new(100, 100);
    let square = MaskShape::Rect {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
    };
    let moved = MaskSpec::new(square).moved(30.0, 0.0).moved(0.0, 40.0);
    // Two moves are kept as one.
    assert!(matches!(
        &moved.parts[0].shape,
        MaskShape::Moved { mask, x, y }
            if (*x, *y) == (30.0, 40.0) && matches!(mask.parts[0].shape, MaskShape::Rect { .. })
    ));
    let mask = moved.render(&picture, 1.0);
    assert_eq!((mask.get(50, 60), mask.get(20, 20)), (255, 0));
    // A preview at half size moves half as far.
    let small = moved.render(&Image::new(50, 50), 0.5);
    assert_eq!((small.get(25, 30), small.get(10, 10)), (255, 0));
}

#[test]
fn refine_edge_moves_a_rough_outline_onto_the_picture_s_own() {
    // A light disc on a dark ground, selected with a circle three pixels too big.
    let mut picture = Image::new(200, 200);
    picture.for_each_pixel(|x, y, p| {
        let inside = (x as f32 - 100.0).hypot(y as f32 - 100.0) < 60.0;
        let v = if inside { 200 } else { 30 };
        p.copy_from_slice(&[v, v, v, 255]);
    });
    let wide = MaskShape::Ellipse {
        rect: Rect::new(37.0, 37.0, 126.0, 126.0),
    };
    let mut spec = MaskSpec::new(wide);
    assert_eq!(spec.render(&picture, 1.0).get(161, 100), 255);
    spec.refine = 16.0;
    let mask = spec.render(&picture, 1.0);
    // What was taken in of the ground nearly goes.
    assert!(mask.get(161, 100) < 80, "{}", mask.get(161, 100));
    assert_eq!((mask.get(100, 100), mask.get(5, 5)), (255, 0));
    assert!(mask.get(155, 100) > 200, "{}", mask.get(155, 100));
}

#[test]
fn distorting_pins_the_whole_picture_to_four_corners() {
    let picture = Image::filled(100, 100, [200, 40, 40, 255]);
    let corners = [[0.25, 0.0], [0.75, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let out = Filter::Perspective { corners }.apply(&picture, 1.0);
    assert_eq!((out.width, out.height), (100, 100));
    // A trapezium: the upper corners of the box are left empty.
    assert_eq!(out.pixel(5, 5)[3], 0);
    assert_eq!(out.pixel(50, 5), [200, 40, 40, 255]);
    assert_eq!(out.pixel(5, 95)[3], 255);
    // Corners all in a line leave the picture as it was.
    let flat = [[0.0, 0.0]; 4];
    let same = Filter::Perspective { corners: flat }.apply(&picture, 1.0);
    assert_eq!(same.pixel(5, 5)[3], 255);
}

#[test]
fn a_distorted_picture_takes_its_cut_out_with_it() {
    // A dark square on white, pushed into the left half.
    let mut stored = Image::filled(100, 100, [255, 255, 255, 255]);
    stored.for_each_pixel(|x, y, p| {
        if (20..80).contains(&x) && (20..80).contains(&y) {
            p.copy_from_slice(&[0, 0, 0, 255]);
        }
    });
    let half = Filter::Perspective {
        corners: [[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
    };
    let shown = half.apply(&stored, 1.0);
    let dark = MaskShape::Luminosity {
        low: 0.0,
        high: 0.5,
        softness: 0.0,
    };
    let mask = MaskSpec::new(dark).render_distorted(&stored, &shown, 1.0, &half);
    // Found on the stored square, then squeezed like the picture.
    assert_eq!((mask.get(25, 50), mask.get(60, 50)), (255, 0));
    // What was drawn on the picture as shown stays where it was drawn.
    let drawn = MaskShape::Rect {
        rect: Rect::new(60.0, 0.0, 20.0, 100.0),
    };
    let mask = MaskSpec::new(drawn).render_distorted(&stored, &shown, 1.0, &half);
    assert_eq!((mask.get(70, 50), mask.get(30, 50)), (255, 0));
}

#[test]
fn a_plain_edge_is_told_from_a_busy_one() {
    let white = Image::filled(50, 50, [250, 250, 250, 255]);
    assert!(select::plain_rim(&white, 32));
    let mut busy = Image::new(50, 50);
    busy.for_each_pixel(|x, y, p| {
        let v = ((x * 37 + y * 53) % 256) as u8;
        p.copy_from_slice(&[v, 255 - v, v / 2, 255]);
    });
    assert!(!select::plain_rim(&busy, 32));
}

#[cfg(feature = "ai-cutout")]
#[test]
fn focus_goes_to_the_subject_rather_than_to_the_busiest_part() {
    // A plain red disc on the right of a grey wall, and a strip of small coloured
    // checks down the left edge, which has far more contrast than the disc.
    let mut picture = Image::new(400, 300);
    picture.for_each_pixel(|x, y, p| {
        let (dx, dy) = (x as f32 - 290.0, y as f32 - 150.0);
        p.copy_from_slice(&if dx.hypot(dy) < 70.0 {
            [200, 40, 30, 255]
        } else if x < 30 && (x / 3 + y / 3) % 2 == 0 {
            [20, 200, 90, 255]
        } else {
            [180, 180, 175, 255]
        });
    });
    let at = suggest_focus(&picture);
    assert!((at.x - 0.72).abs() < 0.06, "{at:?}");
    assert!((0.35..0.55).contains(&at.y), "{at:?}");
}

#[test]
fn a_colour_range_changes_its_own_colours_and_shares_those_between() {
    let mut ranges = [[0.0; 3]; 6];
    // Reds lose all their colour.
    ranges[0] = [0.0, -100.0, 0.0];
    let adjustment = Adjustment::HueSaturation {
        hue: 0.0,
        saturation: 0.0,
        lightness: 0.0,
        colorize: false,
        ranges,
    };
    let chroma = |rgb: [u8; 3]| {
        let out = adjustment.apply(&Image::filled(1, 1, [rgb[0], rgb[1], rgb[2], 255]));
        let p = out.pixel(0, 0);
        p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap()
    };
    assert_eq!(chroma([200, 40, 40]), 0);
    // Orange lies between reds and yellows, so it keeps about half.
    assert!(
        (60..100).contains(&chroma([200, 120, 40])),
        "{}",
        chroma([200, 120, 40])
    );
    // Yellow, green, blue and grey are left as they were.
    for rgb in [
        [200, 200, 40],
        [40, 200, 40],
        [40, 40, 200],
        [128, 128, 128],
    ] {
        let before = rgb.iter().max().unwrap() - rgb.iter().min().unwrap();
        assert_eq!(chroma(rgb), before, "{rgb:?}");
    }
    // Saved without ranges when there are none, so older files read the same.
    let none = create_step("hue_saturation", &serde_json::json!({"hue": 5.0})).unwrap();
    assert!(!serde_json::to_string(&none).unwrap().contains("ranges"));
}

#[test]
fn a_stored_mask_made_smaller_is_averaged() {
    let mut checks = Mask::new(8, 8);
    checks.for_each(|x, y, v| *v = if (x + y) % 2 == 0 { 255 } else { 0 });
    let spec = MaskSpec::new(MaskShape::bitmap(&checks));
    let small = spec.render(&Image::new(4, 4), 0.5);
    assert!(small.data.iter().all(|&v| v == 128), "{:?}", small.data);
}
