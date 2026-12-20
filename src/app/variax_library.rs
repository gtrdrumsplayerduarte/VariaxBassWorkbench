//! Verified Variax backup receipts and their local startup preferences.

use line6_devices::backup::{variax_preset_stem, verified_manifest_entries};
use line6_devices::family::variax::{BANKS, Preset};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BackupSource {
    DeviceCheck,
    FullBackup,
    ImportedBackup,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BackupIdentity {
    pub device: String,
    pub firmware: String,
    pub usb_path: String,
    pub product_id: u32,
}

/// Only a completed capture with a verified manifest produces a receipt.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CompletedVariaxBackup {
    #[serde(with = "crate::library_preferences::os_path")]
    pub(crate) folder: PathBuf,
    pub source: BackupSource,
    pub completed_at: SystemTime,
    pub identity: BackupIdentity,
    manifest_verified_files: usize,
}

impl CompletedVariaxBackup {
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn manifest_verified_files(&self) -> usize {
        self.manifest_verified_files
    }

    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    pub(crate) fn verify(
        folder: PathBuf,
        source: BackupSource,
        completed_at: SystemTime,
        identity: BackupIdentity,
    ) -> Result<Self, String> {
        let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
        Ok(Self {
            manifest_verified_files: verify_complete_manifest(&folder, source)?.len(),
            folder,
            source,
            completed_at,
            identity,
        })
    }

    /// Admit an existing complete backup as read-only input. A legacy
    /// capture does not identify the original USB path in its identity reply.
    pub fn import(folder: &Path) -> Result<Self, String> {
        use std::{fs, io::Read};
        let folder = folder.canonicalize().map_err(|error| error.to_string())?;
        let source = BackupSource::ImportedBackup;
        let manifest_verified_files = verify_complete_manifest(&folder, source)?.len();
        let path = folder.join("identity.syx");
        let facts = crate::path_facts(&path).map_err(|error| error.to_string())?;
        if !facts.regular_file || facts.len != 17 {
            return Err("The backup identity.syx must contain one complete Variax reply.".into());
        }
        let mut bytes = Vec::new();
        crate::open_regular_file(&path)
            .and_then(|file| file.take(18).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        let identity = crate::midi::Identity::parse(&bytes)?;
        let product_id = identity.product_id();
        if !matches!(product_id, 0x0007_0000 | 0x0007_0004) || identity.version.is_none() {
            return Err(
                "The backup identity must identify a legacy electric Variax and its firmware."
                    .into(),
            );
        }
        let completed_at = fs::metadata(folder.join("MANIFEST.sha256"))
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("Could not read the backup completion time: {error}"))?;
        Ok(Self {
            folder,
            source,
            completed_at,
            identity: BackupIdentity {
                device: line6_devices::family::variax::member_name(identity.model).into(),
                firmware: identity.version_string(),
                usb_path: String::new(),
                product_id,
            },
            manifest_verified_files,
        })
    }

    pub(crate) fn verified_entries(&self) -> Result<Vec<String>, String> {
        let entries = verify_complete_manifest(&self.folder, self.source)?;
        if entries.len() != self.manifest_verified_files {
            return Err("The Variax backup manifest file count changed.".into());
        }
        Ok(entries)
    }

    pub(crate) fn verify_again(&self) -> bool {
        self.verified_entries().is_ok()
    }
}

fn verify_complete_manifest(folder: &Path, source: BackupSource) -> Result<Vec<String>, String> {
    if folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().ends_with("-INCOMPLETE"))
    {
        return Err("The Variax backup is incomplete.".into());
    }
    let entries = verified_manifest_entries(folder)?;
    let names: BTreeSet<&str> = entries.iter().map(String::as_str).collect();
    for required in ["identity.syx", "original-1.syx", "original-2.syx"]
        .into_iter()
        .map(str::to_owned)
        .chain((0..BANKS.len()).map(|bank| format!("bank-names/{bank:02}.syx")))
        .chain(Preset::all().flat_map(|preset| {
            let stem = variax_preset_stem(preset);
            [format!("{stem}-1.syx"), format!("{stem}-2.syx")]
        }))
    {
        if !names.contains(required.as_str()) {
            return Err(format!("The Variax backup manifest is missing {required}."));
        }
    }
    if names.len() != entries.len() {
        return Err("The Variax backup manifest lists duplicate files.".into());
    }
    let programs = names
        .iter()
        .filter(|name| name.starts_with("programs/") && name.ends_with(".bin"))
        .count();
    if (source == BackupSource::FullBackup
        || source == BackupSource::ImportedBackup && programs != 0)
        && programs != Preset::all().count()
    {
        return Err("The full Variax backup manifest is missing program files.".into());
    }
    Ok(entries)
}

/// Open a complete verified backup as an offline library and retain its provenance.
pub fn open_verified_backup(
    folder: &Path,
) -> Result<(CompletedVariaxBackup, crate::bundle::BackupBundle), String> {
    let receipt = CompletedVariaxBackup::import(folder)?;
    let bundle = crate::bundle::BackupBundle::load(receipt.folder())?;
    Ok((receipt, bundle))
}

#[derive(Debug)]
pub enum BackupResult {
    Variax {
        backup: CompletedVariaxBackup,
        notice: String,
    },
    Podxt {
        backup: crate::podxt_library::CompletedPodxtBackup,
        notice: String,
    },
    WorkbenchHd {
        folder: PathBuf,
        notice: String,
    },
}

pub use crate::library_preferences::{LibraryPreferences, variax_cache};
