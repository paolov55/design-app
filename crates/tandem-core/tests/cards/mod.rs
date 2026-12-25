//! Busy cards, the kind automatic layout has to get right, and a check of what
//! went wrong in each format. Used by the `busy_cards` test and example.

use tandem_core::{
    Asset, Document, FormatId, Layer, LayerId, LayerKind, Props, Rect, TextAlign, TextEngine,
    presets::safe_insets, render::layer_rect,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

pub const FORMATS: [(&str, u32, u32); 5] = [
    ("Feed", 1080, 1350),
    ("Story", 1080, 1920),
    ("Square", 1080, 1080),
    ("Wide", 1920, 1080),
    ("Link", 1200, 628),
];

pub const NAMES: [&str; 31] = [
    "sale",
    "event",
    "carousel",
    "quote",
    "checklist",
    "testimonial",
    "prices",
    "collage",
    "portuguese",
    "numbers",
    "story sale",
    "story photo",
    "wide event",
    "wide banner",
    "wide features",
    "compare",
    "team",
    "app",
    "recipe",
    "partners",
    "tags",
    "badge",
    "timeline",
    "tiles",
    "sticker",
    "halves",
    "steps",
    "coupon",
    "location",
    "lookbook",
    "wide stats",
];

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
        Card::sized(background, "Feed", W as u32, H as u32)
    }

    /// A card designed in the format given.
    fn sized(background: [u8; 4], format: &str, width: u32, height: u32) -> Card {
        let mut doc = Document::default();
        doc.background = background;
        let feed = doc.add_format(format, width, height);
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
        "compare" => {
            c = Card::new([245, 240, 232, 255]);
            c.text(
                "Title",
                "One week apart",
                [60.0, 110.0, 960.0],
                92.0,
                INK,
                Center,
                true,
            );
            for (i, label) in ["Before", "After"].iter().enumerate() {
                let x = 60.0 + 490.0 * i as f32;
                c.picture(
                    &format!("Photo {i}"),
                    scene(700, 1000),
                    [x, 300.0, 470.0, 700.0],
                    24.0,
                );
                c.text(
                    &format!("Label {i}"),
                    label,
                    [x, 1030.0, 470.0],
                    44.0,
                    INK,
                    Center,
                    true,
                );
            }
            c.text(
                "Handle",
                "@ateliê.nimbus",
                [60.0, 1220.0, 960.0],
                32.0,
                RED,
                Center,
                false,
            );
        }
        "team" => {
            c = Card::new([28, 58, 70, 255]);
            c.text(
                "Title",
                "Meet the team",
                [60.0, 90.0, 960.0],
                92.0,
                WHITE,
                Center,
                true,
            );
            let people = [
                ("Ana Ribeiro", "Art direction"),
                ("Caio Lima", "Motion"),
                ("Duda Alves", "Illustration"),
                ("Noa Castro", "Copy"),
            ];
            for (i, (who, role)) in people.iter().enumerate() {
                let x = 130.0 + 500.0 * (i % 2) as f32;
                let y = 270.0 + 500.0 * (i / 2) as f32;
                c.picture(
                    &format!("Face {i}"),
                    portrait(),
                    [x + 25.0, y, 270.0, 270.0],
                    135.0,
                );
                c.text(
                    &format!("Who {i}"),
                    who,
                    [x - 30.0, y + 295.0, 380.0],
                    42.0,
                    WHITE,
                    Center,
                    true,
                );
                c.text(
                    &format!("Role {i}"),
                    role,
                    [x - 30.0, y + 355.0, 380.0],
                    32.0,
                    GOLD,
                    Center,
                    false,
                );
            }
        }
        "app" => {
            c = Card::new([238, 232, 250, 255]);
            c.text(
                "Headline",
                "Your week,\nin one place",
                [80.0, 100.0, 920.0],
                90.0,
                INK,
                Center,
                true,
            );
            c.shape("Phone", Box, [340.0, 370.0, 400.0, 720.0], INK, 56.0);
            c.picture(
                "Screen",
                scene(720, 1360),
                [360.0, 390.0, 360.0, 680.0],
                40.0,
            );
            for (i, store) in ["App Store", "Google Play"].iter().enumerate() {
                let x = 190.0 + 370.0 * i as f32;
                c.shape(
                    &format!("Button {i}"),
                    Box,
                    [x, 1160.0, 330.0, 96.0],
                    INK,
                    48.0,
                );
                c.text(
                    &format!("Store {i}"),
                    store,
                    [x, 1188.0, 330.0],
                    36.0,
                    WHITE,
                    Center,
                    true,
                );
            }
        }
        "recipe" => {
            c = Card::new([255, 250, 242, 255]);
            c.picture("Dish", scene(1400, 800), [0.0, 0.0, W, 560.0], 0.0);
            c.text(
                "Title",
                "Pão de queijo",
                [80.0, 620.0, 920.0],
                88.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Time",
                "40 min  •  makes 24",
                [80.0, 740.0, 920.0],
                34.0,
                RED,
                Left,
                true,
            );
            c.text(
                "Ingredients",
                "500 g sour starch\n250 ml whole milk\n120 ml oil\n2 eggs\n200 g aged cheese\n1 tsp salt",
                [80.0, 830.0, 420.0],
                34.0,
                INK,
                Left,
                false,
            );
            c.text(
                "Method",
                "Scald the starch with the hot milk and oil. Let it cool, then work in the eggs and cheese. Roll small balls and bake at 200 °C until golden.",
                [580.0, 830.0, 420.0],
                34.0,
                INK,
                Left,
                false,
            );
        }
        "partners" => {
            c = Card::new([250, 248, 244, 255]);
            c.text(
                "Title",
                "Made with our friends",
                [80.0, 320.0, 920.0],
                72.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Intro",
                "Five studios, one weekend of workshops and open doors.",
                [140.0, 450.0, 800.0],
                36.0,
                INK,
                Center,
                false,
            );
            for i in 0..5 {
                let x = 80.0 + 190.0 * i as f32;
                c.shape(
                    &format!("Plate {i}"),
                    Box,
                    [x, 860.0, 160.0, 100.0],
                    INK,
                    16.0,
                );
                c.picture(
                    &format!("Partner {i}"),
                    logo(),
                    [x + 16.0, 892.0, 128.0, 36.0],
                    0.0,
                );
            }
            c.text(
                "Date",
                "14 and 15 March",
                [80.0, 1180.0, 920.0],
                40.0,
                RED,
                Center,
                true,
            );
        }
        "tags" => {
            c = Card::new([28, 58, 70, 255]);
            c.text(
                "Title",
                "What are you into?",
                [80.0, 220.0, 920.0],
                80.0,
                WHITE,
                Left,
                true,
            );
            let tags = [
                ("Branding", 80.0, 420.0, 290.0),
                ("Editorial", 390.0, 420.0, 280.0),
                ("Motion", 690.0, 420.0, 240.0),
                ("Type design", 80.0, 540.0, 340.0),
                ("Packaging", 440.0, 540.0, 310.0),
            ];
            for (i, (label, x, y, w)) in tags.iter().enumerate() {
                c.shape(&format!("Chip {i}"), Box, [*x, *y, *w, 96.0], GOLD, 48.0);
                c.text(
                    &format!("Tag {i}"),
                    label,
                    [*x, *y + 26.0, *w],
                    38.0,
                    INK,
                    Center,
                    true,
                );
            }
            c.text(
                "Ask",
                "Tell us in the comments and we will plan the next talks around it.",
                [80.0, 760.0, 760.0],
                40.0,
                WHITE,
                Left,
                false,
            );
            c.picture("Logo", logo(), [80.0, 1200.0, 216.0, 60.0], 0.0);
        }
        "badge" => {
            c = Card::new([245, 240, 232, 255]);
            c.text(
                "Title",
                "New in the shop",
                [80.0, 90.0, 920.0],
                76.0,
                INK,
                Left,
                true,
            );
            c.picture(
                "Product",
                scene(900, 800),
                [80.0, 240.0, 920.0, 700.0],
                32.0,
            );
            let first = c.doc.layers.len();
            c.shape("Seal", Ellipse, [770.0, 190.0, 260.0, 260.0], RED, 0.0);
            c.text(
                "From",
                "from",
                [770.0, 260.0, 260.0],
                36.0,
                WHITE,
                Center,
                false,
            );
            c.text(
                "Price",
                "R$ 49",
                [770.0, 310.0, 260.0],
                68.0,
                WHITE,
                Center,
                true,
            );
            let seal: Vec<LayerId> = c.doc.layers[first..].iter().map(|l| l.id).collect();
            c.doc.group_layers(&seal).expect("groups");
            let first = c.doc.layers.len();
            c.text(
                "Name",
                "Clay mug",
                [80.0, 990.0, 700.0],
                52.0,
                INK,
                Left,
                true,
            );
            c.text(
                "About",
                "Thrown by hand and glazed in the back room. Each one comes out a little different.",
                [80.0, 1070.0, 760.0],
                34.0,
                INK,
                Left,
                false,
            );
            let words: Vec<LayerId> = c.doc.layers[first..].iter().map(|l| l.id).collect();
            c.doc.group_layers(&words).expect("groups");
        }
        "timeline" => {
            c = Card::new([250, 248, 244, 255]);
            c.text(
                "Title",
                "Our first ten years",
                [80.0, 100.0, 920.0],
                76.0,
                INK,
                Left,
                true,
            );
            c.shape("Line", Box, [115.0, 290.0, 6.0, 870.0], INK, 3.0);
            let years = [
                ("2016", "Two friends and a borrowed press"),
                ("2019", "The first shop opens on Rua do Sol"),
                ("2022", "Twelve people, three workshops"),
                ("2026", "Shipping to forty cities"),
            ];
            for (i, (year, what)) in years.iter().enumerate() {
                let y = 300.0 + 240.0 * i as f32;
                c.shape(
                    &format!("Dot {i}"),
                    Ellipse,
                    [94.0, y, 48.0, 48.0],
                    RED,
                    0.0,
                );
                c.text(
                    &format!("Year {i}"),
                    year,
                    [190.0, y - 4.0, 400.0],
                    48.0,
                    RED,
                    Left,
                    true,
                );
                c.text(
                    &format!("What {i}"),
                    what,
                    [190.0, y + 66.0, 800.0],
                    34.0,
                    INK,
                    Left,
                    false,
                );
            }
        }
        "tiles" => {
            c = Card::new([28, 58, 70, 255]);
            c.text(
                "Title",
                "The year in numbers",
                [80.0, 110.0, 920.0],
                76.0,
                WHITE,
                Center,
                true,
            );
            let stats = [
                ("1 200", "orders"),
                ("38", "cities"),
                ("96%", "came back"),
                ("7", "new people"),
            ];
            for (i, (n, what)) in stats.iter().enumerate() {
                let x = 80.0 + 470.0 * (i % 2) as f32;
                let y = 320.0 + 430.0 * (i / 2) as f32;
                c.shape(&format!("Tile {i}"), Box, [x, y, 450.0, 410.0], WHITE, 32.0);
                c.text(
                    &format!("Stat {i}"),
                    n,
                    [x, y + 110.0, 450.0],
                    110.0,
                    RED,
                    Center,
                    true,
                );
                c.text(
                    &format!("Unit {i}"),
                    what,
                    [x, y + 270.0, 450.0],
                    40.0,
                    INK,
                    Center,
                    false,
                );
            }
            c.picture("Logo", logo(), [432.0, 1230.0, 216.0, 60.0], 0.0);
        }
        "sticker" => {
            c = Card::new([245, 240, 232, 255]);
            c.picture("Photo", scene(1200, 1500), [0.0, 0.0, W, H], 0.0);
            c.shape("Sticker", Box, [620.0, 130.0, 400.0, 130.0], RED, 16.0);
            c.text(
                "Shout",
                "NEW!",
                [620.0, 160.0, 400.0],
                64.0,
                WHITE,
                Center,
                true,
            );
            let turned: Vec<LayerId> = c.doc.layers[c.doc.layers.len() - 2..]
                .iter()
                .map(|l| l.id)
                .collect();
            for id in turned {
                let layer = c.doc.layer_mut(id).expect("added");
                layer.placements.get_mut(&c.feed).expect("placed").rotation = 12.0;
            }
            c.shape("Panel", Box, [60.0, 960.0, 960.0, 330.0], WHITE, 28.0);
            c.text(
                "Title",
                "Ceramics for slow mornings",
                [110.0, 1010.0, 860.0],
                58.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Info",
                "Open studio on Saturday, from 10 to 6. Coffee is on us.",
                [110.0, 1110.0, 760.0],
                36.0,
                INK,
                Left,
                false,
            );
        }
        "halves" => {
            c = Card::new([250, 248, 244, 255]);
            c.picture("Photo", scene(700, 1400), [0.0, 0.0, 500.0, H], 0.0);
            c.text(
                "Kicker",
                "JUST ARRIVED",
                [560.0, 260.0, 440.0],
                34.0,
                RED,
                Left,
                true,
            );
            c.text(
                "Title",
                "The linen\napron",
                [560.0, 330.0, 440.0],
                80.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Body",
                "Washed twice, with a pocket deep enough for a whole notebook.",
                [560.0, 560.0, 440.0],
                34.0,
                INK,
                Left,
                false,
            );
            c.shape("Button", Box, [560.0, 840.0, 320.0, 100.0], INK, 50.0);
            c.text(
                "Shop",
                "Shop now",
                [560.0, 868.0, 320.0],
                36.0,
                WHITE,
                Center,
                true,
            );
        }
        "steps" => {
            c = Card::new([250, 248, 244, 255]);
            c.text(
                "Title",
                "How it works",
                [80.0, 260.0, 920.0],
                84.0,
                INK,
                Center,
                true,
            );
            for (i, (word, more)) in [
                ("Pick", "a plan"),
                ("Send", "your files"),
                ("Get", "it printed"),
            ]
            .iter()
            .enumerate()
            {
                let x = 100.0 + 330.0 * i as f32;
                c.shape(
                    &format!("Disc {i}"),
                    Ellipse,
                    [x + 35.0, 520.0, 150.0, 150.0],
                    RED,
                    0.0,
                );
                c.text(
                    &format!("Digit {i}"),
                    &(i + 1).to_string(),
                    [x + 35.0, 552.0, 150.0],
                    72.0,
                    WHITE,
                    Center,
                    true,
                );
                c.text(
                    &format!("Word {i}"),
                    word,
                    [x, 710.0, 220.0],
                    48.0,
                    INK,
                    Center,
                    true,
                );
                c.text(
                    &format!("More {i}"),
                    more,
                    [x, 780.0, 220.0],
                    34.0,
                    INK,
                    Center,
                    false,
                );
                if i < 2 {
                    c.shape(
                        &format!("Link {i}"),
                        Box,
                        [x + 205.0, 592.0, 140.0, 6.0],
                        INK,
                        3.0,
                    );
                }
            }
            c.text(
                "Foot",
                "First order ships free",
                [80.0, 1080.0, 920.0],
                40.0,
                INK,
                Center,
                false,
            );
        }
        "coupon" => {
            c = Card::new([214, 69, 52, 255]);
            c.text(
                "Title",
                "A gift for you",
                [80.0, 140.0, 920.0],
                90.0,
                WHITE,
                Center,
                true,
            );
            c.shape("Ticket", Box, [90.0, 380.0, 900.0, 640.0], WHITE, 36.0);
            c.text(
                "Off",
                "20% off",
                [90.0, 450.0, 900.0],
                150.0,
                RED,
                Center,
                true,
            );
            c.text(
                "On",
                "on your next order",
                [90.0, 650.0, 900.0],
                44.0,
                INK,
                Center,
                false,
            );
            c.shape("Rule", Box, [150.0, 760.0, 780.0, 4.0], INK, 2.0);
            c.text(
                "Code",
                "THANKS20",
                [90.0, 810.0, 900.0],
                72.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Until",
                "Valid until 31 January",
                [90.0, 930.0, 900.0],
                30.0,
                INK,
                Center,
                false,
            );
            c.picture("Logo", logo(), [432.0, 1180.0, 216.0, 60.0], 0.0);
        }
        "location" => {
            c = Card::new([28, 58, 70, 255]);
            c.picture("Map", scene(1080, 800), [0.0, 0.0, W, 800.0], 0.0);
            c.shape("Pin", Ellipse, [490.0, 300.0, 100.0, 100.0], RED, 0.0);
            c.shape("Pin dot", Ellipse, [522.0, 332.0, 36.0, 36.0], WHITE, 0.0);
            c.text(
                "Title",
                "We have moved",
                [80.0, 880.0, 920.0],
                80.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "Address",
                "Rua das Flores, 210\nSecond floor, door B",
                [80.0, 1000.0, 600.0],
                38.0,
                WHITE,
                Left,
                false,
            );
            c.text(
                "Hours",
                "Mon to Fri\n9 to 6",
                [720.0, 1000.0, 280.0],
                38.0,
                GOLD,
                Right,
                false,
            );
            c.picture("Logo", logo(), [80.0, 1220.0, 216.0, 60.0], 0.0);
        }
        "lookbook" => {
            c = Card::new([245, 240, 232, 255]);
            c.text(
                "Title",
                "Autumn, three ways",
                [60.0, 120.0, 960.0],
                76.0,
                INK,
                Left,
                true,
            );
            for (i, (what, price)) in [("Coat", "R$ 420"), ("Knit", "R$ 180"), ("Boot", "R$ 360")]
                .iter()
                .enumerate()
            {
                let x = 60.0 + 330.0 * i as f32;
                c.picture(
                    &format!("Look {i}"),
                    scene(600, 1200),
                    [x, 290.0, 300.0, 700.0],
                    16.0,
                );
                c.text(
                    &format!("What {i}"),
                    what,
                    [x, 1020.0, 300.0],
                    40.0,
                    INK,
                    Left,
                    true,
                );
                c.text(
                    &format!("Price {i}"),
                    price,
                    [x, 1080.0, 300.0],
                    34.0,
                    RED,
                    Left,
                    false,
                );
            }
            c.text(
                "Foot",
                "In store from Friday",
                [60.0, 1220.0, 960.0],
                34.0,
                INK,
                Left,
                false,
            );
        }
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
        "testimonial" => {
            c = Card::new([40, 84, 72, 255]);
            c.shape("Card", Box, [70.0, 260.0, 940.0, 830.0], WHITE, 36.0);
            c.picture("Face", portrait(), [440.0, 160.0, 200.0, 200.0], 100.0);
            for i in 0..5 {
                let x = 390.0 + 62.0 * i as f32;
                c.shape(
                    &format!("Star {i}"),
                    Ellipse,
                    [x, 420.0, 48.0, 48.0],
                    GOLD,
                    0.0,
                );
            }
            c.text(
                "Quote",
                "I booked on Monday and had my new kitchen plan by Friday. \
                 Nothing was left for me to chase.",
                [140.0, 540.0, 800.0],
                54.0,
                INK,
                Center,
                false,
            );
            c.text(
                "Name",
                "Bruno Tavares",
                [140.0, 900.0, 800.0],
                40.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Role",
                "Customer since 2021",
                [140.0, 960.0, 800.0],
                30.0,
                INK,
                Center,
                false,
            );
            c.picture("Logo", logo(), [432.0, 1180.0, 216.0, 60.0], 0.0);
        }
        "prices" => {
            c = Card::new([34, 30, 28, 255]);
            c.text(
                "Title",
                "Price list",
                [90.0, 100.0, 900.0],
                110.0,
                WHITE,
                Center,
                true,
            );
            c.text(
                "Kicker",
                "Barbershop Norte",
                [90.0, 250.0, 900.0],
                34.0,
                GOLD,
                Center,
                false,
            );
            let items = [
                ("Haircut", "R$ 45"),
                ("Beard trim", "R$ 30"),
                ("Cut and beard", "R$ 65"),
                ("Kids cut", "R$ 35"),
                ("Hot towel shave", "R$ 40"),
                ("Colour", "R$ 90"),
            ];
            for (i, (item, price)) in items.iter().enumerate() {
                let y = 370.0 + 120.0 * i as f32;
                c.text(
                    &format!("Item {i}"),
                    item,
                    [90.0, y, 560.0],
                    44.0,
                    WHITE,
                    Left,
                    false,
                );
                c.text(
                    &format!("Price {i}"),
                    price,
                    [770.0, y, 220.0],
                    44.0,
                    GOLD,
                    Right,
                    true,
                );
                c.shape(
                    &format!("Rule {i}"),
                    Box,
                    [90.0, y + 80.0, 900.0, 2.0],
                    GOLD,
                    0.0,
                );
            }
            c.shape("Button", Box, [290.0, 1150.0, 500.0, 100.0], GOLD, 50.0);
            c.text(
                "Button label",
                "Book a time",
                [290.0, 1174.0, 500.0],
                38.0,
                INK,
                Center,
                true,
            );
        }
        "collage" => {
            c = Card::new([250, 250, 250, 255]);
            c.picture("Photo A", scene(640, 640), [60.0, 60.0, 470.0, 470.0], 16.0);
            c.picture(
                "Photo B",
                scene(640, 800),
                [550.0, 60.0, 470.0, 470.0],
                16.0,
            );
            c.picture(
                "Photo C",
                scene(800, 640),
                [60.0, 550.0, 470.0, 470.0],
                16.0,
            );
            c.picture(
                "Photo D",
                scene(900, 600),
                [550.0, 550.0, 470.0, 470.0],
                16.0,
            );
            c.text(
                "Title",
                "Summer at the studio",
                [60.0, 1070.0, 960.0],
                70.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Caption",
                "Four days, two murals and far too much coffee.",
                [60.0, 1170.0, 960.0],
                34.0,
                INK,
                Left,
                false,
            );
            c.text(
                "Handle",
                "@studio.nimbus",
                [60.0, 1250.0, 500.0],
                28.0,
                RED,
                Left,
                true,
            );
        }
        "portuguese" => {
            c = Card::new([255, 248, 232, 255]);
            c.shape("Tag", Box, [80.0, 90.0, 330.0, 70.0], RED, 35.0);
            c.text(
                "Tag label",
                "INSCRIÇÕES",
                [80.0, 106.0, 330.0],
                32.0,
                WHITE,
                Center,
                true,
            );
            c.text(
                "Title",
                "Programação de férias para crianças e adolescentes",
                [80.0, 210.0, 920.0],
                84.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Body",
                "Oficinas de ilustração, fotografia e animação durante três semanas de \
                 janeiro, com turmas de até doze participantes e materiais incluídos na \
                 inscrição. Não é preciso ter experiência: cada aluno sai com um projeto \
                 próprio e uma pequena exposição no último sábado.",
                [80.0, 580.0, 920.0],
                38.0,
                INK,
                Left,
                false,
            );
            c.shape("Divider", Box, [80.0, 1040.0, 920.0, 3.0], INK, 0.0);
            c.text(
                "When",
                "De 6 a 24 de janeiro, às 14h",
                [80.0, 1080.0, 920.0],
                40.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Where",
                "Fundação Cultural São João, Praça da Sé, 100",
                [80.0, 1145.0, 920.0],
                32.0,
                INK,
                Left,
                false,
            );
            c.text(
                "Fine print",
                "Vagas limitadas. Consulte condições no regulamento.",
                [80.0, 1260.0, 920.0],
                24.0,
                INK,
                Left,
                false,
            );
        }
        "numbers" => {
            c = Card::new([22, 40, 80, 255]);
            c.picture("Logo", logo(), [80.0, 70.0, 216.0, 60.0], 0.0);
            c.text(
                "Title",
                "Our year in numbers",
                [80.0, 250.0, 920.0],
                96.0,
                WHITE,
                Left,
                true,
            );
            let stats = [("128", "projects"), ("42", "new clients"), ("9", "awards")];
            for (i, (value, label)) in stats.iter().enumerate() {
                let x = 80.0 + 320.0 * i as f32;
                c.text(
                    &format!("Value {i}"),
                    value,
                    [x, 620.0, 280.0],
                    120.0,
                    GOLD,
                    Center,
                    true,
                );
                c.text(
                    &format!("Label {i}"),
                    label,
                    [x, 770.0, 280.0],
                    34.0,
                    WHITE,
                    Center,
                    false,
                );
            }
            c.text(
                "Thanks",
                "Thank you for building it with us.",
                [80.0, 1000.0, 920.0],
                40.0,
                WHITE,
                Left,
                false,
            );
            c.text(
                "Site",
                "nimbus.studio",
                [80.0, 1240.0, 920.0],
                28.0,
                GOLD,
                Left,
                false,
            );
        }
        "story sale" => {
            c = Card::sized([46, 32, 26, 255], "Story", 1080, 1920);
            c.picture("Logo", logo(), [432.0, 300.0, 216.0, 60.0], 0.0);
            c.text(
                "Kicker",
                "THIS WEEK ONLY",
                [90.0, 430.0, 900.0],
                38.0,
                GOLD,
                Center,
                true,
            );
            c.text(
                "Headline",
                "2 for 1",
                [90.0, 490.0, 900.0],
                180.0,
                WHITE,
                Center,
                true,
            );
            c.picture(
                "Product",
                scene(900, 600),
                [90.0, 730.0, 900.0, 600.0],
                32.0,
            );
            c.text(
                "Body",
                "All pastries from the counter, every morning until eleven.",
                [140.0, 1370.0, 800.0],
                40.0,
                WHITE,
                Center,
                false,
            );
            c.shape("Button", Box, [340.0, 1500.0, 400.0, 100.0], GOLD, 50.0);
            c.text(
                "Button label",
                "See the menu",
                [340.0, 1524.0, 400.0],
                36.0,
                INK,
                Center,
                true,
            );
        }
        "story photo" => {
            c = Card::sized([0, 0, 0, 255], "Story", 1080, 1920);
            c.picture("Photo", scene(1080, 1920), [0.0, 0.0, 1080.0, 1920.0], 0.0);
            c.text(
                "Handle",
                "@studio.nimbus",
                [70.0, 300.0, 500.0],
                36.0,
                WHITE,
                Left,
                true,
            );
            c.shape("Card", Box, [60.0, 1120.0, 960.0, 420.0], WHITE, 32.0);
            c.text(
                "Kicker",
                "NEW EXHIBITION",
                [120.0, 1170.0, 840.0],
                32.0,
                RED,
                Left,
                true,
            );
            c.text(
                "Title",
                "Light and paper",
                [120.0, 1230.0, 840.0],
                84.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Body",
                "Forty works by six artists, open every day from ten to six.",
                [120.0, 1360.0, 840.0],
                38.0,
                INK,
                Left,
                false,
            );
        }
        "wide event" => {
            c = Card::sized([20, 30, 48, 255], "Wide", 1920, 1080);
            c.picture("Photo", scene(900, 1080), [1040.0, 0.0, 880.0, 1080.0], 0.0);
            c.picture("Logo", logo(), [110.0, 90.0, 216.0, 60.0], 0.0);
            c.text(
                "Kicker",
                "LIVE SESSION",
                [110.0, 270.0, 800.0],
                36.0,
                GOLD,
                Left,
                true,
            );
            c.text(
                "Title",
                "Designing for every screen at once",
                [110.0, 340.0, 820.0],
                96.0,
                WHITE,
                Left,
                true,
            );
            c.text(
                "When",
                "Wednesday 14:00",
                [110.0, 660.0, 800.0],
                44.0,
                WHITE,
                Left,
                false,
            );
            c.shape("Button", Box, [110.0, 800.0, 380.0, 100.0], GOLD, 12.0);
            c.text(
                "Button label",
                "Save a seat",
                [110.0, 824.0, 380.0],
                38.0,
                INK,
                Center,
                true,
            );
        }
        "wide banner" => {
            c = Card::sized([245, 240, 232, 255], "Wide", 1920, 1080);
            c.picture("Logo", logo(), [90.0, 80.0, 216.0, 60.0], 0.0);
            c.shape("Logo back", Box, [70.0, 70.0, 260.0, 80.0], INK, 16.0);
            c.doc.layers.swap(0, 1);
            c.text(
                "Title",
                "Fresh bread, delivered",
                [260.0, 330.0, 1400.0],
                110.0,
                INK,
                Center,
                true,
            );
            c.text(
                "Subtitle",
                "Baked at five, at your door by eight",
                [260.0, 520.0, 1400.0],
                48.0,
                INK,
                Center,
                false,
            );
            c.shape("Button", Box, [760.0, 680.0, 400.0, 100.0], RED, 50.0);
            c.text(
                "Button label",
                "Order today",
                [760.0, 704.0, 400.0],
                38.0,
                WHITE,
                Center,
                true,
            );
            c.text(
                "Fine print",
                "Free delivery within 5 km",
                [260.0, 970.0, 1400.0],
                28.0,
                INK,
                Center,
                false,
            );
        }
        // A slide: a heading over three large figures on panels.
        "wide stats" => {
            c = Card::sized([255, 255, 255, 255], "Wide", 1920, 1080);
            c.text(
                "Title",
                "Quarterly results",
                [120.0, 100.0, 1200.0],
                80.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Subtitle",
                "January to March",
                [120.0, 240.0, 1200.0],
                44.0,
                RED,
                Left,
                false,
            );
            let stats = [("+38%", "visitors"), ("12k", "members"), ("4.8", "rating")];
            for (i, (figure, label)) in stats.iter().enumerate() {
                let x = 120.0 + 580.0 * i as f32;
                c.shape(
                    &format!("Panel {i}"),
                    Box,
                    [x, 420.0, 520.0, 420.0],
                    [238, 242, 245, 255],
                    32.0,
                );
                c.text(
                    &format!("Figure {i}"),
                    figure,
                    [x + 40.0, 480.0, 440.0],
                    130.0,
                    INK,
                    Center,
                    true,
                );
                c.text(
                    &format!("Label {i}"),
                    label,
                    [x + 40.0, 700.0, 440.0],
                    48.0,
                    INK,
                    Center,
                    false,
                );
            }
        }
        "wide features" => {
            c = Card::sized([250, 250, 250, 255], "Wide", 1920, 1080);
            c.text(
                "Title",
                "What you get",
                [120.0, 390.0, 800.0],
                96.0,
                INK,
                Left,
                true,
            );
            c.text(
                "Subtitle",
                "In every plan",
                [120.0, 530.0, 800.0],
                44.0,
                RED,
                Left,
                false,
            );
            let items = ["Unlimited projects", "Shared libraries", "Priority support"];
            for (i, item) in items.iter().enumerate() {
                let y = 270.0 + 220.0 * i as f32;
                c.shape(
                    &format!("Dot {i}"),
                    Ellipse,
                    [1000.0, y, 90.0, 90.0],
                    RED,
                    0.0,
                );
                c.text(
                    &format!("Item {i}"),
                    item,
                    [1130.0, y + 16.0, 700.0],
                    48.0,
                    INK,
                    Left,
                    false,
                );
            }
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
    let own = c.doc.format(c.feed).expect("source").name.clone();
    let ids = FORMATS
        .iter()
        .filter(|f| f.0 != own)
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
fn is_figure(layer: &Layer, r: Rect, source: (f32, f32)) -> bool {
    layer.kind != LayerKind::Text
        && layer.name != "Logo"
        && r.w * r.h <= 0.12 * source.0 * source.1
        // Panels with words on them are cards, not things words sit beside.
        && !(layer.kind == LayerKind::Rect && r.h >= 0.25 * source.1)
        && r.w <= 1.5 * r.h
        && r.h <= 1.5 * r.w
}

fn level(text: Rect, figure: Rect) -> bool {
    let middle = text.y + text.h / 2.0;
    middle >= figure.y && middle <= figure.bottom()
}

fn beside(text: Rect, figure: Rect, width: f32) -> bool {
    let gap = (text.x - figure.right()).max(figure.x - text.right());
    level(text, figure) && (-1.0..=0.08 * width).contains(&gap)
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
    // The size the card was designed at.
    let source = doc.format(feed).expect("source").size();
    let (sw, sh) = source;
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
    // A card of words alone uses both halves of a wide format.
    let pictured = layers
        .iter()
        .any(|l| l.kind == LayerKind::Image && l.name != "Logo");
    // Words set on one panel (a ticket) are one object, which may sit centred.
    let ticket = layers.iter().zip(&now).any(|(panel, p)| {
        let words = layers
            .iter()
            .zip(&now)
            .filter(|(l, _)| l.kind == LayerKind::Text);
        let on = words
            .clone()
            .filter(|(_, r)| overlap(*p, **r) >= 0.9 * r.w * r.h)
            .count();
        panel.kind == LayerKind::Rect && 2 * on > words.count()
    });
    if w > 1.15 * h && !pictured && !ticket {
        let right = layers
            .iter()
            .zip(&now)
            .filter(|(l, _)| l.kind == LayerKind::Text)
            .map(|(_, r)| r.right())
            .fold(0.0, f32::max);
        if right < 0.65 * w {
            out.push("half empty".into());
        }
    }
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
        // A photo is not cut down to a strip of itself.
        if l.kind == LayerKind::Image && !logo && !(r.w >= 0.98 * w && r.h >= 0.98 * h) {
            let (before, after) = (was[i].w / was[i].h, r.w / r.h);
            if after > 2.0 && after > 1.7 * before {
                out.push(format!("cut to a strip: {name} {:.0} by {:.0}", r.w, r.h));
            }
        }
        // Margins that lined up still do, or are clearly apart.
        for (j, other) in layers.iter().enumerate().skip(i + 1) {
            if words
                && other.kind == LayerKind::Text
                && l.props(feed).align == Left
                && other.props(feed).align == Left
                && (was[i].x - was[j].x).abs() < 0.01 * sw
                && (0.015 * w..0.25 * w).contains(&(r.x - now[j].x).abs())
            {
                out.push(format!("out of line: {name} and {}", other.name));
            }
        }
        // A row of a price list stays a row: what it is, then what it costs.
        for (j, other) in layers.iter().enumerate() {
            if words
                && other.kind == LayerKind::Text
                && l.props(feed).align == Left
                && other.props(feed).align == Right
                && level(was[i], was[j])
                && level(was[j], was[i])
                && was[i].right() < was[j].x
                && !(level(r, now[j]) && r.right() < now[j].x + 1.0)
            {
                out.push(format!("row broke: {name} and {}", other.name));
            }
        }
        // Pictures neither pile up nor lose their common size.
        if l.kind == LayerKind::Image && !logo {
            for (j, other) in layers.iter().enumerate().skip(i + 1) {
                if other.kind != LayerKind::Image || other.name == "Logo" {
                    continue;
                }
                if overlap(was[i], was[j]) <= 0.0 && share(r, now[j]) > 0.02 {
                    out.push(format!("overlap: {name} and {}", other.name));
                }
                let gutter = |a: Rect, b: Rect| {
                    (b.x - a.right())
                        .max(a.x - b.right())
                        .max(b.y - a.bottom())
                        .max(a.y - b.bottom())
                };
                if gutter(was[i], was[j]) <= 0.02 * sw && gutter(r, now[j]) > 0.035 * w.min(h) {
                    out.push(format!("collage torn: {name} and {}", other.name));
                }
                let area = |a: Rect| a.w * a.h;
                let alike = (area(was[i]) / area(was[j]) - 1.0).abs() < 0.05;
                if alike && (area(r) / area(now[j]) - 1.0).abs() > 0.25 {
                    out.push(format!("uneven: {name} and {}", other.name));
                }
            }
        }
        // Words that sat beside a picture or badge stay beside it.
        for (j, figure) in layers.iter().enumerate() {
            if words && is_figure(figure, was[j], source) && beside(was[i], was[j], sw) {
                let gap = |t: Rect, f: Rect| (t.x - f.right()).max(f.x - t.right()) / f.h;
                if !level(r, now[j]) || gap(r, now[j]) > gap(was[i], was[j]) + 0.6 {
                    out.push(format!("pulled apart: {name} and {}", figure.name));
                }
            }
        }
        // Buttons set close together stay close together.
        if l.kind == LayerKind::Rect && was[i].w < 0.45 * sw {
            for (j, other) in layers.iter().enumerate().skip(i + 1) {
                let (a, b) = (was[i], was[j]);
                let gap = (b.x - a.right()).max(a.x - b.right());
                if other.kind == LayerKind::Rect
                    && b.w < 0.45 * sw
                    && (a.y - b.y).abs() < 0.3 * a.h
                    && (0.0..=0.05 * sw).contains(&gap)
                    && (now[j].x - r.right()).max(r.x - now[j].right()) > 0.07 * w.min(h)
                {
                    out.push(format!("drifted apart: {name} and {}", other.name));
                }
            }
        }
        // A dot that marked a spot on a photo still marks it.
        if l.kind == LayerKind::Ellipse && was[i].w * was[i].h <= 0.02 * sw * sh {
            for (j, photo) in layers.iter().enumerate() {
                let p = was[j];
                let inner = Rect::new(p.x + 0.05 * p.w, p.y + 0.05 * p.h, 0.9 * p.w, 0.9 * p.h);
                let Some(asset) = photo.props(feed).asset.and_then(|a| doc.asset(a)) else {
                    continue;
                };
                if photo.name == "Logo" || overlap(inner, was[i]) < 0.99 * was[i].w * was[i].h {
                    continue;
                }
                // Where in the picture a point of its frame is, when the
                // picture covers the frame and is centred.
                let spot = |dot: Rect, frame: Rect| {
                    let picture = asset.width() as f32 / asset.height() as f32;
                    let shape = frame.w / frame.h;
                    let (w, h) = if picture > shape {
                        (shape / picture, 1.0)
                    } else {
                        (1.0, picture / shape)
                    };
                    (
                        (1.0 - w) / 2.0 + (dot.x + dot.w / 2.0 - frame.x) / frame.w * w,
                        (1.0 - h) / 2.0 + (dot.y + dot.h / 2.0 - frame.y) / frame.h * h,
                    )
                };
                let (a, b) = (spot(was[i], was[j]), spot(r, now[j]));
                if (a.0 - b.0).hypot(a.1 - b.1) > 0.03 {
                    out.push(format!("lost its spot: {name} on {}", photo.name));
                }
            }
        }
        // Tags and plates set side by side stay that way.
        if l.kind == LayerKind::Rect && was[i].w < 0.45 * sw {
            for (j, other) in layers.iter().enumerate() {
                let (a, b) = (was[i], was[j]);
                if other.kind == LayerKind::Rect
                    && b.w < 0.45 * sw
                    && (a.y - b.y).abs() < 1.0
                    && (0.0..=0.05 * sw).contains(&(b.x - a.right()))
                    && ((r.y - now[j].y).abs() > 1.0 || now[j].x - r.right() < 0.005 * w.min(h))
                    // Large cards may be stacked into a column instead.
                    && !(a.h >= 0.25 * sh && (r.x - now[j].x).abs() < 1.0)
                {
                    out.push(format!("set broke: {name} and {}", other.name));
                }
            }
        }
        // A headline and the line under it stay together.
        if words && l.props(feed).font_size >= 0.06 * sw.min(sh) {
            for (j, other) in layers.iter().enumerate() {
                if other.kind == LayerKind::Text
                    && other.props(feed).align == l.props(feed).align
                    && was[j].x < was[i].right()
                    && was[i].x < was[j].right()
                    && (0.0..=0.8 * l.props(feed).font_size).contains(&(was[j].y - was[i].bottom()))
                    && (now[j].y - r.bottom()).abs() > 0.15 * h
                {
                    out.push(format!("subtitle left: {name} and {}", other.name));
                }
            }
        }
        // A short line set under a picture stays under that picture.
        for (j, picture) in layers.iter().enumerate() {
            let (t, p) = (was[i], was[j]);
            if words
                && matches!(picture.kind, LayerKind::Image | LayerKind::Ellipse)
                && picture.name != "Logo"
                && p.w <= 0.6 * sw
                && l.props(feed).font_size <= 0.05 * sw.min(sh)
                && (-1.0..=0.04 * sh).contains(&(t.y - p.bottom()))
                && (t.x + t.w / 2.0 - p.x - p.w / 2.0).abs() <= 0.25 * p.w
            {
                let (t, p) = (r, now[j]);
                let under = (-1.0..=0.06 * h).contains(&(t.y - p.bottom()));
                if !under || (t.x + t.w / 2.0 - p.x - p.w / 2.0).abs() > 0.5 * p.w {
                    out.push(format!("caption strayed: {name} from {}", picture.name));
                }
            }
        }
        // The lines of a paragraph stay short enough to read.
        if words && was[i].h > 3.0 * l.props(feed).font_size {
            let size = l.props(format).font_size * l.placements[&format].scale;
            if r.w / size > 1.4 * was[i].w / l.props(feed).font_size {
                out.push(format!("long lines: {name}"));
            }
        }
        // A one-line headline does not break.
        let heading = l.props(feed).font_size >= 0.08 * sw;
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
            // A channel banner is read through the window the platform leaves.
            let (sw, sh) = (w - safe.left - safe.right, h - safe.top - safe.bottom);
            let floor = 0.02
                * if sw * sh < 0.3 * w * h {
                    sw.min(sh)
                } else {
                    w.min(h)
                };
            if size < floor - 0.1 {
                out.push(format!("tiny: {name} {size:.1} px (floor {floor:.1})"));
            }
        }
        for (j, other) in layers.iter().enumerate() {
            let meant = overlap(was[i], was[j]) > 0.0;
            // Words on words or pictures that were apart. A shaded photo that a
            // layout lays behind everything is there to be written on.
            let shaded = other
                .placements
                .get(&format)
                .is_some_and(|p| p.styled.effects.is_some())
                && now[j].w >= 0.98 * w
                && now[j].h >= 0.98 * h;
            let pictured = matches!(other.kind, LayerKind::Image) && !shaded;
            if words
                && ((other.kind == LayerKind::Text && j > i) || pictured)
                && !meant
                && share(r, now[j]) > 0.02
            {
                out.push(format!("overlap: {name} and {}", other.name));
            }
            // Words keep clear of the sides of a panel they sit on.
            let panel = matches!(other.kind, LayerKind::Rect) && was[j].h >= 0.3 * sh;
            if words
                && panel
                && (was[i].x - was[j].x).min(was[j].right() - was[i].right()) >= 0.02 * sw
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
                && was[j].w * was[j].h < 0.5 * sw * sh;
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
