//! Object removal with the LaMa network, run on the person's own computer.
//!
//! The weights are too large to ship inside the app, which downloads them the first time the
//! tool is asked for: see [`URL`] and `model/NOTICE`. Nothing about the picture is sent
//! anywhere. This crate only runs the network; it does no downloading and reads no files.

use std::sync::Mutex;

use tract_onnx::prelude::*;

/// The network reads and writes pictures this many pixels a side.
pub const SIDE: u32 = 512;

/// Where the weights come from: one fixed revision, so the file cannot change under us.
pub const URL: &str = "https://huggingface.co/Carve/LaMa-ONNX/resolve/c3c0c9e468934d62e79c329e35d82dd09ff8c444/lama_fp32.onnx";

/// The name of that place, to tell the person before anything is fetched from it.
pub const HOST: &str = "huggingface.co";

/// How long the weights are, in bytes.
pub const BYTES: u64 = 208_044_816;

/// What the weights hash to. A file that does not is not to be used.
pub const SHA256: &str = "1faef5301d78db7dda502fe59966957ec4b79dd64e16f03ed96913c7a4eb68d6";

/// The name to keep them under, which changes when the revision does.
pub const FILE: &str = "lama-fp32-c3c0c9e4.onnx";

/// The network takes a lot of memory while it works, so only one run at a time.
static BUSY: Mutex<()> = Mutex::new(());

/// Draws the pixels marked in `hole` anew from the others. `rgb` and `hole` hold a [`SIDE`]
/// x [`SIDE`] picture row by row; so does the answer. `weights` is the content of the file
/// at [`URL`], which the caller has checked. `None` if this build cannot run it.
///
/// Takes a few seconds: call it away from the window.
pub fn redraw(weights: &[u8], rgb: &[[u8; 3]], hole: &[bool]) -> Option<Vec<[u8; 3]>> {
    let side = SIDE as usize;
    if rgb.len() != side * side || hole.len() != rgb.len() {
        return None;
    }
    let _one_at_a_time = BUSY.lock().unwrap_or_else(|held| held.into_inner());
    let network = onnx()
        .model_for_read(&mut &weights[..])
        .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, side, side]).into()))
        .and_then(|m| m.with_input_fact(1, f32::fact([1, 1, side, side]).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .ok()?;
    let image = tract_ndarray::Array4::from_shape_fn((1, 3, side, side), |(_, c, y, x)| {
        f32::from(rgb[y * side + x][c]) / 255.0
    });
    let mask = tract_ndarray::Array4::from_shape_fn((1, 1, side, side), |(_, _, y, x)| {
        if hole[y * side + x] { 1.0f32 } else { 0.0 }
    });
    let outputs = network
        .run(tvec!(Tensor::from(image).into(), Tensor::from(mask).into()))
        .ok()?;
    let found = outputs.first()?.to_plain_array_view::<f32>().ok()?;
    if found.shape() != [1, 3, side, side] {
        return None;
    }
    Some(
        (0..side * side)
            .map(|i| {
                [0, 1, 2].map(|c| found[[0, c, i / side, i % side]].round().clamp(0.0, 255.0) as u8)
            })
            .collect(),
    )
}
