use design_import::{Color, read_palette};

fn utf16(text: &str) -> Vec<u8> {
    let mut out: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    out.extend([0, 0]);
    out
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn read(data: &[u8]) -> Vec<(String, Color)> {
    read_palette(data)
        .unwrap()
        .into_iter()
        .map(|c| (c.name, c.color))
        .collect()
}

/// An `.ase` block holding one colour.
fn block(name: &str, model: &str, values: &[f32]) -> Vec<u8> {
    let mut body = words(&[name.encode_utf16().count() as u16 + 1]);
    body.extend(utf16(name));
    body.extend(model.bytes());
    body.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    body.extend(words(&[2]));
    let mut out = words(&[1]);
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

#[test]
fn an_exchange_file_gives_named_colours_of_each_space() {
    let mut file = b"ASEF\x00\x01\x00\x00\x00\x00\x00\x05".to_vec();
    // A group around them.
    file.extend(words(&[0xC001, 0, 8, 2]));
    file.extend(utf16("B"));
    file.extend(words(&[0]));
    file.extend(block("Verde", "RGB ", &[0.0, 1.0, 0.0]));
    file.extend(block("Preto", "CMYK", &[0.0, 0.0, 0.0, 1.0]));
    file.extend(block("Branco", "LAB ", &[1.0, 0.0, 0.0]));
    file.extend(block("Cinza", "Gray", &[0.2]));
    assert_eq!(
        read(&file),
        [
            ("Verde".to_string(), Color::rgb(0, 255, 0)),
            ("Preto".to_string(), Color::rgb(0, 0, 0)),
            ("Branco".to_string(), Color::rgb(255, 255, 255)),
            ("Cinza".to_string(), Color::rgb(51, 51, 51)),
        ]
    );
}

#[test]
fn a_swatch_file_takes_the_names_of_its_second_part() {
    let red = [0, 0xFFFF, 0, 0, 0];
    let blue = [1, 43690, 0xFFFF, 0xFFFF, 0];
    let mut file = words(&[1, 2]);
    file.extend(words(&red));
    file.extend(words(&blue));
    file.extend(words(&[2, 2]));
    for (color, name) in [(red, "Sale red"), (blue, "Azul")] {
        file.extend(words(&color));
        file.extend((name.len() as u32 + 1).to_be_bytes());
        file.extend(utf16(name));
    }
    assert_eq!(
        read(&file),
        [
            ("Sale red".to_string(), Color::rgb(255, 0, 0)),
            ("Azul".to_string(), Color::rgb(0, 0, 255)),
        ]
    );
}

#[test]
fn other_files_are_refused() {
    assert!(read_palette(b"not a palette").is_err());
    assert!(read_palette(b"ASEF\x00\x01\x00\x00\xFF\xFF\xFF\xFF").is_err());
    assert!(read_palette(&words(&[1, 500])).is_err());
}
