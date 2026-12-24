//! Layer styles (`lfx2`), which Photoshop draws itself.

use raster_tools::effects::{
    BevelDirection, BevelStyle, GlowSource, GradientStyle, StrokePosition,
};
use raster_tools::{BlendMode, Effect};

use crate::psd_text::{Item, descriptor};

/// The largest size, width and gradient scale Photoshop takes.
const MAX_SIZE: f32 = 250.0;
const MAX_SOFTEN: f32 = 16.0;
const MAX_GRADIENT_SCALE: f32 = 150.0;
const MAX_DISTANCE: f32 = 30_000.0;
/// How many of one kind a layer can have.
const MAX_OF_A_KIND: usize = 10;

/// The kinds, in the order Photoshop lists them: the key for one of them, and
/// the key for a list of them where a layer can have several.
const KINDS: [(&str, Option<&str>); 8] = [
    ("DrSh", Some("dropShadowMulti")),
    ("OrGl", None),
    ("GrFl", Some("gradientFillMulti")),
    ("SoFi", Some("solidFillMulti")),
    ("IrGl", None),
    ("IrSh", Some("innerShadowMulti")),
    ("FrFX", Some("frameFXMulti")),
    ("ebbl", None),
];

fn kind(effect: &Effect) -> usize {
    match effect {
        Effect::DropShadow(_) => 0,
        Effect::OuterGlow(_) => 1,
        Effect::GradientOverlay(_) => 2,
        Effect::ColorOverlay(_) => 3,
        Effect::InnerGlow(_) => 4,
        Effect::InnerShadow(_) => 5,
        Effect::Stroke(_) => 6,
        Effect::BevelEmboss(_) => 7,
    }
}

fn within(value: f32, low: f32, high: f32) -> bool {
    (low..=high).contains(&value)
}

/// Whether Photoshop's layer styles can hold `effects`, whose lengths are in
/// pixels of the written image. An effect that is off does not have to fit.
pub fn psd_can_style(effects: &[Effect]) -> bool {
    let mut count = [0; KINDS.len()];
    !effects.is_empty()
        && effects.iter().all(|effect| {
            let kind = kind(effect);
            count[kind] += 1;
            let most = if KINDS[kind].1.is_some() {
                MAX_OF_A_KIND
            } else {
                1
            };
            let fits = match effect {
                Effect::DropShadow(s) | Effect::InnerShadow(s) => {
                    !s.enabled
                        || (within(s.size, 0.0, MAX_SIZE) && within(s.distance, 0.0, MAX_DISTANCE))
                }
                Effect::OuterGlow(g) | Effect::InnerGlow(g) => {
                    !g.enabled || within(g.size, 0.0, MAX_SIZE)
                }
                Effect::Stroke(s) => !s.enabled || within(s.width, 1.0, MAX_SIZE),
                Effect::ColorOverlay(_) => true,
                Effect::GradientOverlay(g) => {
                    !g.enabled || within(g.scale, 10.0, MAX_GRADIENT_SCALE)
                }
                Effect::BevelEmboss(b) => {
                    !b.enabled
                        || (within(b.size, 0.0, MAX_SIZE) && within(b.soften, 0.0, MAX_SOFTEN))
                }
            };
            fits && count[kind] <= most
        })
}

fn blend(mode: BlendMode) -> Item<'static> {
    use BlendMode as B;
    let name = match mode {
        B::Normal => "Nrml",
        B::Dissolve => "Dslv",
        B::Darken => "Drkn",
        B::Multiply => "Mltp",
        B::ColorBurn => "CBrn",
        B::LinearBurn => "linearBurn",
        B::DarkerColor => "darkerColor",
        B::Lighten => "Lghn",
        B::Screen => "Scrn",
        B::ColorDodge => "CDdg",
        B::LinearDodge => "linearDodge",
        B::LighterColor => "lighterColor",
        B::Overlay => "Ovrl",
        B::SoftLight => "SftL",
        B::HardLight => "HrdL",
        B::VividLight => "vividLight",
        B::LinearLight => "linearLight",
        B::PinLight => "pinLight",
        B::HardMix => "hardMix",
        B::Difference => "Dfrn",
        B::Exclusion => "Xclu",
        B::Subtract => "blendSubtraction",
        B::Divide => "blendDivide",
        B::Hue => "H   ",
        B::Saturation => "Strt",
        B::Color => "Clr ",
        B::Luminosity => "Lmns",
    };
    Item::Enum("BlnM", name)
}

fn pixels(v: f32) -> Item<'static> {
    Item::Unit(b"#Pxl", v.into())
}

/// A share of 0 to 1.
fn share(v: f32) -> Item<'static> {
    percent(v.clamp(0.0, 1.0) * 100.0)
}

fn percent(v: f32) -> Item<'static> {
    Item::Unit(b"#Prc", v.into())
}

/// Degrees from -180 to 180, as Photoshop has them.
fn angle(v: f32) -> Item<'static> {
    let v = if v.is_finite() { v } else { 0.0 };
    let turned = if within(v, -180.0, 180.0) {
        v
    } else {
        (v + 180.0).rem_euclid(360.0) - 180.0
    };
    Item::Unit(b"#Ang", turned.into())
}

fn rgb([r, g, b]: [u8; 3]) -> Item<'static> {
    Item::Object(
        "RGBC",
        vec![
            ("Rd  ", Item::Double(r.into())),
            ("Grn ", Item::Double(g.into())),
            ("Bl  ", Item::Double(b.into())),
        ],
    )
}

/// The straight line Photoshop calls its "Linear" contour.
fn contour() -> Item<'static> {
    let point = |v: f64| {
        Item::Object(
            "CrPt",
            vec![("Hrzn", Item::Double(v)), ("Vrtc", Item::Double(v))],
        )
    };
    Item::Object(
        "ShpC",
        vec![
            ("Nm  ", Item::Text("Linear")),
            ("Crv ", Item::List(vec![point(0.0), point(255.0)])),
        ],
    )
}

fn gradient(stops: &[(f32, [u8; 3])], color: &impl Fn([u8; 3]) -> [u8; 3]) -> Item<'static> {
    let mut stops: Vec<_> = stops.iter().copied().filter(|s| s.0.is_finite()).collect();
    if stops.is_empty() {
        stops = vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])];
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Places along the gradient run from 0 to 4096.
    let place = |at: f32| Item::Long((at.clamp(0.0, 1.0) * 4096.0).round() as i32);
    let colors = stops
        .into_iter()
        .map(|(at, shade)| {
            Item::Object(
                "Clrt",
                vec![
                    ("Clr ", rgb(color(shade))),
                    ("Type", Item::Enum("Clry", "UsrS")),
                    ("Lctn", place(at)),
                    ("Mdpn", Item::Long(50)),
                ],
            )
        })
        .collect();
    let opaque = |at: f32| {
        Item::Object(
            "TrnS",
            vec![
                ("Opct", percent(100.0)),
                ("Lctn", place(at)),
                ("Mdpn", Item::Long(50)),
            ],
        )
    };
    Item::Object(
        "Grdn",
        vec![
            ("Nm  ", Item::Text("Custom")),
            ("GrdF", Item::Enum("GrdF", "CstS")),
            ("Intr", Item::Double(4096.0)),
            ("Clrs", Item::List(colors)),
            ("Trns", Item::List(vec![opaque(0.0), opaque(1.0)])),
        ],
    )
}

/// One effect as the object that describes it.
fn object(effect: &Effect, color: &impl Fn([u8; 3]) -> [u8; 3]) -> Item<'static> {
    let class = KINDS[kind(effect)].0;
    let head = |enabled: bool| {
        vec![
            ("enab", Item::Bool(enabled)),
            ("present", Item::Bool(true)),
            ("showInDialog", Item::Bool(true)),
        ]
    };
    let items = match effect {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => {
            let mut items = head(s.enabled);
            items.extend([
                ("Md  ", blend(s.blend)),
                ("Clr ", rgb(color(s.color))),
                ("Opct", share(s.opacity)),
                ("uglg", Item::Bool(false)),
                ("lagl", angle(s.angle)),
                ("Dstn", pixels(s.distance)),
                ("Ckmt", pixels(s.spread.clamp(0.0, 100.0))),
                ("blur", pixels(s.size)),
                ("Nose", percent(0.0)),
                ("AntA", Item::Bool(false)),
                ("TrnS", contour()),
            ]);
            if matches!(effect, Effect::DropShadow(_)) {
                items.push(("layerConceals", Item::Bool(s.knockout)));
            }
            items
        }
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => {
            let mut items = head(g.enabled);
            items.extend([
                ("Md  ", blend(g.blend)),
                ("Clr ", rgb(color(g.color))),
                ("Opct", share(g.opacity)),
                ("GlwT", Item::Enum("BETE", "SfBL")),
                ("Ckmt", pixels(g.spread.clamp(0.0, 100.0))),
                ("blur", pixels(g.size)),
                ("Nose", percent(0.0)),
                ("ShdN", percent(0.0)),
                ("AntA", Item::Bool(false)),
                ("TrnS", contour()),
                ("Inpr", percent(g.range.clamp(1.0, 100.0))),
            ]);
            if matches!(effect, Effect::InnerGlow(_)) {
                let source = match g.source {
                    GlowSource::Edge => "SrcE",
                    GlowSource::Center => "SrcC",
                };
                items.push(("glwS", Item::Enum("IGSr", source)));
            }
            items
        }
        Effect::Stroke(s) => {
            let position = match s.position {
                StrokePosition::Outside => "OutF",
                StrokePosition::Inside => "InsF",
                StrokePosition::Center => "CtrF",
            };
            let mut items = head(s.enabled);
            items.extend([
                ("Styl", Item::Enum("FStl", position)),
                ("PntT", Item::Enum("FrFl", "SClr")),
                ("Md  ", blend(s.blend)),
                ("Opct", share(s.opacity)),
                ("Sz  ", pixels(s.width)),
                ("Clr ", rgb(color(s.color))),
                ("overprint", Item::Bool(false)),
            ]);
            items
        }
        Effect::ColorOverlay(o) => {
            let mut items = head(o.enabled);
            items.extend([
                ("Md  ", blend(o.blend)),
                ("Clr ", rgb(color(o.color))),
                ("Opct", share(o.opacity)),
            ]);
            items
        }
        Effect::GradientOverlay(g) => {
            let shape = match g.style {
                GradientStyle::Linear => "Lnr ",
                GradientStyle::Radial => "Rdl ",
            };
            let offset = Item::Object("Pnt ", vec![("Hrzn", percent(0.0)), ("Vrtc", percent(0.0))]);
            let mut items = head(g.enabled);
            items.extend([
                ("Md  ", blend(g.blend)),
                ("Opct", share(g.opacity)),
                ("Grad", gradient(&g.stops, color)),
                ("Angl", angle(g.angle)),
                ("Type", Item::Enum("GrdT", shape)),
                ("Rvrs", Item::Bool(g.reverse)),
                ("Dthr", Item::Bool(false)),
                ("Algn", Item::Bool(true)),
                ("Scl ", percent(g.scale)),
                ("Ofst", offset),
            ]);
            items
        }
        Effect::BevelEmboss(b) => {
            let style = match b.style {
                BevelStyle::InnerBevel => "InrB",
                BevelStyle::OuterBevel => "OtrB",
                BevelStyle::Emboss => "Embs",
            };
            let direction = match b.direction {
                BevelDirection::Up => "In  ",
                BevelDirection::Down => "Out ",
            };
            let strength = b.opacity.clamp(0.0, 1.0);
            let mut items = head(b.enabled);
            items.extend([
                ("hglM", blend(b.blend)),
                ("hglC", rgb(color(b.highlight_color))),
                ("hglO", share(b.highlight_opacity * strength)),
                ("sdwM", blend(b.shadow_blend)),
                ("sdwC", rgb(color(b.shadow_color))),
                ("sdwO", share(b.shadow_opacity * strength)),
                ("bvlT", Item::Enum("bvlT", "SfBL")),
                ("bvlS", Item::Enum("BESl", style)),
                ("uglg", Item::Bool(false)),
                ("lagl", angle(b.angle)),
                ("Lald", angle(b.altitude.clamp(0.0, 90.0))),
                ("srgR", percent(b.depth.clamp(1.0, 1000.0))),
                ("blur", pixels(b.size)),
                ("bvlD", Item::Enum("BESs", direction)),
                ("TrnS", contour()),
                ("antialiasGloss", Item::Bool(false)),
                ("Sftn", pixels(b.soften)),
                ("useShape", Item::Bool(false)),
                ("useTexture", Item::Bool(false)),
            ]);
            items
        }
    };
    Item::Object(class, items)
}

/// The block that gives a layer `effects`. `color` puts a color in the file's
/// profile.
pub(crate) fn block(effects: &[Effect], color: impl Fn([u8; 3]) -> [u8; 3]) -> ([u8; 4], Vec<u8>) {
    let mut items = vec![
        ("Scl ", percent(100.0)),
        ("masterFXSwitch", Item::Bool(true)),
    ];
    let mut several = false;
    for (i, (one, many)) in KINDS.iter().enumerate() {
        // Photoshop lists the one drawn last first.
        let mut found: Vec<Item<'_>> = (effects.iter().rev())
            .filter(|e| kind(e) == i)
            .map(|e| object(e, &color))
            .collect();
        match many {
            Some(many) if found.len() > 1 => {
                several = true;
                items.push((many, Item::List(found)));
            }
            _ => items.extend(found.pop().map(|item| (*one, item))),
        }
    }
    let mut data = 0u32.to_be_bytes().to_vec(); // object effects version
    descriptor(&mut data, "null", &items);
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    (if several { *b"lmfx" } else { *b"lfx2" }, data)
}
