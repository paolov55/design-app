//! Points and rectangles in pixels. Origin is top-left, y grows downwards.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn scaled(&self, s: f32) -> Rect {
        Rect::new(self.x * s, self.y * s, self.w * s, self.h * s)
    }
    /// Integer pixel bounds, padded and clipped to a `width` x `height` image: `(x0, y0, x1, y1)`.
    pub fn pixel_bounds(&self, pad: f32, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let clamp = |v: f32, max: u32| v.clamp(0.0, max as f32) as u32;
        (
            clamp((self.x - pad).floor(), width),
            clamp((self.y - pad).floor(), height),
            clamp((self.x + self.w + pad).ceil(), width),
            clamp((self.y + self.h + pad).ceil(), height),
        )
    }
}
