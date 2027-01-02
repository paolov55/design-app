//! Temporary: draws emoji on this machine and saves what came out.
use tandem_core::render::render_format;
use tandem_core::*;

#[test]
fn emoji_probe() {
    let dir = std::path::PathBuf::from("../../target/emoji-probe");
    std::fs::create_dir_all(&dir).unwrap();
    let mut text = TextEngine::new();
    let mut doc = Document::default();
    doc.background = [255, 255, 255, 255];
    let format = doc.add_format("Card", 900, 900);
    let rows = [
        ("flags", "🇧🇷🇺🇸🇯🇵🏳️‍🌈🏴󠁧󠁢󠁥󠁮󠁧󠁿"),
        ("tones", "👍👍🏻👍🏼👍🏽👍🏾👍🏿"),
        ("families", "👨‍👩‍👧‍👦👩‍👩‍👧🧑‍🤝‍🧑👩🏾‍💻"),
        ("signs", "❤️☕✂️1️⃣#️⃣⭐✅⚠️"),
        ("plain", "Oi 🔥 hoje 🎉 ✓ ★ © ™"),
    ];
    for (i, (name, words)) in rows.into_iter().enumerate() {
        let props = Props {
            text: words.into(),
            font_family: "Inter".into(),
            font_size: 72.0,
            fill: [20, 30, 60, 255],
            ..Props::default()
        };
        let letters = text.colour_letters(&props, 72.0, 4000.0, 1.0);
        let sizes: Vec<_> = (letters.iter())
            .map(|l| (l.pixels.width(), l.pixels.height()))
            .collect();
        println!("{name}: {} pictures {sizes:?}", letters.len());
        let area = Rect::new(20.0, 20.0 + 130.0 * i as f32, 860.0, 120.0);
        doc.add_layer(LayerKind::Text, format, area, props);
    }
    let see_through = Props {
        text: "meio 🔥❤️".into(),
        font_family: "Inter".into(),
        font_size: 72.0,
        fill: [20, 30, 60, 255],
        opacity: 0.5,
        ..Props::default()
    };
    let area = Rect::new(20.0, 680.0, 860.0, 120.0);
    doc.add_layer(LayerKind::Text, format, area, see_through);
    let pixels = render_format(&doc, format, &mut text, 1.0).unwrap();
    pixels.save_png(dir.join("emoji.png")).unwrap();
}
