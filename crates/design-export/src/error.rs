use std::fmt;
use tandem_i18n::trf;

#[derive(Debug)]
pub enum ExportError {
    /// The request itself can't be carried out (bad pattern, bad size, missing data).
    Invalid(String),
    /// The pixel renderer supplied by the caller failed.
    Render(String),
    /// An encoder failed.
    Encode(String),
    /// Reading or writing a file failed.
    Io(std::io::Error),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(m) => f.write_str(m),
            Self::Render(m) => {
                f.write_str(&trf!("could not draw the artboard: {error}", error = m))
            }
            Self::Encode(m) => f.write_str(&trf!("could not encode the file: {error}", error = m)),
            Self::Io(e) => f.write_str(&trf!("could not write the file: {error}", error = e)),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
