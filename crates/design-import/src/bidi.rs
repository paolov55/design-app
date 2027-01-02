//! Just enough about right-to-left writing to read it out of files that place
//! letters where they are seen rather than in the order they are read.

/// Whether a letter reads from right to left: Hebrew, Arabic and their kin.
/// Their digits read the other way, as all digits do.
pub(crate) fn is_right_to_left(c: char) -> bool {
    matches!(c,
        '\u{0591}'..='\u{065F}' | '\u{066B}'..='\u{06EF}' | '\u{06FA}'..='\u{08FF}'
        | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}')
}

/// Whether a character sits on the letter before it.
pub(crate) fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}' | '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}' | '\u{05C2}'
        | '\u{05C4}' | '\u{05C5}' | '\u{05C7}' | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}'
        | '\u{06DF}'..='\u{06E4}' | '\u{06E7}' | '\u{06E8}' | '\u{06EA}'..='\u{06ED}'
        | '\u{08D3}'..='\u{08FF}')
}

/// Puts what was read from left to right into the order it is read in.
pub(crate) fn logical<T>(visual: &mut [T], letters: impl Fn(&T) -> &str) {
    #[derive(Clone, Copy, PartialEq)]
    enum Way {
        Right,
        Left,
        Number,
        Either,
    }
    let way = |item: &T| {
        let text = letters(item);
        if text.chars().any(is_right_to_left) {
            Way::Right
        } else if text.chars().any(char::is_alphabetic) {
            Way::Left
        } else if text.chars().any(char::is_numeric) {
            Way::Number
        } else {
            Way::Either
        }
    };
    let count = |wanted| visual.iter().filter(|i| way(i) == wanted).count();
    // The way most of the letters go is the way the line goes.
    let backwards = count(Way::Right) >= count(Way::Left);
    if backwards {
        visual.reverse();
    }
    // Then what goes the other way within it is turned back.
    let odd = |w| match w {
        Way::Right => !backwards,
        Way::Left | Way::Number => backwards,
        Way::Either => false,
    };
    let mut from = 0;
    while from < visual.len() {
        if !odd(way(&visual[from])) {
            from += 1;
            continue;
        }
        let mut last = from;
        for (i, item) in visual.iter().enumerate().skip(from + 1) {
            let w = way(item);
            if odd(w) {
                last = i;
            } else if w != Way::Either {
                break;
            }
        }
        visual[from..=last].reverse();
        from = last + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(visual: &str) -> String {
        let mut letters: Vec<String> = visual.chars().map(String::from).collect();
        logical(&mut letters, |s| s);
        letters.concat()
    }

    #[test]
    fn right_to_left_lines_are_read_from_their_right_end() {
        // Seen: the year, then the two Hebrew words from right to left.
        assert_eq!(read("2027 םלוע םולש"), "שלום עולם 2027");
        assert_eq!(read("abc םולש"), "שלום abc");
        // One Hebrew word inside an English sentence.
        assert_eq!(read("say םולש twice"), "say שלום twice");
        assert_eq!(read("plain words"), "plain words");
    }
}
