//! Where the subject of a picture is, as the small U²-Netp network sees it.
//!
//! The network and its weights ship inside the app and run on the person's own
//! computer; nothing is sent anywhere. See `model/NOTICE` for where they come from.

use std::sync::OnceLock;

use tract_onnx::prelude::*;

/// The network reads pictures squashed to this many pixels a side.
pub const SIDE: usize = 320;

const WEIGHTS: &[u8] = include_bytes!("../model/u2netp.onnx");

type Network = std::sync::Arc<TypedRunnableModel>;

/// Built once, on first use; `None` if this build cannot run it.
fn network() -> Option<&'static Network> {
    static NETWORK: OnceLock<Option<Network>> = OnceLock::new();
    NETWORK
        .get_or_init(|| {
            let shape = f32::fact([1, 3, SIDE, SIDE]);
            onnx()
                .model_for_read(&mut &WEIGHTS[..])
                .and_then(|m| m.with_input_fact(0, shape.into()))
                .and_then(|m| m.into_optimized())
                .and_then(|m| m.into_runnable())
                .ok()
        })
        .as_ref()
}

/// How much each point of a [`SIDE`] x [`SIDE`] picture belongs to the subject,
/// 0 to 1 as the network gives it. `rgb` holds the picture row by row.
pub fn saliency(rgb: &[[u8; 3]]) -> Option<Vec<f32>> {
    if rgb.len() != SIDE * SIDE {
        return None;
    }
    // As the network was trained: brightest value to 1, then ImageNet's levels.
    let top = f32::from(rgb.iter().flatten().copied().max().unwrap_or(0).max(1));
    let (mean, spread) = ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225]);
    let input = tract_ndarray::Array4::from_shape_fn((1, 3, SIDE, SIDE), |(_, c, y, x)| {
        (f32::from(rgb[y * SIDE + x][c]) / top - mean[c]) / spread[c]
    });
    let outputs = network()?.run(tvec!(Tensor::from(input).into())).ok()?;
    let found = outputs.first()?.to_plain_array_view::<f32>().ok()?;
    (found.len() == SIDE * SIDE).then(|| found.iter().copied().collect())
}
