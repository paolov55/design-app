//! Photoshop's "action descriptor" serialization, used by text, shape,
//! effect and artboard data.

use super::reader::Reader;
use crate::error::{ImportError, Result};
use tandem_i18n::{noop, tr};

const MAX_DEPTH: usize = 32;
/// Total values read from one descriptor.
const MAX_VALUES: usize = 100_000;

#[derive(Debug)]
pub(super) enum Value {
    Object(Descriptor),
    List(Vec<Value>),
    Number(f64),
    /// A number with a unit such as `#Pxl`, `#Pnt` or `#Prc`.
    Unit([u8; 4], f64),
    Text(String),
    Enum(String),
    Bool(bool),
    Data(Vec<u8>),
    Other,
}

#[derive(Debug, Default)]
pub(super) struct Descriptor {
    pub items: Vec<(String, Value)>,
}

impl Descriptor {
    /// Keys are compared without the padding spaces of four-letter codes.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.items
            .iter()
            .find(|(k, _)| k.trim_end() == key)
            .map(|(_, v)| v)
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            Value::Number(n) | Value::Unit(_, n) => Some(*n).filter(|n| n.is_finite()),
            _ => None,
        }
    }

    pub fn object(&self, key: &str) -> Option<&Descriptor> {
        match self.get(key)? {
            Value::Object(d) => Some(d),
            _ => None,
        }
    }

    pub fn list(&self, key: &str) -> &[Value] {
        match self.get(key) {
            Some(Value::List(l)) => l,
            _ => &[],
        }
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn enumeration(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Enum(e) => Some(e.trim_end()),
            _ => None,
        }
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn data(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            Value::Data(d) => Some(d),
            _ => None,
        }
    }
}

/// Reads a descriptor, leaving `r` just after it.
pub(super) fn read(r: &mut Reader<'_>) -> Result<Descriptor> {
    Parser { r, values: 0 }.descriptor(0)
}

/// Reads the version number that precedes most descriptors, then one.
pub(super) fn read_versioned(r: &mut Reader<'_>) -> Result<Descriptor> {
    let version = r.u32()?;
    if version != 16 {
        return Err(bad(noop("unknown descriptor version")));
    }
    read(r)
}

fn bad(what: &str) -> ImportError {
    ImportError::Malformed(tr(what).into())
}

struct Parser<'r, 'a> {
    r: &'r mut Reader<'a>,
    values: usize,
}

impl Parser<'_, '_> {
    /// An identifier: a length-prefixed string, or four bytes when the length
    /// is zero.
    fn id(&mut self) -> Result<String> {
        let len = self.r.u32()? as usize;
        let bytes = self.r.bytes(if len == 0 { 4 } else { len })?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn count(&mut self) -> Result<usize> {
        let n = self.r.u32()? as usize;
        self.values = self.values.saturating_add(n);
        if self.values > MAX_VALUES {
            return Err(bad(noop("descriptor too large")));
        }
        Ok(n)
    }

    fn descriptor(&mut self, depth: usize) -> Result<Descriptor> {
        self.r.unicode()?;
        self.id()?; // Class.
        let n = self.count()?;
        let mut items = Vec::new();
        for _ in 0..n {
            let key = self.id()?;
            let value = self.value(depth + 1)?;
            items.push((key, value));
        }
        Ok(Descriptor { items })
    }

    fn value(&mut self, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(bad(noop("descriptor nested too deeply")));
        }
        let kind: [u8; 4] = self.r.array()?;
        Ok(match &kind {
            b"Objc" | b"GlbO" => Value::Object(self.descriptor(depth)?),
            b"VlLs" => {
                let n = self.count()?;
                let mut list = Vec::new();
                for _ in 0..n {
                    list.push(self.value(depth + 1)?);
                }
                Value::List(list)
            }
            b"doub" => Value::Number(self.r.f64()?),
            b"UntF" => {
                let unit = self.r.array()?;
                Value::Unit(unit, self.r.f64()?)
            }
            b"TEXT" => Value::Text(self.r.unicode()?),
            b"enum" => {
                self.id()?;
                Value::Enum(self.id()?)
            }
            b"long" => Value::Number(f64::from(self.r.i32()?)),
            b"comp" => Value::Number(self.r.u64()? as i64 as f64),
            b"bool" => Value::Bool(self.r.u8()? != 0),
            b"tdta" | b"alis" | b"Pth " => {
                let len = self.r.u32()? as usize;
                Value::Data(self.r.bytes(len)?.to_vec())
            }
            b"type" | b"GlbC" => {
                self.r.unicode()?;
                self.id()?;
                Value::Other
            }
            b"UnFl" => {
                self.r.skip(4)?;
                let n = self.count()?;
                self.r
                    .skip(n.checked_mul(8).ok_or_else(|| bad(noop("descriptor")))?)?;
                Value::Other
            }
            b"ObAr" => {
                // Object array: a descriptor whose values are number columns.
                self.r.skip(4)?;
                self.descriptor(depth)?;
                Value::Other
            }
            b"obj " => {
                let n = self.count()?;
                for _ in 0..n {
                    let form: [u8; 4] = self.r.array()?;
                    match &form {
                        b"prop" => {
                            self.r.unicode()?;
                            self.id()?;
                            self.id()?;
                        }
                        b"Clss" => {
                            self.r.unicode()?;
                            self.id()?;
                        }
                        b"Enmr" => {
                            self.r.unicode()?;
                            self.id()?;
                            self.id()?;
                            self.id()?;
                        }
                        b"rele" => {
                            self.r.unicode()?;
                            self.id()?;
                            self.r.skip(4)?;
                        }
                        b"Idnt" | b"indx" => self.r.skip(4)?,
                        b"name" => {
                            self.r.unicode()?;
                            self.id()?;
                            self.r.unicode()?;
                        }
                        _ => return Err(bad(noop("unknown reference in descriptor"))),
                    }
                }
                Value::Other
            }
            _ => return Err(bad(noop("unknown value in descriptor"))),
        })
    }
}
