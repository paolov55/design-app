//! Keeps words readable where a format's layout lays the photo behind them: a
//! shade on the photo, on the side the words are, and light type for words that
//! were dark. Both belong to the layout and go when another one is chosen; what
//! the person sets for the format comes on top.

use raster_tools::effects::GradientOverlay;
use raster_tools::{BlendMode, Effect};

use crate::adapt::LayoutOption;
use crate::geom::Rect;
use crate::model::{Document, FormatId, LayerKind};
use crate::props::{FillStyle, Overrides, Rgba};

/// What the shade multiplies the photo by at its darkest: white type on the
/// palest photo still stands out by more than 4.5 to 1.
const SHADE: [u8; 3] = [105, 105, 105];

impl Document {
    /// Sets what `format`'s layout changes in the look of its layers.
    pub(crate) fn dress(&mut self, format: FormatId) {
        for layer in &mut self.layers {
            if let Some(p) = layer.placements.get_mut(&format) {
                p.styled = Overrides::default();
            }
        }
        let Some(f) = self.format(format) else {
            return;
        };
        if f.arrangement != LayoutOption::PictureBehind {
            return;
        }
        let (w, h) = (f.width as f32, f.height as f32);
        let covers = |r: Rect| r.w >= 0.98 * w && r.h >= 0.98 * h;
        let picture = self.layers.iter().rposition(|l| {
            l.kind == LayerKind::Image
                && l.props(format).visible
                && l.placements.get(&format).is_some_and(|p| covers(p.rect))
        });
        let Some(picture) = picture else {
            return;
        };

        // What is drawn over the photo, and the opaque things some of it sits on.
        let mut panels: Vec<Rect> = Vec::new();
        let mut bare: Vec<Rect> = Vec::new();
        let mut light: Vec<usize> = Vec::new();
        for (i, layer) in self.layers.iter().enumerate().skip(picture + 1) {
            let Some(p) = layer.placements.get(&format) else {
                continue;
            };
            let props = layer.props(format);
            if !props.visible {
                continue;
            }
            let (cx, cy) = p.rect.center();
            let on_panel = panels.iter().any(|r| r.contains(cx, cy));
            match layer.kind {
                LayerKind::Rect | LayerKind::Ellipse | LayerKind::Path => {
                    let opaque = f32::from(props.fill[3]) * props.opacity >= 190.0;
                    if opaque && !covers(p.rect) {
                        panels.push(p.rect);
                    }
                }
                LayerKind::Text | LayerKind::Image if !on_panel => {
                    bare.push(p.rect);
                    if layer.kind == LayerKind::Text {
                        light.push(i);
                    }
                }
                _ => {}
            }
        }
        let Some(words) = bare.into_iter().reduce(|a, b| a.union(&b)) else {
            return;
        };

        for i in light {
            let layer = &mut self.layers[i];
            let props = layer.props(format);
            let Some(p) = layer.placements.get_mut(&format) else {
                continue;
            };
            if props.fill_style == FillStyle::Solid && dark(props.fill) {
                p.styled.fill = Some([255, 255, 255, props.fill[3]]);
            }
            let mut runs = props.runs;
            let mut changed = false;
            for run in &mut runs {
                if run.fill.is_some_and(dark) {
                    run.fill = None;
                    changed = true;
                }
            }
            if changed {
                p.styled.runs = Some(runs);
            }
        }

        // Words are meant to run over the photo now, not round it.
        let mut wrap = self.layers[picture].props(format).wrap;
        if wrap.on
            && let Some(p) = self.layers[picture].placements.get_mut(&format)
        {
            wrap.on = false;
            p.styled.wrap = Some(wrap);
        }

        let mut effects = self.layers[picture].props(format).effects;
        effects.push(Effect::GradientOverlay(shade(words, w, h)));
        if let Some(p) = self.layers[picture].placements.get_mut(&format) {
            p.styled.effects = Some(effects);
        }
    }
}

/// Whether a colour would be hard to read on the shade.
fn dark(c: Rgba) -> bool {
    let linear = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2]) < 0.35
}

/// A shade from the side of a `w` by `h` canvas that `words` are nearest to,
/// as far as they reach and then fading out.
fn shade(words: Rect, w: f32, h: f32) -> GradientOverlay {
    // How far into the canvas the words reach from each side, and the angle of
    // a gradient that starts there.
    let sides = [
        ((h - words.y) / h, 90.0),
        (words.bottom() / h, 270.0),
        (words.right() / w, 0.0),
        ((w - words.x) / w, 180.0),
    ];
    let (reach, angle) = sides
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((1.0, 90.0));
    let reach = reach.clamp(0.0, 1.0);
    let stops = if reach > 0.8 {
        vec![(0.0, SHADE), (1.0, SHADE)]
    } else {
        let clear = (reach + 0.3).min(1.0);
        vec![(0.0, SHADE), (reach, SHADE), (clear, [255, 255, 255])]
    };
    GradientOverlay {
        blend: BlendMode::Multiply,
        stops,
        angle,
        ..GradientOverlay::default()
    }
}
