//! Turns the AI's photo changes into the same edits the image panel makes, so
//! the sliders show them and the person can adjust or remove each one.

use std::sync::Arc;

use ai_bridge::model::PhotoPatch;
use serde_json::{Map, Value as Json, json};
use tandem_core::raster_tools::{
    Adjustment, Filter, Framing, Op, Rect, Step, Tool, catalog, create_step, suggest_focus,
};
use tandem_core::{Asset, Command, LayerId, Props, photo};

use crate::image_edits::{black_and_white, panel_step, sharpen, straighten_of};

/// The app's adjustments and filters a prompt can set. A colour lookup table is left
/// out: it comes from a `.cube` file, not from numbers someone would write.
pub fn filter_tools() -> Vec<Tool> {
    catalog()
        .into_iter()
        .filter(|t| matches!(t.op, "adjust" | "filter") && t.id != "color_lookup")
        .collect()
}

/// How to write the settings that `filter_tools` only marks as `data`.
pub fn data_settings() -> Json {
    json!({
        "hue_saturation": "ranges: one [hue -180 to 180, saturation -100 to 100, lightness -100 \
                           to 100] each for reds, yellows, greens, cyans, blues and magentas, in \
                           that order and on top of the values for the whole picture. Making only \
                           the blues richer: [[0,0,0], [0,0,0], [0,0,0], [0,0,0], [0,30,0], \
                           [0,0,0]]",
        "levels": "rgb, red, green, blue: {\"in_black\": 0, \"in_white\": 255, \"gamma\": 1, \
                   \"out_black\": 0, \"out_white\": 255}, any field may be left out",
        "curves": "rgb, red, green, blue: points [[input, output], ...] from 0 to 255, such as \
                   [[0, 0], [64, 52], [192, 205], [255, 255]] for more contrast",
        "color_balance": "shadows, midtones, highlights: [cyan to red, magenta to green, \
                          yellow to blue], each -100 to 100",
        "gradient_map": "stops: [[position 0 to 1, [r, g, b]], ...] from the darkest colour to \
                         the lightest; two stops make a duotone",
        "channel_mixer": "red, green, blue: [red %, green %, blue %, constant %] of the input",
        "black_and_white": "tint: [r, g, b], or null for plain grey",
    })
}

/// The adjustments and filters to add, change or remove on a picture that
/// currently has `props`.
pub fn edits(id: LayerId, props: &Props, patch: &PhotoPatch) -> Result<Vec<Command>, String> {
    // The tools that the named values drive; `filters` may not set them as well.
    let named = [
        ("exposure", patch.exposure.is_some()),
        (
            "brightness_contrast",
            patch.brightness.is_some() || patch.contrast.is_some(),
        ),
        (
            "vibrance",
            patch.saturation.is_some() || patch.vibrance.is_some(),
        ),
        (
            "temperature",
            patch.temperature.is_some() || patch.tint.is_some(),
        ),
        ("hue_saturation", patch.hue.is_some()),
        ("black_and_white", patch.black_and_white.is_some()),
        ("invert", patch.invert.is_some()),
        ("sharpen", patch.sharpen.is_some()),
        ("gaussian_blur", patch.blur.is_some()),
        ("vignette", patch.vignette.is_some()),
    ];
    let mut commands = Vec::new();
    if patch.reset {
        commands.extend(
            props
                .edits
                .steps
                .iter()
                .map(|step| Command::RemoveEdit { id, step: step.id }),
        );
    }
    // The AI changes the whole picture, so steps limited to a selection stay as they are.
    let existing = |tool: &Op| panel_step(&props.edits, tool, None).filter(|_| !patch.reset);
    // Sets the step of one tool, or takes it away when it would do nothing.
    let mut set = |op: Op, neutral: bool| match (existing(&op), neutral) {
        (Some(old), false) => commands.push(Command::UpdateEdit {
            id,
            step: Box::new(Step {
                op,
                enabled: true,
                ..old.clone()
            }),
        }),
        (Some(old), true) => commands.push(Command::RemoveEdit { id, step: old.id }),
        (None, false) => commands.push(Command::AddEdit {
            id,
            step: Box::new(Step::new(op)),
        }),
        (None, true) => {}
    };
    // The values a tool has now; controls that share a step keep each other's.
    let now = |tool: Adjustment| match existing(&Op::Adjust(tool.clone())).map(|s| &s.op) {
        Some(Op::Adjust(current)) => current.clone(),
        _ => tool,
    };

    if patch.exposure.is_some() {
        let neutral = Adjustment::Exposure {
            exposure: 0.0,
            offset: 0.0,
            gamma: 1.0,
        };
        if let Adjustment::Exposure {
            exposure,
            offset,
            gamma,
        } = now(neutral)
        {
            let exposure = patch.exposure.unwrap_or(exposure);
            let idle = exposure == 0.0 && offset == 0.0 && gamma == 1.0;
            let op = Adjustment::Exposure {
                exposure,
                offset,
                gamma,
            };
            set(Op::Adjust(op), idle);
        }
    }
    if patch.brightness.is_some() || patch.contrast.is_some() {
        let neutral = Adjustment::BrightnessContrast {
            brightness: 0.0,
            contrast: 0.0,
        };
        if let Adjustment::BrightnessContrast {
            brightness,
            contrast,
        } = now(neutral)
        {
            let brightness = patch.brightness.unwrap_or(brightness);
            let contrast = patch.contrast.unwrap_or(contrast);
            let idle = brightness == 0.0 && contrast == 0.0;
            let op = Adjustment::BrightnessContrast {
                brightness,
                contrast,
            };
            set(Op::Adjust(op), idle);
        }
    }
    if patch.saturation.is_some() || patch.vibrance.is_some() {
        let neutral = Adjustment::Vibrance {
            vibrance: 0.0,
            saturation: 0.0,
        };
        if let Adjustment::Vibrance {
            vibrance,
            saturation,
        } = now(neutral)
        {
            let vibrance = patch.vibrance.unwrap_or(vibrance);
            let saturation = patch.saturation.unwrap_or(saturation);
            let idle = vibrance == 0.0 && saturation == 0.0;
            let op = Adjustment::Vibrance {
                vibrance,
                saturation,
            };
            set(Op::Adjust(op), idle);
        }
    }
    if patch.temperature.is_some() || patch.tint.is_some() {
        let neutral = Adjustment::Temperature {
            temperature: 0.0,
            tint: 0.0,
        };
        if let Adjustment::Temperature { temperature, tint } = now(neutral) {
            let temperature = patch.temperature.unwrap_or(temperature);
            let tint = patch.tint.unwrap_or(tint);
            let idle = temperature == 0.0 && tint == 0.0;
            set(
                Op::Adjust(Adjustment::Temperature { temperature, tint }),
                idle,
            );
        }
    }
    if patch.hue.is_some() {
        let neutral = Adjustment::HueSaturation {
            hue: 0.0,
            saturation: 0.0,
            lightness: 0.0,
            colorize: false,
            ranges: Default::default(),
        };
        if let Adjustment::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
            ranges,
        } = now(neutral)
        {
            let hue = patch.hue.unwrap_or(hue);
            let plain = hue == 0.0 && saturation == 0.0 && lightness == 0.0 && !colorize;
            let idle = plain && ranges == [[0.0; 3]; 6];
            let op = Adjustment::HueSaturation {
                hue,
                saturation,
                lightness,
                colorize,
                ranges,
            };
            set(Op::Adjust(op), idle);
        }
    }
    for (wanted, tool) in [
        (patch.black_and_white, black_and_white()),
        (patch.invert, Adjustment::Invert),
    ] {
        // Already on stays as the person set it up.
        if let Some(on) = wanted
            && on != existing(&Op::Adjust(tool.clone())).is_some()
        {
            set(Op::Adjust(tool), !on);
        }
    }
    if let Some(amount) = patch.sharpen {
        set(sharpen(amount), amount == 0.0);
    }
    if let Some(radius) = patch.blur {
        set(Op::Filter(Filter::GaussianBlur { radius }), radius == 0.0);
    }
    if let Some(amount) = patch.vignette {
        let (midpoint, feather) = match existing(&Op::Filter(Filter::Vignette {
            amount: 0.0,
            midpoint: 50.0,
            feather: 50.0,
        }))
        .map(|s| &s.op)
        {
            Some(Op::Filter(Filter::Vignette {
                midpoint, feather, ..
            })) => (*midpoint, *feather),
            _ => (50.0, 50.0),
        };
        let op = Filter::Vignette {
            amount,
            midpoint,
            feather,
        };
        set(Op::Filter(op), amount == 0.0);
    }
    for (name, given) in &patch.filters {
        let tool = filter_tools()
            .into_iter()
            .find(|t| t.id == name)
            .ok_or_else(|| format!("There is no filter {name:?}; list_app_commands lists them."))?;
        if named.contains(&(tool.id, true)) {
            return Err(format!("Set {name:?} once, not in two ways."));
        }
        // Any step of the tool finds the one the picture already has. A gradient map
        // has no default colours, so it needs an empty list to be built at all.
        let blank = match tool.id {
            "gradient_map" => json!({ "stops": [] }),
            _ => Json::Null,
        };
        let blank = create_step(tool.id, &blank)?;
        let Some(given) = given else {
            set(blank.op, true);
            continue;
        };
        // What is not given stays as it is.
        let current = existing(&blank.op).and_then(|step| serde_json::to_value(&step.op).ok());
        let mut all: Map<String, Json> = tool
            .params
            .iter()
            .filter_map(|p| Some((p.name, current.as_ref()?.get(p.name)?)))
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect();
        all.extend(given.clone());
        set(create_step(tool.id, &all.into())?.op, false);
    }
    Ok(commands)
}

/// The crop, angle and mirroring asked for, if they differ from `props`.
pub fn framing(props: &Props, asset: &Arc<Asset>, patch: &PhotoPatch) -> Option<Framing> {
    let mut framing = if patch.reset {
        Framing::default()
    } else {
        props.framing
    };
    if let Some(straighten) = patch.straighten {
        framing.angle += straighten - straighten_of(framing.angle);
    }
    if let Some(flip) = patch.flip_horizontal {
        framing.flip_h = flip;
    }
    if let Some(flip) = patch.flip_vertical {
        framing.flip_v = flip;
    }
    if let Some([x, y, w, h]) = patch.crop {
        let (width, height) = (asset.width() as f32, asset.height() as f32);
        let (cx, cy) = ((x + w / 2.0) * width, (y + h / 2.0) * height);
        let (mut w, mut h) = (w * width, h * height);
        // A picture turned on its side keeps its crop in the turned frame.
        if (framing.angle / 90.0).round().rem_euclid(2.0) == 1.0 {
            std::mem::swap(&mut w, &mut h);
        }
        framing.crop = Some(Rect::new(cx - w / 2.0, cy - h / 2.0, w, h));
    }
    (framing != props.framing).then_some(framing)
}

/// Which part of the picture boxes of another shape keep in view, if it changes.
pub fn focus(props: &Props, asset: &Arc<Asset>, patch: &PhotoPatch) -> Option<[f32; 2]> {
    let mut focus = if patch.reset { [0.5, 0.5] } else { props.focus };
    // A mirrored picture keeps the same part in view.
    if !patch.reset {
        if patch
            .flip_horizontal
            .is_some_and(|f| f != props.framing.flip_h)
        {
            focus[0] = 1.0 - focus[0];
        }
        if patch
            .flip_vertical
            .is_some_and(|f| f != props.framing.flip_v)
        {
            focus[1] = 1.0 - focus[1];
        }
    }
    if patch.focus_on_subject {
        let at = suggest_focus(&photo::source(asset));
        focus = [at.x, at.y];
    }
    let focus = patch.focus.unwrap_or(focus);
    (focus != props.focus).then_some(focus)
}
