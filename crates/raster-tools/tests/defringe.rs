use raster_tools::{Image, defringe};

/// A grey square on green, its rim blended over four pixels, and the mask of it.
fn cut_out(front: [u8; 3], back: [u8; 3]) -> (Image, Vec<u8>) {
    let mut picture = Image::new(120, 120);
    let mut mask = vec![0u8; 120 * 120];
    picture.for_each_pixel(|x, y, p| {
        let inside = (x.min(119 - x) as f32 - 30.0).min(y.min(119 - y) as f32 - 30.0);
        let share = (inside / 4.0 + 0.5).clamp(0.0, 1.0);
        for c in 0..3 {
            let mixed = back[c] as f32 + (front[c] as f32 - back[c] as f32) * share;
            p[c] = mixed.round() as u8;
        }
        p[3] = 255;
    });
    for (i, a) in mask.iter_mut().enumerate() {
        let (x, y) = (i % 120, i / 120);
        // The mask reaches a little further out than the subject does.
        let inside = (x.min(119 - x) as f32 - 28.0).min(y.min(119 - y) as f32 - 28.0);
        *a = ((inside / 2.0 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
    }
    (picture, mask)
}

#[test]
fn the_backdrop_colour_leaves_the_rim() {
    let (mut picture, mask) = cut_out([150, 140, 130], [60, 160, 40]);
    let before = picture.clone();
    defringe(&mut picture, &mask, 8.0);
    // On the rim the green is gone.
    let greenness = |p: [u8; 4]| i32::from(p[1]) - (i32::from(p[0]) + i32::from(p[2])) / 2;
    assert!(greenness(before.pixel(30, 60)) > 40);
    assert!(
        greenness(picture.pixel(30, 60)) < 12,
        "{:?}",
        picture.pixel(30, 60)
    );
    // Inside and far outside nothing changed.
    assert_eq!(picture.pixel(60, 60), before.pixel(60, 60));
    assert_eq!(picture.pixel(5, 60), before.pixel(5, 60));
}

#[test]
fn a_pale_detail_on_the_rim_stays_pale() {
    let (mut picture, mask) = cut_out([110, 80, 60], [60, 160, 40]);
    for x in 29..33 {
        let i = (60 * 120 + x) * 4;
        picture.data[i..i + 3].copy_from_slice(&[235, 235, 235]);
    }
    defringe(&mut picture, &mask, 8.0);
    assert_eq!(picture.pixel(30, 60), [235, 235, 235, 255]);
}

#[test]
fn odd_input_is_left_alone() {
    let mut picture = Image::filled(3, 3, [10, 20, 30, 255]);
    let same = picture.clone();
    defringe(&mut picture, &[255; 4], 8.0);
    defringe(&mut picture, &[128; 9], f32::NAN);
    defringe(&mut picture, &[128; 9], 1000.0);
    assert_eq!(picture, same);
}
