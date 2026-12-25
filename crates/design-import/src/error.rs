use tandem_i18n::{tr, trf};

/// Why a file could not be imported at all. Problems that only affect part of
/// a file are reported as [`crate::Warning`]s instead.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{}", tr("unsupported file format"))]
    UnsupportedFormat,
    #[error("{}", trf!("the file is damaged or not valid: {detail}", detail = .0))]
    Malformed(String),
    #[error("{}", trf!("the file is too large to import: {detail}", detail = .0))]
    TooLarge(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("{}", trf!("could not read the file: {error}", error = .0))]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, ImportError>;
