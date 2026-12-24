//! Sums typed into number fields, as in Photoshop and Illustrator: `1080/2`,
//! `90+15*3`. A comma works as the decimal point.

use eframe::egui::{DragValue, emath::Numeric};

/// A number field that also takes a sum.
pub fn drag<Num: Numeric>(value: &mut Num) -> DragValue<'_> {
    DragValue::new(value).custom_parser(parse)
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
