//! An example design that shows one campaign in three formats.

use tandem_core::{
    Command, Document, LayerKind, Props, Rect, Scope, Target, TextAlign, Value, command,
};

const CREAM: [u8; 4] = [243, 232, 213, 255];
const INK: [u8; 4] = [30, 27, 22, 255];

struct Sample {
    batch: Vec<(Target, Command)>,
    target: Target,
}

impl Sample {
    fn add(&mut self, name: &str, kind: LayerKind, rect: Rect, props: Props) {
        self.batch.push((
            self.target,
            Command::AddLayer {
                kind,
                rect,
                props: Box::new(props),
                name: Some(name.into()),
            },
        ));
    }
}

fn filled(fill: [u8; 4], radius: f32) -> Props {
    Props {
        fill,
        corner_radius: radius,
        ..Props::default()
    }
}

fn words(text: &str, size: f32, fill: [u8; 4]) -> Props {
    Props {
        text: text.into(),
        font_size: size,
        fill,
        bold: true,
        align: TextAlign::Center,
        ..Props::default()
    }
}

pub fn document() -> Document {
    let mut doc = Document::new_social();
    doc.background = [23, 60, 54, 255];
    let square = doc.add_format("Square", 1080, 1080);
    let feed = doc.formats[0].id;
    let story = doc.formats[1].id;
    let mut s = Sample {
        batch: Vec::new(),
        target: Target {
            format: feed,
            scope: Scope::All,
        },
    };

    s.add(
        "Glow",
        LayerKind::Ellipse,
        Rect::new(610.0, 250.0, 660.0, 660.0),
        filled([33, 76, 68, 255], 0.0),
    );
    for (name, x) in [("Steam left", 468.0), ("Steam right", 550.0)] {
        s.add(
            name,
            LayerKind::Rect,
            Rect::new(x, 500.0, 24.0, 125.0),
            filled(CREAM, 12.0),
        );
    }
    s.add(
        "Handle",
        LayerKind::Ellipse,
        Rect::new(650.0, 720.0, 150.0, 150.0),
        Props {
            fill: [0, 0, 0, 0],
            stroke: CREAM,
            stroke_width: 34.0,
            ..Props::default()
        },
    );
    s.add(
        "Cup",
        LayerKind::Rect,
        Rect::new(340.0, 680.0, 360.0, 270.0),
        filled(CREAM, 105.0),
    );
    s.add(
        "Cup rim",
        LayerKind::Rect,
        Rect::new(340.0, 680.0, 360.0, 110.0),
        filled(CREAM, 0.0),
    );
    s.add(
        "Coffee",
        LayerKind::Ellipse,
        Rect::new(340.0, 645.0, 360.0, 72.0),
        filled([122, 74, 44, 255], 0.0),
    );
    let mut headline = words("Winter\nBlend", 140.0, CREAM);
    headline.line_height = 1.05;
    s.add(
        "Headline",
        LayerKind::Text,
        Rect::new(90.0, 110.0, 900.0, 294.0),
        headline,
    );
    s.add(
        "Button",
        LayerKind::Rect,
        Rect::new(315.0, 1120.0, 450.0, 118.0),
        filled([232, 163, 75, 255], 59.0),
    );
    s.add(
        "Button label",
        LayerKind::Text,
        Rect::new(315.0, 1150.0, 450.0, 53.0),
        words("Order ahead", 44.0, INK),
    );
    command::apply_all(&mut doc, &s.batch).expect("the sample is valid");

    // The story keeps clear of the app's own buttons at the top and bottom.
    let custom = Target {
        format: story,
        scope: Scope::Format,
    };
    let moves: Vec<_> = doc
        .layers
        .iter()
        .filter_map(|l| {
            let mut rect = l.placements[&story].rect;
            match l.name.as_str() {
                "Headline" => rect.y = 320.0,
                "Button" => rect.y = 1370.0,
                "Button label" => rect.y = 1400.0,
                _ => return None,
            }
            Some((custom, Command::SetRect { id: l.id, rect }))
        })
        .collect();
    command::apply_all(&mut doc, &moves).expect("the sample is valid");

    // The square has less height, so its headline is smaller and higher.
    let custom = Target {
        format: square,
        scope: Scope::Format,
    };
    if let Some(headline) = doc.layers.iter().find(|l| l.name == "Headline") {
        let mut rect = headline.placements[&square].rect;
        rect.y = 55.0;
        let smaller = [
            (
                custom,
                Command::SetRect {
                    id: headline.id,
                    rect,
                },
            ),
            (
                custom,
                Command::Set {
                    id: headline.id,
                    value: Value::FontSize(118.0),
                },
            ),
        ];
        command::apply_all(&mut doc, &smaller).expect("the sample is valid");
    }
    doc
}
