#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;

use design_export::Raster;
use design_export::scene::{Content, FontFace, Node, Scene, Shape, Text, TextRun};

/// One of the fonts bundled with the app.
pub fn font_bytes() -> Vec<u8> {
    include_bytes!("../../../../assets/fonts/Inter-Regular.ttf").to_vec()
}

pub fn face(data: Vec<u8>) -> FontFace {
    FontFace {
        family: "Test Sans".into(),
        weight: 400,
        italic: false,
        data: Arc::new(data),
        index: 0,
    }
}

pub fn run(text: &str, x: f32, y: f32) -> TextRun {
    TextRun {
        text: text.into(),
        x,
        y,
        width: None,
        font: 0,
        size: 24.0,
        fill: [0, 0, 0, 255].into(),
        stroke: None,
        letter_spacing: 0.0,
        underline: false,
        strikethrough: false,
    }
}

pub fn scene() -> Scene {
    Scene {
        width: 200.0,
        height: 100.0,
        background: Some([255, 255, 255, 255]),
        fonts: vec![face(font_bytes())],
        nodes: vec![
            Node::shape(
                "Card",
                Shape::Rect {
                    x: 10.0,
                    y: 10.0,
                    w: 180.0,
                    h: 80.0,
                    radius: 8.0,
                },
                [200, 220, 255, 255],
            ),
            Node::new(
                "Title <&>",
                Content::Text(Text {
                    align: Default::default(),
                    runs: vec![run("Hello & goodbye", 20.0, 50.0)],
                }),
            ),
        ],
    }
}

pub fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Raster {
    Raster::from_rgba8(w, h, rgba.repeat((w * h) as usize)).unwrap()
}

/// Repeatable noise, which compresses badly.
pub fn noise(w: u32, h: u32) -> Raster {
    let mut state = 0x2545_f491u32;
    let data = (0..w * h)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let [r, g, b, _] = state.to_le_bytes();
            [r, g, b, 255]
        })
        .collect();
    Raster::from_rgba8(w, h, data).unwrap()
}

pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("design-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
