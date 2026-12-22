//! Atomic saves for Rig Check and editor documents.
use std::{
    ffi::OsStr,
    fs::{self, File, Permissions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;

const TEMP_PREFIX: &str = ".variax-workbench-save-";
const TEMP_RANDOM_LEN: usize = 12;

fn parent_folder(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub(crate) fn cleanup_stale_saves(
    directory: &Path,
    started: SystemTime,
    destination: Option<&OsStr>,
) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let is_old = |metadata: &fs::Metadata| {
        metadata.is_file() && metadata.modified().is_ok_and(|modified| modified < started)
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if destination == Some(name.as_os_str()) {
            continue;
        }
        let Some(random) = name
            .to_str()
            .and_then(|name| name.strip_prefix(TEMP_PREFIX))
        else {
            continue;
        };
        if random.len() != TEMP_RANDOM_LEN
            || !random.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            continue;
        }
        let path = entry.path();
        if !path
            .symlink_metadata()
            .is_ok_and(|metadata| is_old(&metadata))
        {
            continue;
        }
        // A concurrently running save holds this lock until publication or
        // cleanup. Recheck age and file type after acquiring it.
        if let Ok(file) = File::options().read(true).write(true).open(&path)
            && file.try_lock().is_ok()
            && file.metadata().is_ok_and(|metadata| is_old(&metadata))
            && path
                .symlink_metadata()
                .is_ok_and(|metadata| is_old(&metadata))
        {
            let _ = fs::remove_file(&path);
        }
    }
}

fn stage_save(
    directory: &Path,
    destination: Option<&OsStr>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<NamedTempFile, String> {
    cleanup_stale_saves(directory, SystemTime::now(), destination);
    #[cfg(test)]
    failure::check(failure::Stage::Create)?;
    let mut temporary = loop {
        let temporary = tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .rand_bytes(TEMP_RANDOM_LEN)
            .tempfile_in(directory)
            .map_err(|error| error.to_string())?;
        match temporary.as_file().try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            Err(error) => return Err(error.to_string()),
        }
        // Cleanup can win the race just after creation and before the lock.
        match temporary.path().symlink_metadata() {
            Ok(_) => break temporary,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.to_string()),
        }
    };
    #[cfg(test)]
    failure::check(failure::Stage::Write)?;
    write(temporary.as_file_mut()).map_err(|error| error.to_string())?;
    #[cfg(test)]
    failure::check(failure::Stage::Sync)?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    #[cfg(test)]
    failure::check(failure::Stage::Cancel)?;
    Ok(temporary)
}

pub fn save_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    save_new_from(path, bytes)
}

pub fn save_new_from(path: &Path, mut source: impl Read) -> Result<(), String> {
    let temporary = stage_save(parent_folder(path), path.file_name(), |file| {
        io::copy(&mut source, file).map(|_| ())
    })?;
    #[cfg(test)]
    failure::check(failure::Stage::Publish)?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| format!("{}: {}", path.display(), error.error))?;
    Ok(())
}

/// Save an editor-selected destination. Replacement needs explicit consent and
/// uses the same protected-location checks as Save on an open document.
pub fn save_editor_copy(path: &Path, bytes: &[u8], replace: bool) -> Result<(), String> {
    use crate::session_log::{Endpoint, Operation, SaveReplacement};

    if !replace {
        return save_new(path, bytes);
    }

    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return save_new(path, bytes),
        Err(error) => return Err(error.to_string()),
    };
    let replacement = match (bytes.get(..4), bytes.get(8..12)) {
        (Some(b"H5EP"), _) | (Some(b"FORM"), Some(b"L6PA" | b"L6AS" | b"L6FS" | b"WB2P")) => {
            crate::shared::file::editor_copy_target(path)
        }
        _ => Err(()),
    };
    let (canonical, original) = replacement.map_err(|()| {
        Operation::begin(Endpoint::Workbench).save_replacement(SaveReplacement::Refused);
        "Cannot replace this file. Choose a new filename, or select an eligible model or preset outside protected folders.".to_owned()
    })?;
    replace_checked(&canonical, &original, bytes, metadata.permissions())?;
    Operation::begin(Endpoint::Workbench).save_replacement(SaveReplacement::Replaced);
    Ok(())
}

pub(crate) fn replace_owned(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = stage_save(parent_folder(path), path.file_name(), |file| {
        file.write_all(bytes)
    })?;
    publish_replacement(temporary, path)
}

fn publish_replacement(temporary: NamedTempFile, path: &Path) -> Result<(), String> {
    #[cfg(test)]
    failure::check(failure::Stage::Publish)?;
    temporary
        .persist(path)
        .map_err(|error| format!("{}: {}", path.display(), error.error))?;
    Ok(())
}

/// Save the original selection as individual copies. A competing save claims
/// its chosen name atomically and the next numbered name remains available.
pub(crate) fn save_named_copies<'a>(
    directory: &Path,
    extension: &str,
    entries: impl IntoIterator<Item = (&'a str, &'a [u8])>,
) -> Result<Vec<PathBuf>, String> {
    entries
        .into_iter()
        .map(|(name, bytes)| {
            let stem: String = name
                .chars()
                .map(|ch| {
                    if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
                        '_'
                    } else {
                        ch
                    }
                })
                .collect();
            let stem = stem.trim_matches([' ', '.']);
            let stem = if stem.is_empty() { "(unnamed)" } else { stem };

            let mut temporary = stage_save(directory, None, |file| file.write_all(bytes))?;
            #[cfg(test)]
            failure::check(failure::Stage::Publish)?;
            for index in 0.. {
                let file = if index == 0 {
                    format!("{stem}.{extension}")
                } else {
                    format!("{stem} ({index}).{extension}")
                };
                let path = directory.join(file);
                match temporary.persist_noclobber(&path) {
                    Ok(_) => return Ok(path),
                    Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                        temporary = error.file;
                    }
                    Err(error) => return Err(format!("{}: {}", path.display(), error.error)),
                }
            }
            unreachable!("unbounded sequence")
        })
        .collect()
}

/// Replace a regular editor source after verifying the current bytes.
pub(crate) fn save_open(path: &Path, saved: &[u8], bytes: &[u8]) -> Result<(), String> {
    let canonical = crate::shared::file::editor_save_target(path)?;
    let metadata = fs::metadata(&canonical).map_err(|error| error.to_string())?;
    replace_checked(&canonical, saved, bytes, metadata.permissions())
}

pub(crate) fn replace_checked(
    path: &Path,
    saved: &[u8],
    bytes: &[u8],
    permissions: Permissions,
) -> Result<(), String> {
    let temporary = stage_save(parent_folder(path), path.file_name(), |file| {
        file.write_all(bytes)?;
        file.set_permissions(permissions)
    })?;

    // Compare just before publishing so an external edit is normally caught.
    let mut current = Vec::new();
    File::open(path)
        .and_then(|file| file.take(saved.len() as u64 + 1).read_to_end(&mut current))
        .map_err(|error| error.to_string())?;
    if current != saved {
        return Err("The original changed on disk. Use Save As to keep your edits.".into());
    }
    publish_replacement(temporary, path)
}

#[cfg(test)]
pub(crate) mod failure;
#[cfg(test)]
mod tests;
