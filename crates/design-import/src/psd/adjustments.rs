//! Adjustment layers. Each block is a small record of its own, or a
//! descriptor.

use raster_tools::{Adjustment, LevelsChannel};

use super::descriptor::{self, Descriptor};
use super::pixels::{cmyk_to_rgb, lab_to_rgb};
use super::reader::Reader;
use crate::error::Result;

/// The adjustment a record's blocks describe, and whether some detail of it
/// was left behind. `None` when it cannot be reproduced.
pub(super) fn read<'a>(block: impl Fn(&[u8; 4]) -> Option<&'a [u8]>) -> Option<(Adjustment, bool)> {
    let exact = |a| Some((a, false));
    if block(b"nvrt").is_some() {
        return exact(Adjustment::Invert);
    }
    if let Some(data) = block(b"brit") {
        // Newer files keep the settings in a descriptor beside the old block.
        if let Some(d) = block(b"CgEd").and_then(versioned) {
            return exact(Adjustment::BrightnessContrast {
                brightness: d.number("Brgh").unwrap_or(0.0) as f32,
                contrast: d.number("Cntr").unwrap_or(0.0) as f32,
            });
        }
        let mut r = Reader::new(data);
        return exact(Adjustment::BrightnessContrast {
            brightness: f32::from(r.i16().ok()?),
            contrast: f32::from(r.i16().ok()?),
        });
    }
    if let Some(data) = block(b"levl") {
        return exact(levels(Reader::new(data)).ok()?);
    }
    if let Some(data) = block(b"curv") {
        return exact(curves(Reader::new(data)).ok()??);
    }
    if let Some(data) = block(b"expA") {
        let mut r = Reader::new(data);
        r.u16().ok()?; // Version.
        let mut float = || r.u32().ok().map(f32::from_bits);
        return exact(Adjustment::Exposure {
            exposure: float()?,
            offset: float()?,
            gamma: float()?,
        });
    }
    if let Some(data) = block(b"hue2") {
        return hue_saturation(Reader::new(data)).ok();
    }
    if let Some(data) = block(b"blnc") {
        return exact(color_balance(Reader::new(data)).ok()?);
    }
    if let Some(data) = block(b"post") {
        let levels = u32::from(Reader::new(data).u16().ok()?);
        return exact(Adjustment::Posterize { levels });
    }
    if let Some(data) = block(b"thrs") {
        let level = f32::from(Reader::new(data).u16().ok()?);
        return exact(Adjustment::Threshold { level });
    }
    if let Some(data) = block(b"mixr") {
        return exact(channel_mixer(Reader::new(data)).ok()?);
    }
    if let Some(data) = block(b"phfl") {
        return exact(photo_filter(Reader::new(data)).ok()??);
    }
    if let Some(data) = block(b"grdm") {
        return gradient_map(Reader::new(data)).ok()?;
    }
    if let Some(d) = block(b"vibA").and_then(versioned) {
        return exact(Adjustment::Vibrance {
            vibrance: d.number("vibrance").unwrap_or(0.0) as f32,
            saturation: d.number("Strt").unwrap_or(0.0) as f32,
        });
    }
    if let Some(d) = block(b"blwh").and_then(versioned) {
        let n = |key, or: f64| d.number(key).unwrap_or(or) as f32;
        let tint = (d.bool("useTint") == Some(true))
            .then(|| d.object("tintColor").and_then(super::vector::color))
            .flatten()
            .map(|c| [c.r, c.g, c.b]);
        return exact(Adjustment::BlackAndWhite {
            reds: n("Rd", 40.0),
            yellows: n("Yllw", 60.0),
            greens: n("Grn", 40.0),
            cyans: n("Cyn", 60.0),
            blues: n("Bl", 20.0),
            magentas: n("Mgnt", 80.0),
            tint,
        });
    }
    None
}

fn versioned(data: &[u8]) -> Option<Descriptor> {
    descriptor::read_versioned(&mut Reader::new(data)).ok()
}

fn levels(mut r: Reader<'_>) -> Result<Adjustment> {
    r.u16()?; // Version.
    let mut channel = || -> Result<LevelsChannel> {
        let mut n = || r.u16().map(f32::from);
        Ok(LevelsChannel {
            in_black: n()?,
            in_white: n()?,
            out_black: n()?,
            out_white: n()?,
            gamma: n()? / 100.0,
        })
    };
    // The composite, then red, green and blue.
    Ok(Adjustment::Levels {
        rgb: channel()?,
        red: channel()?,
        green: channel()?,
        blue: channel()?,
    })
}

/// `None` for curves drawn freehand.
fn curves(mut r: Reader<'_>) -> Result<Option<Adjustment>> {
    let freehand = r.u8()? != 0;
    let version = r.u16()?;
    let which = r.u32()?;
    if freehand || version != 1 {
        return Ok(None);
    }
    // One bit for each channel that has a curve: all, red, green, blue.
    let mut curves: [Vec<(f32, f32)>; 4] = Default::default();
    for bit in 0..32 {
        if which & (1 << bit) == 0 {
            continue;
        }
        let count = r.u16()?.min(19);
        let mut points = Vec::new();
        for _ in 0..count {
            let output = f32::from(r.u16()?);
            let input = f32::from(r.u16()?);
            points.push((input, output));
        }
        if let Some(curve) = curves.get_mut(bit) {
            // A straight line from corner to corner changes nothing.
            if points != [(0.0, 0.0), (255.0, 255.0)] {
                *curve = points;
            }
        }
    }
    let [rgb, red, green, blue] = curves;
    Ok(Some(Adjustment::Curves {
        rgb,
        red,
        green,
        blue,
    }))
}

fn hue_saturation(mut r: Reader<'_>) -> Result<(Adjustment, bool)> {
    r.u16()?; // Version.
    let colorize = r.u8()? != 0;
    r.u8()?;
    let mut n = || r.i16().map(f32::from);
    let tint = [n()?, n()?, n()?];
    let master = [n()?, n()?, n()?];
    // Six color ranges: four limits, then three settings. Ranges moved away from
    // Photoshop's own limits are read at the usual ones, and reported.
    let mut ranges = [[0.0; 3]; 6];
    let mut moved = false;
    for (at, range) in ranges.iter_mut().enumerate() {
        let mut limits = [0.0; 4];
        for limit in &mut limits {
            *limit = n()?;
        }
        *range = [n()?, n()?, n()?];
        let centre = at as f32 * 60.0;
        let usual = [-45.0, -15.0, 15.0, 45.0].map(|d: f32| (centre + d).rem_euclid(360.0));
        moved |= *range != [0.0; 3] && limits != usual;
    }
    let [hue, saturation, lightness] = if colorize { tint } else { master };
    Ok((
        Adjustment::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
            ranges: if colorize { Default::default() } else { ranges },
        },
        moved && !colorize,
    ))
}

fn color_balance(mut r: Reader<'_>) -> Result<Adjustment> {
    let mut three = || -> Result<[f32; 3]> {
        let mut n = || r.i16().map(f32::from);
        Ok([n()?, n()?, n()?])
    };
    let (shadows, midtones, highlights) = (three()?, three()?, three()?);
    Ok(Adjustment::ColorBalance {
        shadows,
        midtones,
        highlights,
        preserve_luminosity: r.u8()? != 0,
    })
}

fn channel_mixer(mut r: Reader<'_>) -> Result<Adjustment> {
    r.u16()?; // Version.
    let monochrome = r.u16()? != 0;
    // Red, green and blue out, each from red, green, blue, black (only in
    // CMYK) and a constant. With one gray output, it comes first.
    let mut row = || -> Result<[f32; 4]> {
        let mut n = || r.i16().map(f32::from);
        let [red, green, blue, _black, constant] = [n()?, n()?, n()?, n()?, n()?];
        Ok([red, green, blue, constant])
    };
    let red = row()?;
    let (green, blue) = if monochrome {
        (red, red)
    } else {
        (row()?, row()?)
    };
    Ok(Adjustment::ChannelMixer {
        red,
        green,
        blue,
        monochrome,
    })
}

/// `None` for the version that stores its color as XYZ.
fn photo_filter(mut r: Reader<'_>) -> Result<Option<Adjustment>> {
    if r.u16()? != 2 {
        return Ok(None);
    }
    let Some(color) = stored_color(&mut r)? else {
        return Ok(None);
    };
    Ok(Some(Adjustment::PhotoFilter {
        color,
        density: r.u32()? as f32,
        preserve_luminosity: r.u8()? != 0,
    }))
}

/// A color as a space number and four components.
fn stored_color(r: &mut Reader<'_>) -> Result<Option<[u8; 3]>> {
    let space = r.u16()?;
    let [a, b, c, d] = [r.u16()?, r.u16()?, r.u16()?, r.u16()?];
    let part = |v: u16| f32::from(v) / 65535.0;
    let byte = |v: u16| (part(v) * 255.0).round() as u8;
    Ok(match space {
        0 => Some([byte(a), byte(b), byte(c)]),
        // Zero is full ink.
        2 => Some(cmyk_to_rgb(
            1.0 - part(a),
            1.0 - part(b),
            1.0 - part(c),
            1.0 - part(d),
        )),
        // Hundredths, with the color axes signed.
        7 => Some(lab_to_rgb(
            f32::from(a) / 100.0,
            f32::from(b as i16) / 100.0,
            f32::from(c as i16) / 100.0,
        )),
        // Ten thousandths of black.
        8 => Some([(255.0 - f32::from(a) * 0.0255).round().clamp(0.0, 255.0) as u8; 3]),
        _ => None,
    })
}

/// The color stops of a gradient map, and whether their midpoints were moved.
/// `None` for a noise gradient or colors that cannot be read.
fn gradient_map(mut r: Reader<'_>) -> Result<Option<(Adjustment, bool)>> {
    let version = r.u16()?;
    if version != 1 && version != 3 {
        return Ok(None);
    }
    let reverse = r.u8()? != 0;
    r.u8()?; // Dithered.
    if version == 3 {
        r.skip(4)?; // How colors are blended between the stops.
    }
    r.unicode()?; // Name.
    let mut stops = Vec::new();
    let mut moved = false;
    for _ in 0..r.u16()? {
        let location = r.u32()?;
        let midpoint = r.u32()?;
        let color = stored_color(&mut r)?;
        r.skip(2)?;
        let Some(color) = color else {
            return Ok(None);
        };
        // The last midpoint leads nowhere.
        moved |= midpoint != 50 && location < 4096;
        stops.push((location as f32 / 4096.0, color));
    }
    Ok((!stops.is_empty()).then_some((Adjustment::GradientMap { stops, reverse }, moved)))
}
