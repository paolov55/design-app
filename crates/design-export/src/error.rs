use std::fmt;
use tandem_i18n::{tr, trf};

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
            Self::Io(e) => f.write_str(&write_problem(e)),
        }
    }
}

/// Why a file could not be written, with what to do about it where that is
/// known. The system's own words say neither.
fn write_problem(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    // Windows reports a file another program holds open with its own code.
    const SHARING_VIOLATION: i32 = 32;
    if cfg!(windows) && e.raw_os_error() == Some(SHARING_VIOLATION) {
        return tr("the file is open in another program. Close it and export again.").into();
    }
    let what = match e.kind() {
        ErrorKind::PermissionDenied => tr(
            "no permission to write here. Close the file if another program has it open, or \
             choose another folder.",
        ),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            tr("the disk is full. Free some space or choose another folder.")
        }
        ErrorKind::ReadOnlyFilesystem => tr("this disk can only be read. Choose another folder."),
        ErrorKind::NotFound => {
            tr("the folder is gone. Was a disk unplugged? Choose another folder.")
        }
        ErrorKind::AlreadyExists | ErrorKind::IsADirectory | ErrorKind::NotADirectory => {
            tr("a file or folder of the same name is in the way. Change the file names.")
        }
        ErrorKind::InvalidFilename => {
            tr("the file name is too long or not allowed. Shorten the file names.")
        }
        _ => return trf!("could not write the file: {error}", error = e),
    };
    what.into()
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn what_stops_a_file_is_said_with_what_to_do() {
        let said = |kind| ExportError::from(Error::from(kind)).to_string();
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::StorageFull,
            ErrorKind::ReadOnlyFilesystem,
            ErrorKind::NotFound,
        ] {
            assert!(!said(kind).contains("could not write"), "{kind:?}");
        }
        assert!(said(ErrorKind::Other).starts_with("could not write the file"));
    }
}
