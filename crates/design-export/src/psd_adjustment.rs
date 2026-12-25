//! Adjustment layers in a PSD: the block of a layer that tells Photoshop to
//! adjust what is under it. The layouts follow what the `ag-psd` library
//! writes, which Photoshop reads.

use raster_tools::{Adjustment, LevelsChannel};

use crate::psd_text::{Item, descriptor, unicode};

/// Tagged blocks of a layer record: a four letter key and its data.
pub(crate) type Blocks = Vec<([u8; 4], Vec<u8>)>;

/// Whether Photoshop has this adjustment with these settings, so that
/// [`PsdLayer::adjustment`](crate::PsdLayer::adjustment) can hold it. It works
/// some of them out its own way, so colors can differ a little.
pub fn psd_can_adjust(adjustment: &Adjustment) -> bool {
    blocks(adjustment, |c| c).is_some()
}

fn u16_be(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn i16_be(out: &mut Vec<u8>, v: i16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn u32_be(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

/// `v` rounded, if Photoshop's slider reaches it.
fn whole(v: f32, min: i16, max: i16) -> Option<i16> {
    let v = v.round();
    (f32::from(min)..=f32::from(max))
        .contains(&v)
        .then_some(v as i16)
}

fn three(values: [f32; 3], min: i16, max: i16) -> Option<[i16; 3]> {
    let [a, b, c] = values;
    Some([
        whole(a, min, max)?,
        whole(b, min, max)?,
        whole(c, min, max)?,
    ])
}

/// A color as a space number (0 is RGB) and four components.
fn color_value(out: &mut Vec<u8>, [r, g, b]: [u8; 3]) {
    u16_be(out, 0);
    for v in [r, g, b] {
        u16_be(out, u16::from(v) * 257);
    }
    u16_be(out, 0);
}

fn one(key: &[u8; 4], data: Vec<u8>) -> Option<Blocks> {
    Some(vec![(*key, data)])
}

/// The blocks for `adjustment`, or `None` when Photoshop cannot hold it.
/// `color` converts its sRGB colors to those of the file.
pub(crate) fn blocks(
    adjustment: &Adjustment,
    mut color: impl FnMut([u8; 3]) -> [u8; 3],
) -> Option<Blocks> {
    use Adjustment as A;
    let mut data = Vec::new();
    match adjustment {
        A::Invert => one(b"nvrt", data),
        A::BrightnessContrast {
            brightness,
            contrast,
        } => {
            // Not the legacy mode, which clips; its contrast starts at -50.
            let brightness = whole(*brightness, -150, 150)?;
            let contrast = whole(*contrast, -50, 100)?;
            for v in [brightness, contrast, 127] {
                i16_be(&mut data, v);
            }
            data.extend_from_slice(&[0, 0]);
            let mut settings = Vec::new();
            descriptor(
                &mut settings,
                "null",
                &[
                    ("Vrsn", Item::Long(1)),
                    ("Brgh", Item::Long(brightness.into())),
                    ("Cntr", Item::Long(contrast.into())),
                    ("means", Item::Long(127)),
                    ("Lab ", Item::Bool(false)),
                    ("useLegacy", Item::Bool(false)),
                    ("Auto", Item::Bool(false)),
                ],
            );
            Some(vec![(*b"brit", data), (*b"CgEd", settings)])
        }
        A::Exposure {
            exposure,
            offset,
            gamma,
        } => {
            let inside = (-20.0..=20.0).contains(exposure)
                && (-0.5..=0.5).contains(offset)
                && (0.01..=9.99).contains(gamma);
            if !inside {
                return None;
            }
            u16_be(&mut data, 1);
            for v in [exposure, offset, gamma] {
                u32_be(&mut data, v.to_bits());
            }
            data.extend_from_slice(&[0, 0]);
            one(b"expA", data)
        }
        A::Levels {
            rgb,
            red,
            green,
            blue,
        } => {
            u16_be(&mut data, 2);
            let channel = |c: &LevelsChannel| -> Option<[i16; 5]> {
                let black = whole(c.in_black, 0, 253)?;
                let white = whole(c.in_white, 2, 255)?;
                if white < black + 2 || !(0.1..=9.99).contains(&c.gamma) {
                    return None;
                }
                Some([
                    black,
                    white,
                    whole(c.out_black, 0, 255)?,
                    whole(c.out_white, 0, 255)?,
                    (c.gamma * 100.0).round() as i16,
                ])
            };
            let mut channels = Vec::new();
            for c in [rgb, red, green, blue] {
                channels.push(channel(c)?);
            }
            // The block has 29 records, of which RGB images use the first four.
            channels.resize(29, [0, 255, 0, 255, 100]);
            for v in channels.into_iter().flatten() {
                i16_be(&mut data, v);
            }
            one(b"levl", data)
        }
        A::Curves {
            rgb,
            red,
            green,
            blue,
        } => {
            let mut curves = Vec::new();
            for (channel, points) in [rgb, red, green, blue].into_iter().enumerate() {
                if !points.is_empty() {
                    curves.push((channel as u16, curve(points)?));
                }
            }
            if curves.is_empty() {
                curves.push((0, vec![(0, 0), (255, 255)]));
            }
            let write = |data: &mut Vec<u8>, points: &[(u16, u16)]| {
                u16_be(data, points.len() as u16);
                for &(input, output) in points {
                    u16_be(data, output);
                    u16_be(data, input);
                }
            };
            data.push(0); // points, not freehand
            u16_be(&mut data, 1);
            u32_be(&mut data, curves.iter().fold(0, |bits, c| bits | 1 << c.0));
            for (_, points) in &curves {
                write(&mut data, points);
            }
            // The same again, each curve with its channel.
            data.extend_from_slice(b"Crv ");
            u16_be(&mut data, 4);
            u32_be(&mut data, curves.len() as u32);
            for (channel, points) in &curves {
                u16_be(&mut data, *channel);
                write(&mut data, points);
            }
            one(b"curv", data)
        }
        A::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
            ranges,
        } => {
            // Stored from -180 to 180.
            let hue = whole((hue + 180.0).rem_euclid(360.0) - 180.0, -180, 180)?;
            let lightness = whole(*lightness, -100, 100)?;
            let saturation = whole(*saturation, -100, 100)?;
            let (tint, master) = if *colorize {
                ([hue, saturation.max(0), lightness], [0; 3])
            } else {
                ([0, 25, 0], [hue, saturation, lightness])
            };
            u16_be(&mut data, 2);
            data.extend_from_slice(&[u8::from(*colorize), 0]);
            for v in tint.into_iter().chain(master) {
                i16_be(&mut data, v);
            }
            // Reds, yellows, greens, cyans, blues and magentas.
            for (at, limits) in [
                [315, 345, 15, 45],
                [15, 45, 75, 105],
                [75, 105, 135, 165],
                [135, 165, 195, 225],
                [195, 225, 255, 285],
                [255, 285, 315, 345],
            ]
            .into_iter()
            .enumerate()
            {
                let [h, sat, light] = if *colorize { [0.0; 3] } else { ranges[at] };
                let values = [
                    whole(h, -180, 180)?,
                    whole(sat, -100, 100)?,
                    whole(light, -100, 100)?,
                ];
                for v in limits.into_iter().chain(values) {
                    i16_be(&mut data, v);
                }
            }
            one(b"hue2", data)
        }
        A::Vibrance {
            vibrance,
            saturation,
        } => {
            descriptor(
                &mut data,
                "null",
                &[
                    ("vibrance", Item::Long(whole(*vibrance, -100, 100)?.into())),
                    ("Strt", Item::Long(whole(*saturation, -100, 100)?.into())),
                ],
            );
            one(b"vibA", data)
        }
        A::ColorBalance {
            shadows,
            midtones,
            highlights,
            preserve_luminosity,
        } => {
            for range in [shadows, midtones, highlights] {
                for v in three(*range, -100, 100)? {
                    i16_be(&mut data, v);
                }
            }
            data.extend_from_slice(&[u8::from(*preserve_luminosity), 0]);
            one(b"blnc", data)
        }
        A::BlackAndWhite {
            reds,
            yellows,
            greens,
            cyans,
            blues,
            magentas,
            tint,
        } => {
            let mix = |v: &f32| whole(*v, -200, 300).map(|v| Item::Long(v.into()));
            let [r, g, b] = color(tint.unwrap_or([225, 211, 179])).map(f64::from);
            let shade_items = [
                ("Rd  ", Item::Double(r)),
                ("Grn ", Item::Double(g)),
                ("Bl  ", Item::Double(b)),
            ];
            descriptor(
                &mut data,
                "null",
                &[
                    ("Rd  ", mix(reds)?),
                    ("Yllw", mix(yellows)?),
                    ("Grn ", mix(greens)?),
                    ("Cyn ", mix(cyans)?),
                    ("Bl  ", mix(blues)?),
                    ("Mgnt", mix(magentas)?),
                    ("useTint", Item::Bool(tint.is_some())),
                    ("tintColor", Item::Object("RGBC", shade_items.into())),
                    ("bwPresetKind", Item::Long(1)),
                    ("blackAndWhitePresetFileName", Item::Text("")),
                ],
            );
            one(b"blwh", data)
        }
        A::PhotoFilter {
            color: lens,
            density,
            preserve_luminosity,
        } => {
            let density = whole(*density, 1, 100)?;
            u16_be(&mut data, 2);
            color_value(&mut data, color(*lens));
            u32_be(&mut data, density as u32);
            data.extend_from_slice(&[u8::from(*preserve_luminosity), 0, 0, 0]);
            one(b"phfl", data)
        }
        A::ChannelMixer {
            red,
            green,
            blue,
            monochrome,
        } => {
            let row = |values: &[f32; 4]| -> Option<[i16; 5]> {
                let [r, g, b, constant] = *values;
                let [r, g, b] = three([r, g, b], -200, 200)?;
                Some([r, g, b, 0, whole(constant, -200, 200)?])
            };
            // With one gray output, it comes first and the rest is empty.
            let mut rows = if *monochrome {
                vec![row(red)?]
            } else {
                vec![row(red)?, row(green)?, row(blue)?]
            };
            rows.resize(4, [0; 5]);
            u16_be(&mut data, 1);
            u16_be(&mut data, u16::from(*monochrome));
            for v in rows.into_iter().flatten() {
                i16_be(&mut data, v);
            }
            one(b"mixr", data)
        }
        A::Posterize { levels } => {
            if !(2..=255).contains(levels) {
                return None;
            }
            u16_be(&mut data, *levels as u16);
            u16_be(&mut data, 0);
            one(b"post", data)
        }
        A::Threshold { level } => {
            // White from `level` upwards, in whole steps.
            u16_be(&mut data, whole((level - 0.001).ceil(), 1, 255)? as u16);
            u16_be(&mut data, 0);
            one(b"thrs", data)
        }
        A::GradientMap { stops, reverse } => {
            let mut stops = stops.clone();
            stops.retain(|s| s.0.is_finite());
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Photoshop's gradients have two stops or more.
            if let [(_, only)] = stops[..] {
                stops = vec![(0.0, only), (1.0, only)];
            }
            if stops.is_empty() || stops.len() > 1000 {
                return None;
            }
            u16_be(&mut data, 1);
            data.extend_from_slice(&[u8::from(*reverse), 0]); // not dithered
            unicode(&mut data, "Gradient");
            u16_be(&mut data, stops.len() as u16);
            for (at, stop) in stops {
                u32_be(&mut data, (at.clamp(0.0, 1.0) * 4096.0).round() as u32);
                u32_be(&mut data, 50); // midpoint
                color_value(&mut data, color(stop));
                u16_be(&mut data, 0);
            }
            u16_be(&mut data, 2); // opaque from end to end
            for at in [0, 4096] {
                u32_be(&mut data, at);
                u32_be(&mut data, 50);
                u16_be(&mut data, 255);
            }
            // Smoothness, then what only noise gradients use.
            for v in [2, 4096, 32, 0] {
                u16_be(&mut data, v);
            }
            u32_be(&mut data, 0); // seed
            u32_be(&mut data, 0); // no added transparency, colors not restricted
            u32_be(&mut data, 4096); // roughness
            u16_be(&mut data, 3); // RGB
            for v in [0, 0, 0, 0, 0x8000, 0x8000, 0x8000, 0x8000] {
                u16_be(&mut data, v);
            }
            u32_be(&mut data, 0);
            one(b"grdm", data)
        }
        // Photoshop has no warm and cool adjustment, and a lookup table would
        // need a color profile of its own.
        A::Temperature { .. } | A::ColorLookup { .. } => None,
    }
}

/// Points of a curve as Photoshop keeps them: 2 to 19 whole `(input, output)`
/// pairs, from dark to light.
fn curve(points: &[(f32, f32)]) -> Option<Vec<(u16, u16)>> {
    let step = |v: f32| v.is_finite().then(|| v.clamp(0.0, 255.0).round() as u16);
    let mut out = Vec::new();
    for &(input, output) in points {
        out.push((step(input)?, step(output)?));
    }
    out.sort_by_key(|p| p.0);
    out.dedup_by_key(|p| p.0);
    (2..=19).contains(&out.len()).then_some(out)
}
