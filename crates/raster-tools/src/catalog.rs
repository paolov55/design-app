//! A machine-readable list of tools, so menus, sliders and AI/MCP tool schemas can be built
//! from one place. [`create_step`] turns a tool id and a JSON object of parameters into a
//! [`Step`], rejecting unknown names and out-of-range numbers with a readable message.

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::edit::Step;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Basic,
    Intermediate,
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    Number {
        min: f32,
        max: f32,
        default: f32,
    },
    Toggle {
        default: bool,
    },
    Color {
        default: [u8; 3],
    },
    /// Structured value (curve points, gradient stops, strokes); see the Rust type.
    Data,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Param {
    pub name: &'static str,
    pub label: &'static str,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tool {
    /// The tool's name for [`create_step`]; also the `type` value of adjustments, filters and retouching.
    pub id: &'static str,
    /// The `op` value of a serialized step.
    pub op: &'static str,
    pub label: &'static str,
    pub level: Level,
    /// Menu group.
    pub category: &'static str,
    pub params: Vec<Param>,
}

fn num(name: &'static str, label: &'static str, min: f32, max: f32, default: f32) -> Param {
    Param {
        name,
        label,
        kind: Kind::Number { min, max, default },
    }
}
fn toggle(name: &'static str, label: &'static str, default: bool) -> Param {
    Param {
        name,
        label,
        kind: Kind::Toggle { default },
    }
}
fn color(name: &'static str, label: &'static str, default: [u8; 3]) -> Param {
    Param {
        name,
        label,
        kind: Kind::Color { default },
    }
}
fn data(name: &'static str, label: &'static str) -> Param {
    Param {
        name,
        label,
        kind: Kind::Data,
    }
}

/// Every kind of step: adjustments, filters, retouching and painting, in menu order.
pub fn catalog() -> Vec<Tool> {
    use Level::{Advanced as A, Basic as B, Intermediate as I};
    let adjust = |id, label, level, params| Tool {
        id,
        op: "adjust",
        label,
        level,
        category: "Adjustments",
        params,
    };
    let filter = |category, id, label, level, params| Tool {
        id,
        op: "filter",
        label,
        level,
        category,
        params,
    };
    let tool = |op, category, id, label, level, params| Tool {
        id,
        op,
        label,
        level,
        category,
        params,
    };
    let pct = |name, label| num(name, label, -100.0, 100.0, 0.0);
    vec![
        adjust(
            "brightness_contrast",
            "Brightness/Contrast",
            B,
            vec![pct("brightness", "Brightness"), pct("contrast", "Contrast")],
        ),
        adjust(
            "exposure",
            "Exposure",
            B,
            vec![
                num("exposure", "Exposure", -5.0, 5.0, 0.0),
                num("offset", "Offset", -0.5, 0.5, 0.0),
                num("gamma", "Gamma", 0.1, 3.0, 1.0),
            ],
        ),
        adjust(
            "hue_saturation",
            "Hue/Saturation",
            B,
            vec![
                num("hue", "Hue", -180.0, 360.0, 0.0),
                pct("saturation", "Saturation"),
                pct("lightness", "Lightness"),
                toggle("colorize", "Colorize", false),
                data("ranges", "Colour ranges"),
            ],
        ),
        adjust(
            "vibrance",
            "Vibrance",
            B,
            vec![pct("vibrance", "Vibrance"), pct("saturation", "Saturation")],
        ),
        adjust(
            "temperature",
            "Temperature/Tint",
            B,
            vec![pct("temperature", "Temperature"), pct("tint", "Tint")],
        ),
        adjust(
            "black_and_white",
            "Black & White",
            B,
            vec![
                num("reds", "Reds", -200.0, 300.0, 40.0),
                num("yellows", "Yellows", -200.0, 300.0, 60.0),
                num("greens", "Greens", -200.0, 300.0, 40.0),
                num("cyans", "Cyans", -200.0, 300.0, 60.0),
                num("blues", "Blues", -200.0, 300.0, 20.0),
                num("magentas", "Magentas", -200.0, 300.0, 80.0),
                data("tint", "Tint colour"),
            ],
        ),
        adjust("invert", "Invert", B, vec![]),
        adjust(
            "photo_filter",
            "Photo Filter",
            I,
            vec![
                color("color", "Colour", [236, 138, 0]),
                num("density", "Density", 0.0, 100.0, 25.0),
                toggle("preserve_luminosity", "Preserve luminosity", true),
            ],
        ),
        adjust(
            "levels",
            "Levels",
            I,
            vec![
                data("rgb", "RGB"),
                data("red", "Red"),
                data("green", "Green"),
                data("blue", "Blue"),
            ],
        ),
        adjust(
            "curves",
            "Curves",
            A,
            vec![
                data("rgb", "RGB"),
                data("red", "Red"),
                data("green", "Green"),
                data("blue", "Blue"),
            ],
        ),
        adjust(
            "color_balance",
            "Color Balance",
            I,
            vec![
                data("shadows", "Shadows"),
                data("midtones", "Midtones"),
                data("highlights", "Highlights"),
                toggle("preserve_luminosity", "Preserve luminosity", true),
            ],
        ),
        adjust(
            "posterize",
            "Posterize",
            I,
            vec![num("levels", "Levels", 2.0, 255.0, 4.0)],
        ),
        adjust(
            "threshold",
            "Threshold",
            I,
            vec![num("level", "Level", 0.0, 255.0, 128.0)],
        ),
        adjust(
            "gradient_map",
            "Gradient Map",
            I,
            vec![
                data("stops", "Gradient"),
                toggle("reverse", "Reverse", false),
            ],
        ),
        adjust(
            "channel_mixer",
            "Channel Mixer",
            A,
            vec![
                data("red", "Red output"),
                data("green", "Green output"),
                data("blue", "Blue output"),
                toggle("monochrome", "Monochrome", false),
            ],
        ),
        adjust(
            "color_lookup",
            "Color Lookup (LUT)",
            A,
            vec![
                data("size", "Size"),
                data("table", "Table"),
                num("intensity", "Intensity", 0.0, 100.0, 100.0),
            ],
        ),
        filter(
            "Blur",
            "gaussian_blur",
            "Gaussian Blur",
            I,
            vec![num("radius", "Radius", 0.0, 250.0, 5.0)],
        ),
        filter(
            "Blur",
            "box_blur",
            "Box Blur",
            I,
            vec![num("radius", "Radius", 0.0, 250.0, 5.0)],
        ),
        filter(
            "Blur",
            "motion_blur",
            "Motion Blur",
            I,
            vec![
                num("angle", "Angle", -180.0, 180.0, 0.0),
                num("distance", "Distance", 0.0, 500.0, 50.0),
            ],
        ),
        filter(
            "Sharpen",
            "sharpen",
            "Sharpen",
            B,
            vec![num("amount", "Amount", 0.0, 100.0, 50.0)],
        ),
        filter(
            "Sharpen",
            "unsharp_mask",
            "Unsharp Mask",
            I,
            vec![
                num("amount", "Amount", 0.0, 500.0, 100.0),
                num("radius", "Radius", 0.1, 250.0, 1.0),
                num("threshold", "Threshold", 0.0, 255.0, 0.0),
            ],
        ),
        filter(
            "Sharpen",
            "clarity",
            "Clarity",
            I,
            vec![pct("amount", "Amount")],
        ),
        filter(
            "Light",
            "shadows_highlights",
            "Shadows/Highlights",
            I,
            vec![
                num("shadows", "Shadows", 0.0, 100.0, 0.0),
                num("highlights", "Highlights", 0.0, 100.0, 0.0),
                num("radius", "Radius", 1.0, 250.0, 50.0),
            ],
        ),
        filter(
            "Light",
            "vignette",
            "Vignette",
            I,
            vec![
                pct("amount", "Amount"),
                num("midpoint", "Midpoint", 0.0, 100.0, 50.0),
                num("feather", "Feather", 0.0, 100.0, 50.0),
            ],
        ),
        filter(
            "Noise",
            "add_noise",
            "Add Noise",
            I,
            vec![
                num("amount", "Amount", 0.0, 100.0, 5.0),
                toggle("monochrome", "Monochrome", false),
                num("seed", "Seed", 0.0, 9999.0, 0.0),
            ],
        ),
        filter(
            "Noise",
            "reduce_noise",
            "Reduce Noise",
            B,
            vec![
                num("luminance", "Luminance noise", 0.0, 100.0, 40.0),
                num("color", "Color noise", 0.0, 100.0, 60.0),
            ],
        ),
        filter(
            "Noise",
            "median",
            "Median",
            I,
            vec![num("radius", "Radius", 0.0, 50.0, 1.0)],
        ),
        filter(
            "Stylize",
            "pixelate",
            "Mosaic",
            I,
            vec![num("size", "Cell size", 1.0, 200.0, 10.0)],
        ),
        filter("Stylize", "find_edges", "Find Edges", A, vec![]),
        filter(
            "Stylize",
            "emboss",
            "Emboss",
            A,
            vec![
                num("angle", "Angle", -180.0, 180.0, 0.0),
                num("height", "Height", 0.5, 20.0, 1.0),
                num("amount", "Amount", 0.0, 500.0, 100.0),
            ],
        ),
        filter(
            "Stylize",
            "high_pass",
            "High Pass",
            A,
            vec![num("radius", "Radius", 0.1, 250.0, 5.0)],
        ),
        tool(
            "retouch",
            "Retouch",
            "red_eye",
            "Red Eye",
            B,
            vec![
                data("center", "Center"),
                num("radius", "Radius", 0.0, 500.0, 10.0),
            ],
        ),
        tool(
            "retouch",
            "Retouch",
            "spot_healing",
            "Spot Healing Brush",
            I,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "retouch",
            "Retouch",
            "clone_stamp",
            "Clone Stamp",
            I,
            vec![data("stroke", "Stroke"), data("offset", "Source offset")],
        ),
        tool(
            "retouch",
            "Retouch",
            "healing",
            "Healing Brush",
            A,
            vec![data("stroke", "Stroke"), data("offset", "Source offset")],
        ),
        tool(
            "retouch",
            "Retouch",
            "dodge",
            "Dodge",
            I,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "retouch",
            "Retouch",
            "burn",
            "Burn",
            I,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "retouch",
            "Retouch",
            "sponge",
            "Sponge",
            I,
            vec![
                data("stroke", "Stroke"),
                toggle("saturate", "Saturate", false),
            ],
        ),
        tool(
            "retouch",
            "Retouch",
            "blur_brush",
            "Blur Tool",
            I,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "retouch",
            "Retouch",
            "sharpen_brush",
            "Sharpen Tool",
            I,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "retouch",
            "Retouch",
            "liquify",
            "Liquify",
            A,
            vec![
                data("stroke", "Stroke"),
                data("mode", "push, bloat, pucker, twirl_right or twirl_left"),
            ],
        ),
        tool(
            "retouch",
            "Retouch",
            "content_aware_fill",
            "Content-Aware Fill",
            A,
            vec![data("region", "Region")],
        ),
        tool(
            "retouch",
            "Retouch",
            "smudge",
            "Smudge",
            A,
            vec![
                data("stroke", "Stroke"),
                num("strength", "Strength", 0.0, 1.0, 0.5),
            ],
        ),
        tool(
            "paint",
            "Paint",
            "paint",
            "Brush",
            B,
            vec![
                data("stroke", "Stroke"),
                color("color", "Colour", [0, 0, 0]),
            ],
        ),
        tool(
            "erase",
            "Paint",
            "erase",
            "Eraser",
            B,
            vec![data("stroke", "Stroke")],
        ),
        tool(
            "fill",
            "Paint",
            "fill",
            "Solid Color",
            B,
            vec![data("color", "Colour (RGBA)")],
        ),
        tool(
            "gradient",
            "Paint",
            "gradient",
            "Gradient",
            B,
            vec![
                data("from", "From"),
                data("to", "To"),
                data("stops", "Stops"),
            ],
        ),
    ]
}

/// Parameters that only hold whole numbers.
const INTEGERS: [&str; 3] = ["levels", "seed", "size"];

/// Builds a step from a tool id and parameters, for example
/// `create_step("exposure", &json!({"exposure": 0.5}))`. Omitted parameters use their defaults.
pub fn create_step(id: &str, params: &Value) -> Result<Step, String> {
    let tool = catalog()
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("unknown tool `{id}`"))?;
    let empty = Map::new();
    let params = match params {
        Value::Null => &empty,
        Value::Object(map) => map,
        _ => return Err("parameters must be a JSON object".into()),
    };
    let mut step = Map::new();
    step.insert("op".into(), json!(tool.op));
    if matches!(tool.op, "adjust" | "filter" | "retouch") {
        step.insert("type".into(), json!(tool.id));
    }
    for p in &tool.params {
        // Defaults that serde does not supply on its own.
        if let Kind::Color { default } = p.kind {
            step.insert(p.name.into(), json!(default));
        }
    }
    for (name, value) in params {
        let Some(param) = tool.params.iter().find(|p| p.name == name) else {
            let known: Vec<_> = tool.params.iter().map(|p| p.name).collect();
            return Err(format!(
                "`{id}` has no parameter `{name}`; it has: {}",
                known.join(", ")
            ));
        };
        let mut value = value.clone();
        if let Kind::Number { min, max, .. } = param.kind {
            let n = value
                .as_f64()
                .ok_or_else(|| format!("`{name}` must be a number"))?;
            if n < min as f64 || n > max as f64 {
                return Err(format!("`{name}` must be between {min} and {max}"));
            }
            if INTEGERS.contains(&param.name) {
                value = json!(n.round() as u64);
            }
        }
        step.insert(name.clone(), value);
    }
    serde_json::from_value(Value::Object(step))
        .map_err(|e| format!("invalid parameters for `{id}`: {e}"))
}
