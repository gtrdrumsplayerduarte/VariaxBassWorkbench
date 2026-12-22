pub(super) mod podxt_edit;
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) mod podxt_live;
pub(super) mod podxt_session;

use super::*;

#[cfg(feature = "usb")]
pub(super) mod downloads;
pub(super) mod locker;
mod podxt_diagnostic;
mod podxt_review;
mod recall;
mod store;
pub(super) mod stream;
#[cfg(any(test, target_os = "linux"))]
pub(super) mod string_volume;
#[cfg(feature = "usb")]
pub(super) mod try_tone;
#[cfg(any(test, target_os = "linux"))]
pub(super) mod variax_live;
#[cfg(any(test, target_os = "linux"))]
pub(super) mod variax_sync;
use crate::{
    cli_actions::{Unit, UnitSelectionError, resolve_unit},
    firmware_notice::FirmwareNotice,
    hardware_gates::{Gate, is_locked, run_if_unlocked},
    session_log::{
        ConnectionOutcome as Outcome, ConnectionRoute, ConnectionStage, DeviceCheckAuxAction,
        DeviceCheckAuxEvent, DeviceCheckIntent, Disposition, Endpoint, Operation as Trace,
    },
};
use line6_devices::{
    family::{Family, variax},
    gate::{GatePolicy, Operation},
    identity::Identity,
    session::{Link, Quiet, Session},
};

#[cfg(feature = "usb")]
pub(super) mod backup;
mod variax_recall;
mod variax_select;

#[derive(Debug)]
pub(super) struct Failure {
    pub(super) state: State,
    pub(super) detail: String,
}

impl Failure {
    pub(super) fn refused(detail: impl Into<String>) -> Self {
        Self {
            state: State::Refused,
            detail: detail.into(),
        }
    }

    pub(super) fn cancelled() -> Self {
        Self {
            state: State::Cancelled,
            detail: "Device command cancelled.".into(),
        }
    }
}

pub(super) struct Evidence {
    pub(super) model: &'static str,
    pub(super) firmware: Option<String>,
    pub(super) notice: Option<FirmwareNotice>,
    /// The identity is admitted to the shared read-only actions despite its
    /// notice (the Variax 500 read-only profile). Edits and stores ignore it.
    pub(super) read_only: bool,
}

impl Evidence {
    pub(super) fn from_identity(identity: &Identity, family: Family) -> Self {
        Self::from_identity_with(
            identity,
            family,
            line6_devices::family::variax::procedures::APPROVED_VARIAX_500_READ_ONLY,
        )
    }

    pub(super) fn from_identity_with(
        identity: &Identity,
        family: Family,
        read_only_profile: bool,
    ) -> Self {
        let notice = match family {
            Family::Podxt => FirmwareNotice::podxt(identity),
            Family::Variax => FirmwareNotice::variax_with(identity, read_only_profile),
        };
        Self {
            model: if Family::from_identity(identity) == Some(family) {
                family.member_name(identity.member)
            } else {
                "Unknown model"
            },
            firmware: notice.map_or_else(
                || Some(identity.version_text()),
                FirmwareNotice::reported_version,
            ),
            read_only: notice.is_some_and(FirmwareNotice::read_only_profile),
            notice,
        }
    }
}

pub(super) trait Backend {
    type Lease;
    fn begin(&self) -> Result<Self::Lease, Failure>;
    fn stopping(&self) -> bool;
    #[cfg(feature = "usb")]
    fn begin_download(
        &self,
        _kind: super::download::Kind,
        _trace: &Trace,
    ) -> Result<Self::Lease, Failure> {
        self.begin()
    }

    #[cfg(feature = "usb")]
    fn attachment_present(&self, _location: &Location) -> Result<bool, String> {
        Ok(true)
    }

    #[cfg(feature = "usb")]
    fn recover_guitar(&self, _lease: &Self::Lease, _location: &Location) -> Result<(), Failure> {
        Err(Failure::refused(
            "Guitar driver recovery is available only on Linux.",
        ))
    }

    #[cfg(feature = "usb")]
    fn before_variax_reopen(&self) {}

    #[cfg(feature = "usb")]
    fn backup_progress(&self, _line: &str) {}

    #[cfg(feature = "usb")]
    fn backup_preferences(&self) -> Option<crate::variax_library::LibraryPreferences> {
        None
    }
    #[cfg(all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn with_podxt_live<T>(
        &self,
        _lease: &Self::Lease,
        _location: &Location,
        _trace: &Trace,
        _session: impl FnOnce(&podxt_live::LiveHandle) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        Err(Failure::refused(
            "A Live session needs the native PODxt route.",
        ))
    }

    fn with_link<T>(
        &self,
        lease: &Self::Lease,
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure>;

    fn with_return_link<T>(
        &self,
        lease: &Self::Lease,
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        verify_and_return: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        self.with_link(lease, location, profile, trace, verify_and_return)
    }

    fn stored_recall_evidence(
        &self,
        _lease: &Self::Lease,
        _location: &Location,
        _target: variax::Preset,
    ) -> Result<variax_recall::StoredEvidence<'_>, Failure> {
        // The GUI's current native Follow route loses its observation on the
        // foreground handoff. The CLI has no continuous selector source.
        Err(Failure::refused(
            "Stored recall needs continuous guitar selector evidence and verified program images for both slots.",
        ))
    }

    fn settle_linked_recall(&self, stopping: &dyn Fn() -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !stopping()
            && let Some(remaining) = end.checked_duration_since(std::time::Instant::now())
        {
            std::thread::sleep(remaining.min(std::time::Duration::from_millis(50)));
        }
    }

    fn verify_guitar(
        &self,
        lease: &Self::Lease,
        location: &Location,
        trace: &Trace,
    ) -> Result<Evidence, Failure> {
        let profile = ProductProfile::Variax600;
        self.with_link(lease, location, profile, trace, |link| {
            verify_on(link, profile, &|| self.stopping())
                .map(|identity| Evidence::from_identity(&identity, Family::Variax))
        })
    }
}

pub(super) fn checked_link<L: Link, T>(
    mut link: L,
    trace: &Trace,
    read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    finish: impl FnOnce(L) -> Result<(), String>,
) -> Result<T, Failure> {
    let result = read(&mut link);
    let start = std::time::Instant::now();
    let release = finish(link);
    trace.checked_release(release.is_ok(), start.elapsed());
    match (result, release) {
        (result, Ok(())) => result,
        (result, Err(cleanup)) => Err(Failure {
            state: State::CleanupFailed,
            detail: match result {
                Ok(_) => format!("Checked release failed: {cleanup}"),
                Err(error) => format!("{} Checked release also failed: {cleanup}", error.detail),
            },
        }),
    }
}

struct IdentityOnly;

impl GatePolicy for IdentityOnly {
    fn allows(&self, operation: Operation) -> bool {
        match operation {
            Operation::PodxtIdentity => !is_locked(Gate::DeviceCheckCurrentSettingsRead),
            Operation::VariaxIdentity => !is_locked(Gate::IdentityRequest),
            _ => false,
        }
    }
}

pub(super) fn verify_on(
    link: &mut dyn Link,
    profile: ProductProfile,
    stopping: &dyn Fn() -> bool,
) -> Result<Identity, Failure> {
    let mut log = Quiet;
    let mut session = Session::new(link, &IdentityOnly, &mut log);
    verify_in(&mut session, profile, stopping)
}

fn verify_in<L: Link>(
    session: &mut Session<L>,
    profile: ProductProfile,
    stopping: &dyn Fn() -> bool,
) -> Result<Identity, Failure> {
    let result = if profile == ProductProfile::PodxtLive {
        verify_podxt(session, stopping)
    } else {
        let delay = session.link.route_caps().variax_identity_silence;
        variax::identify_if_present_cancellable(session, delay, stopping)
            .map(|answer| answer.map(|device| device.identity))
    };
    match result {
        _ if stopping() => Err(Failure::cancelled()),
        Ok(Some(identity)) => Ok(identity),
        Ok(None) => Err(incomplete("No complete identity reply arrived.")),
        Err(error) => Err(incomplete(error)),
    }
}

fn verify_podxt<L: Link>(
    session: &mut Session<L>,
    stopping: &dyn Fn() -> bool,
) -> Result<Option<Identity>, String> {
    let check = || {
        if stopping() {
            Err(variax::IDENTITY_CANCELLED.into())
        } else {
            Ok(())
        }
    };
    use crate::identity_stage::podxt::{IdentityRead, identify_on_route};
    identify_on_route(session, IdentityRead::Survey, check)
}

fn incomplete(detail: impl Into<String>) -> Failure {
    Failure {
        state: State::Incomplete,
        detail: detail.into(),
    }
}

fn select(request: &Request, candidates: &[UnitReport]) -> Result<Vec<usize>, String> {
    select_units(request.family, request.unit.as_deref(), candidates)
}

fn select_units(
    family_filter: Option<DeviceFamily>,
    id: Option<&str>,
    candidates: &[UnitReport],
) -> Result<Vec<usize>, String> {
    let profiles = [ProductProfile::PodxtLive, ProductProfile::Variax600];
    let units: Vec<_> = candidates
        .iter()
        .map(|row| Unit {
            id: &row.id,
            profile: if row.family == "podxt" {
                ProductProfile::PodxtLive
            } else {
                ProductProfile::Variax600
            },
        })
        .collect();

    if id.is_none()
        && family_filter.is_none()
        && units
            .iter()
            .map(|unit| unit.id.split_once(':').map(|(_, path)| path))
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            > 1
    {
        return Err(
            "Several USB attachments match. Run 'device list' and specify --unit ID.".into(),
        );
    }

    let mut selected = Vec::new();
    for profile in profiles {
        let family = profile.family();
        if family_filter.is_some_and(|wanted| wanted != family) {
            continue;
        }
        match resolve_unit(&units, family, id) {
            Ok(unit) => selected.push(
                units
                    .iter()
                    .position(|candidate| std::ptr::eq(unit, candidate))
                    .unwrap(),
            ),
            Err(UnitSelectionError::NoMatch) => {}
            Err(UnitSelectionError::UnitIdRequired) => {
                return Err("Several units match. Run 'device list' and specify --unit ID.".into());
            }
            Err(UnitSelectionError::DuplicateUnitId) => {
                return Err("The OS scan returned a duplicate unit ID.".into());
            }
        }
    }
    if selected.is_empty() {
        return Err("No matching device unit. Run 'device list' to see available IDs.".into());
    }
    Ok(selected)
}

fn admitted(
    action: &Action,
    run: impl FnOnce() -> Result<Report, String>,
) -> Result<Report, String> {
    admitted_checked(action, |_| Ok(()), run)
}

fn admitted_checked(
    action: &Action,
    check: impl Fn(Gate) -> Result<(), String>,
    run: impl FnOnce() -> Result<Report, String>,
) -> Result<Report, String> {
    let gate = |gate| check(gate).map(|()| gate);
    run_if_unlocked(gate(Gate::OsDiscovery)?, || {
        run_if_unlocked(gate(Gate::IdentityRequest)?, || {
            run_if_unlocked(
                gate(Gate::DeviceCheckCurrentSettingsRead)?,
                || match action {
                    Action::ReadCurrent => run_if_unlocked(gate(Gate::CurrentSettingsRead)?, run),
                    Action::Backup => run_if_unlocked(gate(Gate::DeviceCheckBackup)?, run),
                    Action::FullBackup => run_if_unlocked(gate(Gate::DeviceCheckBackup)?, || {
                        run_if_unlocked(gate(Gate::CurrentSettingsRead)?, run)
                    }),
                    _ => run(),
                },
            )
        })
    })
}

pub(super) fn run<B: Backend>(
    request: &Request,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
) -> Report {
    match &request.action {
        Action::PodxtDiagnostic(command) => {
            return podxt_diagnostic::run(request, *command, trace, inventory, backend);
        }
        Action::SelectPodxt(target) => {
            return recall::select_channel(request, *target, trace, inventory, backend);
        }
        Action::Recall(target) => return recall::run(request, *target, trace, inventory, backend),
        Action::PodxtEdit(edit) => {
            return super::podxt_edit::run_with(request, *edit, trace, |target, staged, trace| {
                podxt_edit::run(request, target, staged, trace, inventory, backend)
            });
        }
        Action::PodxtReview(action) => {
            return podxt_review::run(request, action, trace, inventory, backend);
        }
        Action::CancelPodxt(action) => {
            cancel_podxt(*action, trace);
            return Report {
                units: vec![],
                error: None,
            };
        }
        Action::SelectVariax(preset) => {
            return variax_select::run(request, *preset, trace, inventory, backend);
        }
        Action::Store(slot, backup) => {
            return store::run(request, *slot, backup.as_deref(), trace, inventory, backend);
        }
        _ => {}
    }
    if request.action.is_variax_recall() {
        return variax_recall::run(request, trace, inventory, backend);
    }
    let choice = if request.yes {
        crate::device_probe::Consent::Yes
    } else {
        crate::device_probe::DEFAULT_CONSENT
    };
    let disposition = if request.yes {
        Disposition::Accepted
    } else {
        Disposition::Blocked
    };
    let aux = request.action.is_backup().then(|| {
        if request.action == Action::FullBackup {
            DeviceCheckAuxAction::VariaxFullBackup
        } else if request.family == Some(DeviceFamily::PodXt) {
            DeviceCheckAuxAction::PodxtBackup
        } else {
            DeviceCheckAuxAction::VariaxBackup
        }
    });
    let backup_trace = aux.map(|action| trace.child(action.endpoint()));
    let record_backup = |event, disposition| {
        if let (Some(action), Some(trace)) = (aux, &backup_trace) {
            trace.device_check_aux(action, event, disposition);
        }
    };
    if aux.is_some() {
        record_backup(DeviceCheckAuxEvent::Consent { choice }, disposition);
    } else {
        let stage = if request.action == Action::ReadCurrent {
            crate::device_probe::Stage::SettingsRead
        } else {
            crate::device_probe::Stage::Identification
        };
        trace.device_check(DeviceCheckIntent::Consent { stage, choice }, disposition);
    }
    if !request.yes {
        return Report::failed(CommandError::refused(CONSENT));
    }
    let worker_started = std::cell::Cell::new(false);
    let report = admitted(&request.action, || {
        #[cfg(feature = "usb")]
        if request.action.is_backup()
            && !backup::offered(request.family, request.action == Action::FullBackup)
        {
            return Err("Device Check does not offer that backup on this platform.".into());
        }
        #[cfg(not(feature = "usb"))]
        if request.action.is_backup() {
            return Err("The library backup requires the USB feature.".into());
        }
        let bridges = discover(trace, inventory)?;
        let candidates = list(&bridges).units;
        let selected = select(request, &candidates)?;
        let lease = match backend.begin() {
            Ok(lease) => lease,
            Err(error) => {
                return Ok(Report::failed(CommandError::new(
                    error.state.status(),
                    error.detail,
                )));
            }
        };
        let mut units = Vec::new();
        let mut error = None;
        let mut pod_verified = false;
        for (index, mut row) in candidates
            .into_iter()
            .enumerate()
            .filter(|(index, _)| selected.contains(index))
        {
            let bridge = super::bridge_for(&bridges, index);
            let is_pod = row.family == "podxt";
            let operation = backup_trace.clone().unwrap_or_else(|| {
                trace.child(if is_pod {
                    Endpoint::Podxt
                } else {
                    Endpoint::Variax
                })
            });
            operation.connection(
                ConnectionRoute::Unspecified,
                ConnectionStage::Verification,
                Outcome::Started,
            );
            // The Variax 500 read-only test profile lists only the read actions.
            let read_only_profile = std::cell::Cell::new(false);
            let result = operation.observe_device(|| {
                let location = bridge.location.as_ref().ok_or_else(|| {
                    Failure::refused(
                        bridge
                            .detail
                            .as_deref()
                            .unwrap_or("The device route is unavailable."),
                    )
                })?;
                let stopping = || backend.stopping();
                if stopping() {
                    return Err(Failure::cancelled());
                }
                let selection = if is_pod {
                    ProductProfile::PodxtLive
                } else {
                    ProductProfile::Variax600
                };
                if !is_pod && !pod_verified && !location.standalone_variax {
                    let pod_trace = operation.child(Endpoint::Podxt);
                    let parent = pod_trace.observe_device(|| {
                        backend.with_link(
                            &lease,
                            location,
                            ProductProfile::PodxtLive,
                            &pod_trace,
                            |link| verify_on(link, ProductProfile::PodxtLive, &stopping),
                        )
                    });
                    if let Some(notice) = FirmwareNotice::podxt(&parent?) {
                        return Err(Failure {
                            state: State::Unverified,
                            detail: format!("Bridge identity is unverified. {}", notice.message()),
                        });
                    }
                }
                #[cfg(feature = "usb")]
                if request.action.is_backup() {
                    if request.action == Action::FullBackup {
                        let identified = backend.verify_guitar(&lease, location, &operation)?;
                        read_only_profile.set(identified.read_only);
                        publish_read_identity(&mut row, identified, None)?;
                    }
                    worker_started.set(true);
                    record_backup(DeviceCheckAuxEvent::WorkerStarted, Disposition::Accepted);
                    let result = backup::run(
                        backend, &lease, location, selection, &operation, request, &mut row,
                    );
                    if backend.stopping() {
                        record_backup(DeviceCheckAuxEvent::StopRequested, Disposition::Accepted);
                    }
                    record_backup(
                        DeviceCheckAuxEvent::WorkerCompleted,
                        match &result {
                            Ok(()) => Disposition::Applied,
                            Err(error) if error.state == State::Cancelled => Disposition::Cancelled,
                            Err(_) => Disposition::Failed,
                        },
                    );
                    return result;
                }
                #[cfg(feature = "usb")]
                if is_pod && request.action == Action::ReadCurrent {
                    let mut identity_failure = None;
                    let (identity, tone) =
                        backend.with_link(&lease, location, selection, &operation, |link| {
                            let result = crate::live_families::read_podxt_current(
                                link,
                                || {
                                    if stopping() {
                                        Err(Failure::cancelled().detail)
                                    } else {
                                        Ok(())
                                    }
                                },
                                |identity| {
                                    check_identity(
                                        identity,
                                        Family::Podxt,
                                        &stopping,
                                        &mut identity_failure,
                                    )
                                },
                            );
                            if stopping() {
                                return Err(Failure::cancelled());
                            }
                            let tone = result.map_err(|error| {
                                identity_failure.take().unwrap_or_else(|| incomplete(error))
                            })?;
                            Ok((
                                Evidence::from_identity(&tone.identity, Family::Podxt),
                                tone.tone,
                            ))
                        })?;
                    if stopping() {
                        return Err(Failure::cancelled());
                    }
                    publish_identity(&mut row, identity, None)?;
                    row.tone = Some(ToneReport {
                        name: tone.name(),
                        summary: tone.describe(),
                        controller_values: (0..=127).map(|cc| tone.cc(cc)).collect(),
                    });
                    return Ok(());
                }
                #[cfg(not(feature = "usb"))]
                if is_pod && request.action == Action::ReadCurrent {
                    return Err(Failure::refused(
                        "The current tone read requires the USB feature.",
                    ));
                }
                let (identity, settings) = if request.action == Action::ReadCurrent {
                    let identified = backend.verify_guitar(&lease, location, &operation)?;
                    publish_read_identity(&mut row, identified, None)?;
                    backend.with_link(&lease, location, selection, &operation, |link| {
                        read_current_on(link, &stopping)
                    })?
                } else if is_pod {
                    let identity =
                        backend.with_link(&lease, location, selection, &operation, |link| {
                            verify_on(link, selection, &stopping)
                        })?;
                    (Evidence::from_identity(&identity, Family::Podxt), None)
                } else {
                    (backend.verify_guitar(&lease, location, &operation)?, None)
                };
                if stopping() {
                    return Err(Failure::cancelled());
                }
                read_only_profile.set(identity.read_only);
                publish_read_identity(&mut row, identity, settings)?;
                pod_verified |= is_pod;
                Ok(())
            });
            let outcome = match result {
                Ok(()) => {
                    row.state = State::Verified;
                    row.operations.push("device status");
                    if cfg!(feature = "usb") && !is_locked(Gate::CurrentSettingsRead) {
                        row.operations.push(if is_pod {
                            "device read-current podxt"
                        } else {
                            "device read-current variax"
                        });
                    }
                    if is_pod
                        && cfg!(feature = "usb")
                        && !is_locked(Gate::CurrentSettingsRead)
                        && crate::hardware_gates::PodxtEditorWrite::admitted()
                    {
                        row.operations.extend([
                            "device stage podxt",
                            "device edit podxt",
                            "device edit-session podxt",
                        ]);
                    }
                    #[cfg(all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    ))]
                    if !is_pod && !read_only_profile.get() {
                        use crate::variax_device_sync::Action as SyncAction;
                        for (action, commands) in [
                            (
                                SyncAction::ReadUnmodified,
                                ["device read-unmodified variax", "device revert variax"]
                                    .as_slice(),
                            ),
                            (
                                SyncAction::WriteSelected,
                                ["device write-to-device variax"].as_slice(),
                            ),
                            (SyncAction::Sync, ["device sync variax"].as_slice()),
                        ] {
                            if action.permitted() && action.check_gates().is_ok() {
                                row.operations.extend(commands);
                            }
                        }
                    }
                    #[cfg(feature = "usb")]
                    if backup::offered(Some(selection_family(is_pod)), false) {
                        row.operations.push(if is_pod {
                            "device backup podxt"
                        } else {
                            "device backup variax"
                        });
                    }
                    #[cfg(feature = "usb")]
                    if !is_pod
                        && backup::offered(Some(DeviceFamily::VariaxWorkbench), true)
                        && !is_locked(Gate::CurrentSettingsRead)
                    {
                        row.operations.push("device backup variax --full");
                    }
                    if row.backup.is_none() {
                        row.detail = None;
                    }
                    Outcome::Verified
                }
                Err(failure) => {
                    row.state = failure.state;
                    row.detail = Some(failure.detail);
                    error = Some("Device command stopped. See the unit result.".into());
                    match failure.state {
                        State::Unverified => Outcome::Unverified,
                        State::Cancelled => Outcome::Cancelled,
                        State::Incomplete => Outcome::Incomplete,
                        State::CleanupFailed => Outcome::CleanupFailed,
                        _ => Outcome::Failed,
                    }
                }
            };
            operation.connection(
                ConnectionRoute::Unspecified,
                ConnectionStage::Verification,
                outcome,
            );
            operation.finished(outcome == Outcome::Verified);
            units.push(row);
            if error.is_some() {
                break;
            }
        }
        Ok(Report { units, error })
    })
    .unwrap_or_else(|detail| Report::failed(admission_error(detail)));
    if report.error.is_some() && !worker_started.get() {
        record_backup(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
    }
    report
}

#[cfg(feature = "usb")]
fn selection_family(is_pod: bool) -> DeviceFamily {
    if is_pod {
        DeviceFamily::PodXt
    } else {
        DeviceFamily::VariaxWorkbench
    }
}

#[cfg(feature = "usb")]
/// Admit an identity to a read-only action: current tone read or backup.
fn check_identity(
    identity: &Identity,
    family: Family,
    stopping: &dyn Fn() -> bool,
    failure: &mut Option<Failure>,
) -> Result<(), String> {
    if stopping() {
        return Err(Failure::cancelled().detail);
    }
    let evidence = Evidence::from_identity(identity, family);
    if let Some(notice) = evidence.notice.filter(|_| !evidence.read_only) {
        let detail = notice.message();
        *failure = Some(Failure {
            state: State::Unverified,
            detail: detail.clone(),
        });
        return Err(detail);
    }
    Ok(())
}

/// Publish an identity for identity, current preset read or library backup.
fn publish_read_identity(
    row: &mut UnitReport,
    identity: Evidence,
    settings: Option<Settings>,
) -> Result<(), Failure> {
    publish_identity(row, admitted_for_read(identity), settings)
}

/// Clear the notice of an identity admitted to the read-only actions only.
fn admitted_for_read(mut identity: Evidence) -> Evidence {
    if identity.read_only {
        identity.firmware = identity
            .firmware
            .map(|firmware| format!("{firmware} (read-only test profile)"));
        identity.notice = None;
    }
    identity
}

fn publish_identity(
    row: &mut UnitReport,
    identity: Evidence,
    settings: Option<Settings>,
) -> Result<(), Failure> {
    row.model = identity.model;
    row.firmware = identity.firmware;
    if let Some(notice) = identity.notice {
        return Err(Failure {
            state: State::Unverified,
            detail: notice.message(),
        });
    }
    row.settings = settings;
    Ok(())
}

#[cfg(feature = "usb")]
fn read_current_on(
    link: &mut dyn Link,
    stopping: &dyn Fn() -> bool,
) -> Result<(Evidence, Option<Settings>), Failure> {
    let mut reported = None;
    let cleanup_failed = std::cell::Cell::new(false);
    let result = crate::live_families::read_variax_metadata(
        link,
        &mut Quiet,
        Some(crate::live_families::CheckedRead {
            stopping,
            reported: &mut reported,
            cleanup_failed: &cleanup_failed,
        }),
    );
    match result {
        Err(detail) if cleanup_failed.get() => Err(Failure {
            state: State::CleanupFailed,
            detail,
        }),
        _ if stopping() => Err(Failure::cancelled()),
        Ok((identity, metadata)) => Ok((
            Evidence::from_identity(&identity, Family::Variax),
            Some(settings(metadata)),
        )),
        Err(error) => {
            if let Some(identity) = reported {
                let evidence = Evidence::from_identity(&identity, Family::Variax);
                if evidence.notice.is_some() {
                    return Ok((evidence, None));
                }
            }
            Err(incomplete(error))
        }
    }
}

#[cfg(all(test, not(feature = "usb")))]
fn read_current_on(
    _link: &mut dyn Link,
    _stopping: &dyn Fn() -> bool,
) -> Result<(Evidence, Option<Settings>), Failure> {
    Err(Failure::refused(
        "The settings read requires the USB feature.",
    ))
}

#[cfg(feature = "usb")]
fn settings(metadata: crate::PresetMetadata) -> Settings {
    use crate::ParameterValue;
    Settings {
        scope: "current_settings_metadata",
        name: metadata.name,
        parameters: metadata
            .parameters
            .into_iter()
            .map(|(key, value)| {
                let value = match value {
                    ParameterValue::Integer(value) => serde_json::json!(value),
                    ParameterValue::Boolean(value) => serde_json::json!(value),
                    ParameterValue::Float(value) => serde_json::json!(value),
                };
                (key, value)
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
