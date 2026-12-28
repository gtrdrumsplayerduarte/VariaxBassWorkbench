use super::super::variax_sync::{Request, ResultRow};
use super::*;
use crate::{
    document::{EditorDocument, save_new},
    variax_device_sync::{self as sync, BankTarget, Batch, Target, TaskPlayback},
    variax_library::CompletedVariaxBackup,
};
use line6_devices::family::variax::{
    BANKS, PRESETS_PER_BANK, Preset,
    procedures::{self, Image},
};
use std::{io::Write as _, path::Path};

pub(in crate::cli_device) fn run<B: Backend>(
    request: &Request,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    data_root: Option<&Path>,
) -> Report {
    if let Some(reason) = request.refusal() {
        return Report::failed(CommandError::refused(reason));
    }

    let result = (|| {
        request.action.check_gates()?;
        run_if_unlocked(Gate::DeviceCheckCurrentSettingsRead, || {
            let prepared = Prepared::new(request, data_root, || backend.stopping())?;
            if prepared.targets.is_empty()
                && prepared.banks.is_empty()
                && prepared.playback.is_none()
            {
                return Ok(Report {
                    units: Vec::new(),
                    error: None,
                });
            }
            run_prepared(request, prepared, trace, inventory, backend)
        })
    })();
    result.unwrap_or_else(|detail| Report::failed(admission_error(detail)))
}

pub(super) struct Prepared {
    pub(super) document: EditorDocument,
    pub(super) targets: Vec<Target>,
    pub(super) stores: Option<Vec<Image>>,
    banks: Vec<BankTarget>,
    playback: Option<TaskPlayback>,
    /// The file product of an explicitly supplied Sync baseline.
    pub(super) baseline_product: Option<u32>,
}

fn position(preset: Preset) -> (usize, usize) {
    (usize::from(preset.bank()), usize::from(preset.slot()))
}

impl Prepared {
    pub(super) fn new(
        request: &Request,
        data_root: Option<&Path>,
        stopping: impl Fn() -> bool,
    ) -> Result<Self, String> {
        let mut prepared = Self::read_draft(request)?;
        if !request.action.writes() {
            match std::fs::symlink_metadata(&request.destination) {
                Ok(_) => {
                    return Err("Choose a new output path for the reloaded Variax library.".into());
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
            prepared.prepare_playback(request, data_root)?;
            return Ok(prepared);
        }
        let stopping = || {
            if stopping() {
                Err(Failure::cancelled().detail)
            } else {
                Ok(())
            }
        };
        stopping()?;
        // An explicitly supplied legacy baseline can still filter unchanged Sync rows.
        if !request.destination.as_os_str().is_empty() {
            let backup = CompletedVariaxBackup::import(&request.destination)?;
            let restore_images =
                sync::read_restore_images(&backup, request.slots.iter().copied(), stopping)?;
            let baselines = request
                .slots
                .iter()
                .zip(&restore_images)
                .map(|(&preset, image)| {
                    let (bank, slot) = position(preset);
                    let model = sync::decode_model(image, backup.identity.product_id)?;
                    Ok((bank, slot, model))
                })
                .collect::<Result<Vec<_>, String>>()?;
            prepared.document.accept_guitar_models(&baselines, false)?;
            prepared.baseline_product = Some(backup.identity.product_id);

            prepared.targets.retain(|target| {
                let (bank, slot) = position(target.position);
                request.action != sync::Action::Sync || prepared.document.slot_is_unsent(bank, slot)
            });
        }
        if !prepared.targets.is_empty() || !prepared.banks.is_empty() {
            if prepared.targets.is_empty() {
                prepared.stores = Some(Vec::new());
                prepared.prepare_playback(request, data_root)?;
                return Ok(prepared);
            }
            let preferences = data_root
                .ok_or("Variax stores require a local app data directory.")?
                .join("editor-preferences.txt");
            prepared.stores = Some(sync::prepare_candidates(
                &preferences,
                prepared.targets.iter(),
                stopping,
            )?);
        }
        prepared.prepare_playback(request, data_root)?;
        Ok(prepared)
    }

    fn prepare_playback(
        &mut self,
        request: &Request,
        data_root: Option<&Path>,
    ) -> Result<(), String> {
        if request.playing_model.is_none() && request.playing_slot.is_none() {
            return Ok(());
        }
        if let Some(reason) = TaskPlayback::refusal() {
            return Err(reason.into());
        }
        let preferences = data_root.map(|root| root.join("editor-preferences.txt"));
        let model = request
            .playing_model
            .as_deref()
            .map(EditorDocument::open)
            .transpose()?;
        let playing = match (&model, request.playing_slot) {
            (Some(model), _) => model.selected_preset().ok_or("Select the playing model.")?,
            (None, Some(position)) => {
                let (bank, slot) = (usize::from(position.bank()), usize::from(position.slot()));
                &self.document.banks().expect("fixed library")[bank].presets()[slot]
            }
            _ => return Err("Provide --playing-slot BANK SLOT or --playing-model FILE.".into()),
        };
        self.playback = Some(TaskPlayback::prepare(
            preferences.as_deref(),
            playing,
            request.playing_slot,
            request.playing_slot.is_some() && request.playing_model.is_none(),
        )?);
        Ok(())
    }

    pub(super) fn read_draft(request: &Request) -> Result<Self, String> {
        let document = EditorDocument::open(&request.draft)?;
        let bundle = document
            .bundle()
            .filter(|bundle| bundle.fixed)
            .ok_or("Open a fixed Variax guitar library (.vwb) as the draft.")?;
        let banks = bundle.banks();
        if banks.len() != BANKS.len()
            || banks
                .iter()
                .any(|bank| !bank.fixed || bank.presets().len() != usize::from(PRESETS_PER_BANK))
        {
            return Err("The draft must contain all 12 Variax banks with five slots each.".into());
        }
        let targets = request
            .slots
            .iter()
            .map(|&preset| {
                let (bank, slot) = position(preset);
                Target {
                    position: preset,
                    model: banks[bank].presets()[slot].clone(),
                }
            })
            .collect();
        let selected_banks = request
            .banks
            .iter()
            .map(|&bank| BankTarget {
                bank,
                name: banks[usize::from(bank)].name.clone(),
            })
            .collect();
        Ok(Self {
            document,
            targets,
            banks: selected_banks,
            stores: None,
            playback: None,
            baseline_product: None,
        })
    }
}

pub(super) fn run_prepared<B: Backend>(
    request: &Request,
    mut prepared: Prepared,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
) -> Result<Report, String> {
    let bridges = discover(trace, inventory)?;
    let mut candidates = list(&bridges).units;
    let index = select_units(
        Some(DeviceFamily::VariaxWorkbench),
        request.unit.as_deref(),
        &candidates,
    )?[0];
    let mut row = candidates.swap_remove(index);
    let bridge = crate::cli_device::bridge_for(&bridges, index);
    let stopping = || backend.stopping();
    let mut sync_report = sync::Report::default();
    let result = trace.observe_device(|| {
        let location = bridge.location.as_ref().ok_or_else(|| {
            Failure::refused(
                bridge
                    .detail
                    .as_deref()
                    .unwrap_or("The device route is unavailable."),
            )
        })?;
        let lease = backend.begin()?;
        if stopping() {
            return Err(Failure::cancelled());
        }
        if !location.standalone_variax {
            let bridge_trace = trace.child(Endpoint::Podxt);
            let identity = bridge_trace.observe_device(|| {
                backend.with_status_link(
                    &lease,
                    location,
                    ProductProfile::PodxtLive,
                    &bridge_trace,
                    |link| verify_on(link, ProductProfile::PodxtLive, &stopping),
                )
            })?;
            if let Some(notice) = FirmwareNotice::podxt(&identity) {
                return Err(Failure {
                    state: State::Unverified,
                    detail: format!("Bridge identity is unverified. {}", notice.message()),
                });
            }
        }
        if stopping() {
            return Err(Failure::cancelled());
        }
        backend.with_variax_editor_link(&lease, location, trace, |link| {
            let mut log = trace.clone();
            let mut session = Session::new(link, &request.action, &mut log);
            session.log_packets = false;
            let identified = procedures::identify_reported(&mut session);
            if stopping() {
                return Err(Failure::cancelled());
            }
            let identified = identified.map_err(incomplete)?;
            let mut evidence = Evidence::from_identity(&identified.identity, Family::Variax);
            let check = request.action.check_identity(
                &identified.identity,
                None,
                sync::Rows::of(&prepared.targets, &prepared.banks),
            );
            if check.is_ok() {
                evidence.notice = None;
            }
            publish_identity(&mut row, evidence, None)?;
            check.map_err(|detail| Failure {
                state: State::Unverified,
                detail,
            })?;
            let product_id = sync::electric_product(session.variax_500_identified());
            if prepared
                .baseline_product
                .is_some_and(|baseline| baseline != product_id)
            {
                return Err(Failure::refused(
                    "The supplied Sync baseline was read from another Variax model.",
                ));
            }
            sync_report = sync::sync_with_playback(
                &mut session,
                Batch {
                    models: &prepared.targets,
                    banks: &prepared.banks,
                    stores: prepared.stores.as_deref(),
                },
                prepared.playback.as_ref(),
                stopping,
                |notice| {
                    let _ = writeln!(std::io::stderr().lock(), "{notice}");
                },
            );
            if let Some(error) = sync_report.error.take() {
                let state = if sync_report.store_unknown || sync_report.bank_store_unknown {
                    State::SlotStateUnknown
                } else if stopping() {
                    State::Cancelled
                } else {
                    State::Incomplete
                };
                return Err(Failure {
                    state,
                    detail: error,
                });
            }
            Ok(())
        })
    });

    let writes = request.action.writes();
    let mut slots = ResultRow {
        #[cfg(all(test, feature = "test-support"))]
        electric: None,
        verified: sync_report
            .verified
            .iter()
            .map(|&(bank, slot, _)| (bank as u8, slot as u8))
            .collect(),
        pending: Vec::new(),
        store_unknown: sync_report.store_unknown,
        reloaded_banks: sync_report
            .bank_names
            .iter()
            .map(|(bank, _)| *bank)
            .collect(),
        sent_banks: sync_report.sent_banks.clone(),
        bank_store_unknown: sync_report.bank_store_unknown,
        output: None,
    };
    // Keep verified progress and pending guitar changes even when a later
    // slot or checked release fails. A failed reload keeps the draft file.
    let evidence = prepared
        .document
        .accept_guitar_sync(&sync_report.verified, &sync_report.bank_names, !writes)
        .map_err(incomplete);
    if writes {
        let unknown = sync_report
            .store_unknown
            .then(|| prepared.targets[sync_report.verified.len()].position);
        slots.pending = request
            .slots
            .iter()
            .copied()
            .filter(|&preset| {
                let (bank, slot) = position(preset);
                unknown == Some(preset) || prepared.document.slot_is_unsent(bank, slot)
            })
            .map(|preset| (preset.bank(), preset.slot()))
            .collect();
    }
    let result = result.and(evidence).and_then(|()| {
        if !writes {
            if stopping() {
                return Err(Failure::cancelled());
            }
            save_new(&request.destination, prepared.document.as_bytes()).map_err(incomplete)?;
            slots.output = Some(request.destination.display().to_string());
        }
        Ok(())
    });
    row.variax_sync = Some(slots);
    let error = match result {
        Ok(()) => {
            row.state = State::Verified;
            row.detail = None;
            None
        }
        Err(failure) => {
            row.state = failure.state;
            row.detail = Some(failure.detail);
            Some("Variax library action stopped. See the unit result.".into())
        }
    };
    Ok(Report {
        units: vec![row],
        error,
    })
}
