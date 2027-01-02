//! Sums typed into number fields, as in Photoshop and Illustrator: `1080/2`,
//! `90+15*3`. A comma works as the decimal point.

use std::ops::RangeInclusive;

use eframe::egui::{DragValue, Event, Key, Response, Ui, emath::Numeric};

/// A number field that also takes a sum.
pub fn drag<Num: Numeric>(value: &mut Num) -> DragValue<'_> {
    DragValue::new(value).custom_parser(parse)
}

/// Shift with an arrow steps a focused number field by ten steps, as in
/// Photoshop, Illustrator and Figma. egui takes one step for it, so the other
/// nine are added here. `add` draws the field.
pub fn tens(
    ui: &mut Ui,
    value: &mut f32,
    step: f32,
    range: RangeInclusive<f32>,
    add: impl FnOnce(&mut Ui, &mut f32) -> Response,
) -> Response {
    let taps: f32 = ui.input(|i| i.events.iter().map(shifted_arrow).sum());
    let mut response = add(ui, value);
    if taps != 0.0 && response.has_focus() {
        *value = (*value + 9.0 * step * taps).clamp(*range.start(), *range.end());
        response.mark_changed();
    }
    response
}

/// One up or down for a Shift+arrow press.
fn shifted_arrow(event: &Event) -> f32 {
    match event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } if modifiers.shift && !modifiers.command => match key {
            Key::ArrowUp => 1.0,
            Key::ArrowDown => -1.0,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// The value of `text`, or nothing while it is not a whole sum.
fn parse(text: &str) -> Option<f64> {
    let chars: Vec<char> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '−' => '-',
            '×' | 'x' => '*',
            '÷' => '/',
            ',' => '.',
            c => c,
        })
        .collect();
    // Brackets deeper than anyone types would only run out of stack.
    if chars.len() > 100 {
        return None;
    }
    let mut at = 0;
    let value = sum(&chars, &mut at)?;
    (at == chars.len() && value.is_finite()).then_some(value)
}

fn sum(chars: &[char], at: &mut usize) -> Option<f64> {
    let mut value = product(chars, at)?;
    while let Some(&op @ ('+' | '-')) = chars.get(*at) {
        *at += 1;
        let next = product(chars, at)?;
        value = if op == '+' {
            value + next
        } else {
            value - next
        };
    }
    Some(value)
}

fn product(chars: &[char], at: &mut usize) -> Option<f64> {
    let mut value = term(chars, at)?;
    while let Some(&op @ ('*' | '/')) = chars.get(*at) {
        *at += 1;
        let next = term(chars, at)?;
        value = if op == '*' {
            value * next
        } else {
            value / next
        };
    }
    Some(value)
}

/// A number, a bracketed sum, or either of them with a sign.
fn term(chars: &[char], at: &mut usize) -> Option<f64> {
    match chars.get(*at)? {
        '-' => {
            *at += 1;
            term(chars, at).map(|v| -v)
        }
        '+' => {
            *at += 1;
            term(chars, at)
        }
        '(' => {
            *at += 1;
            let value = sum(chars, at)?;
            (chars.get(*at) == Some(&')')).then(|| {
                *at += 1;
                value
            })
        }
        _ => {
            let from = *at;
            while chars
                .get(*at)
                .is_some_and(|c| c.is_ascii_digit() || *c == '.')
            {
                *at += 1;
            }
            chars[from..*at].iter().collect::<String>().parse().ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Modifiers};

    #[test]
    fn shift_and_an_arrow_step_by_ten() {
        let ctx = egui::Context::default();
        let mut value = 100.0_f32;
        let mut run = |events: Vec<Event>, focus: bool| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let response = tens(ui, &mut value, 1.0, 0.0..=1000.0, |ui, value| {
                    ui.add(drag(value).speed(1.0))
                });
                if focus {
                    response.request_focus();
                }
            });
            output.textures_delta.clear();
            value
        };
        let arrow = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        run(Vec::new(), true);
        run(Vec::new(), false);
        assert_eq!(
            run(vec![arrow(Key::ArrowUp, Modifiers::NONE)], false),
            101.0
        );
        assert_eq!(
            run(vec![arrow(Key::ArrowUp, Modifiers::SHIFT)], false),
            111.0
        );
        assert_eq!(
            run(vec![arrow(Key::ArrowDown, Modifiers::SHIFT)], false),
            101.0
        );
    }

    #[test]
    fn number_fields_take_sums() {
        for (text, value) in [
            ("1080", 1080.0),
            (" -12.5 ", -12.5),
            ("−4", -4.0),
            ("1,5", 1.5),
            ("1080/2", 540.0),
            ("90+15*3", 135.0),
            ("(90+10)*3", 300.0),
            ("2 x 8 - 1", 15.0),
            ("-(4+1)", -5.0),
        ] {
            assert_eq!(parse(text), Some(value), "{text}");
        }
        for text in ["", "100+", "(1+2", "1/0", "12px", "1..2", "abc"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
