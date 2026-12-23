//! "EngineData": the PostScript-like dictionary that holds the styling of a
//! Photoshop text layer.

const MAX_DEPTH: usize = 64;
const MAX_VALUES: usize = 200_000;

#[derive(Debug, PartialEq)]
pub(super) enum Data {
    Dict(Vec<(String, Data)>),
    Array(Vec<Data>),
    Number(f64),
    Bool(bool),
    Text(String),
    Name(String),
}

impl Data {
    /// Follows a path of dictionary keys.
    pub fn at(&self, path: &[&str]) -> Option<&Data> {
        path.iter().try_fold(self, |node, key| match node {
            Data::Dict(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        })
    }

    pub fn array(&self, path: &[&str]) -> &[Data] {
        match self.at(path) {
            Some(Data::Array(a)) => a,
            _ => &[],
        }
    }

    pub fn number(&self, path: &[&str]) -> Option<f64> {
        match self.at(path)? {
            Data::Number(n) => Some(*n).filter(|n| n.is_finite()),
            _ => None,
        }
    }

    pub fn bool(&self, path: &[&str]) -> Option<bool> {
        match self.at(path)? {
            Data::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn text(&self, path: &[&str]) -> Option<&str> {
        match self.at(path)? {
            Data::Text(t) => Some(t),
            _ => None,
        }
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    values: usize,
}

/// Returns `None` when the data is damaged.
pub(super) fn parse(data: &[u8]) -> Option<Data> {
    Parser {
        b: data,
        i: 0,
        values: 0,
    }
    .value(0)
}

impl Parser<'_> {
    fn space(&mut self) {
        while self
            .b
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == 0)
        {
            self.i += 1;
        }
    }

    fn starts(&self, s: &[u8]) -> bool {
        self.b[self.i..].starts_with(s)
    }

    fn word(&mut self) -> &[u8] {
        let start = self.i;
        while self
            .b
            .get(self.i)
            .is_some_and(|c| !c.is_ascii_whitespace() && !b"<>[]()/".contains(c))
        {
            self.i += 1;
        }
        &self.b[start..self.i]
    }

    fn value(&mut self, depth: usize) -> Option<Data> {
        self.values += 1;
        if depth > MAX_DEPTH || self.values > MAX_VALUES {
            return None;
        }
        self.space();
        match *self.b.get(self.i)? {
            b'<' if self.starts(b"<<") => {
                self.i += 2;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if self.starts(b">>") {
                        self.i += 2;
                        return Some(Data::Dict(items));
                    }
                    if *self.b.get(self.i)? != b'/' {
                        return None;
                    }
                    self.i += 1;
                    let key = String::from_utf8_lossy(self.word()).into_owned();
                    items.push((key, self.value(depth + 1)?));
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.space();
                    if *self.b.get(self.i)? == b']' {
                        self.i += 1;
                        return Some(Data::Array(items));
                    }
                    items.push(self.value(depth + 1)?);
                }
            }
            b'(' => self.string(),
            b'/' => {
                self.i += 1;
                Some(Data::Name(
                    String::from_utf8_lossy(self.word()).into_owned(),
                ))
            }
            _ => match self.word() {
                b"true" => Some(Data::Bool(true)),
                b"false" => Some(Data::Bool(false)),
                w => std::str::from_utf8(w).ok()?.parse().ok().map(Data::Number),
            },
        }
    }

    /// A parenthesised string, normally UTF-16 with a byte-order mark.
    fn string(&mut self) -> Option<Data> {
        self.i += 1;
        let mut bytes = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b')' => break,
                b'\\' => {
                    bytes.push(*self.b.get(self.i)?);
                    self.i += 1;
                }
                c => bytes.push(c),
            }
        }
        let text = match bytes.as_slice() {
            [0xFE, 0xFF, rest @ ..] => {
                let units: Vec<u16> = rest
                    .chunks_exact(2)
                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            other => String::from_utf8_lossy(other).into_owned(),
        };
        Some(Data::Text(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_dictionaries_and_utf16_strings() {
        let mut src = b"\n\n<<\n\t/Editor << /Text (\xfe\xff\0O\0\\)\0k) >>\n\t/Sizes [ 1.5 .25 -3 ] /On true\n>>".to_vec();
        src.push(0);
        let d = parse(&src).unwrap();
        assert_eq!(d.text(&["Editor", "Text"]), Some("O)k"));
        assert_eq!(d.array(&["Sizes"]).len(), 3);
        assert_eq!(d.bool(&["On"]), Some(true));
    }
}
