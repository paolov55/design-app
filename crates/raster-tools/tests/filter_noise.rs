use raster_tools::{Filter, Image};

/// Two flat halves, a grey-blue and a warm orange, with grain that is the same each run.
fn noisy(clean: &Image, amount: i32) -> Image {
    let mut img = clean.clone();
    let mut state = 7u32;
    for p in img.data.chunks_exact_mut(4) {
        for c in &mut p[..3] {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (state >> 16) as i32 % (2 * amount + 1) - amount;
            *c = (i32::from(*c) + n).clamp(0, 255) as u8;
        }
    }
    img
}

fn halves(w: u32, h: u32) -> Image {
    let mut img = Image::new(w, h);
    img.for_each_pixel(|x, _, p| {
        let c = if x < w / 2 {
            [60, 80, 110, 255]
        } else {
            [200, 140, 70, 255]
        };
        p.copy_from_slice(&c);
    });
    img
}

fn error(a: &Image, b: &Image, columns: std::ops::Range<u32>) -> f32 {
    let (mut sum, mut n) = (0u64, 0u64);
    for y in 0..a.height {
        for x in columns.clone() {
            for c in 0..3 {
                sum += u64::from(a.pixel(x, y)[c].abs_diff(b.pixel(x, y)[c]));
                n += 1;
            }
        }
    }
    sum as f32 / n as f32
}

fn reduce(image: &Image, luminance: f32, color: f32, scale: f32) -> Image {
    Filter::ReduceNoise { luminance, color }.apply(image, scale)
}

#[test]
fn grain_goes_and_the_edge_stays() {
    // Taller than one band, so the joins between bands are covered too.
    let clean = halves(120, 600);
    let grainy = noisy(&clean, 18);
    let out = reduce(&grainy, 60.0, 80.0, 1.0);
    let (before, after) = (error(&grainy, &clean, 0..120), error(&out, &clean, 0..120));
    assert!(after < before * 0.4, "{after} against {before}");
    // Right beside the edge the two colours have not run into each other.
    for x in [58..60, 60..62] {
        let e = error(&out, &clean, x.clone());
        assert!(e < 10.0, "edge at {x:?}: {e}");
    }
    // Bands leave no seam.
    let seam = error(&out, &clean, 0..50);
    assert!(seam < 7.0, "{seam}");
    assert!(reduce(&grainy, 60.0, 80.0, 1.0) == out);
    assert!(reduce(&grainy, 0.0, 0.0, 1.0) == grainy);
}

#[test]
fn colour_blotches_alone_can_be_removed() {
    let clean = halves(80, 80);
    let grainy = noisy(&clean, 18);
    let out = reduce(&grainy, 0.0, 100.0, 1.0);
    // Brightness is left as it was.
    let light =
        |p: [u8; 4]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
    assert!((light(out.pixel(20, 20)) - light(grainy.pixel(20, 20))).abs() < 2.0);
    let tint = |img: &Image| {
        (0..30)
            .map(|x| {
                let p = img.pixel(x, 40);
                (i32::from(p[0]) - i32::from(p[2]) + 50).unsigned_abs()
            })
            .sum::<u32>()
    };
    assert!(tint(&out) * 2 < tint(&grainy));
}

#[test]
fn see_through_pixels_stay_so_and_do_not_bleed() {
    let mut img = Image::filled(40, 40, [200, 200, 200, 255]);
    img.for_each_pixel(|x, _, p| {
        if x < 20 {
            p.copy_from_slice(&[0, 0, 0, 0]);
        }
    });
    let out = reduce(&img, 100.0, 100.0, 1.0);
    assert_eq!(out.pixel(5, 5), [0, 0, 0, 0]);
    assert_eq!(out.pixel(20, 5), [200, 200, 200, 255]);
}

/// The error against the clean photo, before and after, on a real picture:
/// `cargo test --release -p raster-tools --test filter_noise -- --ignored --nocapture`.
#[test]
#[ignore = "prints figures"]
fn on_a_photo() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/noise-probe.rgba");
    let data = std::fs::read(path).expect("write 1000x667 RGBA to target/noise-probe.rgba");
    let clean = Image::from_rgba8(1000, 667, data).unwrap();
    for amount in [8, 16, 30] {
        let grainy = noisy(&clean, amount);
        print!("grain {amount}: {:.2}", error(&grainy, &clean, 0..1000));
        for strength in [20.0, 40.0, 60.0] {
            let started = std::time::Instant::now();
            let out = reduce(&grainy, strength, 60.0, 1.0);
            print!(
                " | {strength}: {:.2} ({:?})",
                error(&out, &clean, 0..1000),
                started.elapsed()
            );
        }
        let median = Filter::Median { radius: 1.0 }.apply(&grainy, 1.0);
        println!(" | median {:.2}", error(&median, &clean, 0..1000));
    }
}

#[test]
fn a_motion_blur_longer_than_the_picture_stops_at_its_edges() {
    let mut flat = Image::new(5, 4);
    flat.for_each_pixel(|_, _, p| p.copy_from_slice(&[90, 140, 200, 180]));
    for angle in [0.0, 30.0, 90.0, -135.0] {
        let blur = Filter::MotionBlur {
            angle,
            distance: 40.0,
        };
        assert_eq!(blur.apply(&flat, 1.0), flat, "{angle}");
    }
}
