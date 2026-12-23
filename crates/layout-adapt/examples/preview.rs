//! Writes an SVG contact sheet of sample designs adapted to several formats.
//! `cargo run --example preview -- out_dir`

use std::fmt::Write as _;

use layout_adapt::*;

fn text(id: &str, rect: Rect, content: &str, size: f32, align: TextAlign) -> Element {
    let mut t = TextSpec::new(content, size);
    t.align = align;
    Element::new(id, rect, ElementKind::Text(t))
}

fn photo(id: &str, rect: Rect) -> Element {
    Element::new(id, rect, ElementKind::Image(ImageSpec::default()))
}

fn designs() -> Vec<(&'static str, Design)> {
    let full = Rect::new(0.0, 0.0, 1080.0, 1350.0);
    let promo = Design {
        format: presets::instagram_post(),
        elements: vec![
            Element::new("bg", full, ElementKind::Shape).role(Role::Background),
            Element::new(
                "logo",
                Rect::new(80.0, 80.0, 200.0, 70.0),
                ElementKind::Logo,
            ),
            text(
                "title",
                Rect::new(80.0, 220.0, 920.0, 230.0),
                "Summer sale starts today",
                96.0,
                TextAlign::Left,
            ),
            photo("product", Rect::new(80.0, 500.0, 920.0, 560.0)),
            Element::new(
                "button",
                Rect::new(340.0, 1120.0, 400.0, 110.0),
                ElementKind::Shape,
            ),
            text(
                "cta",
                Rect::new(390.0, 1151.0, 300.0, 48.0),
                "Shop now",
                40.0,
                TextAlign::Center,
            ),
        ],
    };
    let panel = Design {
        format: presets::instagram_post(),
        elements: vec![
            Element::new("bg", full, ElementKind::Shape),
            photo("hero", Rect::new(0.0, 0.0, 1080.0, 760.0)),
            text(
                "kicker",
                Rect::new(90.0, 830.0, 900.0, 43.0),
                "NEW COLLECTION",
                36.0,
                TextAlign::Center,
            ),
            text(
                "title",
                Rect::new(90.0, 895.0, 900.0, 200.0),
                "Made for slow mornings",
                84.0,
                TextAlign::Center,
            ),
            text(
                "body",
                Rect::new(140.0, 1130.0, 800.0, 96.0),
                "Soft linen pieces in five warm colours, out this Friday.",
                34.0,
                TextAlign::Center,
            ),
            Element::new(
                "badge",
                Rect::new(880.0, 40.0, 160.0, 160.0),
                ElementKind::Logo,
            ),
        ],
    };
    vec![("promo", promo), ("panel", panel)]
}

fn colour(id: &str) -> &'static str {
    match id {
        "bg" => "#f3ead8",
        "logo" | "badge" => "#1d3557",
        "product" | "hero" => "#8ab6a9",
        "button" => "#e76f51",
        _ => "none",
    }
}

fn draw(svg: &mut String, design: &Design, format: &Format, a: &Adaptation) {
    for (e, p) in design.elements.iter().zip(&a.placements) {
        if !p.visible {
            continue;
        }
        let r = p.rect;
        match &e.kind {
            ElementKind::Text(t) => {
                let size = p.font_size.unwrap_or(t.font_size);
                let ink = if e.id == "cta" { "#ffffff" } else { "#222222" };
                let (x, anchor) = match t.align {
                    TextAlign::Left => (r.x, "start"),
                    TextAlign::Center => (r.cx(), "middle"),
                    TextAlign::Right => (r.right(), "end"),
                };
                // Greedy wrap, limited to the planned number of lines.
                let planned = p.lines.unwrap_or(1) as usize;
                let mut lines: Vec<String> = vec![String::new()];
                for word in t.content.split_whitespace() {
                    let last = lines.last_mut().unwrap();
                    let candidate = format!("{last} {word}").trim().to_string();
                    let probe = TextSpec::new(candidate.clone(), t.font_size);
                    if !last.is_empty()
                        && lines.len() < planned
                        && ApproxMeasurer.line_count(&probe, size, r.w * 1.05) > 1
                    {
                        lines.push(word.to_string());
                    } else {
                        *lines.last_mut().unwrap() = candidate;
                    }
                }
                for (n, line) in lines.iter().enumerate() {
                    let y = r.y + size * t.line_height * (n as f32) + size * 0.95;
                    let _ = write!(
                        svg,
                        r#"<text x="{x}" y="{y}" font-family="Inter" font-weight="700" font-size="{size}" fill="{ink}" text-anchor="{anchor}">{line}</text>"#
                    );
                }
                let _ = write!(
                    svg,
                    r##"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#d00" stroke-width="2" stroke-dasharray="8 8" opacity="0.5"/>"##,
                    r.x, r.y, r.w, r.h
                );
            }
            _ => {
                let _ = write!(
                    svg,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" rx="{}"/>"#,
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    colour(&e.id),
                    if e.id == "button" {
                        24.0 * p.scale
                    } else {
                        0.0
                    }
                );
                if matches!(e.kind, ElementKind::Image(_)) {
                    // A circle at the focal point shows how the crop behaves.
                    let d = r.w.min(r.h) * 0.3;
                    let _ = write!(
                        svg,
                        r##"<circle cx="{}" cy="{}" r="{d}" fill="#457b9d"/>"##,
                        r.cx(),
                        r.cy()
                    );
                }
            }
        }
    }
    let s = format.safe_rect();
    let _ = write!(
        svg,
        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#06f" stroke-width="3" opacity="0.4"/>"##,
        s.x, s.y, s.w, s.h
    );
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "preview".into());
    std::fs::create_dir_all(&out).expect("create output folder");
    let targets = [
        presets::instagram_post(),
        presets::instagram_story(),
        presets::meta_story_ad(),
        presets::instagram_square(),
        presets::facebook_post(),
        presets::youtube_banner(),
        presets::linkedin_cover(),
    ];
    for (name, design) in designs() {
        let height = 640.0;
        let mut x = 20.0;
        let mut body = String::new();
        for f in &targets {
            let a = adapt(&design, f);
            let k = height / f.height;
            let k = k.min(760.0 / f.width);
            let _ = write!(
                body,
                r##"<text x="{x}" y="30" font-family="Inter" font-size="16" fill="#000">{} {:?}</text><g transform="translate({x},45) scale({k})"><clipPath id="c{name}{}"><rect width="{}" height="{}"/></clipPath><g clip-path="url(#c{name}{})">"##,
                f.name, a.arrangement, f.id, f.width, f.height, f.id
            );
            draw(&mut body, &design, f, &a);
            body.push_str("</g></g>");
            x += (f.width * k).max(190.0) + 24.0;
            println!("{name} {}: {:?} {:?}", f.id, a.arrangement, a.warnings);
        }
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{x}" height="710"><rect width="100%" height="100%" fill="#ffffff"/>{body}</svg>"##
        );
        std::fs::write(format!("{out}/{name}.svg"), svg).expect("write svg");
    }
}
