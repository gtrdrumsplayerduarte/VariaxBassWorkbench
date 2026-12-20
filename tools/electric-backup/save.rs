//! Write the read-only electric Variax backup folder. Never replaces a folder.

use line6_devices::family::variax::{
    PresetMetadata, electric_read::EditableLibrary, procedures::PROGRAM_BYTES,
};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Program words 851..915 hold the two metadata blocks with the preset name.
const METADATA_BYTES: std::ops::Range<usize> = 851 * 3..915 * 3;

pub fn program_name(program: &[u8; PROGRAM_BYTES]) -> Option<String> {
    let raw: [u8; 192] = program[METADATA_BYTES].try_into().ok()?;
    PresetMetadata::from_bytes(raw)
        .ok()
        .map(|metadata| metadata.name.trim().to_owned())
}

pub fn file_name(preset: line6_devices::family::variax::Preset) -> String {
    format!(
        "{:02}-{}-{}.bin",
        preset.bank(),
        preset.bank_name().replace(' ', "_"),
        preset.slot() + 1
    )
}

#[cfg_attr(any(test, feature = "test-support"), allow(dead_code))]
pub fn write_backup(
    root: &Path,
    identity_reply: &[u8],
    library: &EditableLibrary,
) -> Result<PathBuf, String> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let (stamp, when) = line6_devices::backup::utc(seconds);
    let folder = root.join(format!("Variax-500-700-backup-{stamp}"));
    write_into(&folder, &when, identity_reply, library)?;
    Ok(folder)
}

pub fn write_into(
    folder: &Path,
    when: &str,
    identity_reply: &[u8],
    library: &EditableLibrary,
) -> Result<(), String> {
    let io = |what: &str, error: std::io::Error| format!("{what}: {error}");
    if folder.exists() {
        return Err(format!("{} already exists.", folder.display()));
    }
    std::fs::create_dir_all(folder.join("programs")).map_err(|e| io("create folder", e))?;
    let mut sums = String::new();
    let mut index = format!(
        "Variax 500/700 read-only backup (editable programs, {} bytes each, checksum verified)\n\
         Read at {when} UTC\nIdentity reply: {}\nPrograms: {}/60\n",
        PROGRAM_BYTES,
        identity_reply
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" "),
        library.programs.len()
    );
    if let Some(stopped) = &library.stopped {
        let _ = writeln!(index, "Stopped: {stopped}");
    }
    index.push('\n');
    for (preset, program) in &library.programs {
        let name = file_name(*preset);
        let relative = format!("programs/{name}");
        std::fs::write(folder.join(&relative), program.as_slice()).map_err(|e| io(&relative, e))?;
        let _ = writeln!(sums, "{:x}  {relative}", Sha256::digest(program.as_slice()));
        let _ = writeln!(
            index,
            "{} {}\t{}\t{relative}",
            preset.bank_name(),
            preset.slot() + 1,
            program_name(program).unwrap_or_else(|| "?".into())
        );
    }
    std::fs::write(folder.join("index.txt"), &index).map_err(|e| io("index.txt", e))?;
    let _ = writeln!(sums, "{:x}  index.txt", Sha256::digest(index.as_bytes()));
    std::fs::write(folder.join("SHA256SUMS.txt"), sums).map_err(|e| io("SHA256SUMS.txt", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use line6_devices::family::variax::Preset;

    fn library(count: usize, stopped: Option<&str>) -> EditableLibrary {
        EditableLibrary {
            programs: Preset::all()
                .take(count)
                .enumerate()
                .map(|(index, preset)| (preset, Box::new([index as u8; PROGRAM_BYTES])))
                .collect(),
            stopped: stopped.map(str::to_owned),
        }
    }

    fn fresh(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "electric-backup-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn writes_every_program_with_index_and_checksums() {
        let folder = fresh("complete");
        write_into(
            &folder,
            "2026-12-20 21:40:00",
            &[0xf0, 0xf7],
            &library(60, None),
        )
        .unwrap();
        let programs = std::fs::read_dir(folder.join("programs")).unwrap().count();
        assert_eq!(programs, 60);
        let first = std::fs::read(folder.join("programs/00-Custom_1-1.bin")).unwrap();
        assert_eq!(first.len(), PROGRAM_BYTES);
        let index = std::fs::read_to_string(folder.join("index.txt")).unwrap();
        assert!(index.contains("Programs: 60/60"));
        assert!(index.contains("Identity reply: F0 F7"));
        let sums = std::fs::read_to_string(folder.join("SHA256SUMS.txt")).unwrap();
        assert_eq!(sums.lines().count(), 61);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_partial_read_records_why_it_stopped() {
        let folder = fresh("partial");
        write_into(&folder, "t", &[], &library(2, Some("Spank 3: checksum"))).unwrap();
        let index = std::fs::read_to_string(folder.join("index.txt")).unwrap();
        assert!(index.contains("Programs: 2/60"));
        assert!(index.contains("Stopped: Spank 3: checksum"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_existing_folder_is_never_replaced() {
        let folder = fresh("exists");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(write_into(&folder, "t", &[], &library(1, None)).is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
