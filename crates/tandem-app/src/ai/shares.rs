//! What the person has let the AI use beyond the open design. The AI never names
//! files: it can only place pictures chosen here, and export to the folder chosen
//! here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tandem_i18n::{tr, trf};

use tandem_core::Asset;

/// Ids of shared pictures start here, well clear of the ids a design hands out.
const FIRST_PICTURE: u64 = 1 << 40;

#[derive(Default)]
pub struct Shares {
    pictures: Vec<(u64, Arc<Asset>)>,
    added: u64,
    pub export_folder: Option<PathBuf>,
}

impl Shares {
    pub fn add_picture(&mut self, name: &str, data: Vec<u8>) -> Result<u64, String> {
        let asset = Asset::decode(name, data)?;
        let id = FIRST_PICTURE + self.added;
        self.added += 1;
        self.pictures.push((id, Arc::new(asset)));
        Ok(id)
    }

    pub fn remove_picture(&mut self, id: u64) {
        self.pictures.retain(|(p, _)| *p != id);
    }

    pub fn pictures(&self) -> &[(u64, Arc<Asset>)] {
        &self.pictures
    }

    pub fn picture(&self, id: u64) -> Option<&Arc<Asset>> {
        self.pictures.iter().find(|(p, _)| *p == id).map(|(_, a)| a)
    }
}

/// Makes a folder that did not exist inside `parent`, so that nothing is overwritten.
pub fn new_folder(parent: &Path, name: &str) -> Result<PathBuf, String> {
    for n in 1..1000 {
        let folder = match n {
            1 => parent.join(name),
            _ => parent.join(trf!("{name} {n}", name, n)),
        };
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tr("There are too many exports in that folder.").into())
}
