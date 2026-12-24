//! Busy cards, the kind automatic layout has to get right, and a check of what
//! went wrong in each format. Used by the `busy_cards` test and example.

use tandem_core::{
    Asset, Document, FormatId, Layer, LayerId, LayerKind, Props, Rect, TextAlign, TextEngine,
    presets::safe_insets, render::layer_rect,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

pub const FORMATS: [(&str, u32, u32); 4] = [
    ("Story", 1080, 1920),
    ("Square", 1080, 1080),
    ("Wide", 1920, 1080),
    ("Link", 1200, 628),
];

pub const NAMES: [&str; 5] = ["sale", "event", "carousel", "quote", "checklist"];

const W: f32 = 1080.0;
const H: f32 = 1350.0;

fn png(w: u32, h: u32, draw: impl FnOnce(&mut Pixmap)) -> Vec<u8> {
    let mut pixmap = Pixmap::new(w, h).expect("size");
    draw(&mut pixmap);
    pixmap.encode_png().expect("encodes")
}

fn disc(p: &mut Pixmap, x: f32, y: f32, r: f32, [red, green, blue]: [u8; 3]) {
    let path = PathBuilder::from_circle(x, y, r).expect("circle");
    let mut paint = Paint::default();
    paint.set_color_rgba8(red, green, blue, 255);
    paint.anti_alias = true;
    p.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

/// A stand-in portrait: head and shoulders.
fn portrait() -> Vec<u8> {
    png(600, 600, |p| {
        p.fill(Color::from_rgba8(70, 110, 140, 255));
        disc(p, 300.0, 250.0, 130.0, [226, 180, 150]);
        disc(p, 300.0, 640.0, 260.0, [40, 40, 60]);
    })
}

/// A stand-in product or scene photo with a clear subject.
fn scene(w: u32, h: u32) -> Vec<u8> {
    png(w, h, |p| {
        p.fill(Color::from_rgba8(150, 120, 100, 255));
        let (cx, cy, r) = (w as f32 * 0.55, h as f32 * 0.45, w.min(h) as f32 * 0.3);
        disc(p, cx, cy, r, [215, 160, 80]);
        disc(p, cx - r * 0.3, cy - r * 0.3, r * 0.25, [250, 220, 170]);
    })
}

/// A wordmark-shaped logo on a transparent ground.
fn logo() -> Vec<u8> {
    png(360, 100, |p| {
        disc(p, 50.0, 50.0, 46.0, [250, 250, 250]);
        for i in 0..4 {
            disc(p, 140.0 + 62.0 * i as f32, 50.0, 26.0, [250, 250, 250]);
        }
    })
}

pub struct Card {
    pub doc: Document,
    pub feed: FormatId,
}

impl Card {
    fn new(background: [u8; 4]) -> Card {
        let mut doc = Document::default();
        doc.background = background;
        let feed = doc.add_format("Feed", W as u32, H as u32);
        Card { doc, feed }
    }

    fn add(&mut self, name: &str, kind: LayerKind, r: [f32; 4], props: Props) -> LayerId {
        let rect = Rect::new(r[0], r[1], r[2], r[3]);
        let id = self.doc.add_layer(kind, self.feed, rect, props);
        self.doc.layer_mut(id).expect("added").name = name.into();
        id
    }

    fn shape(&mut self, name: &str, kind: LayerKind, r: [f32; 4], fill: [u8; 4], radius: f32) {
        let props = Props {
            fill,
            corner_radius: radius,
            ..Props::default()
        };
        self.add(name, kind, r, props);
    }

    fn picture(&mut self, name: &str, data: Vec<u8>, r: [f32; 4], radius: f32) {
        let asset = Asset::decode(&format!("{name}.png"), data).expect("decodes");
        let asset = self.doc.add_asset(asset);
        let props = Props {
            asset: Some(asset),
            corner_radius: radius,
            ..Props::default()
        };
        self.add(name, LayerKind::Image, r, props);
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        name: &str,
        text: &str,
        r: [f32; 3],
        size: f32,
        fill: [u8; 4],
        align: TextAlign,
        bold: bool,
    ) {
        let props = Props {
            text: text.into(),
            font_size: size,
            fill,
            align,
            bold,
            line_height: if size > 60.0 { 1.05 } else { 1.3 },
            ..Props::default()
        };
        self.add(name, LayerKind::Text, [r[0], r[1], r[2], size], props);
    }
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const INK: [u8; 4] = [25, 25, 30, 255];
const GOLD: [u8; 4] = [242, 184, 75, 255];
const RED: [u8; 4] = [214, 69, 52, 255];
use TextAlign::{Center, Left, Right};

pub fn card(name: &str) -> Card {
    use LayerKind::{Ellipse, Rect as Box};
    let mut c;
    match name {
        "sale" => {
            c = Card::new([28, 58, 70, 255]);
            c.picture("Logo", logo(), [80.0, 70.0, 216.0, 60.0], 0.0);
            c.text(
                "Kicker",
                "WINTER SALE",
                [80.0, 170.0, 620.0],
                40.0,
                GOLD,
                Left,
                true,
            );
            c.text(
                "Headline",
                "40% OFF",
                [80.0, 230.0, 920.0],
                190.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "Subline",
                "Everything in the winter collection",
                [80.0, 450.0, 920.0],
                44.0,
                WHITE,
                Left,
                false,
            );
            c.picture(
                "Product",
                scene(920, 520),
                [80.0, 540.0, 920.0, 520.0],
                24.0,
            );
            c.shape("Price tag", Ellipse, [800.0, 480.0, 220.0, 220.0], RED, 0.0);
            c.text(
                "Price",
                "from\n$19",
                [820.0, 532.0, 180.0],
                48.0,
                WHITE,
                Center,
                true,
            );
            c.text(
                "Date",
                "Ends Sunday 12 January",
                [80.0, 1100.0, 500.0],
                34.0,
                WHITE,
                Left,
                false,
            );
            c.shape("Button", Box, [660.0, 1085.0, 340.0, 90.0], GOLD, 45.0);
            c.text(
                "Button label",
                "Shop now",
                [660.0, 1106.0, 340.0],
                36.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Fine print",
                "Online and in store while stocks last. Exclusions apply.",
                [80.0, 1240.0, 920.0],
                24.0,
                WHITE,
                Center,
                false,
            );
        }
        "event" => {
            c = Card::new([245, 240, 232, 255]);
            c.shape("Header band", Box, [0.0, 0.0, W, 170.0], INK, 0.0);
            c.picture("Logo", logo(), [80.0, 55.0, 216.0, 60.0], 0.0);
            c.text(
                "Series",
                "DESIGN TALKS",
                [640.0, 66.0, 360.0],
                34.0,
                GOLD,
                Right,
                true,
            );
            c.text(
                "Title",
                "How small teams ship big ideas",
                [80.0, 230.0, 920.0],
                90.0,
                INK,
                Left,
                true,
            );
            c.picture("Speaker", portrait(), [80.0, 520.0, 360.0, 360.0], 180.0);
            c.text(
                "Name",
                "Marina Costa",
                [480.0, 620.0, 520.0],
                52.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Role",
                "Head of Product, Nimbus Studio",
                [480.0, 695.0, 520.0],
                34.0,
                INK,
                Left,
                false,
            );
            c.shape("Divider", Box, [80.0, 940.0, 920.0, 4.0], INK, 0.0);
            c.text(
                "When",
                "Thu 23 Jan, 19:00",
                [80.0, 980.0, 920.0],
                44.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Where",
                "Auditorium 2, Rua Augusta 1200",
                [80.0, 1045.0, 920.0],
                34.0,
                INK,
                Left,
                false,
            );
            c.shape("Button", Box, [80.0, 1170.0, 420.0, 100.0], RED, 12.0);
            c.text(
                "Button label",
                "Register free",
                [80.0, 1194.0, 420.0],
                38.0,
                WHITE,
                Center,
                true,
            );
            c.text(
                "Seats",
                "80 seats only",
                [640.0, 1198.0, 360.0],
                30.0,
                INK,
                Right,
                false,
            );
        }
        "carousel" => {
            c = Card::new([0, 0, 0, 255]);
            c.picture("Photo", scene(1080, 1350), [0.0, 0.0, W, H], 0.0);
            c.shape("Shade", Box, [0.0, 760.0, W, 590.0], [0, 0, 0, 170], 0.0);
            c.text(
                "Handle",
                "@studio.nimbus",
                [70.0, 60.0, 460.0],
                32.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "Page",
                "1/8",
                [890.0, 60.0, 120.0],
                32.0,
                WHITE,
                Right,
                false,
            );
            c.shape("Chip", Box, [70.0, 800.0, 200.0, 62.0], GOLD, 31.0);
            c.text(
                "Chip label",
                "GUIDE",
                [70.0, 812.0, 200.0],
                30.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Title",
                "7 mistakes that make your posts look crowded",
                [70.0, 890.0, 940.0],
                80.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "Subtitle",
                "And the quick fix for each one",
                [70.0, 1170.0, 940.0],
                36.0,
                WHITE,
                Left,
                false,
            );
            c.text(
                "Swipe",
                "Swipe to read",
                [650.0, 1260.0, 360.0],
                30.0,
                GOLD,
                Right,
                true,
            );
        }
        "quote" => {
            c = Card::new([60, 35, 70, 255]);
            c.shape(
                "Circle",
                Ellipse,
                [760.0, -160.0, 520.0, 520.0],
                [90, 55, 105, 255],
                0.0,
            );
            c.text(
                "Mark",
                "\u{201c}",
                [90.0, 120.0, 200.0],
                240.0,
                GOLD,
                Left,
                true,
            );
            c.text(
                "Quote",
                "The team turned a messy brief into a launch we are proud of. \
                 Every format looked like it was designed on purpose.",
                [90.0, 360.0, 900.0],
                60.0,
                WHITE,
                Left,
                false,
            );
            c.shape("Accent", Box, [90.0, 870.0, 120.0, 8.0], GOLD, 0.0);
            c.picture("Face", portrait(), [90.0, 920.0, 130.0, 130.0], 65.0);
            c.text(
                "Name",
                "Ana Ribeiro",
                [250.0, 938.0, 600.0],
                42.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "Role",
                "Marketing lead, Padaria Aurora",
                [250.0, 996.0, 700.0],
                30.0,
                WHITE,
                Left,
                false,
            );
            c.picture("Logo", logo(), [432.0, 1200.0, 216.0, 60.0], 0.0);
        }
        _ => {
            c = Card::new([250, 247, 240, 255]);
            c.text(
                "Title",
                "Before you publish, check these",
                [90.0, 110.0, 900.0],
                82.0,
                INK,
                Left,
                true,
            );
            let items = [
                "One message per card",
                "Text large enough to read on a phone",
                "Margins that survive every crop",
                "A clear next step",
            ];
            for (i, item) in items.iter().enumerate() {
                let y = 390.0 + 170.0 * i as f32;
                c.shape(
                    &format!("Dot {i}"),
                    Ellipse,
                    [90.0, y, 72.0, 72.0],
                    RED,
                    0.0,
                );
                c.text(
                    &format!("Number {i}"),
                    &(i + 1).to_string(),
                    [90.0, y + 12.0, 72.0],
                    36.0,
                    WHITE,
                    Center,
                    true,
                );
                c.text(
                    &format!("Item {i}"),
                    item,
                    [200.0, y + 10.0, 800.0],
                    40.0,
                    INK,
                    Left,
                    false,
                );
            }
            c.shape("Footer", Box, [0.0, 1180.0, W, 170.0], INK, 0.0);
            c.picture("Logo", logo(), [90.0, 1235.0, 216.0, 60.0], 0.0);
            c.text(
                "Save",
                "Save this post",
                [640.0, 1246.0, 350.0],
                34.0,
                WHITE,
                Right,
                false,
            );
        }
    }
    c
}

/// The card with every format added after it was designed.
pub fn adapted(name: &str) -> (Card, Vec<FormatId>) {
    let mut c = card(name);
    let ids = FORMATS
        .iter()
        .map(|&(n, w, h)| c.doc.add_format(n, w, h))
        .collect();
    (c, ids)
}

/// Where a layer draws: a text's glyphs, anything else's box.
fn ink(doc: &Document, text: &mut TextEngine, id: LayerId, format: FormatId) -> Rect {
    let layer = doc.layer(id).expect("layer");
    let rect = layer_rect(text, layer, format).expect("placed");
    if layer.kind != LayerKind::Text {
        return rect;
    }
    let props = layer.props(format);
    let size = props.font_size * layer.placements[&format].scale;
    match text.path(&props, size, rect.w) {
        Some(path) => {
            let b = path.bounds();
            Rect::new(rect.x + b.x(), rect.y + b.y(), b.width(), b.height())
        }
        None => rect,
    }
}

fn overlap(a: Rect, b: Rect) -> f32 {
    let w = a.right().min(b.right()) - a.x.max(b.x);
    let h = a.bottom().min(b.bottom()) - a.y.max(b.y);
    w.max(0.0) * h.max(0.0)
}

fn share(a: Rect, b: Rect) -> f32 {
    overlap(a, b) / (a.w * a.h).min(b.w * b.h).max(1.0)
}

/// A small round or square thing that words can sit beside.
fn is_figure(layer: &Layer, r: Rect) -> bool {
    layer.kind != LayerKind::Text
        && layer.name != "Logo"
        && r.w * r.h <= 0.12 * W * H
        && r.w <= 1.5 * r.h
        && r.h <= 1.5 * r.w
}

fn level(text: Rect, figure: Rect) -> bool {
    let middle = text.y + text.h / 2.0;
    middle >= figure.y && middle <= figure.bottom()
}

fn beside(text: Rect, figure: Rect) -> bool {
    let gap = (text.x - figure.right()).max(figure.x - text.right());
    level(text, figure) && (-1.0..=0.08 * W).contains(&gap)
}

/// What a designer would have to fix in `format`, in words.
pub fn problems(
    doc: &Document,
    text: &mut TextEngine,
    feed: FormatId,
    format: FormatId,
) -> Vec<String> {
    let mut out = Vec::new();
    let f = doc.format(format).expect("format");
    let (w, h) = (f.width as f32, f.height as f32);
    let safe = safe_insets(&f.name, f.width, f.height);
    let layers: Vec<_> = doc
        .layers
        .iter()
        .filter(|l| l.props(format).visible)
        .collect();
    let now: Vec<Rect> = layers
        .iter()
        .map(|l| ink(doc, text, l.id, format))
        .collect();
    let was: Vec<Rect> = layers.iter().map(|l| ink(doc, text, l.id, feed)).collect();
    for (i, l) in layers.iter().enumerate() {
        let (r, name) = (now[i], &l.name);
        let words = l.kind == LayerKind::Text;
        let logo = name == "Logo";
        if words || logo {
            if r.x < -1.0 || r.y < -1.0 || r.right() > w + 1.0 || r.bottom() > h + 1.0 {
                out.push(format!("cut off: {name} {r:?}"));
            }
            if r.x < safe.left - 1.0
                || r.y < safe.top - 1.0
                || r.right() > w - safe.right + 1.0
                || r.bottom() > h - safe.bottom + 1.0
            {
                out.push(format!("covered by the app's buttons: {name}"));
            }
        }
        // A round picture stays round.
        if l.kind == LayerKind::Image
            && l.props(feed).corner_radius >= 0.4 * was[i].w.min(was[i].h)
            && ((r.w / r.h) / (was[i].w / was[i].h) - 1.0).abs() > 0.05
        {
            out.push(format!("squashed: {name} {:.0} by {:.0}", r.w, r.h));
        }
        // Words that sat beside a picture or badge stay beside it.
        for (j, figure) in layers.iter().enumerate() {
            if words && is_figure(figure, was[j]) && beside(was[i], was[j]) {
                let gap = |t: Rect, f: Rect| (t.x - f.right()).max(f.x - t.right()) / f.h;
                if !level(r, now[j]) || gap(r, now[j]) > gap(was[i], was[j]) + 0.6 {
                    out.push(format!("pulled apart: {name} and {}", figure.name));
                }
            }
        }
        // A one-line headline does not break.
        let heading = l.props(feed).font_size >= 0.08 * W;
        if words
            && heading
            && was[i].h < l.props(feed).font_size
            && !l.props(feed).text.contains('\n')
        {
            let size = l.props(format).font_size * l.placements[&format].scale;
            if r.h > size * 1.2 {
                out.push(format!("headline broke: {name}"));
            }
        }
        if words {
            let size = l.props(format).font_size * l.placements[&format].scale;
            let floor = 0.02 * w.min(h);
            if size < floor - 0.1 {
                out.push(format!("tiny: {name} {size:.1} px (floor {floor:.1})"));
            }
        }
        for (j, other) in layers.iter().enumerate() {
            let meant = overlap(was[i], was[j]) > 0.0;
            // Words on words or pictures that were apart.
            let pictured = matches!(other.kind, LayerKind::Image);
            if words
                && ((other.kind == LayerKind::Text && j > i) || pictured)
                && !meant
                && share(r, now[j]) > 0.02
            {
                out.push(format!("overlap: {name} and {}", other.name));
            }
            // Words keep clear of the sides of a panel they sit on.
            let panel = matches!(other.kind, LayerKind::Rect) && was[j].h >= 0.3 * H;
            if words
                && panel
                && (was[i].x - was[j].x).min(was[j].right() - was[i].right()) >= 0.02 * W
                && overlap(was[i], was[j]) >= 0.99 * was[i].w * was[i].h
                && (r.x - now[j].x).min(now[j].right() - r.right()) < 0.01 * w.min(h)
            {
                out.push(format!("against the edge: {name} on {}", other.name));
            }
            // A box that was clear of some words does not cover them.
            if words
                && matches!(other.kind, LayerKind::Rect)
                && other.name != "Shade"
                && !meant
                && share(r, now[j]) > 0.02
            {
                out.push(format!("overlap: {name} and {}", other.name));
            }
            // Words that sat inside a box stay inside it.
            let boxed = matches!(other.kind, LayerKind::Rect | LayerKind::Ellipse)
                && was[j].w * was[j].h < 0.5 * W * H;
            if words
                && boxed
                && overlap(was[i], was[j]) >= 0.99 * was[i].w * was[i].h
                && overlap(r, now[j]) < 0.95 * r.w * r.h
            {
                out.push(format!("left its box: {name} and {}", other.name));
            }
        }
    }
    out
}
