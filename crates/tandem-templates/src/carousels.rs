//! Carousel templates: several slides side by side on one canvas, each 1080
//! wide. The app lays them out slide by slide in the other sizes.

use layout_adapt::Role;

use crate::model::*;

/// Where slide `n` starts.
fn slide(n: u32) -> f32 {
    n as f32 * W
}

/// A rectangle that fills slide `n`.
fn backdrop(name: &str, n: u32, fill: Rgba) -> Layer {
    rect(name, slide(n), 0.0, W, H, fill).role(Role::Background)
}

/// A cover and three numbered steps.
pub fn step_by_step() -> Template {
    let forest = rgb(0x1E3B2C);
    let cream = rgb(0xF4EEE1);
    let lime = rgb(0xB9D56A);
    let coral = rgb(0xC9532F);

    let mut layers = vec![
        photo("Photo", "house-plant", (0.5, 0.45), 0.0, 0.0, W, 880.0),
        rect("Card", 0.0, 840.0, W, 510.0, forest),
        text(
            "Shop",
            "ROSA & FERN",
            72.0,
            896.0,
            936.0,
            Font::Sans,
            28.0,
            lime,
        )
        .bold()
        .group("cover"),
        text(
            "Title",
            "Repot a plant in three steps",
            72.0,
            946.0,
            900.0,
            Font::Serif,
            92.0,
            cream,
        )
        .group("cover"),
        text(
            "Cover note",
            "All you need is a bigger pot",
            72.0,
            1150.0,
            936.0,
            Font::Sans,
            32.0,
            cream,
        )
        .role(Role::Content)
        .group("cover"),
    ];
    let steps = [
        (
            "Loosen the roots",
            "Tip the pot on its side and ease the plant out. Tease apart any roots that have grown in a circle.",
        ),
        (
            "Add fresh soil",
            "Pick a pot one size up. Cover the bottom with new soil, stand the plant in the middle and fill around it.",
        ),
        (
            "Water and wait",
            "Water until it drains, then leave it in soft light for a week. No feeding until new leaves show.",
        ),
    ];
    for (i, (heading, body)) in (1u32..).zip(steps) {
        let x = slide(i) + 96.0;
        let (ground, ink, accent) = if i % 2 == 1 {
            (cream, forest, coral)
        } else {
            (forest, cream, lime)
        };
        let group = format!("step{i}");
        layers.extend([
            backdrop(&format!("Step {i} background"), i, ground),
            text(
                &format!("Step {i} number"),
                &i.to_string(),
                x,
                150.0,
                400.0,
                Font::Display,
                380.0,
                accent,
            ),
            text(
                &format!("Step {i} heading"),
                heading,
                x,
                760.0,
                888.0,
                Font::Serif,
                96.0,
                ink,
            )
            .group(&group),
            text(
                &format!("Step {i} text"),
                body,
                x,
                900.0,
                850.0,
                Font::Sans,
                40.0,
                ink,
            )
            .leading(1.5)
            .group(&group),
            text(
                &format!("Step {i} count"),
                &format!("{i} / 3"),
                slide(i) + 760.0,
                1230.0,
                224.0,
                Font::Sans,
                30.0,
                ink,
            )
            .right(),
        ]);
    }
    Template {
        slug: "step-by-step",
        title: "Step-by-step tips",
        about: "A carousel with a cover and three numbered steps.",
        background: forest,
        slides: 4,
        layers,
        tweaks: vec![],
    }
}

/// Where a piece of work started and how it ended up.
pub fn before_after() -> Template {
    let ink = rgb(0x2A1F1B);
    let cream = rgb(0xF6EADC);
    let amber = rgb(0xE9A15B);

    let mut layers = vec![];
    let halves = [
        (
            "Before",
            "pottery-hands",
            "BEFORE",
            "A ball of wet clay",
            "Tuesday evening, first time on the wheel.",
        ),
        (
            "After",
            "mug-shelf",
            "AFTER",
            "A shelf of new mugs",
            "Four weeks later, glazed and fired.",
        ),
    ];
    for (i, (name, asset, label, heading, line)) in (0u32..).zip(halves) {
        let x = slide(i);
        let tag = format!("{name} tag");
        let words = format!("{name} words");
        layers.extend([
            backdrop(&format!("{name} background"), i, ink),
            photo(
                &format!("{name} photo"),
                asset,
                (0.5, 0.5),
                x,
                0.0,
                W,
                900.0,
            ),
            rect(&format!("{name} label"), x + 56.0, 56.0, 240.0, 82.0, amber)
                .radius(41.0)
                .group(&tag),
            text(
                &format!("{name} label text"),
                label,
                x + 56.0,
                76.0,
                240.0,
                Font::Sans,
                32.0,
                ink,
            )
            .bold()
            .center()
            .group(&tag),
            text(
                &format!("{name} heading"),
                heading,
                x + 72.0,
                960.0,
                936.0,
                Font::Serif,
                80.0,
                cream,
            )
            .group(&words),
            text(
                &format!("{name} line"),
                line,
                x + 72.0,
                1076.0,
                936.0,
                Font::Sans,
                34.0,
                cream,
            )
            .group(&words),
        ]);
    }
    // The same line on both slides, so that every size treats them alike.
    layers.push(
        text(
            "Hint",
            "Every mug starts like this",
            72.0,
            1150.0,
            936.0,
            Font::Sans,
            28.0,
            amber,
        )
        .role(Role::Content)
        .group("Before words"),
    );
    layers.push(
        text(
            "Class",
            "Beginners' classes at Kiln Street Studio",
            slide(1) + 72.0,
            1150.0,
            936.0,
            Font::Sans,
            28.0,
            amber,
        )
        .role(Role::Content)
        .group("After words"),
    );
    Template {
        slug: "before-after",
        title: "Before and after",
        about: "A two-slide carousel showing where something started and how it ended up.",
        background: ink,
        slides: 2,
        layers,
        tweaks: vec![],
    }
}

/// A cover, then one slide for each of three products.
pub fn product_range() -> Template {
    let paper = rgb(0xF3EFE8);
    let ink = rgb(0x1F2430);
    let blue = rgb(0x2F5C8F);

    let mut layers = vec![
        backdrop("Cover background", 0, ink),
        photo(
            "Cover photo",
            "kiln-shelves",
            (0.5, 0.5),
            0.0,
            0.0,
            W,
            880.0,
        ),
        text(
            "Studio",
            "KILN STREET STUDIO",
            72.0,
            950.0,
            936.0,
            Font::Sans,
            28.0,
            paper,
        )
        .bold(),
        text(
            "Title",
            "The spring range",
            72.0,
            1000.0,
            936.0,
            Font::Display,
            124.0,
            paper,
        ),
        text(
            "Cover line",
            "Three new pieces, thrown by hand",
            72.0,
            1180.0,
            936.0,
            Font::Sans,
            34.0,
            paper,
        ),
    ];
    let products = [
        (
            "bud-vases",
            "Bud vase",
            "£18",
            "Celadon glaze, about 12 cm tall",
        ),
        ("bowls", "Noodle bowl", "£24", "Hand-painted blue flowers"),
        (
            "plate",
            "Supper plate",
            "£26",
            "Dishwasher safe, 24 cm across",
        ),
    ];
    for (i, (asset, name, price, detail)) in (1u32..).zip(products) {
        let x = slide(i);
        let group = format!("product{i}");
        layers.extend([
            backdrop(&format!("Product {i} background"), i, paper),
            photo(
                &format!("Product {i} photo"),
                asset,
                (0.5, 0.5),
                x,
                0.0,
                W,
                920.0,
            ),
            text(
                &format!("Product {i} name"),
                name,
                x + 72.0,
                984.0,
                700.0,
                Font::Serif,
                84.0,
                ink,
            )
            .group(&group),
            text(
                &format!("Product {i} detail"),
                detail,
                x + 72.0,
                1108.0,
                700.0,
                Font::Sans,
                32.0,
                ink,
            )
            .group(&group),
            text(
                &format!("Product {i} price"),
                price,
                x + 780.0,
                984.0,
                228.0,
                Font::Display,
                96.0,
                blue,
            )
            .right()
            .group(&group),
        ]);
    }
    Template {
        slug: "product-range",
        title: "Product range",
        about: "A carousel with a cover and one slide for each of three products.",
        background: paper,
        slides: 4,
        layers,
        tweaks: vec![],
    }
}
