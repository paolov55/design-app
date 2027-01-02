//! Templates for everyday posts: hiring, tips, a giveaway, opening hours, a
//! product, a poll, a new episode and a holiday greeting.

use layout_adapt::Role;

use crate::model::*;

/// Photo above the job, the duties and an apply button.
pub fn hiring() -> Template {
    let clay = rgb(0x2A1F1B);
    let cream = rgb(0xF6EADC);
    let amber = rgb(0xE9A15B);
    Template {
        slug: "hiring",
        title: "Hiring",
        about: "A job opening with a photo, three duties and an apply button.",
        background: clay,
        slides: 1,
        layers: vec![
            photo("Photo", "pottery-hands", (0.5, 0.5), 0.0, 0.0, W, 640.0),
            text(
                "Studio",
                "KILN STREET STUDIO",
                72.0,
                690.0,
                936.0,
                Font::Sans,
                28.0,
                amber,
            )
            .bold(),
            text(
                "Title",
                "We're hiring",
                72.0,
                728.0,
                936.0,
                Font::Display,
                150.0,
                cream,
            ),
            text(
                "Job",
                "Studio assistant, weekends",
                72.0,
                916.0,
                936.0,
                Font::Serif,
                52.0,
                cream,
            ),
            text(
                "Duties",
                "Load and fire the kilns\nHelp at Saturday classes\nNo experience needed",
                72.0,
                1002.0,
                760.0,
                Font::Sans,
                30.0,
                rgb(0xD8C6B6),
            )
            .leading(1.6),
            rect("Button", 72.0, 1190.0, 430.0, 92.0, amber)
                .radius(46.0)
                .group("cta"),
            text(
                "Button text",
                "Apply by 31 January",
                72.0,
                1214.0,
                430.0,
                Font::Sans,
                30.0,
                clay,
            )
            .bold()
            .center()
            .group("cta"),
            text(
                "Contact",
                "jobs@kilnstreet.example",
                540.0,
                1219.0,
                468.0,
                Font::Sans,
                26.0,
                cream,
            )
            .right(),
        ],
        tweaks: vec![],
    }
}

/// A headline and three numbered tips.
pub fn tips() -> Template {
    let mint = rgb(0xE6EFE2);
    let green = rgb(0x1F3B2D);
    let coral = rgb(0xD9553B);
    let moss = rgb(0x4C6455);
    let mut layers = vec![
        ellipse("Bud", 850.0, -110.0, 340.0, 340.0, rgb(0xF4B8A8)).role(Role::Decoration),
        text(
            "Series",
            "ROSA & FERN  •  CARE GUIDE",
            72.0,
            92.0,
            700.0,
            Font::Sans,
            26.0,
            coral,
        )
        .bold()
        .group("head"),
        text(
            "Title",
            "Make your tulips\nlast longer",
            72.0,
            144.0,
            860.0,
            Font::Serif,
            98.0,
            green,
        )
        .group("head"),
    ];
    let steps = [
        (
            "Trim the stems",
            "Cut two centimetres off at a slant before they go in water.",
        ),
        (
            "Keep them cool",
            "A spot away from radiators and fruit buys you extra days.",
        ),
        (
            "Change the water",
            "Every other day, and only a hand deep. Tulips drink fast.",
        ),
    ];
    for (i, (heading, detail)) in steps.iter().enumerate() {
        let y = 500.0 + i as f32 * 218.0;
        let n = i + 1;
        let group = format!("tip{n}");
        layers.extend([
            ellipse(&format!("Tip {n} dot"), 72.0, y, 92.0, 92.0, coral).group(&group),
            text(
                &format!("Tip {n} number"),
                &n.to_string(),
                72.0,
                y + 18.0,
                92.0,
                Font::Display,
                46.0,
                WHITE,
            )
            .center()
            .group(&group),
            text(
                &format!("Tip {n}"),
                heading,
                204.0,
                y,
                804.0,
                Font::Serif,
                48.0,
                green,
            )
            .group(&group),
            text(
                &format!("Tip {n} detail"),
                detail,
                204.0,
                y + 66.0,
                760.0,
                Font::Sans,
                28.0,
                moss,
            )
            .leading(1.4)
            .group(&group),
        ]);
    }
    layers.extend([
        rect("Rule", 72.0, 1184.0, 936.0, 3.0, green),
        text(
            "Save",
            "Save this for your next bunch",
            72.0,
            1224.0,
            936.0,
            Font::Serif,
            38.0,
            green,
        )
        .italic()
        .center(),
    ]);
    Template {
        slug: "tips",
        title: "Tips list",
        about: "A headline and three numbered tips, ready to save.",
        background: mint,
        slides: 1,
        layers,
        tweaks: vec![],
    }
}

/// Big word, the prize and a card with the steps to enter.
pub fn giveaway() -> Template {
    let blue = rgb(0x2637A8);
    let butter = rgb(0xFFD75E);
    let pink = rgb(0xFF7A8A);
    let paper = rgb(0xFFF8EC);
    Template {
        slug: "giveaway",
        title: "Giveaway",
        about: "Contest announcement with the prize and the steps to enter.",
        background: blue,
        slides: 1,
        layers: vec![
            ellipse("Pink dot", -120.0, -120.0, 330.0, 330.0, pink).role(Role::Decoration),
            ellipse("Butter dot", 900.0, 500.0, 260.0, 260.0, butter).role(Role::Decoration),
            text("Occasion", "HARBOUR KITCHEN TURNS FIVE", 72.0, 128.0, 936.0, Font::Sans, 30.0, butter)
                .bold()
                .center(),
            text("Title", "GIVEAWAY", 72.0, 182.0, 936.0, Font::Display, 220.0, paper)
                .center()
                .leading(1.05),
            text("Prize", "Win brunch for two", 72.0, 440.0, 936.0, Font::Serif, 74.0, butter)
                .center(),
            rect("Card", 72.0, 640.0, 936.0, 440.0, paper).radius(36.0).group("enter"),
            text("How", "HOW TO ENTER", 132.0, 698.0, 816.0, Font::Sans, 28.0, blue)
                .bold()
                .group("enter"),
            text(
                "Steps",
                "1.  Follow @harbourkitchen\n2.  Like this post\n3.  Tag the friend you would bring",
                132.0, 770.0, 816.0, Font::Sans, 36.0, blue,
            )
            .leading(2.1)
            .group("enter"),
            text(
                "Terms",
                "Closes 17 January. One winner, drawn at random.",
                132.0, 1182.0, 816.0, Font::Sans, 26.0, paper,
            )
            .center()
            .leading(1.45),
        ],
        tweaks: vec![],
    }
}

/// Photo above a table of days and times.
pub fn opening_hours() -> Template {
    let paper = rgb(0xF6EFE2);
    let green = rgb(0x1E3D34);
    let tomato = rgb(0xC8472B);
    let mut layers = vec![
        photo("Photo", "cafe-counter", (0.38, 0.55), 0.0, 0.0, W, 560.0),
        text(
            "Kitchen",
            "HARBOUR KITCHEN",
            72.0,
            612.0,
            936.0,
            Font::Sans,
            27.0,
            tomato,
        )
        .bold(),
        text(
            "Title",
            "Winter opening hours",
            72.0,
            652.0,
            936.0,
            Font::Serif,
            86.0,
            green,
        ),
    ];
    let days = [
        ("Monday to Friday", "8 am – 4 pm"),
        ("Saturday", "9 am – 5 pm"),
        ("Sunday", "9 am – 2 pm"),
        ("Bank holidays", "Closed"),
    ];
    for (i, (day, hours)) in days.iter().enumerate() {
        let y = 812.0 + i as f32 * 96.0;
        let n = i + 1;
        let group = format!("day{n}");
        layers.extend([
            rect(
                &format!("Line {n}"),
                72.0,
                y,
                936.0,
                2.0,
                rgba(0x1E3D34, 70),
            )
            .group(&group),
            text(
                &format!("Day {n}"),
                day,
                72.0,
                y + 26.0,
                500.0,
                Font::Sans,
                34.0,
                green,
            )
            .group(&group),
            text(
                &format!("Hours {n}"),
                hours,
                600.0,
                y + 26.0,
                408.0,
                Font::Sans,
                34.0,
                green,
            )
            .bold()
            .right()
            .group(&group),
        ]);
    }
    layers.push(
        text(
            "Address",
            "12 Quay Street, by the ferry steps",
            72.0,
            1242.0,
            936.0,
            Font::Serif,
            34.0,
            tomato,
        )
        .italic()
        .center(),
    );
    Template {
        slug: "opening-hours",
        title: "Opening hours",
        about: "Photo above a table of days and times.",
        background: paper,
        slides: 1,
        layers,
        tweaks: vec![],
    }
}

/// A product photo with its name and a large price.
pub fn product() -> Template {
    let linen = rgb(0xF4ECE0);
    let bark = rgb(0x33261C);
    let leaf = rgb(0x5B6E3A);
    Template {
        slug: "product",
        title: "Product price",
        about: "A product photo with its name, a short description and the price.",
        background: linen,
        slides: 1,
        layers: vec![
            photo("Photo", "daisy-tin", (0.52, 0.5), 0.0, 0.0, W, 860.0),
            ellipse("Badge", 786.0, 60.0, 236.0, 236.0, linen).group("price"),
            text(
                "Price",
                "£18",
                786.0,
                106.0,
                236.0,
                Font::Display,
                92.0,
                leaf,
            )
            .center()
            .group("price"),
            text(
                "Per",
                "per tin",
                786.0,
                222.0,
                236.0,
                Font::Sans,
                27.0,
                bark,
            )
            .center()
            .group("price"),
            text(
                "Kicker",
                "NEW AT ROSA & FERN",
                72.0,
                910.0,
                936.0,
                Font::Sans,
                26.0,
                leaf,
            )
            .bold(),
            text(
                "Name",
                "The Daisy Tin",
                72.0,
                950.0,
                936.0,
                Font::Serif,
                96.0,
                bark,
            ),
            text(
                "About",
                "Chamomile and daisies, tied by hand in a tin you can keep.",
                72.0,
                1076.0,
                936.0,
                Font::Sans,
                30.0,
                bark,
            )
            .leading(1.45),
            rect("Rule", 72.0, 1192.0, 936.0, 3.0, bark),
            text(
                "Order",
                "Order in the shop or online",
                72.0,
                1228.0,
                560.0,
                Font::Sans,
                28.0,
                bark,
            )
            .bold(),
            text(
                "Pickup",
                "Pick up from Saturday",
                640.0,
                1228.0,
                368.0,
                Font::Sans,
                28.0,
                bark,
            )
            .right(),
        ],
        tweaks: vec![],
    }
}

/// Two pictures side by side, for a poll in the comments.
pub fn this_or_that() -> Template {
    let sun = rgb(0xF6C453);
    let ink = rgb(0x22331F);
    let rust = rgb(0xB5462A);
    Template {
        slug: "this-or-that",
        title: "This or that",
        about: "Two pictures side by side for a vote in the comments.",
        background: sun,
        slides: 1,
        layers: vec![
            text(
                "Title",
                "Which one are you on Mondays?",
                72.0,
                76.0,
                936.0,
                Font::Serif,
                84.0,
                ink,
            )
            .center(),
            photo(
                "Left photo",
                "red-panda",
                (0.47, 0.32),
                48.0,
                326.0,
                480.0,
                700.0,
            )
            .group("left"),
            text(
                "Left name",
                "RUSTY",
                48.0,
                1054.0,
                480.0,
                Font::Display,
                70.0,
                ink,
            )
            .center()
            .group("left"),
            text(
                "Left line",
                "Up before the alarm",
                48.0,
                1148.0,
                480.0,
                Font::Sans,
                30.0,
                ink,
            )
            .center()
            .group("left"),
            photo(
                "Right photo",
                "sloth",
                (0.6, 0.45),
                552.0,
                326.0,
                480.0,
                700.0,
            )
            .group("right"),
            text(
                "Right name",
                "ATHENA",
                552.0,
                1054.0,
                480.0,
                Font::Display,
                70.0,
                ink,
            )
            .center()
            .group("right"),
            text(
                "Right line",
                "Five more minutes",
                552.0,
                1148.0,
                480.0,
                Font::Sans,
                30.0,
                ink,
            )
            .center()
            .group("right"),
            ellipse("Or circle", 465.0, 601.0, 150.0, 150.0, rust).group("or"),
            text("Or", "or", 465.0, 632.0, 150.0, Font::Serif, 64.0, WHITE)
                .italic()
                .center()
                .group("or"),
            text(
                "Vote",
                "Vote in the comments  •  @wildwood.sanctuary",
                72.0,
                1262.0,
                936.0,
                Font::Sans,
                24.0,
                ink,
            )
            .bold()
            .center(),
        ],
        tweaks: vec![],
    }
}

/// A picture, the episode's title and a listen button.
pub fn new_episode() -> Template {
    let night = rgb(0x101820);
    let mint = rgb(0x7EE0B8);
    let mist = rgb(0xEAF0EE);
    Template {
        slug: "new-episode",
        title: "New episode",
        about: "Podcast or video release with a picture, title and listen button.",
        background: night,
        slides: 1,
        layers: vec![
            photo("Photo", "microphone", (0.55, 0.5), 0.0, 0.0, W, 700.0),
            rect("Tag", 72.0, 664.0, 330.0, 72.0, mint)
                .radius(36.0)
                .group("tag"),
            text(
                "Tag text",
                "NEW EPISODE",
                72.0,
                682.0,
                330.0,
                Font::Sans,
                28.0,
                night,
            )
            .bold()
            .center()
            .group("tag"),
            text(
                "Show",
                "Field Notes, the podcast",
                72.0,
                780.0,
                936.0,
                Font::Serif,
                36.0,
                mint,
            )
            .italic(),
            text(
                "Title",
                "Where have all the owls gone?",
                72.0,
                836.0,
                780.0,
                Font::Serif,
                82.0,
                mist,
            ),
            text(
                "Meta",
                "Episode 12  •  38 minutes",
                72.0,
                1056.0,
                936.0,
                Font::Sans,
                30.0,
                rgb(0x9FB0AD),
            ),
            rect("Button", 72.0, 1168.0, 360.0, 96.0, mist)
                .radius(48.0)
                .group("cta"),
            text(
                "Button text",
                "Listen now",
                72.0,
                1193.0,
                360.0,
                Font::Sans,
                32.0,
                night,
            )
            .bold()
            .center()
            .group("cta"),
            text(
                "Where",
                "On every podcast app",
                500.0,
                1198.0,
                508.0,
                Font::Sans,
                27.0,
                mist,
            )
            .right(),
        ],
        tweaks: vec![],
    }
}

/// Full-bleed fireworks with a greeting and the reopening date.
pub fn holiday() -> Template {
    let night = rgb(0x120712);
    let gold = rgb(0xFFD88A);
    Template {
        slug: "holiday",
        title: "Holiday greeting",
        about: "Season's greetings over fireworks, with a short note.",
        background: night,
        slides: 1,
        layers: vec![
            photo("Photo", "fireworks", (0.5, 0.42), 0.0, 0.0, W, H),
            rect("Shade", 0.0, 0.0, W, H, night)
                .opacity(0.3)
                .role(Role::Background),
            text(
                "Greeting",
                "Happy\nNew Year",
                72.0,
                190.0,
                936.0,
                Font::Serif,
                150.0,
                WHITE,
            )
            .center()
            .leading(1.05),
            text(
                "Year",
                "2027",
                72.0,
                540.0,
                936.0,
                Font::Display,
                260.0,
                gold,
            )
            .center()
            .leading(1.05),
            text(
                "Note",
                "Thank you for a bright year.\nWe are back on Monday 4 January.",
                132.0,
                1080.0,
                816.0,
                Font::Sans,
                34.0,
                WHITE,
            )
            .center()
            .leading(1.5),
            text(
                "From",
                "Rosa & Fern",
                72.0,
                1230.0,
                936.0,
                Font::Serif,
                44.0,
                gold,
            )
            .italic()
            .center(),
        ],
        tweaks: vec![],
    }
}
