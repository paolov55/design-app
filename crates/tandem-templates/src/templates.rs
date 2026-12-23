//! The starter templates. All brands, places and offers in them are invented.

use layout_adapt::Role;

use crate::model::*;
use crate::text::Shaper;

pub fn all(shaper: &Shaper) -> Vec<Template> {
    // A text box is as tall as its lines.
    let height = |l: &Layer| -> f32 {
        match &l.kind {
            Kind::Text(c) => shaper.text_height(c, &l.style, l.style.font_size, l.w),
            _ => l.h,
        }
    };
    let mut all = vec![
        new_arrival(),
        otter_weekend(),
        night_owl(),
        winter_sale(),
        week_recap(),
        brunch_menu(),
        workshop(),
        quote_card(),
    ];
    for t in &mut all {
        for l in &mut t.layers {
            if l.h == 0.0 {
                l.h = height(l);
            }
        }
    }
    all
}

/// Full photo with a floating card, a label overlapping its edge and a badge.
fn new_arrival() -> Template {
    let cream = rgb(0xFBF4E6);
    let ink = rgb(0x1F2A1C);
    let orange = rgb(0xD9481F);
    Template {
        slug: "new-arrival",
        title: "New arrival",
        about: "Announcement over a full photo, with a floating card and a badge.",
        background: ink,
        layers: vec![
            photo("Photo", "cheetah-cub", (0.5, 0.4), 0.0, 0.0, W, H),
            text("Wordmark", "WILDWOOD", 72.0, 64.0, 320.0, Font::Display, 52.0, ink),
            ellipse("Badge", 838.0, 58.0, 184.0, 184.0, orange).group("badge"),
            text("Badge text", "Kids go free", 858.0, 108.0, 144.0, Font::Serif, 38.0, WHITE)
                .center()
                .leading(1.1)
                .group("badge"),
            rect("Card", 48.0, 842.0, 984.0, 460.0, cream).radius(36.0),
            text("Title", "Meet our newest resident", 96.0, 918.0, 888.0, Font::Display, 80.0, ink),
            text(
                "Body",
                "This cheetah cub is nine weeks old and already faster than our volunteers. Come say hello from Saturday on the Savanna Walk.",
                96.0, 1036.0, 888.0, Font::Sans, 31.0, rgb(0x3F4A39),
            )
            .leading(1.45),
            text("Footer", "WILDWOOD SANCTUARY  •  OPEN DAILY 10–5", 96.0, 1224.0, 888.0, Font::Sans, 23.0, orange)
                .bold(),
            rect("Label", 96.0, 806.0, 316.0, 74.0, orange).radius(37.0).group("label"),
            text("Label text", "JUST ARRIVED", 96.0, 823.0, 316.0, Font::Sans, 28.0, WHITE)
                .bold()
                .center()
                .group("label"),
        ],
        // The card would cover the cub's face on a wide canvas, so the photo
        // moves left and the card goes to the right.
        tweaks: vec![
            at("link", "Photo", 0.0, 0.0, 1200.0, 628.0).focal(0.62, 0.4),
            at("link", "Card", 640.0, 160.0, 520.0, 300.0),
            at("link", "Label", 668.0, 138.0, 190.0, 44.0),
            at("link", "Label text", 668.0, 147.0, 190.0, 0.0).size(17.0),
            at("link", "Title", 668.0, 196.0, 470.0, 0.0).size(42.0),
            at("link", "Body", 668.0, 262.0, 464.0, 0.0).size(19.0),
            at("link", "Footer", 668.0, 424.0, 464.0, 0.0).size(15.0),
        ],
    }
}

/// Photo above a colour panel, with a button and a sticker across the seam.
fn otter_weekend() -> Template {
    let teal = rgb(0x0F4350);
    let cream = rgb(0xF7F1E3);
    let amber = rgb(0xF2B33D);
    let coral = rgb(0xE4572E);
    let mut layers = vec![
        photo("Photo", "otter", (0.5, 0.42), 0.0, 0.0, W, 760.0),
        rect("Panel", 0.0, 760.0, W, 590.0, teal),
        text("Kicker", "SATURDAY 14 + SUNDAY 15 MARCH", 72.0, 818.0, 700.0, Font::Sans, 28.0, amber).bold(),
        text("Title", "Otter Weekend", 72.0, 862.0, 936.0, Font::Serif, 128.0, cream),
        text(
            "Body",
            "Feeding talks, keeper questions and a riverside trail for small explorers. Bring boots.",
            72.0, 1022.0, 860.0, Font::Sans, 32.0, cream,
        )
        .leading(1.45),
        rect("Divider", 72.0, 1152.0, 936.0, 3.0, amber),
        rect("Button", 72.0, 1192.0, 348.0, 90.0, amber).radius(45.0).group("cta"),
        text("Button text", "Get tickets", 72.0, 1215.0, 348.0, Font::Sans, 32.0, teal)
            .bold()
            .center()
            .group("cta"),
        text("Details", "10 am to 5 pm\nRiverside Gate, Wildwood", 520.0, 1197.0, 488.0, Font::Sans, 28.0, cream)
            .right()
            .leading(1.4),
    ];
    layers.extend([
        ellipse("Sticker", 826.0, 660.0, 200.0, 200.0, coral).group("sticker"),
        text(
            "Sticker text",
            "TWO DAYS ONLY",
            856.0,
            684.0,
            140.0,
            Font::Display,
            46.0,
            WHITE,
        )
        .center()
        .group("sticker"),
    ]);
    Template {
        slug: "otter-weekend",
        title: "Event weekend",
        about: "Photo over a colour panel, with date, button and a sticker.",
        background: teal,
        layers,
        // The sticker straddles the photo and the panel, which the engine does
        // not handle yet. The wide format also needs margins in its text column.
        tweaks: vec![
            at("story", "Sticker", 862.0, 846.0, 200.0, 200.0),
            at("story", "Sticker text", 892.0, 870.0, 140.0, 0.0).size(46.0),
            at("square", "Sticker", 866.0, 478.0, 190.0, 190.0),
            at("square", "Sticker text", 891.0, 500.0, 140.0, 0.0).size(44.0),
            at("square", "Body", 72.0, 822.0, 860.0, 0.0),
            at("pin", "Sticker", 776.0, 748.0, 190.0, 190.0),
            at("pin", "Sticker text", 801.0, 770.0, 140.0, 0.0).size(44.0),
            at("link", "Sticker", 494.0, 40.0, 148.0, 148.0),
            at("link", "Sticker text", 508.0, 58.0, 120.0, 0.0).size(34.0),
            at("link", "Kicker", 720.0, 80.0, 432.0, 0.0).size(20.0),
            at("link", "Title", 720.0, 128.0, 432.0, 0.0).size(56.0),
            at("link", "Body", 720.0, 240.0, 432.0, 0.0).size(22.0),
            at("link", "Divider", 720.0, 390.0, 432.0, 2.0),
            at("link", "Button", 720.0, 436.0, 190.0, 56.0),
            at("link", "Button text", 720.0, 450.0, 190.0, 0.0).size(21.0),
            at("link", "Details", 916.0, 443.0, 236.0, 0.0).size(16.0),
        ],
    }
}

/// Editorial story with long copy under a photo that fades into black.
fn night_owl() -> Template {
    let night = rgb(0x000000);
    let cream = rgb(0xF3EBDD);
    let amber = rgb(0xE8A13A);
    Template {
        slug: "night-owl",
        title: "Editorial story",
        about: "Long-form carousel cover: headline, two paragraphs and a page number.",
        background: night,
        layers: vec![
            photo("Photo", "barred-owl", (0.72, 0.45), 0.0, 0.0, W, 660.0),
            text("Section", "FIELD NOTES  /  NO. 12", 72.0, 700.0, 560.0, Font::Sans, 24.0, amber).bold(),
            text("Headline", "The night is getting quieter", 72.0, 746.0, 860.0, Font::Serif, 78.0, cream),
            rect("Rule", 72.0, 944.0, 6.0, 250.0, amber).group("copy"),
            text(
                "Body",
                "Barred owls call to each other across kilometres of woodland. Street lights, traffic and leaf blowers now cover much of that conversation, so pairs take longer to find each other and hunt less.\n\nThree small changes at home can give them the dark back.",
                102.0, 940.0, 880.0, Font::Sans, 28.0, rgb(0xC9C2B4),
            )
            .leading(1.45)
            .group("copy"),
            text("Read more", "Swipe to read the three changes", 72.0, 1244.0, 700.0, Font::Serif, 34.0, amber).italic(),
            text("Page", "1 / 6", 868.0, 1250.0, 140.0, Font::Sans, 26.0, cream).right(),
        ],
        tweaks: vec![
            at("square", "Rule", 72.0, 719.0, 5.0, 219.0),
            at("square", "Body", 99.0, 716.0, 770.0, 0.0),
        ],
    }
}

/// Big number, a full-width ribbon and a fine-print card.
fn winter_sale() -> Template {
    let navy = rgb(0x14213D);
    let pink = rgb(0xE23E6B);
    let mut layers = vec![
        photo("Photo", "flamingos-snow", (0.45, 0.55), 0.0, 0.0, W, H),
        rect("Shade", 0.0, 0.0, W, H, navy)
            .opacity(0.34)
            .role(Role::Background),
        text(
            "Eyebrow",
            "UP TO",
            72.0,
            92.0,
            936.0,
            Font::Sans,
            40.0,
            WHITE,
        )
        .bold()
        .center(),
        text(
            "Number",
            "50%",
            72.0,
            132.0,
            936.0,
            Font::Display,
            380.0,
            WHITE,
        )
        .center()
        .leading(1.05),
        text(
            "Off",
            "OFF EVERYTHING WARM",
            72.0,
            548.0,
            936.0,
            Font::Display,
            84.0,
            WHITE,
        )
        .center(),
    ];
    layers.extend([
        rect("Ribbon", 0.0, 868.0, W, 136.0, pink).group("ribbon"),
        text(
            "Ribbon text",
            "WINTER CLEARANCE",
            90.0,
            901.0,
            900.0,
            Font::Display,
            62.0,
            WHITE,
        )
        .center()
        .group("ribbon"),
        rect("Info card", 72.0, 1090.0, 936.0, 188.0, rgb(0xFFF8F2)).radius(20.0),
        text(
            "Shop",
            "Rosa & Fern",
            112.0,
            1116.0,
            420.0,
            Font::Serif,
            54.0,
            navy,
        ),
        text(
            "Address",
            "14 Mill Lane, and online",
            112.0,
            1190.0,
            420.0,
            Font::Sans,
            26.0,
            navy,
        ),
        text(
            "Terms",
            "Ends 10 January. Excludes gift cards and already reduced items.",
            568.0,
            1138.0,
            400.0,
            Font::Sans,
            24.0,
            rgb(0x51607F),
        )
        .right()
        .leading(1.45),
    ]);
    Template {
        slug: "winter-sale",
        title: "Seasonal sale",
        about: "Oversized discount, a ribbon and a shop card.",
        background: navy,
        layers,
        // The ribbon should stay edge to edge.
        tweaks: vec![
            at("story", "Ribbon", 0.0, 1122.0, 1080.0, 120.0),
            at("square", "Ribbon", 0.0, 685.0, 1080.0, 107.0),
            at("link", "Ribbon", 0.0, 398.0, 1200.0, 62.0),
        ],
    }
}

/// Three overlapping prints: the busiest composition of the set.
fn week_recap() -> Template {
    let sage = rgb(0xD6E0CD);
    let ink = rgb(0x22331F);
    let rust = rgb(0xB5462A);
    let print =
        |n: u8, asset: &'static str, focal: (f32, f32), caption: &str, x: f32, y: f32, w: f32| {
            let group = format!("print{n}");
            let h = w * 1.02;
            vec![
                rect(&format!("Print {n}"), x, y, w, h, rgb(0xFFFDF8))
                    .radius(6.0)
                    .stroke(rgba(0x22331F, 40), 2.0)
                    .group(&group),
                photo(
                    &format!("Photo {n}"),
                    asset,
                    focal,
                    x + 22.0,
                    y + 22.0,
                    w - 44.0,
                    h - 112.0,
                )
                .group(&group),
                text(
                    &format!("Caption {n}"),
                    caption,
                    x + 22.0,
                    y + h - 72.0,
                    w - 44.0,
                    Font::Serif,
                    34.0,
                    ink,
                )
                .italic()
                .center()
                .group(&group),
            ]
        };
    let mut layers = vec![
        ellipse("Sun", 760.0, -120.0, 460.0, 460.0, rgb(0xF2C14E)).role(Role::Decoration),
        ellipse("Hill", -220.0, 1140.0, 640.0, 420.0, rgb(0xB9CBAA)).role(Role::Decoration),
        text(
            "Title",
            "This week at the sanctuary",
            72.0,
            76.0,
            720.0,
            Font::Serif,
            90.0,
            ink,
        )
        .leading(1.05),
    ];
    layers.extend(print(
        1,
        "red-panda",
        (0.55, 0.45),
        "Rusty wakes up",
        56.0,
        300.0,
        540.0,
    ));
    layers.extend(print(
        2,
        "sloth",
        (0.6, 0.45),
        "Athena, unhurried",
        500.0,
        440.0,
        524.0,
    ));
    layers.extend(print(
        3,
        "leopard-cub",
        (0.55, 0.4),
        "Naptime is over",
        140.0,
        860.0,
        440.0,
    ));
    layers.extend([
        ellipse("Count", 748.0, 1052.0, 210.0, 210.0, rust).group("count"),
        text(
            "Count number",
            "12",
            748.0,
            1082.0,
            210.0,
            Font::Display,
            84.0,
            WHITE,
        )
        .center()
        .group("count"),
        text(
            "Count label",
            "new photos",
            748.0,
            1188.0,
            210.0,
            Font::Sans,
            24.0,
            WHITE,
        )
        .bold()
        .center()
        .group("count"),
        text(
            "Handle",
            "@wildwood.sanctuary",
            628.0,
            1282.0,
            380.0,
            Font::Sans,
            26.0,
            ink,
        )
        .bold()
        .right(),
    ]);
    Template {
        slug: "week-recap",
        title: "Photo recap",
        about: "Three overlapping prints with captions and a counter.",
        background: sage,
        layers,
        tweaks: print_tweaks(),
    }
}

/// No photos: a long price list under a header band.
fn brunch_menu() -> Template {
    let green = rgb(0x1E3D34);
    let paper = rgb(0xF6EFE2);
    let tomato = rgb(0xC8472B);
    let muted = rgb(0x5E6B63);
    let mut layers = vec![
        rect("Header", 0.0, 0.0, W, 360.0, green),
        ellipse("Lemon", 850.0, -90.0, 320.0, 320.0, rgb(0xF2B33D)).role(Role::Decoration),
        ellipse("Plum", -110.0, 210.0, 230.0, 230.0, tomato).role(Role::Decoration),
        text(
            "Kitchen",
            "Harbour Kitchen",
            72.0,
            78.0,
            936.0,
            Font::Serif,
            56.0,
            paper,
        )
        .italic()
        .center(),
        text(
            "Heading",
            "WEEKEND BRUNCH",
            72.0,
            156.0,
            936.0,
            Font::Display,
            116.0,
            paper,
        )
        .center(),
    ];
    let dishes = [
        ("Shakshuka", "Two eggs, slow tomato, feta, sourdough", "12"),
        (
            "Ricotta pancakes",
            "Roast plums, honey butter, toasted oats",
            "11",
        ),
        (
            "Smoked trout toast",
            "Rye, pickled cucumber, dill cream",
            "13",
        ),
        (
            "Green bowl",
            "Charred broccoli, avocado, soft egg, seeds",
            "10",
        ),
    ];
    for (i, (name, about, price)) in dishes.iter().enumerate() {
        let y = 428.0 + i as f32 * 182.0;
        let group = format!("dish{i}");
        layers.extend([
            text(
                &format!("Dish {}", i + 1),
                name,
                96.0,
                y,
                720.0,
                Font::Serif,
                52.0,
                green,
            )
            .group(&group),
            text(
                &format!("Dish {} detail", i + 1),
                about,
                96.0,
                y + 70.0,
                720.0,
                Font::Sans,
                28.0,
                muted,
            )
            .group(&group),
            text(
                &format!("Dish {} price", i + 1),
                price,
                834.0,
                y + 6.0,
                150.0,
                Font::Display,
                62.0,
                tomato,
            )
            .right()
            .group(&group),
            rect(
                &format!("Line {}", i + 1),
                96.0,
                y + 138.0,
                888.0,
                2.0,
                rgba(0x1E3D34, 60),
            )
            .group(&group),
        ]);
    }
    layers.extend([
        rect("Footer pill", 240.0, 1178.0, 600.0, 82.0, green)
            .radius(41.0)
            .group("when"),
        text(
            "Footer text",
            "Saturday and Sunday, 9 to 2",
            240.0,
            1200.0,
            600.0,
            Font::Sans,
            29.0,
            paper,
        )
        .bold()
        .center()
        .group("when"),
        text(
            "Small print",
            "Ask us about allergens. Prices in pounds.",
            240.0,
            1282.0,
            600.0,
            Font::Sans,
            21.0,
            muted,
        )
        .center(),
    ]);
    Template {
        slug: "brunch-menu",
        title: "Menu",
        about: "Header band and a four-item price list.",
        background: paper,
        layers,
        tweaks: vec![],
    }
}

/// Geometric composition with an agenda.
fn workshop() -> Template {
    let paper = rgb(0xF2EDE3);
    let ink = rgb(0x17171C);
    let blue = rgb(0x2B50D9);
    let red = rgb(0xE5482F);
    let yellow = rgb(0xF4C136);
    let mut layers = vec![
        ellipse("Blue circle", 690.0, -150.0, 540.0, 540.0, blue).role(Role::Decoration),
        ellipse("Red circle", 836.0, 250.0, 200.0, 200.0, red).role(Role::Decoration),
        rect("Yellow block", -80.0, 1180.0, 300.0, 260.0, yellow).role(Role::Decoration),
        text(
            "Kicker",
            "FREE WORKSHOP",
            72.0,
            96.0,
            560.0,
            Font::Sans,
            30.0,
            red,
        )
        .bold(),
        text(
            "Title",
            "Design for\nsmall shops",
            72.0,
            150.0,
            720.0,
            Font::Display,
            132.0,
            ink,
        )
        .leading(1.12),
        text(
            "Lead",
            "One afternoon on making posts that look like you, with the phone in your pocket.",
            72.0,
            500.0,
            820.0,
            Font::Sans,
            36.0,
            ink,
        )
        .leading(1.45),
    ];
    let slots = [
        ("14:00", "Finding your colours and type"),
        ("15:15", "Photos that sell, without a studio"),
        ("16:30", "One layout, every format"),
    ];
    for (i, (time, what)) in slots.iter().enumerate() {
        let y = 720.0 + i as f32 * 100.0;
        let group = format!("slot{i}");
        layers.extend([
            rect(&format!("Slot {} line", i + 1), 72.0, y, 880.0, 3.0, ink).group(&group),
            text(
                &format!("Slot {} time", i + 1),
                time,
                72.0,
                y + 24.0,
                180.0,
                Font::Display,
                46.0,
                blue,
            )
            .group(&group),
            text(
                &format!("Slot {} name", i + 1),
                what,
                260.0,
                y + 30.0,
                692.0,
                Font::Sans,
                32.0,
                ink,
            )
            .group(&group),
        ]);
    }
    layers.extend([
        rect("Button", 270.0, 1118.0, 540.0, 100.0, ink)
            .radius(50.0)
            .group("cta"),
        text(
            "Button text",
            "Save your seat",
            270.0,
            1143.0,
            540.0,
            Font::Sans,
            36.0,
            paper,
        )
        .bold()
        .center()
        .group("cta"),
        text(
            "Where",
            "Thursday 12 February  •  The Corn Exchange, Room 2",
            72.0,
            1256.0,
            936.0,
            Font::Sans,
            24.0,
            ink,
        )
        .center(),
    ]);
    Template {
        slug: "workshop",
        title: "Workshop",
        about: "Geometric shapes, a tall headline and a three-line agenda.",
        background: paper,
        layers,
        // Two columns on the wide format: invitation left, agenda right.
        tweaks: workshop_wide(),
    }
}

/// Type only.
fn quote_card() -> Template {
    let plum = rgb(0x3A1F3D);
    let blush = rgb(0xF6DCD2);
    let gold = rgb(0xE9B44C);
    Template {
        slug: "quote",
        title: "Quote",
        about: "A customer quote with large serif type.",
        background: plum,
        layers: vec![
            ellipse("Halo", 620.0, -260.0, 720.0, 720.0, rgb(0x552F55)).role(Role::Decoration),
            ellipse("Dot", -130.0, 1090.0, 420.0, 420.0, rgb(0x552F55)).role(Role::Decoration),
            text("Mark", "“", 92.0, 190.0, 240.0, Font::Serif, 300.0, gold).leading(0.8),
            text(
                "Quote",
                "I came in for one bunch of tulips and left knowing how to keep them alive for two weeks.",
                96.0, 410.0, 860.0, Font::Serif, 84.0, blush,
            )
            .italic()
            .leading(1.18),
            rect("Rule", 96.0, 1000.0, 120.0, 6.0, gold),
            text("Name", "Priya N.", 96.0, 1040.0, 600.0, Font::Sans, 38.0, blush).bold(),
            text("Role", "Saturday regular since 2023", 96.0, 1098.0, 600.0, Font::Sans, 28.0, rgb(0xC9A9BE)),
            text("Brand", "Rosa & Fern", 608.0, 1238.0, 400.0, Font::Serif, 40.0, gold).right(),
        ],
        tweaks: vec![
            at("square", "Quote", 96.0, 262.0, 860.0, 0.0).size(72.0),
            at("link", "Quote", 56.0, 180.0, 900.0, 0.0),
        ],
    }
}

/// The tall pin restacks the prints so far that captions get covered.
fn print_tweaks() -> Vec<Tweak> {
    let mut out = Vec::new();
    for (n, x, y, w) in [
        (1, 60.0, 240.0, 480.0),
        (2, 460.0, 640.0, 480.0),
        (3, 90.0, 1062.0, 390.0),
    ] {
        let h = w * 1.02;
        out.push(at("pin", &format!("Print {n}"), x, y, w, h));
        out.push(at(
            "pin",
            &format!("Photo {n}"),
            x + 20.0,
            y + 20.0,
            w - 40.0,
            h - 100.0,
        ));
        out.push(
            at(
                "pin",
                &format!("Caption {n}"),
                x + 20.0,
                y + h - 62.0,
                w - 40.0,
                0.0,
            )
            .size(30.0),
        );
    }
    out
}

fn workshop_wide() -> Vec<Tweak> {
    let mut out = vec![
        at("link", "Button", 42.0, 340.0, 260.0, 64.0),
        at("link", "Button text", 42.0, 357.0, 260.0, 0.0).size(22.0),
        at("link", "Where", 42.0, 440.0, 380.0, 0.0),
    ];
    for i in 0..3 {
        let y = 300.0 + i as f32 * 64.0;
        let n = i + 1;
        out.push(at("link", &format!("Slot {n} line"), 660.0, y, 490.0, 2.0));
        out.push(
            at(
                "link",
                &format!("Slot {n} time"),
                660.0,
                y + 16.0,
                100.0,
                0.0,
            )
            .size(30.0),
        );
        out.push(
            at(
                "link",
                &format!("Slot {n} name"),
                768.0,
                y + 20.0,
                382.0,
                0.0,
            )
            .size(21.0),
        );
    }
    out
}
