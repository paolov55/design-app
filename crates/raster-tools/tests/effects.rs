use raster_tools::effects::*;
use raster_tools::{BlendMode, Image, Rect, select};

/// A red square of 40x40 with no margin around it.
fn square() -> Image {
    Image::filled(40, 40, [200, 0, 0, 255])
}

fn parse(json: &str) -> Effect {
    serde_json::from_str(json).unwrap()
}

fn all() -> Vec<Effect> {
    [
        "drop_shadow",
        "inner_shadow",
        "outer_glow",
        "inner_glow",
        "stroke",
        "color_overlay",
        "gradient_overlay",
        "bevel_emboss",
    ]
    .iter()
    .map(|t| parse(&format!(r#"{{"type":"{t}"}}"#)))
    .collect()
}

/// Pixel at layer coordinates.
fn at(r: &Rendered, x: i64, y: i64) -> [u8; 4] {
    r.image
        .pixel((x - r.offset_x) as u32, (y - r.offset_y) as u32)
}

#[test]
fn defaults_round_trip() {
    for e in all() {
        let back: Effect = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(e, back);
    }
    let style: LayerStyle = serde_json::from_str("{}").unwrap();
    assert_eq!(style.fill_opacity, 1.0);
}

#[test]
fn no_effects_returns_the_layer() {
    let r = apply_effects(&square(), &[], 1.0);
    assert_eq!((r.offset_x, r.offset_y, r.image), (0, 0, square()));
}

#[test]
fn listed_order_does_not_matter() {
    let mut list = all();
    let a = apply_effects(&square(), &list, 1.0);
    list.reverse();
    assert_eq!(a, apply_effects(&square(), &list, 1.0));
}

#[test]
fn drop_shadow_falls_away_from_the_light_and_pads_the_image() {
    let r = apply_effects(
        &square(),
        &[parse(
            r#"{"type":"drop_shadow","angle":90,"distance":10,"size":0}"#,
        )],
        1.0,
    );
    assert!(r.offset_x <= -10 && r.offset_y == r.offset_x);
    assert_eq!(r.image.width as i64, 40 - 2 * r.offset_x);
    assert!(at(&r, 20, 45)[3] > 180);
    assert_eq!(at(&r, 20, -5)[3], 0);
    assert_eq!(at(&r, 20, 20), [200, 0, 0, 255]);
    // Preview scale shrinks the distance.
    let half = apply_effects(
        &square(),
        &[parse(
            r#"{"type":"drop_shadow","angle":90,"distance":10,"size":0}"#,
        )],
        0.5,
    );
    assert!(at(&half, 20, 43)[3] > 180);
    assert_eq!(at(&half, 20, 46)[3], 0);
}

#[test]
fn stroke_positions() {
    let green = |position: &str| {
        let e = parse(&format!(
            r#"{{"type":"stroke","width":4,"color":[0,255,0],"position":"{position}"}}"#
        ));
        apply_effects(&square(), &[e], 1.0)
    };
    let out = green("outside");
    assert_eq!(at(&out, -4, 20), [0, 255, 0, 255]);
    assert_eq!(at(&out, -5, 20)[3], 0);
    assert_eq!(at(&out, 0, 20), [200, 0, 0, 255]);
    let ins = green("inside");
    assert_eq!(ins.offset_x, 0);
    assert_eq!(at(&ins, 3, 20), [0, 255, 0, 255]);
    assert_eq!(at(&ins, 4, 20), [200, 0, 0, 255]);
    let mid = green("center");
    assert_eq!(at(&mid, -2, 20), [0, 255, 0, 255]);
    assert_eq!(at(&mid, 1, 20), [0, 255, 0, 255]);
    assert_eq!(at(&mid, 2, 20), [200, 0, 0, 255]);
    assert_eq!(at(&mid, -3, 20)[3], 0);
}

#[test]
fn outside_stroke_meets_an_anti_aliased_edge_without_a_seam() {
    let mask = select::ellipse(60, 60, Rect::new(5.0, 5.0, 50.0, 50.0));
    let mut disc = Image::new(60, 60);
    disc.for_each_pixel(|x, y, p| p.copy_from_slice(&[255, 0, 0, mask.get(x, y)]));
    let r = apply_effects(
        &disc,
        &[parse(r#"{"type":"stroke","width":3,"color":[0,0,255]}"#)],
        1.0,
    );
    for x in 3..30 {
        assert_eq!(at(&r, x, 30)[3], 255, "gap at {x}");
    }
}

#[test]
fn fill_opacity_keeps_effects() {
    let style = LayerStyle {
        effects: vec![
            parse(r#"{"type":"stroke","width":3,"color":[0,0,255]}"#),
            parse(r#"{"type":"drop_shadow"}"#),
        ],
        fill_opacity: 0.0,
    };
    let r = style.render(&square(), 1.0);
    assert_eq!(
        at(&r, 20, 20)[3],
        0,
        "the shadow is knocked out behind the layer"
    );
    assert_eq!(at(&r, -2, 20)[3], 255);
    let overlay = LayerStyle {
        effects: vec![parse(r#"{"type":"color_overlay","color":[0,255,0]}"#)],
        fill_opacity: 0.0,
    };
    assert_eq!(
        at(&overlay.render(&square(), 1.0), 20, 20),
        [0, 255, 0, 255]
    );
}

#[test]
fn inner_effects_stay_inside_and_work_on_full_bleed_layers() {
    let white = Image::filled(60, 60, [255; 4]);
    let r = apply_effects(
        &white,
        &[parse(
            r#"{"type":"inner_shadow","angle":90,"distance":8,"size":4}"#,
        )],
        1.0,
    );
    assert_eq!((r.offset_x, r.image.width), (0, 60));
    assert!(at(&r, 30, 1)[0] < 100, "shadow along the top");
    assert_eq!(at(&r, 30, 30), [255; 4]);
    assert_eq!(at(&r, 30, 58), [255; 4]);
    let g = apply_effects(
        &square(),
        &[parse(
            r#"{"type":"inner_glow","color":[0,0,255],"blend":"normal","opacity":1}"#,
        )],
        1.0,
    );
    assert!(at(&g, 0, 20)[2] > 100);
    assert_eq!(at(&g, 20, 20), [200, 0, 0, 255]);
}

#[test]
fn bevel_lights_the_side_facing_the_light() {
    let grey = Image::filled(60, 60, [128, 128, 128, 255]);
    let r = apply_effects(&grey, &[parse(r#"{"type":"bevel_emboss","size":10}"#)], 1.0);
    assert!(at(&r, 30, 3)[0] > 150);
    assert!(at(&r, 30, 56)[0] < 100);
    assert_eq!(at(&r, 30, 30), [128, 128, 128, 255]);
    for style in ["outer_bevel", "emboss"] {
        let e = parse(&format!(
            r#"{{"type":"bevel_emboss","size":10,"style":"{style}"}}"#
        ));
        let r = apply_effects(&grey, &[e], 1.0);
        assert!(r.offset_x < 0);
        assert!(at(&r, 30, -3)[3] > 0 && at(&r, 30, 62)[3] > 0, "{style}");
    }
}

#[test]
fn gradient_overlay_runs_along_its_angle() {
    let r = apply_effects(
        &square(),
        &[parse(r#"{"type":"gradient_overlay","angle":0}"#)],
        1.0,
    );
    assert!(at(&r, 0, 20)[0] < 10);
    assert!(at(&r, 39, 20)[0] > 245);
}

#[test]
fn draw_blends_shadows_with_the_backdrop() {
    let mut base = Image::filled(100, 100, [100, 200, 100, 255]);
    let style = LayerStyle {
        effects: vec![parse(
            r#"{"type":"drop_shadow","angle":180,"distance":10,"size":0,"opacity":1,"color":[128,128,128]}"#,
        )],
        fill_opacity: 1.0,
    };
    style.draw(&mut base, &square(), 20, 20, 1.0, BlendMode::Normal, 1.0);
    assert_eq!(base.pixel(65, 40), [50, 100, 50, 255], "multiplied");
    assert_eq!(base.pixel(40, 40), [200, 0, 0, 255]);
    assert_eq!(base.pixel(5, 5), [100, 200, 100, 255]);
    // Off-canvas positions are clipped.
    style.draw(&mut base, &square(), -500, 900, 1.0, BlendMode::Normal, 1.0);
}

#[test]
fn a_faded_layer_does_not_show_the_shadow_it_hides() {
    let style = LayerStyle {
        effects: vec![parse(
            r#"{"type":"drop_shadow","angle":180,"distance":10,"size":0,"opacity":1,"color":[0,0,0]}"#,
        )],
        fill_opacity: 1.0,
    };
    let mut base = Image::filled(100, 100, [255, 255, 255, 255]);
    style.draw(&mut base, &square(), 20, 20, 1.0, BlendMode::Normal, 0.5);
    assert_eq!(
        base.pixel(55, 40),
        [228, 128, 128, 255],
        "no black under it"
    );
    assert_eq!(
        base.pixel(65, 40),
        [128, 128, 128, 255],
        "the shadow fades too"
    );
    assert_eq!(base.pixel(5, 5), [255, 255, 255, 255]);
    // The same on nothing: colour and alpha both come out right.
    let mut clear = Image::new(100, 100);
    style.draw(&mut clear, &square(), 20, 20, 1.0, BlendMode::Normal, 0.5);
    assert_eq!(clear.pixel(55, 40), [200, 0, 0, 128]);
    assert_eq!(clear.pixel(65, 40), [0, 0, 0, 128]);
}

#[test]
fn a_layer_that_blends_mixes_with_what_is_under_its_shadow() {
    let style = LayerStyle {
        effects: vec![parse(
            r#"{"type":"drop_shadow","angle":180,"distance":10,"size":0,"opacity":1,"color":[0,0,0]}"#,
        )],
        fill_opacity: 1.0,
    };
    let white = Image::filled(40, 40, [255, 255, 255, 255]);
    let mut base = Image::filled(100, 100, [200, 100, 50, 255]);
    style.draw(&mut base, &white, 20, 20, 1.0, BlendMode::Difference, 1.0);
    // The shadow would turn black under the layer, and the layer white.
    assert_eq!(base.pixel(55, 40), [55, 155, 205, 255]);
    assert_eq!(base.pixel(65, 40), [0, 0, 0, 255], "the shadow beside it");
}

#[test]
fn a_shadow_drawn_on_its_own_looks_the_same_under_its_layer() {
    let shadow = parse(
        r#"{"type":"drop_shadow","angle":180,"distance":10,"size":0,"opacity":0.8,"color":[0,0,0]}"#,
    );
    let style = LayerStyle {
        effects: vec![shadow],
        fill_opacity: 1.0,
    };
    let bare = LayerStyle {
        effects: Vec::new(),
        fill_opacity: 1.0,
    };
    // A see-through layer, drawn faded and not.
    let glass = Image::filled(40, 40, [200, 0, 0, 100]);
    for opacity in [1.0, 0.5] {
        let mut whole = Image::filled(100, 100, [255, 255, 255, 255]);
        style.draw(&mut whole, &glass, 20, 20, 1.0, BlendMode::Normal, opacity);
        let mut parts = Image::filled(100, 100, [255, 255, 255, 255]);
        style.draw_behind(&mut parts, &glass, 20, 20, 1.0, opacity, opacity);
        bare.draw(&mut parts, &glass, 20, 20, 1.0, BlendMode::Normal, opacity);
        for x in [25, 55, 65] {
            let (a, b) = (whole.pixel(x, 40), parts.pixel(x, 40));
            let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
            assert!(near, "at {x}, opacity {opacity}: {a:?} and {b:?}");
        }
    }
}

#[test]
fn hostile_values_do_not_panic_or_exhaust_memory() {
    let mut list = Vec::new();
    for t in [
        "drop_shadow",
        "inner_shadow",
        "outer_glow",
        "inner_glow",
        "stroke",
        "gradient_overlay",
        "bevel_emboss",
    ] {
        list.push(parse(&format!(
            r#"{{"type":"{t}","size":1e30,"distance":1e30,"spread":-5,"width":1e30,"opacity":9,"angle":1e30,"depth":1e30,"range":0,"scale":0,"soften":1e30,"altitude":1e30}}"#
        )));
    }
    let r = apply_effects(&Image::filled(8, 8, [1, 2, 3, 255]), &list, 1.0);
    assert!(r.image.width < 3000);
    for scale in [f32::NAN, -1.0, 0.0, f32::INFINITY, 1e-9] {
        apply_effects(&square(), &all(), scale);
    }
    apply_effects(&Image::new(0, 0), &all(), 1.0);
    apply_effects(&Image::new(5, 0), &all(), 1.0);
    apply_effects(&Image::new(9, 9), &all(), 1.0);
    let nan = Effect::DropShadow(Shadow {
        size: f32::NAN,
        distance: f32::NAN,
        opacity: f32::NAN,
        ..Default::default()
    });
    apply_effects(&square(), &[nan], 1.0);
}
