//! The bundled photos. The app always center-crops an image into its box, so a
//! photo is cropped here until its subject sits in the middle.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;

use image::codecs::jpeg::JpegEncoder;

const FILES: &[(&str, &[u8])] = &[
    (
        "window-tulips",
        include_bytes!("../assets/photos/window-tulips.jpg"),
    ),
    (
        "blue-wall-door",
        include_bytes!("../assets/photos/blue-wall-door.jpg"),
    ),
    (
        "antique-coffee",
        include_bytes!("../assets/photos/antique-coffee.jpg"),
    ),
    (
        "cheetah-cub",
        include_bytes!("../assets/photos/cheetah-cub.jpg"),
    ),
    ("otter", include_bytes!("../assets/photos/otter.jpg")),
    (
        "barred-owl",
        include_bytes!("../assets/photos/barred-owl.jpg"),
    ),
    (
        "flamingos-snow",
        include_bytes!("../assets/photos/flamingos-snow.jpg"),
    ),
    (
        "red-panda",
        include_bytes!("../assets/photos/red-panda.jpg"),
    ),
    ("sloth", include_bytes!("../assets/photos/sloth.jpg")),
    (
        "leopard-cub",
        include_bytes!("../assets/photos/leopard-cub.jpg"),
    ),
    (
        "pottery-hands",
        include_bytes!("../assets/photos/pottery-hands.jpg"),
    ),
    (
        "daisy-tin",
        include_bytes!("../assets/photos/daisy-tin.jpg"),
    ),
    (
        "cafe-counter",
        include_bytes!("../assets/photos/cafe-counter.jpg"),
    ),
    (
        "microphone",
        include_bytes!("../assets/photos/microphone.jpg"),
    ),
    (
        "fireworks",
        include_bytes!("../assets/photos/fireworks.jpg"),
    ),
    (
        "house-plant",
        include_bytes!("../assets/photos/house-plant.jpg"),
    ),
    (
        "kiln-shelves",
        include_bytes!("../assets/photos/kiln-shelves.jpg"),
    ),
    (
        "mug-shelf",
        include_bytes!("../assets/photos/mug-shelf.jpg"),
    ),
    (
        "bud-vases",
        include_bytes!("../assets/photos/bud-vases.jpg"),
    ),
    ("bowls", include_bytes!("../assets/photos/bowls.jpg")),
    ("plate", include_bytes!("../assets/photos/plate.jpg")),
];

pub struct Cropped {
    /// JPEG file.
    pub data: Vec<u8>,
    pub size: (f32, f32),
}

#[derive(Default)]
pub struct Photos {
    cache: RefCell<HashMap<String, Rc<Cropped>>>,
}

impl Photos {
    /// `focal` is the subject's position as fractions of the original picture.
    pub fn get(&self, name: &str, focal: (f32, f32)) -> Rc<Cropped> {
        let key = format!("{name}@{},{}", focal.0, focal.1);
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let bytes = FILES.iter().find(|f| f.0 == name).expect("unknown photo").1;
        let full = image::load_from_memory(bytes).expect("bundled photo decodes");
        // Largest crop centered on the subject, but never less than half a side.
        let span = |f: f32| (2.0 * f.min(1.0 - f)).clamp(0.5, 1.0);
        let (w, h) = (full.width() as f32, full.height() as f32);
        let (cw, ch) = (span(focal.0) * w, span(focal.1) * h);
        let x = (focal.0 * w - cw / 2.0).clamp(0.0, w - cw);
        let y = (focal.1 * h - ch / 2.0).clamp(0.0, h - ch);
        let part = full
            .crop_imm(x as u32, y as u32, cw as u32, ch as u32)
            .to_rgb8();
        let data = if (cw, ch) == (w, h) {
            bytes.to_vec()
        } else {
            let mut data = Vec::new();
            JpegEncoder::new_with_quality(Cursor::new(&mut data), 86)
                .encode_image(&part)
                .expect("JPEG encodes");
            data
        };
        let cropped = Rc::new(Cropped {
            data,
            size: (part.width() as f32, part.height() as f32),
        });
        self.cache.borrow_mut().insert(key, cropped.clone());
        cropped
    }
}
