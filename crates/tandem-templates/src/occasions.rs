//! Templates for moments in a year: a countdown, Mother's Day, a new address,
//! a follower milestone and a fundraiser.

use layout_adapt::Role;

use crate::model::*;

/// A photo, and under it the days left until a launch.
pub fn countdown() -> Template {
    let roast = rgb(0x1E1410);
    let cream = rgb(0xF6EADC);
    let amber = rgb(0xF0A94B);
    Template {
        slug: "countdown",
        title: "Countdown",
        about: "A big number counting down to a launch, under a photo.",
        background: roast,
        slides: 1,
        layers: vec![
            photo("Photo", "antique-coffee", (0.6, 0.5), 0.0, 0.0, W, 620.0),
            text(
                "Shop",
                "HARBOUR KITCHEN",
                72.0,
                668.0,
                936.0,
                Font::Sans,
                28.0,
                amber,
            )
            .bold()
            .center()
            .group("count"),
            text("Days", "3", 72.0, 694.0, 936.0, Font::Display, 230.0, amber)
                .center()
                .group("count"),
            text(
                "Headline",
                "days until we pour\nour own coffee",
                72.0,
                956.0,
                936.0,
                Font::Serif,
                64.0,
                cream,
            )
            .center()
            .group("count"),
            text(
                "Date",
                "On the counter from Friday, 8 am",
                72.0,
                1108.0,
                936.0,
                Font::Sans,
                32.0,
                cream,
            )
            .center()
            .group("count"),
            rect("Button", 330.0, 1208.0, 420.0, 88.0, amber)
                .radius(44.0)
                .group("cta"),
            text(
                "Button text",
                "Remind me",
                330.0,
                1230.0,
                420.0,
                Font::Sans,
                30.0,
                roast,
            )
            .bold()
            .center()
            .group("cta"),
        ],
        tweaks: vec![],
    }
}

/// Flowers, a warm line and a way to order.
pub fn mothers_day() -> Template {
    let blush = rgb(0xF9E9E4);
    let ink = rgb(0x4A1F2D);
    let rose = rgb(0xB8385C);
    Template {
        slug: "mothers-day",
        title: "Mother's Day",
        about: "A seasonal offer with a photo, a warm line and an order button.",
        background: blush,
        slides: 1,
        layers: vec![
            photo("Photo", "window-tulips", (0.5, 0.45), 0.0, 0.0, W, 720.0),
            text(
                "Shop",
                "ROSA & FERN • MOTHER'S DAY",
                72.0,
                760.0,
                936.0,
                Font::Sans,
                28.0,
                rose,
            )
            .bold()
            .center()
            .group("words"),
            text(
                "Headline",
                "For the one who\nraised you",
                72.0,
                806.0,
                936.0,
                Font::Serif,
                78.0,
                ink,
            )
            .center()
            .group("words"),
            text(
                "Offer",
                "Order tulips by Friday and we deliver them on Sunday morning.",
                144.0,
                1000.0,
                792.0,
                Font::Sans,
                32.0,
                ink,
            )
            .center()
            .group("words"),
            rect("Button", 330.0, 1180.0, 420.0, 92.0, rose)
                .radius(46.0)
                .group("cta"),
            text(
                "Button text",
                "Order flowers",
                330.0,
                1204.0,
                420.0,
                Font::Sans,
                30.0,
                WHITE,
            )
            .bold()
            .center()
            .group("cta"),
        ],
        tweaks: vec![],
    }
}

/// A door, and the address behind the next one.
pub fn moved() -> Template {
    let sand = rgb(0xF4EEE3);
    let navy = rgb(0x173B4F);
    let brick = rgb(0xA4471F);
    Template {
        slug: "moved",
        title: "We've moved",
        about: "A new address under a photo of a door.",
        background: sand,
        slides: 1,
        layers: vec![
            photo("Photo", "blue-wall-door", (0.5, 0.55), 0.0, 0.0, W, 640.0),
            text(
                "Title",
                "We've\nmoved",
                72.0,
                668.0,
                936.0,
                Font::Display,
                120.0,
                navy,
            )
            .group("address"),
            text(
                "Lead",
                "Find Rosa & Fern at",
                72.0,
                956.0,
                936.0,
                Font::Sans,
                32.0,
                brick,
            )
            .bold()
            .group("address"),
            text(
                "Address",
                "3 Chapel Row",
                72.0,
                1002.0,
                936.0,
                Font::Serif,
                76.0,
                navy,
            )
            .group("address"),
            text(
                "Details",
                "Two doors down from the library.\nOpen there from Monday.",
                72.0,
                1110.0,
                936.0,
                Font::Sans,
                32.0,
                navy,
            )
            .leading(1.5)
            .group("address"),
        ],
        tweaks: vec![],
    }
}

/// A big round number and a thank-you.
pub fn milestone() -> Template {
    let indigo = rgb(0x2B2466);
    let cream = rgb(0xFFF4E0);
    let coral = rgb(0xFF7A59);
    let mint = rgb(0x7EE0B8);
    let sun = rgb(0xFFC93C);
    let dot = |name: &str, x: f32, y: f32, d: f32, fill: Rgba| {
        ellipse(name, x, y, d, d, fill).role(Role::Decoration)
    };
    Template {
        slug: "milestone",
        title: "Follower milestone",
        about: "A thank-you with a big number and confetti.",
        background: indigo,
        slides: 1,
        layers: vec![
            dot("Coral dot", -90.0, -90.0, 300.0, coral),
            dot("Sun dot", 880.0, 90.0, 120.0, sun),
            dot("Mint dot", 150.0, 235.0, 64.0, mint),
            dot("Small sun dot", -36.0, 1150.0, 120.0, sun),
            dot("Mint ball", 900.0, 1130.0, 280.0, mint),
            dot("Small coral dot", 860.0, 245.0, 44.0, coral),
            text(
                "Show",
                "FIELD NOTES",
                72.0,
                170.0,
                936.0,
                Font::Sans,
                30.0,
                mint,
            )
            .bold()
            .center(),
            text(
                "Number",
                "1,000",
                72.0,
                380.0,
                936.0,
                Font::Display,
                330.0,
                sun,
            )
            .center()
            .group("thanks"),
            text(
                "Headline",
                "of you now\nfollow along",
                120.0,
                760.0,
                840.0,
                Font::Serif,
                68.0,
                cream,
            )
            .center()
            .group("thanks"),
            text(
                "Note",
                "Thank you for listening, sharing and writing in.",
                170.0,
                940.0,
                740.0,
                Font::Sans,
                32.0,
                cream,
            )
            .center()
            .group("thanks"),
        ],
        tweaks: vec![],
    }
}

/// A photo of who it is for, how far the money has got and a button.
pub fn fundraiser() -> Template {
    let pine = rgb(0x17332A);
    let paper = rgb(0xF6F1E4);
    let orange = rgb(0xF08A3C);
    Template {
        slug: "fundraiser",
        title: "Fundraiser",
        about: "A cause with a photo, a progress bar and a button to give.",
        background: pine,
        slides: 1,
        layers: vec![
            photo("Photo", "red-panda", (0.47, 0.32), 0.0, 0.0, W, 700.0),
            text(
                "Charity",
                "WILDWOOD SANCTUARY",
                72.0,
                744.0,
                936.0,
                Font::Sans,
                28.0,
                orange,
            )
            .bold()
            .group("cause"),
            text(
                "Headline",
                "A warmer house\nfor Rusty",
                72.0,
                794.0,
                936.0,
                Font::Serif,
                72.0,
                paper,
            )
            .group("cause"),
            rect("Track", 72.0, 980.0, 936.0, 30.0, rgba(0xF6F1E4, 60))
                .radius(15.0)
                .group("progress"),
            rect("Raised bar", 72.0, 980.0, 580.0, 30.0, orange)
                .radius(15.0)
                .group("progress"),
            text(
                "Raised",
                "£6,200 raised of £10,000",
                72.0,
                1032.0,
                936.0,
                Font::Sans,
                32.0,
                paper,
            )
            .group("progress"),
            rect("Button", 72.0, 1170.0, 360.0, 96.0, paper)
                .radius(48.0)
                .group("cta"),
            text(
                "Button text",
                "Give today",
                72.0,
                1196.0,
                360.0,
                Font::Sans,
                32.0,
                pine,
            )
            .bold()
            .center()
            .group("cta"),
        ],
        tweaks: vec![],
    }
}
