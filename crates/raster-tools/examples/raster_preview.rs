//! Writes a contact sheet of tools applied to a synthetic photo (or to a PNG you pass):
//! `cargo run --example raster_preview -- [photo.png] [out.png]`

use raster_tools::*;

fn synthetic() -> Image {
    let mut img = Image::new(480, 360);
    img.for_each_pixel(|x, y, p| {
        let (fx, fy) = (x as f32, y as f32);
        let mut c = [90.0 + fy * 0.25, 140.0 + fy * 0.15, 215.0 - fy * 0.1];
        if fy > 250.0 {
            c = [
                70.0 + (fx / 9.0).sin() * 12.0,
                120.0 + (fy / 5.0).cos() * 14.0,
                60.0,
            ];
        }
        if (fx - 330.0).hypot(fy - 90.0) < 42.0 {
            c = [250.0, 215.0, 120.0];
        }
        if (fx - 170.0).hypot((fy - 215.0) * 0.8) < 65.0 {
            let shade = 1.0 - (fx - 140.0).hypot(fy - 180.0) / 190.0;
            c = [215.0 * shade, 70.0 * shade, 60.0 * shade];
        }
        p.copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
    });
    img
}

fn load(path: &str) -> Result<Image, Box<dyn std::error::Error>> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path)?));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return Err("use a colour PNG".into());
    }
    Image::from_rgba8(info.width, info.height, buf).ok_or_else(|| "bad size".into())
}

fn save(path: &str, image: &Image) -> Result<(), Box<dyn std::error::Error>> {
    let mut encoder = png::Encoder::new(std::fs::File::create(path)?, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&image.data)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let photo = match args.first() {
        Some(path) => load(path)?,
        None => synthetic(),
    };
    let (w, h) = (photo.width, photo.height);
    let one = |step: Step| {
        render(
            &photo,
            &EditStack {
                steps: vec![step.into()],
            },
            1.0,
        )
    };
    let tool = |id: &str, params: serde_json::Value| one(create_step(id, &params).expect(id));
    let centre = Point::new(w as f32 * 0.36, h as f32 * 0.6);

    let tiles: Vec<Image> = vec![
        photo.clone(),
        tool("exposure", serde_json::json!({"exposure": 0.8})),
        tool("brightness_contrast", serde_json::json!({"contrast": 45})),
        tool("hue_saturation", serde_json::json!({"hue": 120})),
        tool("temperature", serde_json::json!({"temperature": 60})),
        tool("black_and_white", serde_json::Value::Null),
        one(Step::from(Adjustment::Curves {
            rgb: vec![(0.0, 0.0), (64.0, 40.0), (192.0, 220.0), (255.0, 255.0)],
            red: vec![],
            green: vec![],
            blue: vec![],
        })),
        tool(
            "gradient_map",
            serde_json::json!({"stops": [[0, [30, 10, 80]], [1, [255, 200, 120]]]}),
        ),
        tool("gaussian_blur", serde_json::json!({"radius": 6})),
        tool(
            "motion_blur",
            serde_json::json!({"distance": 40, "angle": 20}),
        ),
        tool("pixelate", serde_json::json!({"size": 14})),
        tool("vignette", serde_json::json!({"amount": -70})),
        tool("emboss", serde_json::json!({"height": 2})),
        one(Step::from(Adjustment::BlackAndWhite {
            reds: 40.0,
            yellows: 60.0,
            greens: 40.0,
            cyans: 60.0,
            blues: 20.0,
            magentas: 80.0,
            tint: None,
        })
        .masked(MaskSpec {
            feather: 6.0,
            invert: true,
            ..MaskSpec::new(MaskShape::Ellipse {
                rect: Rect::new(centre.x - 75.0, centre.y - 90.0, 150.0, 180.0),
            })
        })),
        one(Step::new(Op::Gradient {
            from: Point::new(0.0, h as f32),
            to: Point::new(0.0, h as f32 * 0.4),
            stops: vec![(0.0, [0, 0, 0, 220]), (1.0, [0, 0, 0, 0])],
        })),
        transform::render_framing(
            &photo,
            &Framing {
                crop: Some(straighten_crop(w, h, 12.0, w as f32 / h as f32)),
                angle: 12.0,
                ..Default::default()
            },
            1.0,
            w,
            h,
        ),
    ];

    let cols = 4;
    let rows = tiles.len().div_ceil(cols as usize) as u32;
    let mut sheet = Image::filled(cols * (w + 8), rows * (h + 8), [30, 31, 34, 255]);
    for (i, tile) in tiles.iter().enumerate() {
        let (col, row) = (i as u32 % cols, i as u32 / cols);
        composite(
            &mut sheet,
            tile,
            (col * (w + 8) + 4) as i64,
            (row * (h + 8) + 4) as i64,
            BlendMode::Normal,
            1.0,
            None,
        );
    }
    let out = args.get(1).map_or("preview.png", String::as_str);
    save(out, &sheet)?;
    println!("wrote {out}");
    Ok(())
}
