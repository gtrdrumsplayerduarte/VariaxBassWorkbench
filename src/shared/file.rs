#![forbid(unsafe_code)]
//! Common regular-file and bounded input helpers.
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::{ffi::OsStr, fs};
#[cfg(test)]
use {std::cell::Cell, std::rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToneError {
    Format { detail: String },
    WrongTarget { device_id: u32 },
}

/// Facts from [`std::fs::metadata`]. That call does not open the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathFacts {
    pub regular_file: bool,
    pub len: u64,
}

pub fn path_facts(path: &Path) -> std::io::Result<PathFacts> {
    let meta = std::fs::metadata(path)?;
    Ok(PathFacts {
        regular_file: meta.is_file(),
        len: meta.len(),
    })
}

/// Opens an input only when the opened handle itself names a regular file.
/// Callers also check the path facts first so non-file paths are not opened.
pub fn open_regular_file(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "input must be a regular file",
        ));
    }
    Ok(file)
}

pub fn open_candidate(path: &Path, ceiling: u64) -> Result<Vec<u8>, String> {
    let facts = path_facts(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !facts.regular_file {
        return Err("Choose a regular preset, bank, or collection file.".into());
    }
    if facts.len > ceiling {
        return Err("File exceeds the offline open size limit.".into());
    }
    let mut file = open_regular_file(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .take(ceiling.saturating_add(1));
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > ceiling {
        return Err("File exceeds the offline open size limit.".into());
    }
    Ok(bytes)
}

pub(crate) fn read_bounded_file<R: Read>(
    mut reader: R,
    ceiling: u64,
    too_large: &str,
) -> Result<Vec<u8>, ToneError> {
    let capacity = usize::try_from(
        ceiling
            .checked_add(1)
            .ok_or_else(|| ToneError::format("offline file-size ceiling overflow"))?,
    )
    .map_err(|_| ToneError::format("offline file-size ceiling is not addressable"))?;
    let mut bytes = Vec::with_capacity(capacity);
    let mut buffer = [0u8; 8192];
    loop {
        let remaining = capacity - bytes.len();
        if remaining == 0 {
            break;
        }
        let read_len = buffer.len().min(remaining);
        let count = reader
            .read(&mut buffer[..read_len])
            .map_err(|error| ToneError::format(error.to_string()))?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
    if bytes.len() as u64 > ceiling {
        return Err(ToneError::format(too_large));
    }
    Ok(bytes)
}

pub(crate) const PROTECTED_EDITOR_SAVE: &str = "Save can only replace an opened or created Workbench file outside backups, logs, captures, vendor archives and firmware. Use Save As.";

pub(crate) fn editor_save_target(path: &Path) -> Result<PathBuf, String> {
    let protected = PROTECTED_EDITOR_SAVE;
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err(protected.into());
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if [path, canonical.as_path()].into_iter().any(|location| {
        location.ancestors().skip(1).any(|directory| {
            directory.join("MANIFEST.sha256").exists()
                || directory.file_name().is_some_and(|name| {
                    matches!(
                        name.to_ascii_lowercase().to_str(),
                        Some(
                            "backup"
                                | "backups"
                                | "log"
                                | "logs"
                                | "capture"
                                | "captures"
                                | "vendor"
                                | "extracted"
                                | "installers"
                                | "firmware"
                        )
                    )
                })
        })
    }) {
        return Err(protected.into());
    }
    Ok(canonical)
}

/// Confirm both the destination's name and its independently parsed contents.
pub(crate) fn editor_copy_target(path: &Path) -> Result<(PathBuf, Vec<u8>), ()> {
    use crate::{document::EditorDocument, pod_preset, workbench_hd_preview::FileKind};

    let canonical = editor_save_target(path).map_err(|_| ())?;
    let extension = canonical.extension().map(OsStr::to_ascii_lowercase);
    let extension = extension.as_deref();
    let supported_extension = extension.is_none()
        || extension.and_then(OsStr::to_str).is_some_and(|extension| {
            matches!(
                extension,
                "vwm"
                    | "vwb"
                    | "l6c"
                    | "l6b"
                    | "l6e"
                    | "l6t"
                    | "tone"
                    | "l6a"
                    | "l6s"
                    | "5xe"
                    | "5xs"
                    | "5xb"
                    | "h5p"
                    | "whd"
                    | "bnk"
                    | "bun"
            )
        });
    let stem = canonical
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let backup_name = stem == "podxt live backup"
        || stem == "variax backup"
        || stem.starts_with("variax backup ")
        || extension == Some(OsStr::new("bun")) && stem.contains(" backup ");
    if !supported_extension || backup_name {
        return Err(());
    }

    let bytes = open_candidate(&canonical, crate::document::FILE_BYTES_CEILING).map_err(|_| ())?;
    let valid = match (bytes.get(..4), bytes.get(8..12)) {
        (Some(b"H5EP" | b"H5ES" | b"H5EB"), _) => {
            pod_preset::HdEditFile::parse(bytes.clone()).is_ok()
        }
        (Some(b"FORM"), Some(b"WB2P" | b"WB2K" | b"WB2B")) => {
            FileKind::identify(&bytes).is_some_and(|kind| kind.read_names(&bytes).is_ok())
        }
        (Some(b"FORM"), Some(b"L6BA" | b"L6CO")) => {
            EditorDocument::from_file_bytes(bytes.clone(), &canonical).is_ok()
                || pod_preset::PodBundleLibrary::parse(bytes.clone()).is_ok()
        }
        (Some(b"FORM"), Some(b"L6PA" | b"L6AS" | b"L6FS")) => {
            EditorDocument::from_file_bytes(bytes.clone(), &canonical).is_ok()
                || pod_preset::PodTone::import_editor_tone(bytes.clone()).is_ok()
        }
        _ => false,
    };
    valid.then_some((canonical, bytes)).ok_or(())
}

pub(crate) fn replace_editor_file(path: &Path, saved: &[u8], edited: &[u8]) -> Result<(), String> {
    let permissions = fs::metadata(path).map_err(|e| e.to_string())?.permissions();
    super::document::replace_checked(path, saved, edited, permissions)
}

#[cfg(test)]
pub(crate) struct ContinuousReader(pub(crate) Rc<Cell<usize>>);

#[cfg(test)]
impl Read for ContinuousReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        buffer.fill(0x5a);
        self.0.set(self.0.get() + buffer.len());
        Ok(buffer.len())
    }
}
