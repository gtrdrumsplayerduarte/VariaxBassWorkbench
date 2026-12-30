use super::{
    Action, Batch, Report, Target, bank_name_store_refusal, electric_model_from_metadata,
    electric_product,
};
use crate::{
    hardware_gates::{Gate, is_locked, run_if_unlocked},
    preset::PresetFile,
    variax_library::CompletedVariaxBackup,
    variax_live_buffer::{
        PreparedSend, Rendering, editor_math_profile_allowed, prepare_send, render,
    },
};
use line6_devices::{
    family::variax::{
        Preset,
        editor_library::Playback,
        procedures::{self, Image},
        write::{self, Program},
    },
    gate::{GatePolicy, Operation},
    session::{Link, Session},
};
use std::{cell::Cell, io::Read, path::Path};

impl Action {
    pub fn check_gates(self) -> Result<(), String> {
        for gate in [
            Gate::OsDiscovery,
            Gate::IdentityRequest,
            Gate::CurrentSettingsRead,
            Gate::FullBackupRead,
        ] {
            run_if_unlocked(gate, || Ok(()))?;
        }
        if self.writes() {
            run_if_unlocked(Gate::StoreRestore, || Ok(()))?;
        }
        Ok(())
    }
}

impl GatePolicy for Action {
    fn allows(&self, operation: Operation) -> bool {
        let gate = match operation {
            Operation::VariaxIdentity => Gate::IdentityRequest,
            Operation::VariaxRead => Gate::CurrentSettingsRead,
            Operation::VariaxPresetSwitch | Operation::VariaxBankNameRead => Gate::FullBackupRead,
            Operation::VariaxStoreRestore if self.writes() => Gate::StoreRestore,
            Operation::VariaxEditBufferWrite if !SYNC_PLAYBACK_LOCKED => Gate::EditBufferWrite,
            _ => return false,
        };
        !is_locked(gate)
    }
}

pub fn decode_model(image: &Image, product_id: u32) -> Result<PresetFile, String> {
    let metadata = crate::PresetMetadata::from_bytes(
        image[procedures::METADATA]
            .try_into()
            .expect("bounded metadata"),
    )?;
    PresetFile::from_metadata(&metadata, product_id, 0x0310_0000)
}

// Switch path: Variax post-task playback after Write or Sync
// SyncDeviceTask.DoTask reselects a positioned patch after a stopped write.
// OnPostDeviceTask runs only after a completed task.
const SYNC_PLAYBACK_LOCKED: bool = false;

pub struct TaskPlayback {
    position: Option<Preset>,
    synchronized: bool,
    working: Option<PreparedSend>,
}

impl TaskPlayback {
    pub fn enabled() -> bool {
        !SYNC_PLAYBACK_LOCKED
    }

    pub fn refusal() -> Option<&'static str> {
        SYNC_PLAYBACK_LOCKED.then_some("Sync playback is disabled in this build.")
    }

    pub fn prepare(
        preferences: Option<&Path>,
        model: &PresetFile,
        position: Option<Preset>,
        synchronized: bool,
    ) -> Result<Self, String> {
        if let Some(reason) = Self::refusal() {
            return Err(reason.into());
        }
        run_if_unlocked(Gate::EditBufferWrite, || Ok(()))?;
        let synchronized = position.is_some() && synchronized;
        let working = if synchronized {
            None
        } else {
            Some(prepare_send(preferences, model, None)?)
        };
        Ok(Self {
            position,
            synchronized,
            working,
        })
    }

    fn send<L: Link>(
        &self,
        session: &mut Session<L>,
        writing: bool,
        stopped: bool,
        current_processed: bool,
    ) -> Result<(), String> {
        let reselect = writing && self.position.is_some();
        if stopped && !reselect {
            return Ok(());
        }
        let program = self
            .working
            .as_ref()
            .map(PreparedSend::program)
            .transpose()?;
        let playback = if self.synchronized || current_processed {
            Playback::Stored(self.position.expect("synchronized position"))
        } else {
            Playback::Working(program.as_ref().expect("prepared working buffer"))
        };
        if reselect {
            // SyncDeviceTask reselects the current device entry before
            // DeviceTask invokes OnPostDeviceTask.
            let _ = playback.send(session);
        }
        if stopped {
            Ok(())
        } else {
            playback.send(session)
        }
    }
}

pub fn sync_on<L: Link>(
    session: &mut Session<L>,
    targets: &[Target],
    stores: Option<&[Image]>,
    stopping: impl Fn() -> bool,
    notice: impl FnMut(String),
) -> Report {
    sync_with_playback(
        session,
        Batch {
            models: targets,
            banks: &[],
            stores,
        },
        None,
        stopping,
        notice,
    )
}

pub fn sync_with_playback<L: Link>(
    session: &mut Session<L>,
    batch: Batch<'_>,
    playback: Option<&TaskPlayback>,
    stopping: impl Fn() -> bool,
    notice: impl FnMut(String),
) -> Report {
    sync_batch(session, batch, playback, false, stopping, notice)
}

/// Process a library batch on the editor's already enabled connection.
pub fn sync_connected<L: Link>(
    session: &mut Session<L>,
    batch: Batch<'_>,
    playback: Option<&TaskPlayback>,
    stopping: impl Fn() -> bool,
    notice: impl FnMut(String),
) -> Report {
    sync_batch(session, batch, playback, true, stopping, notice)
}

fn sync_batch<L: Link>(
    session: &mut Session<L>,
    batch: Batch<'_>,
    playback: Option<&TaskPlayback>,
    connected: bool,
    stopping: impl Fn() -> bool,
    mut notice: impl FnMut(String),
) -> Report {
    let mut report = Report::default();
    let Batch {
        models: targets,
        banks,
        stores,
    } = batch;
    if stores.is_some()
        && !banks.is_empty()
        && let Some(reason) = bank_name_store_refusal()
    {
        report.error = Some(reason.into());
        return report;
    }
    if targets.is_empty() && banks.is_empty() {
        if let Some(playback) = playback {
            let stopped = stopping();
            let play =
                |session: &mut Session<L>| playback.send(session, stores.is_some(), stopped, false);
            report.error = if connected {
                play(session)
            } else {
                write::editor_playback_session(session, play)
            }
            .err();
        }
        return report;
    }
    if banks.iter().any(|bank| Preset::new(bank.bank, 0).is_none()) {
        report.error = Some("Invalid Variax bank.".into());
        return report;
    }
    if stores.is_some_and(|stores| stores.len() != targets.len()) {
        report.error = Some("Incomplete Variax store preparation.".into());
        return report;
    }
    let patch_block = if connected {
        write::editor_patch_block_connected
    } else {
        write::editor_patch_block
    };
    let product_id = electric_product(session.variax_500_identified());
    let stopped = Cell::new(false);
    let current_processed = Cell::new(false);
    let result = patch_block(
        session,
        stores.is_some(),
        |session: &mut Session<L>| {
            let mut models: Vec<_> = targets.iter().enumerate().collect();
            models.sort_by_key(|(_, target)| target.position.slot());
            for bank in 0..line6_devices::family::variax::BANKS.len() as u8 {
                for target in banks.iter().filter(|target| target.bank == bank) {
                    if stopping() {
                        stopped.set(true);
                        return Ok(());
                    }
                    let label = format!("bank {} name", bank + 1);
                    if stores.is_some() {
                        notice(format!("Storing {label}…"));
                        write::store_editor_bank_name(session, bank, &target.name).map_err(
                            |error| {
                                report.bank_store_unknown = true;
                                format!("{label}: {error}. Bank-name storage outcome is unknown.")
                            },
                        )?;
                        // An upload after the name needs a guitar that is
                        // listening again. Names alone keep the original sends.
                        if session.variax_500_identified()
                            && targets.iter().any(|target| target.position.bank() >= bank)
                        {
                            write::confirm_editor_bank_name(session, &target.name).map_err(
                                |error| {
                                    report.bank_store_unknown = true;
                                    format!("{label}: {error}. No later item was stored.")
                                },
                            )?;
                        }
                        report.sent_banks.push(bank);
                    } else {
                        notice(format!("Reading saved {label}…"));
                        let name = write::read_editor_bank_name(session, bank)
                            .map_err(|error| format!("{label}: {error}"))?;
                        report.bank_names.push((usize::from(bank), name));
                    }
                }
                for (index, target) in models
                    .iter()
                    .copied()
                    .filter(|(_, target)| target.position.bank() == bank)
                {
                    if stopping() {
                        stopped.set(true);
                        return Ok(());
                    }
                    let slot = target.position.slot() + 1;
                    let label = format!("{} {slot}", target.position.bank_name());
                    let (model, metadata) = if let Some(candidate) =
                        stores.map(|images| &images[index])
                    {
                        let program = Program::new(target.model.name(), candidate)?;
                        notice(format!("Storing {label}…"));
                        write::store_editor_patch_with_cancellable_ack(
                            session,
                            target.position,
                            &program,
                            &stopping,
                        )
                        .map_err(|error| {
                            report.store_unknown =
                                !matches!(error, procedures::VerifiedStoreError::BeforeCommit(_));
                            if report.store_unknown {
                                format!(
                                    "{label}: {error} {}",
                                    procedures::spare_warning(target.position)
                                )
                            } else {
                                format!("{label}: {error}")
                            }
                        })?;
                        let raw: [u8; 192] = candidate[procedures::METADATA]
                            .try_into()
                            .expect("metadata window");
                        let metadata =
                            line6_devices::family::variax::PresetMetadata::from_bytes(raw)
                                .map_err(|error| format!("{label}: {error}"))?;
                        (target.model.clone(), metadata)
                    } else {
                        notice(format!("Reading saved {label}…"));
                        let metadata =
                            procedures::read_editor_patch(session, Some(target.position), || false)
                                .map_err(|error| format!("{label}: {error}"))?;
                        let model = electric_model_from_metadata(metadata.clone(), product_id)
                            .map_err(|error| format!("{label}: {error}"))?;
                        (model, metadata)
                    };
                    report.metadata.push((target.position, metadata));
                    if playback.is_some_and(|playback| playback.position == Some(target.position)) {
                        current_processed.set(true);
                    }
                    report.verified.push((
                        usize::from(target.position.bank()),
                        usize::from(slot - 1),
                        model,
                    ));
                }
            }
            Ok(())
        },
        |session: &mut Session<L>| {
            if let Some(playback) = playback {
                playback.send(
                    session,
                    stores.is_some(),
                    stopped.get() || stopping(),
                    current_processed.get(),
                )?;
            }
            Ok(())
        },
    );
    report.error = result.err().or_else(|| {
        (stopped.get() || stopping()).then(|| "Cancelled remaining guitar library work.".into())
    });
    report
}

pub fn prepare_editor_stores(
    action: Action,
    preferences: Option<&Path>,
    batch: &Batch<'_>,
    check_cancel: impl Fn() -> Result<(), String>,
) -> Result<Option<Vec<Image>>, String> {
    if action.writes()
        && !batch.banks.is_empty()
        && let Some(reason) = bank_name_store_refusal()
    {
        return Err(reason.into());
    }
    if let Some(reason) = action.refusal() {
        return Err(reason.into());
    }
    prepare_stores(action, preferences, batch.models, check_cancel)
}

pub fn prepare_stores(
    action: Action,
    preferences: Option<&Path>,
    targets: &[Target],
    check_cancel: impl Fn() -> Result<(), String>,
) -> Result<Option<Vec<Image>>, String> {
    if !action.writes() {
        return Ok(None);
    }
    if targets.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let preferences = preferences.ok_or("Variax stores require a local app data directory.")?;
    prepare_candidates(preferences, targets.iter(), check_cancel).map(Some)
}

pub fn prepare_candidates<'a>(
    preferences: &Path,
    targets: impl Iterator<Item = &'a Target>,
    check_cancel: impl Fn() -> Result<(), String>,
) -> Result<Vec<Image>, String> {
    if !editor_math_profile_allowed() {
        return Err("Variax writes require pinned-glibc-corpus-v1 or host-std-v1.".into());
    }
    let source = Rendering::load(preferences)?;
    targets
        .map(|target| {
            check_cancel()?;
            let candidate = render(&target.model, &source.models, false)?;
            source.verify(&candidate)?;
            Program::new(target.model.name(), &candidate)?;
            Ok(candidate)
        })
        .collect()
}

pub fn read_restore_images(
    backup: &CompletedVariaxBackup,
    positions: impl Iterator<Item = Preset>,
    check_cancel: impl Fn() -> Result<(), String>,
) -> Result<Vec<Image>, String> {
    if !matches!(backup.identity.product_id, 0x0007_0000 | 0x0007_0004)
        || backup.identity.firmware != "3.10"
    {
        return Err(
            "The supplied Sync baseline must identify the supported Variax on firmware 3.10."
                .into(),
        );
    }
    let entries = line6_devices::backup::verified_manifest_entries(backup.folder())?;
    positions
        .map(|p| {
            check_cancel()?;
            let index = (p.bank() + 1) * 5 - 1 - p.slot();
            let name = format!(
                "programs/{index:02}-{}-{}.bin",
                p.bank_name().replace(' ', "_"),
                p.slot() + 1
            );
            if !entries.contains(&name) {
                return Err(format!(
                    "The verified backup must include the byte-level restore image {name}."
                ));
            }
            let path = backup.folder().join(name);
            let mut bytes = Vec::new();
            crate::open_regular_file(&path)
                .and_then(|file| {
                    file.take((procedures::PROGRAM_BYTES + 1) as u64)
                        .read_to_end(&mut bytes)
                })
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Image::try_from(bytes)
                .map_err(|_| format!("{} has an invalid program length.", path.display()))
        })
        .collect()
}

#[cfg(test)]
#[test]
fn candidate_render_admits_only_pinned_and_host_math() {
    let scratch = tempfile::tempdir().unwrap();
    let preferences = scratch.path().join("preferences");
    let target = Target {
        position: Preset::new(0, 0).unwrap(),
        model: PresetFile::default_legacy_model().unwrap(),
    };
    let images = prepare_candidates(&preferences, std::iter::once(&target), || Ok(()));
    match crate::math::PROFILE {
        "pinned-glibc-corpus-v1" | "host-std-v1" => {
            let models = crate::host::ModelLibrary::built_in().unwrap();
            assert_eq!(
                images.unwrap(),
                [render(&target.model, models, false).unwrap()]
            );
        }
        "software-wide-v1/libm-0.2.16" => assert_eq!(
            images.unwrap_err(),
            "Variax writes require pinned-glibc-corpus-v1 or host-std-v1."
        ),
        profile => panic!("update candidate admission coverage for {profile}"),
    }
}

#[cfg(test)]
#[test]
fn sync_playback_admits_stored_position_without_rendering() {
    let model = PresetFile::default_legacy_model().unwrap();
    assert!(TaskPlayback::prepare(None, &model, Preset::new(0, 0), true).is_ok());
    assert!(TaskPlayback::enabled());
    assert!(Action::Sync.allows(Operation::VariaxEditBufferWrite));
}
