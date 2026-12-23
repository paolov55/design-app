/// Why a file could not be imported at all. Problems that only affect part of
/// a file are reported as [`crate::Warning`]s instead.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("unsupported file format")]
    UnsupportedFormat,
    #[error("the file is damaged or not valid: {0}")]
    Malformed(String),
    #[error("the file is too large to import: {0}")]
    TooLarge(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("could not read the file: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ImportError>;
