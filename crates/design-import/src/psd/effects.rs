//! Photoshop layer styles (`lfx2`, `lmfx`).

use super::descriptor::{self, Descriptor, Value};
use super::reader::Reader;
use super::vector::{color, gradient_stops};
use crate::types::*;
use tandem_i18n::noop;

/// The light Photoshop shares between layers, from the image resources.
#[derive(Debug, Clone, Copy)]
pub(super) struct Light {
    pub angle: f32,
    pub altitude: f32,
}

impl Default for Light {
    fn default() -> Self {
        Light {
            angle: 30.0,
            altitude: 30.0,
        }
    }
}

#[derive(Default)]
pub(super) struct Effects {
    pub effects: Vec<Effect>,
    /// Switched on in the file, but not among `effects`.
    pub dropped: Vec<&'static str>,
    /// Carried over without some detail.
    pub approximated: Vec<&'static str>,
    /// Pattern overlays, which become layers of their own.
    pub patterns: Vec<PatternOverlay>,
}

/// A pattern repeated over the layer.
pub(super) struct PatternOverlay {
    /// The id of a pattern stored in the file.
    pub id: String,
    pub opacity: f32,
    pub blend: BlendMode,
    /// Counter-clockwise, in degrees.
    pub angle: f32,
    pub scale: f32,
    /// Whether the pattern moves with the layer.
    pub linked: bool,
    pub phase: (f64, f64),
}

fn pattern(d: &Descriptor) -> Option<PatternOverlay> {
    let number = |key: &str, or: f64| d.number(key).unwrap_or(or);
    let phase = d.object("phase");
    let along = |key: &str| phase.and_then(|p| p.number(key)).unwrap_or(0.0);
    Some(PatternOverlay {
        id: d
            .object("Ptrn")?
            .text("Idnt")?
            .trim_end_matches('\0')
            .to_string(),
        opacity: (number("Opct", 100.0) / 100.0).clamp(0.0, 1.0) as f32,
        blend: d
            .enumeration("Md")
            .and_then(blend_mode)
            .unwrap_or(BlendMode::Normal),
        angle: number("Angl", 0.0) as f32,
        scale: (number("Scl", 100.0) / 100.0).clamp(0.01, 100.0) as f32,
        linked: d.bool("Algn") != Some(false),
        phase: (along("Hrzn"), along("Vrtc")),
    })
}

/// Kinds in the order Photoshop draws them, with the keys that hold them: a
/// list when a layer can have several, and a single object.
const KINDS: &[(&str, &[&str])] = &[
    (noop("drop shadow"), &["dropShadowMulti", "DrSh"]),
    (noop("outer glow"), &["OrGl"]),
    (noop("pattern overlay"), &["patternFill"]),
    (noop("gradient overlay"), &["gradientFillMulti", "GrFl"]),
    (noop("color overlay"), &["solidFillMulti", "SoFi"]),
    (noop("satin"), &["ChFX"]),
    (noop("inner glow"), &["IrGl"]),
    (noop("inner shadow"), &["innerShadowMulti", "IrSh"]),
    (noop("stroke"), &["frameFXMulti", "FrFX"]),
    (noop("bevel and emboss"), &["ebbl"]),
];

/// The descriptor of a `lmfx` or `lfx2` block.
pub(super) fn parse(data: &[u8]) -> Option<Descriptor> {
    let mut r = Reader::new(data);
    r.u32().ok()?; // Version.
    descriptor::read_versioned(&mut r).ok()
}

pub(super) fn read(d: &Descriptor, light: Light) -> Effects {
    let mut out = Effects::default();
    if d.bool("masterFXSwitch") == Some(false) {
        return out;
    }
    for (name, keys) in KINDS {
        // The first key present wins: the list repeats the single object.
        let items: Vec<&Descriptor> = keys
            .iter()
            .find_map(|key| match d.get(key)? {
                Value::List(list) => Some(
                    list.iter()
                        .filter_map(|v| match v {
                            Value::Object(o) => Some(o),
                            _ => None,
                        })
                        .take(10)
                        .collect(),
                ),
                Value::Object(o) => Some(vec![o]),
                _ => None,
            })
            .unwrap_or_default();
        // Photoshop lists the topmost first.
        for item in items.into_iter().rev() {
            if item.bool("enab") != Some(true) {
                continue;
            }
            if *name == "pattern overlay" {
                match pattern(item) {
                    Some(overlay) => out.patterns.push(overlay),
                    None => out.dropped.push(name),
                }
                continue;
            }
            match effect(name, item, light, &mut out.approximated) {
                Some(effect) => out.effects.push(effect),
                None => out.dropped.push(name),
            }
        }
    }
    out.dropped.dedup();
    out.approximated.sort_unstable();
    out.approximated.dedup();
    out
}

fn effect(
    name: &'static str,
    d: &Descriptor,
    light: Light,
    approximated: &mut Vec<&'static str>,
) -> Option<Effect> {
    let number = |key: &str, or: f64| d.number(key).unwrap_or(or) as f32;
    let opacity = |key: &str| (number(key, 75.0) / 100.0).clamp(0.0, 1.0);
    let paint = |key: &str, opacity: f32| {
        d.object(key)
            .and_then(color)
            .map(|c| c.with_opacity(opacity))
    };
    let angle = || {
        if d.bool("uglg") == Some(true) {
            light.angle
        } else {
            number("lagl", 120.0)
        }
    };
    let mode = |key: &str, or: BlendMode| d.enumeration(key).and_then(blend_mode).unwrap_or(or);
    // A glow or stroke painted with a gradient keeps its first color.
    let mut solid = || {
        paint("Clr", opacity("Opct")).or_else(|| {
            let first = gradient_stops(d.object("Grad")?)?.first()?.color;
            approximated.push(noop("gradient colors"));
            Some(first.with_opacity(opacity("Opct")))
        })
    };
    Some(match name {
        "drop shadow" | "inner shadow" => {
            let shadow = Shadow {
                color: paint("Clr", opacity("Opct"))?,
                blend: mode("Md", BlendMode::Multiply),
                angle: angle(),
                distance: number("Dstn", 0.0),
                spread: number("Ckmt", 0.0),
                size: number("blur", 0.0),
            };
            if name == "drop shadow" {
                Effect::DropShadow(shadow)
            } else {
                Effect::InnerShadow(shadow)
            }
        }
        "outer glow" | "inner glow" => {
            let glow = Glow {
                color: solid()?,
                blend: mode("Md", BlendMode::Screen),
                spread: number("Ckmt", 0.0),
                size: number("blur", 0.0),
                range: number("Inpr", 50.0),
                from_center: d.enumeration("glwS") == Some("SrcC"),
            };
            if name == "outer glow" {
                Effect::OuterGlow(glow)
            } else {
                Effect::InnerGlow(glow)
            }
        }
        "stroke" => {
            if d.enumeration("PntT") == Some("Ptrn") {
                return None;
            }
            Effect::Stroke(EffectStroke {
                color: solid()?,
                blend: mode("Md", BlendMode::Normal),
                width: number("Sz", 1.0),
                position: match d.enumeration("Styl") {
                    Some("InsF") => StrokeAlign::Inside,
                    Some("CtrF") => StrokeAlign::Center,
                    _ => StrokeAlign::Outside,
                },
            })
        }
        "color overlay" => Effect::ColorOverlay(ColorOverlay {
            color: paint("Clr", opacity("Opct"))?,
            blend: mode("Md", BlendMode::Normal),
        }),
        "gradient overlay" => {
            let stops = gradient_stops(d.object("Grad")?)?;
            let kind = d.enumeration("Type").unwrap_or("Lnr");
            if !matches!(kind, "Lnr" | "Rdl") {
                approximated.push(noop("gradient style"));
            }
            if stops.iter().any(|s| s.color.a < 255) {
                approximated.push(noop("see-through gradient stops"));
            }
            Effect::GradientOverlay(GradientOverlay {
                stops,
                opacity: opacity("Opct"),
                blend: mode("Md", BlendMode::Normal),
                angle: number("Angl", 90.0),
                scale: number("Scl", 100.0),
                radial: kind == "Rdl",
                reverse: d.bool("Rvrs") == Some(true),
            })
        }
        "bevel and emboss" => {
            let style = match d.enumeration("bvlS") {
                Some("OtrB") => BevelStyle::Outer,
                Some("Embs") => BevelStyle::Emboss,
                Some("InrB") | None => BevelStyle::Inner,
                Some(_) => {
                    approximated.push(noop("bevel style"));
                    BevelStyle::Emboss
                }
            };
            Effect::Bevel(Bevel {
                style,
                down: d.enumeration("bvlD") == Some("Out"),
                depth: number("srgR", 100.0),
                size: number("blur", 5.0),
                soften: number("Sftn", 0.0),
                angle: angle(),
                altitude: if d.bool("uglg") == Some(true) {
                    light.altitude
                } else {
                    number("Lald", 30.0)
                },
                highlight: paint("hglC", opacity("hglO"))?,
                highlight_blend: mode("hglM", BlendMode::Screen),
                shadow: paint("sdwC", opacity("sdwO"))?,
                shadow_blend: mode("sdwM", BlendMode::Multiply),
            })
        }
        _ => return None,
    })
}

/// Blend modes as layer styles name them.
fn blend_mode(name: &str) -> Option<BlendMode> {
    use BlendMode as B;
    Some(match name {
        "Nrml" => B::Normal,
        "Dslv" => B::Dissolve,
        "Drkn" => B::Darken,
        "Mltp" => B::Multiply,
        "CBrn" => B::ColorBurn,
        "linearBurn" => B::LinearBurn,
        "darkerColor" => B::DarkerColor,
        "Lghn" => B::Lighten,
        "Scrn" => B::Screen,
        "CDdg" => B::ColorDodge,
        "linearDodge" => B::LinearDodge,
        "lighterColor" => B::LighterColor,
        "Ovrl" => B::Overlay,
        "SftL" => B::SoftLight,
        "HrdL" => B::HardLight,
        "vividLight" => B::VividLight,
        "linearLight" => B::LinearLight,
        "pinLight" => B::PinLight,
        "hardMix" => B::HardMix,
        "Dfrn" => B::Difference,
        "Xclu" => B::Exclusion,
        "blendSubtraction" => B::Subtract,
        "blendDivide" => B::Divide,
        "H" => B::Hue,
        "Strt" => B::Saturation,
        "Clr" => B::Color,
        "Lmns" => B::Luminosity,
        _ => return None,
    })
}
