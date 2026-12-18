use std::fs::{File, Metadata, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFile {
    pub path: PathBuf,
    pub size_bytes: u64,
    dev: u64,
    ino: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl ImageFile {
    pub fn file_name_label(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub fn from_handle(path: &Path, file: &File) -> Result<Self, String> {
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        Self::from_metadata(path, metadata)
    }

    fn from_metadata(path: &Path, metadata: Metadata) -> Result<Self, String> {
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("Choose a non-empty, regular image file.".into());
        }
        Ok(Self {
            path: path.to_owned(),
            size_bytes: metadata.len(),
            dev: metadata.dev(),
            ino: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    pub fn stamp(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}:{}:{}",
            self.dev,
            self.ino,
            self.size_bytes,
            self.modified.0,
            self.modified.1,
            self.changed.0,
            self.changed.1
        )
    }

    pub fn open_checked(&self) -> Result<File, String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&self.path)
            .map_err(|e| format!("Cannot open the image: {e}"))?;
        self.check(&file)?;
        Ok(file)
    }

    pub fn check(&self, file: &File) -> Result<(), String> {
        if &Self::from_handle(&self.path, file)? != self {
            return Err("Image changed. Select it again before flashing.".into());
        }
        Ok(())
    }
}

pub fn inspect_image(path: impl AsRef<Path>) -> Result<ImageFile, String> {
    let path = path.as_ref();
    let metadata = path
        .metadata()
        .map_err(|e| format!("Cannot inspect image: {e}"))?;
    ImageFile::from_metadata(path, metadata)
}
