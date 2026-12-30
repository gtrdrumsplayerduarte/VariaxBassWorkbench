//! Device commands with explicit consent. Test builds refuse before native discovery.
use crate::outputln;
use line6_devices::{
    family::{podxt, variax},
    session::RouteClass,
    transport::TEST_DEVICE_REFUSAL,
};
use serde::Serialize;
use std::{ffi::OsString, fmt::Write as _, path::PathBuf};

use crate::{
    cli_actions::{WorkbenchCommand, family_id},
    cli_output::{CommandError, Empty, Envelope, Status},
    rig::{DeviceFamily, ProductProfile},
    session_log::PodxtAction,
};

#[cfg(all(
    not(test),
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod native;
#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
mod workflow;

pub mod bass;
mod check;
mod connect_test;
mod download;
mod spider_diagnostic;
mod startup_backup;
mod string_volume;
pub use string_volume::print_help as print_string_volume_help;
pub mod locker;
pub use download::{
    Download, DownloadExecution, DownloadOutcome, DownloadTerminal, Downloads,
    InitialRefreshDocument, InitialRefreshResult, print_download_help,
};
mod podxt_edit;
mod podxt_session;
mod try_tone;
mod variax_sync;
pub use podxt_edit::print_podxt_edit_help;
pub use podxt_session::{HELP as PODXT_SESSION_HELP, run as run_podxt_session};
mod variax_live;
pub use variax_live::VariaxLiveEdit;
pub use variax_sync::print_help as print_variax_sync_help;

#[derive(Debug, PartialEq, Eq)]
enum Action {
    List,
    Status,
    ReadCurrent,
    PodxtDiagnostic(podxt::ReadCommand),
    Recall(podxt::Location),
    SelectPodxt(podxt::Location),
    Backup,
    PodxtEdit(podxt_edit::Request),
    Store(podxt::Location, Option<PathBuf>),
    PodxtReview(PodxtReview),
    CancelPodxt(PodxtAction),
    RecallVariax(variax::Preset),
    SelectVariax(variax::Preset),
    RecallLinked(podxt::Location),
    FullBackup,
    Follow,
    Tuner,
}

#[derive(Debug, PartialEq, Eq)]
enum PodxtReview {
    Locker(podxt::Location),
    CurrentStore,
    CurrentBackup(PathBuf),
    WholeToneBackup(PathBuf),
    Store(podxt::Location, Option<PathBuf>),
}

impl PodxtReview {
    fn intent(&self) -> PodxtAction {
        match self {
            Self::Locker(_) => PodxtAction::ReviewLockerChannel,
            Self::CurrentStore => PodxtAction::ReviewCurrentStore,
            Self::CurrentBackup(_) => PodxtAction::VerifyCurrentStoreBackup,
            Self::WholeToneBackup(_) => PodxtAction::VerifyWholeToneBackup,
            Self::Store(..) => PodxtAction::StoreCurrentTone,
        }
    }
}

impl Action {
    fn is_variax_recall(&self) -> bool {
        matches!(self, Self::RecallVariax(_) | Self::RecallLinked(_))
    }

    const fn is_backup(&self) -> bool {
        matches!(self, Self::Backup | Self::FullBackup)
    }

    const fn admits_startup_backup(&self) -> bool {
        matches!(
            self,
            Self::Status
                | Self::ReadCurrent
                | Self::PodxtDiagnostic(_)
                | Self::Follow
                | Self::Tuner
        ) || self.admits_podxt_one_shot_backup()
    }

    const fn admits_podxt_one_shot_backup(&self) -> bool {
        matches!(
            self,
            Self::SelectPodxt(_)
                | Self::Recall(_)
                | Self::PodxtEdit(podxt_edit::Request::Stage(_) | podxt_edit::Request::Send(_))
                | Self::Store(..)
                | Self::PodxtReview(
                    PodxtReview::Locker(_)
                        | PodxtReview::CurrentStore
                        | PodxtReview::CurrentBackup(_)
                        | PodxtReview::WholeToneBackup(_)
                        | PodxtReview::Store(..)
                )
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Request {
    action: Action,
    family: Option<DeviceFamily>,
    unit: Option<String>,
    json: bool,
    analog: bool,
    yes: bool,
    confirm: bool,
    discard_playing_edits: bool,
    output: Option<std::path::PathBuf>,
    follow_draft: Option<std::path::PathBuf>,
    follow_draft_channel: Option<line6_devices::family::podxt::Location>,
    follow_backup: Option<std::path::PathBuf>,
    startup_backup: Option<startup_backup::Choice>,
    follow_unsaved: Option<FollowUnsavedChoice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FollowUnsavedChoice {
    Save,
    Discard,
    Cancel,
}

impl Request {
    fn new(action: Action, family: Option<DeviceFamily>) -> Self {
        Self {
            action,
            family,
            unit: None,
            json: false,
            analog: false,
            yes: false,
            confirm: false,
            discard_playing_edits: false,
            output: None,
            follow_draft: None,
            follow_draft_channel: None,
            follow_backup: None,
            startup_backup: None,
            follow_unsaved: None,
        }
    }
}

fn parse(command: WorkbenchCommand, args: &[OsString]) -> Result<Request, String> {
    use WorkbenchCommand as W;
    let usage = || format!("Usage: variax-workbench {}", command.spec().usage());
    let tone_slot =
        |slot: &OsString| crate::families::podxt::parse_channel(slot.to_str().ok_or_else(usage)?);
    let is_path = |path: &OsString| !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-");
    let cancel = match command {
        W::DevicePodxtDiagnostic => Some(PodxtAction::CancelDiagnosticRead),
        W::DeviceRecall => Some(PodxtAction::CancelChannelSwitch),
        W::DeviceReviewLockerChannel => Some(PodxtAction::DismissLockerChannelReview),
        W::DeviceReviewCurrentStore | W::DeviceStoreCurrent => Some(PodxtAction::CloseCurrentStore),
        _ => None,
    };
    if let Some(cancel) = cancel
        && matches!(args, [flag] | [flag, _] if flag == "--cancel")
        && args[1..].iter().all(|arg| arg == "--json")
    {
        let mut request = Request::new(Action::CancelPodxt(cancel), Some(DeviceFamily::PodXt));
        request.json = args.len() == 2;
        return Ok(request);
    }
    let (action, family, args) = match command {
        W::DeviceList => (Action::List, None, args),
        W::DeviceStatus => (Action::Status, None, args),
        W::DeviceReadCurrent => (Action::ReadCurrent, None, args),
        W::DevicePodxtDiagnostic => {
            let [kind, rest @ ..] = args else {
                return Err(usage());
            };
            let command = match kind.to_str() {
                Some("globals") => podxt::ReadCommand::Globals,
                Some("packs") => podxt::ReadCommand::Packs,
                Some("tone") => podxt::ReadCommand::Current,
                _ => return Err(usage()),
            };
            (
                Action::PodxtDiagnostic(command),
                Some(DeviceFamily::PodXt),
                rest,
            )
        }
        W::DeviceBackup => (Action::Backup, None, args),
        W::DeviceRecall => match args {
            [family, channel, rest @ ..] if family == "podxt" => (
                Action::Recall(tone_slot(channel)?),
                Some(DeviceFamily::PodXt),
                rest,
            ),
            _ => return Err(usage()),
        },
        W::DeviceSelectPodxt => {
            let [channel, rest @ ..] = args else {
                return Err(usage());
            };
            (
                Action::SelectPodxt(tone_slot(channel)?),
                Some(DeviceFamily::PodXt),
                rest,
            )
        }
        W::DeviceStore => match args {
            [family, slot, backup, rest @ ..] if family == "podxt" && is_path(backup) => (
                Action::Store(tone_slot(slot)?, Some(backup.into())),
                Some(DeviceFamily::PodXt),
                rest,
            ),
            [family, slot, rest @ ..] if family == "podxt" => (
                Action::Store(tone_slot(slot)?, None),
                Some(DeviceFamily::PodXt),
                rest,
            ),
            _ => return Err(usage()),
        },
        W::DeviceReviewLockerChannel
        | W::DeviceReviewCurrentStore
        | W::DeviceVerifyCurrentStoreBackup
        | W::DeviceVerifyWholeToneBackup
        | W::DeviceStoreCurrent => {
            let [family, args @ ..] = args else {
                return Err(usage());
            };
            if family != "podxt" {
                return Err(usage());
            }
            let (review, rest) = match (command, args) {
                (W::DeviceReviewLockerChannel, [channel, rest @ ..]) => {
                    (PodxtReview::Locker(tone_slot(channel)?), rest)
                }
                (W::DeviceReviewCurrentStore, rest) => (PodxtReview::CurrentStore, rest),
                (W::DeviceVerifyCurrentStoreBackup, [backup, rest @ ..]) if is_path(backup) => {
                    (PodxtReview::CurrentBackup(backup.into()), rest)
                }
                (W::DeviceVerifyWholeToneBackup, [backup, rest @ ..]) if is_path(backup) => {
                    (PodxtReview::WholeToneBackup(backup.into()), rest)
                }
                (W::DeviceStoreCurrent, [channel, backup, rest @ ..]) if is_path(backup) => (
                    PodxtReview::Store(tone_slot(channel)?, Some(backup.into())),
                    rest,
                ),
                (W::DeviceStoreCurrent, [channel, rest @ ..]) => {
                    (PodxtReview::Store(tone_slot(channel)?, None), rest)
                }
                _ => return Err(usage()),
            };
            (Action::PodxtReview(review), Some(DeviceFamily::PodXt), rest)
        }
        W::DevicePodxtStage | W::DevicePodxtEdit => {
            let (edit, rest) =
                podxt_edit::Request::parse(args, command == W::DevicePodxtStage, usage)?;
            (Action::PodxtEdit(edit), Some(DeviceFamily::PodXt), rest)
        }
        W::DeviceRecallVariax | W::DeviceSelectVariax => {
            let [bank, slot, rest @ ..] = args else {
                return Err(usage());
            };
            let bank = bank
                .to_str()
                .and_then(|name| {
                    variax::BANKS
                        .iter()
                        .position(|bank| bank.eq_ignore_ascii_case(name))
                })
                .ok_or_else(usage)?;
            let slot = slot
                .to_str()
                .and_then(|slot| slot.parse::<u8>().ok())
                .and_then(|slot| slot.checked_sub(1))
                .ok_or_else(usage)?;
            let target = variax::Preset::new(bank as u8, slot).ok_or_else(usage)?;
            let action = if command == W::DeviceSelectVariax {
                Action::SelectVariax(target)
            } else {
                Action::RecallVariax(target)
            };
            (action, Some(DeviceFamily::VariaxWorkbench), rest)
        }
        W::DeviceRecallLinked => {
            let [channel, rest @ ..] = args else {
                return Err(usage());
            };
            let target = tone_slot(channel)?;
            (
                Action::RecallLinked(target),
                Some(DeviceFamily::VariaxWorkbench),
                rest,
            )
        }
        W::DeviceFollow => (Action::Follow, None, args),
        W::DeviceTuner => (Action::Tuner, None, args),
        _ => return Err(usage()),
    };
    let confirmed_action = matches!(
        action,
        Action::Recall(_)
            | Action::PodxtEdit(_)
            | Action::Store(..)
            | Action::PodxtReview(_)
            | Action::SelectPodxt(_)
            | Action::SelectVariax(_)
            | Action::Follow
    ) || action.is_variax_recall();
    let mut request = Request::new(action, family);
    let extracted;
    let args = if request.action.admits_startup_backup() {
        let (remaining, choice) =
            startup_backup::extract_choice(args).map_err(|error| error.detail)?;
        extracted = remaining;
        request.startup_backup = choice;
        &extracted
    } else {
        args
    };
    let mut args = args.iter().map(|arg| {
        arg.to_str()
            .ok_or("Device arguments must be valid Unicode.")
    });
    while let Some(arg) = args.next().transpose()? {
        match arg {
            "--confirm" if confirmed_action && !request.confirm => {
                request.confirm = true;
            }
            "--discard-playing-edits"
                if matches!(request.action, Action::Recall(_))
                    && !request.discard_playing_edits =>
            {
                request.discard_playing_edits = true;
            }
            "--json" if !request.json => request.json = true,
            "--analog" if request.action == Action::Tuner && !request.analog => {
                request.analog = true
            }
            "--yes" if request.action != Action::List && !request.yes => request.yes = true,
            "--full" if request.action == Action::Backup => {
                request.action = Action::FullBackup;
            }
            "--output" if request.action.is_backup() && request.output.is_none() => {
                let root = args
                    .next()
                    .transpose()?
                    .filter(|root| !root.is_empty() && !root.starts_with('-'))
                    .ok_or_else(usage)?;
                request.output = Some(root.into());
            }
            "--draft" | "--backup" if request.action == Action::Follow => {
                let path = args
                    .next()
                    .transpose()?
                    .filter(|path| !path.is_empty() && !path.starts_with('-'))
                    .ok_or_else(usage)?;
                let previous = if arg == "--draft" {
                    request.follow_draft.replace(path.into())
                } else {
                    request.follow_backup.replace(path.into())
                };
                if previous.is_some() {
                    return Err(usage());
                }
            }
            "--draft-channel"
                if request.action == Action::Follow && request.follow_draft_channel.is_none() =>
            {
                let channel = args.next().transpose()?.ok_or_else(usage)?;
                request.follow_draft_channel =
                    Some(crate::families::podxt::parse_channel(channel)?);
            }
            "--if-unsaved"
                if request.action == Action::Follow && request.follow_unsaved.is_none() =>
            {
                let choice = args.next().transpose()?;
                request.follow_unsaved = Some(match choice {
                    Some("save") => FollowUnsavedChoice::Save,
                    Some("discard") => FollowUnsavedChoice::Discard,
                    Some("cancel") => FollowUnsavedChoice::Cancel,
                    _ => return Err(usage()),
                });
            }
            "--unit" if request.action != Action::List && request.unit.is_none() => {
                let id = args
                    .next()
                    .transpose()?
                    .filter(|id| !id.is_empty() && !id.starts_with('-'))
                    .ok_or_else(usage)?;
                request.unit = Some(id.into());
            }
            family
                if request.action != Action::List
                    && request.family.is_none()
                    && !family.starts_with('-') =>
            {
                request.family = Some(ProductProfile::ALL.into_iter()
                    .map(ProductProfile::family)
                    .find(|&known| family_id(known) == family)
                    .ok_or_else(|| format!("Unknown family {family:?}. Run 'variax-workbench device capabilities'."))?);
            }
            _ => return Err(usage()),
        }
    }
    if request.action == Action::Follow {
        let draft = request.follow_draft.is_some();
        let draft_channel = request.follow_draft_channel.is_some();
        let backup = request.follow_backup.is_some();
        let valid = match request.family {
            Some(DeviceFamily::VariaxWorkbench) => !draft_channel && (!backup || draft),
            Some(DeviceFamily::PodXt) => !backup && draft == draft_channel,
            _ => false,
        };
        if !valid || request.confirm && !draft {
            return Err(usage());
        }
    }
    if request.follow_unsaved.is_some()
        && (request.follow_draft.is_none() || request.family != Some(DeviceFamily::VariaxWorkbench))
    {
        return Err(usage());
    }
    if (matches!(request.action, Action::ReadCurrent | Action::Follow)
        || request.action.is_backup())
        && !matches!(
            request.family,
            Some(DeviceFamily::VariaxWorkbench | DeviceFamily::PodXt)
        )
        || request.action == Action::FullBackup
            && request.family != Some(DeviceFamily::VariaxWorkbench)
        || request.action == Action::Tuner && request.family != Some(DeviceFamily::PodXt)
        || request.analog && request.json
    {
        return Err(usage());
    }
    Ok(request)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Observed,
    BridgeCandidate,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Verified,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Staged,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Sent,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Unverified,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Incomplete,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    CleanupFailed,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    SlotStateUnknown,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Cancelled,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Refused,
}

#[derive(Debug, Serialize)]
struct UnitReport {
    id: String,
    family: &'static str,
    model: &'static str,
    firmware: Option<String>,
    route: &'static str,
    state: State,
    operations: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<Settings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recall: Option<Recall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tone: Option<ToneReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<DiagnosticReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    backup: Option<BackupReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<podxt_edit::ResultRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stored_slot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variax_recall: Option<VariaxRecall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variax_sync: Option<variax_sync::ResultRow>,
}

#[derive(Debug, Serialize)]
struct Recall {
    channel: String,
    tone: String,
    linked_variax: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum VariaxRecall {
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Stored { bank: &'static str, slot: u8 },
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Linked { channel: String, model: String },
}

#[derive(Debug, Serialize)]
struct Settings {
    scope: &'static str,
    name: String,
    parameters: std::collections::BTreeMap<&'static str, serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DiagnosticReport {
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Packs { mask: u8, names: Vec<&'static str> },
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    Globals {
        values: Vec<(&'static str, Option<u16>)>,
    },
}

#[derive(Debug, Serialize)]
struct ToneReport {
    name: String,
    summary: Vec<String>,
    controller_values: Vec<u8>,
}

#[derive(Debug, Serialize)]
struct BackupReport {
    path: std::path::PathBuf,
    complete: bool,
    captured_entries: usize,
}

impl State {
    fn status(self) -> Status {
        #[cfg(any(
            test,
            all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )
        ))]
        match self {
            Self::Refused => return Status::Refused,
            Self::Incomplete | Self::Unverified | Self::SlotStateUnknown => {
                return Status::Incomplete;
            }
            Self::Cancelled => return Status::Cancelled,
            _ => {}
        }
        Status::Failed
    }
}

#[derive(Serialize)]
struct ReportFields<'a> {
    units: &'a [UnitReport],
}

#[derive(Debug)]
struct Report {
    units: Vec<UnitReport>,
    error: Option<CommandError>,
}

impl Serialize for Report {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Envelope::new(
            self.status(),
            self.error.as_deref(),
            ReportFields { units: &self.units },
        )
        .serialize(serializer)
    }
}

impl Report {
    fn failed(error: impl Into<CommandError>) -> Self {
        Self {
            units: vec![],
            error: Some(error.into()),
        }
    }

    fn status(&self) -> Status {
        let Some(error) = &self.error else {
            return Status::Ok;
        };
        let Some(unit) = self.units.last() else {
            return error.status;
        };
        #[cfg(any(
            test,
            all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )
        ))]
        if matches!(unit.state, State::Verified | State::Sent | State::Staged) {
            return error.status;
        }
        unit.state.status()
    }

    fn render(&self, json: bool) -> Result<String, CommandError> {
        if json {
            return serde_json::to_string(self).map_err(|error| error.to_string().into());
        }
        let mut output = String::new();
        for unit in &self.units {
            writeln!(
                output,
                "{}  {}  firmware {}  {}  [{:?}]",
                unit.id,
                unit.model,
                unit.firmware.as_deref().unwrap_or("unknown"),
                unit.route,
                unit.state
            )
            .unwrap();
            if let Some(detail) = &unit.detail {
                writeln!(output, "  {detail}").unwrap();
            }
            if !unit.operations.is_empty() {
                writeln!(output, "  Operations: {}", unit.operations.join(", ")).unwrap();
            }
            if let Some(recall) = &unit.recall {
                writeln!(
                    output,
                    "  Verified channel {}: {:?}",
                    recall.channel, recall.tone
                )
                .unwrap();
                writeln!(
                    output,
                    "  Linked Variax setting in tone: {}",
                    recall.linked_variax
                )
                .unwrap();
            }
            if let Some(tone) = &unit.tone {
                for line in &tone.summary {
                    writeln!(output, "  {line}").unwrap();
                }
            }
            if let Some(diagnostic) = &unit.diagnostic {
                #[cfg(any(
                    test,
                    all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    )
                ))]
                match diagnostic {
                    DiagnosticReport::Packs { mask, names } => {
                        writeln!(
                            output,
                            "  Installed packs (0x{mask:02x}): {}",
                            names.join(", ")
                        )
                        .unwrap();
                    }
                    DiagnosticReport::Globals { values } => {
                        for (name, value) in values {
                            match value {
                                Some(value) => writeln!(output, "  {name}: {value}").unwrap(),
                                None => writeln!(output, "  {name}: no reply").unwrap(),
                            }
                        }
                    }
                }
                #[cfg(not(any(
                    test,
                    all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    )
                )))]
                let _ = diagnostic;
            }
            if let Some(backup) = &unit.backup {
                let status = if backup.complete {
                    "Backup succeeded"
                } else {
                    "Backup failed. Partial backup saved"
                };
                writeln!(
                    output,
                    "  {status}. Entries captured: {}. Saved in {}.",
                    backup.captured_entries,
                    backup.path.display()
                )
                .unwrap();
            }
            if let Some(edit) = &unit.edit {
                writeln!(output, "  {}", edit.summary()).unwrap();
            }
            if let Some(recall) = &unit.variax_recall {
                #[cfg(any(
                    test,
                    all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    )
                ))]
                match recall {
                    VariaxRecall::Stored { bank, slot } => {
                        writeln!(output, "  Verified stored preset {bank} {slot}").unwrap()
                    }
                    VariaxRecall::Linked { channel, model } => writeln!(
                        output,
                        "  Verified linked model {model} on channel {channel}"
                    )
                    .unwrap(),
                }
                #[cfg(not(any(
                    test,
                    all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    )
                )))]
                match *recall {}
            }
            if let Some(sync) = &unit.variax_sync {
                for &(bank, slot) in &sync.verified {
                    writeln!(output, "  Verified slot {bank} {slot}").unwrap();
                }
                for &(bank, slot) in &sync.pending {
                    writeln!(output, "  Pending guitar slot {bank} {slot}").unwrap();
                }
                if let Some(path) = &sync.output {
                    writeln!(output, "  Saved library copy: {path}").unwrap();
                }
            }
            if let Some(settings) = &unit.settings {
                writeln!(output, "  {}: {:?}", settings.scope, settings.name).unwrap();
                for (key, value) in &settings.parameters {
                    writeln!(output, "  {key}: {value}").unwrap();
                }
            }
        }
        if let Some(error) = &self.error {
            writeln!(output, "{}", error.detail).unwrap();
        } else if self.units.is_empty() {
            writeln!(output, "No supported USB units observed.").unwrap();
        }
        Ok(output.trim_end().into())
    }
}

#[derive(Clone, Debug)]
struct Bridge {
    standalone_variax: bool,
    id: String,
    #[cfg(all(not(test), feature = "usb", target_os = "macos"))]
    passive_usb_details: String,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    location: Option<Location>,
    detail: Option<String>,
}

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Location {
    standalone_variax: bool,
    path: String,
    address: u8,
    #[cfg(all(not(test), any(target_os = "macos", windows)))]
    registry_id: u64,
}

#[cfg(all(
    not(test),
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
impl Location {
    fn registry_id(&self) -> Option<u64> {
        #[cfg(any(target_os = "macos", windows))]
        return Some(self.registry_id);
        #[cfg(not(any(target_os = "macos", windows)))]
        None
    }
}

#[cfg(target_os = "macos")]
const DECLARED_ROUTES: [RouteClass; 3] = [
    RouteClass::MacVariaxUsbInterface,
    RouteClass::MacPodxtInterrupt,
    RouteClass::MacVariaxViaPodxtUsb,
];
#[cfg(target_os = "windows")]
const DECLARED_ROUTES: [RouteClass; 3] = [
    RouteClass::WindowsVariaxUsbInterface,
    RouteClass::WindowsPodxtUsb,
    RouteClass::WindowsVariaxViaPodxtUsb,
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const DECLARED_ROUTES: [RouteClass; 3] = [
    RouteClass::LinuxVariaxUsbInterface,
    RouteClass::LinuxPodxtRawMidi,
    RouteClass::LinuxVariaxViaPodxtUsb,
];

fn declared_route(profile: ProductProfile, standalone: bool) -> RouteClass {
    let [interface, podxt, relayed] = DECLARED_ROUTES;
    if standalone {
        interface
    } else if profile == ProductProfile::PodxtLive {
        podxt
    } else {
        relayed
    }
}

fn route_label(route: RouteClass) -> &'static str {
    match route {
        RouteClass::MacVariaxUsbInterface => "macOS Variax USB Interface (hardware untested)",
        RouteClass::LinuxVariaxUsbInterface => "Linux Variax USB Interface (hardware untested)",
        RouteClass::WindowsVariaxUsbInterface => {
            "Windows Variax USB Interface through WinUSB (hardware untested)"
        }
        RouteClass::Unspecified => "no route on this system",
        RouteClass::WindowsPodxtUsb => "Windows PODxt Live through WinUSB (hardware untested)",
        RouteClass::WindowsVariaxViaPodxtUsb => {
            "Windows Variax through PODxt Live VDI (hardware untested)"
        }
        RouteClass::MacPodxtInterrupt => "macOS USB interface 0",
        RouteClass::MacVariaxViaPodxtUsb => "macOS USB interface 1 via PODxt Live",
        RouteClass::LinuxPodxtRawMidi => "Linux ALSA raw MIDI via PODxt Live USB",
        _ => "Linux USB interface 1 via PODxt Live",
    }
}

impl Bridge {
    fn report(&self, profile: ProductProfile) -> UnitReport {
        let family = family_id(profile.family());
        let pod = profile == ProductProfile::PodxtLive;
        UnitReport {
            id: format!("{family}:{}", self.id),
            family,
            model: if pod {
                profile.label()
            } else {
                "Variax 300/600"
            },
            firmware: None,
            route: route_label(declared_route(profile, self.standalone_variax)),
            state: if pod {
                State::Observed
            } else {
                State::BridgeCandidate
            },
            operations: Vec::new(),
            detail: self.detail.clone(),
            settings: None,
            recall: None,
            tone: None,
            diagnostic: None,
            backup: None,
            edit: None,
            stored_slot: None,
            variax_recall: None,
            variax_sync: None,
        }
    }
}

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
fn bridge_for(bridges: &[Bridge], mut index: usize) -> &Bridge {
    for bridge in bridges {
        let count = if bridge.standalone_variax { 1 } else { 2 };
        if index < count {
            return bridge;
        }
        index -= count;
    }
    unreachable!("selected row belongs to the current USB inventory");
}

fn list(bridges: &[Bridge]) -> Report {
    let mut units = Vec::new();
    for bridge in bridges {
        if !bridge.standalone_variax {
            let pod = bridge.report(ProductProfile::PodxtLive);
            #[cfg(all(not(test), feature = "usb", target_os = "macos"))]
            let pod = UnitReport {
                detail: Some(bridge.passive_usb_details.clone()),
                ..pod
            };
            units.push(pod);
        }
        units.push(bridge.report(ProductProfile::Variax600));
    }
    Report { units, error: None }
}

#[cfg(any(test, not(feature = "test-support")))]
fn passive_unit(id: String, vendor: u16, product: u16) -> Option<UnitReport> {
    let detail = crate::device_probe::line6_usb_label(vendor, product)?;
    Some(UnitReport {
        id,
        family: "line6",
        model: "Line 6 device",
        firmware: None,
        route: "USB metadata",
        state: State::Observed,
        operations: Vec::new(),
        detail: Some(detail),
        settings: None,
        recall: None,
        tone: None,
        diagnostic: None,
        backup: None,
        edit: None,
        stored_slot: None,
        variax_recall: None,
        variax_sync: None,
    })
}

#[cfg(test)]
#[test]
fn passive_device_listing_shares_ambiguous_and_unknown_labels() {
    let alias = passive_unit("fixture".into(), 0x0e41, 0x4152).unwrap();
    let detail = alias.detail.unwrap();
    assert!(detail.contains("KB37") && detail.contains("POD Studio KB37"));
    let unknown = passive_unit("fixture".into(), 0x0e41, 0xffff).unwrap();
    assert!(unknown.detail.unwrap().contains("0E41:FFFF"));
    assert!(passive_unit("other".into(), 0x1234, 0x4152).is_none());
}

#[cfg(test)]
#[test]
fn fake_passive_listing_labels_x3_models_without_device_operations() {
    use crate::device_probe::{OsMetadataSource, SyntheticSysfs};

    let mut source = SyntheticSysfs::new();
    source.add_device("8-1", 0x0e41, 0x414a, "fixture", &[]);
    source.add_device("8-2", 0x0e41, 0x414b, "fixture", &[]);
    let units: Vec<_> = source
        .usb_devices()
        .unwrap()
        .into_iter()
        .map(|device| passive_unit(device.sysfs_name, device.vendor_id, device.product_id).unwrap())
        .collect();
    assert!(
        units
            .iter()
            .all(|unit| unit.operations.is_empty() && unit.state == State::Observed)
    );
    let report = Report { units, error: None };
    let text = report.render(false).unwrap();
    assert!(text.contains("POD X3 — supported, connection pending"));
    assert!(text.contains("POD X3 Live — supported, connection pending"));
    let json: serde_json::Value = serde_json::from_str(&report.render(true).unwrap()).unwrap();
    for (row, expected) in json["units"].as_array().unwrap().iter().zip([
        "POD X3 — supported, connection pending",
        "POD X3 Live — supported, connection pending",
    ]) {
        assert_eq!(row["detail"], expected);
        assert_eq!(row["state"], "observed");
        assert!(row["operations"].as_array().unwrap().is_empty());
    }
}

/// Read the same passive inventory used by `device list`; no identity query.
pub fn workbench_hd_passive_observation() -> crate::workbench_hd_device_info::Observation {
    #[cfg(not(any(test, feature = "test-support")))]
    {
        use crate::hardware_gates::{Gate, run_if_unlocked};
        let items = run_if_unlocked(Gate::OsDiscovery, passive_line6_inventory).unwrap_or_default();
        crate::workbench_hd_device_info::from_passive_usb(
            items.into_iter().map(|(_, product)| (0x0e41, product)),
        )
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        Default::default()
    }
}

#[cfg(not(any(test, feature = "test-support")))]
fn passive_line6_inventory() -> Result<Vec<(String, u16)>, String> {
    #[cfg(any(target_os = "windows", all(target_os = "macos", feature = "usb")))]
    use crate::hardware_gates::{Gate, run_if_unlocked};
    #[cfg(target_os = "linux")]
    {
        use crate::device_probe::OsMetadataSource;
        return crate::device_probe::LinuxSysfs::new()
            .usb_devices()
            .map(|items| {
                items
                    .into_iter()
                    .filter(|d| d.vendor_id == 0x0e41)
                    .map(|d| (d.sysfs_name, d.product_id))
                    .collect()
            })
            .map_err(|e| e.to_string());
    }
    #[cfg(all(target_os = "macos", feature = "usb"))]
    {
        return run_if_unlocked(
            Gate::OsDiscovery,
            line6_devices::transport::usb::macos_inventory::vendor_inventory,
        )
        .map(|(pods, direct, other)| {
            pods.into_iter()
                .map(|p| (format!("registry-{}", p.registry_id), 0x4650))
                .chain(direct.into_iter().map(|d| (d.path, 0x534d)))
                .chain(
                    other
                        .into_iter()
                        .map(|(id, p)| (format!("registry-{id}"), p)),
                )
                .collect()
        });
    }
    #[cfg(target_os = "windows")]
    {
        run_if_unlocked(
            Gate::OsDiscovery,
            line6_devices::transport::windows_inventory::inventory,
        )
        .map(|items| items.into_iter().map(|d| (d.instance, d.product)).collect())
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        all(target_os = "macos", feature = "usb")
    )))]
    {
        Err("Passive USB inventory is unavailable in this build.".into())
    }
}

#[cfg(all(target_os = "linux", any(test, not(feature = "test-support"))))]
fn linux_inventory(
    source: &dyn crate::device_probe::OsMetadataSource,
    address: impl Fn(&str) -> Option<u8>,
) -> Result<Vec<Bridge>, String> {
    use crate::device_probe::{PODXT_LIVE_USB, VARIAX_USB_INTERFACE, expected_driver_binding};
    let mut bridges = Vec::new();
    for device in source.usb_devices().map_err(|error| error.to_string())? {
        let id = (device.vendor_id, device.product_id);
        let standalone_variax = id == VARIAX_USB_INTERFACE;
        if id != PODXT_LIVE_USB && !standalone_variax {
            continue;
        }
        let address = address(&device.sysfs_name);
        let drivers_ready = standalone_variax || expected_driver_binding(&device);
        let detail = match (address, drivers_ready) {
            (None, _) => Some("USB address unavailable in the OS scan.".into()),
            (_, false) => {
                Some("The expected PODxt Live and Variax drivers are not both bound.".into())
            }
            _ => None,
        };
        bridges.push(Bridge {
            standalone_variax,
            #[cfg(any(test, feature = "usb"))]
            location: address.map(|address| Location {
                standalone_variax,
                path: device.sysfs_name.clone(),
                address,
            }),
            id: device.sysfs_name,
            detail,
        });
    }
    Ok(bridges)
}

fn system_inventory() -> Result<Vec<Bridge>, String> {
    #[cfg(any(test, feature = "test-support"))]
    return Err(TEST_DEVICE_REFUSAL.into());
    #[cfg(all(not(any(test, feature = "test-support")), target_os = "linux"))]
    {
        let source = crate::device_probe::LinuxSysfs::new();
        linux_inventory(&source, |path| source.usb_device_address(path))
    }
    #[cfg(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        target_os = "macos"
    ))]
    return native::mac_inventory();
    #[cfg(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        target_os = "windows"
    ))]
    return native::windows_inventory();
    #[cfg(all(
        not(any(test, feature = "test-support")),
        not(feature = "usb"),
        target_os = "windows"
    ))]
    return Ok(Vec::new());
    #[cfg(all(
        not(any(test, feature = "test-support")),
        not(target_os = "linux"),
        not(target_os = "windows"),
        not(all(feature = "usb", target_os = "macos"))
    ))]
    Err(crate::offline_device_notice()
        .unwrap_or("Device discovery is unavailable in this build.")
        .into())
}

const CONSENT: &str = "Device access declined by default. Use --yes to let Workbench open the selected route and send read-only requests.";

const RECALL_CONSENT: &str = "Channel recall is declined by default. Supply --yes for device access and --confirm to recall the selected channel.";

const PODXT_SELECT_CONSENT: &str = "Use --yes for device access and --confirm to select the channel. Switching leaves unsaved hardware tweaks behind.";

pub fn print_podxt_select_help() -> Result<(), CommandError> {
    outputln!(
        "{PODXT_SELECT_CONSENT}\nUse a channel from 1A to 32D. A saved tone can recall a model on the linked Variax."
    )?;
    Ok(())
}

pub fn print_recall_help() -> Result<(), CommandError> {
    outputln!(
        "{RECALL_CONSENT}\nUse a channel from 1A to 32D. Unsaved playing-tone edits block the switch unless you explicitly add --discard-playing-edits. Use --cancel alone to keep the playing tone. A saved tone can recall a model on the linked Variax.\nPress Ctrl+C to stop and allow checked release."
    )?;
    outputln!(
        "For Variax recall, see 'device recall variax --help' and 'device recall variax-linked --help'."
    )?;
    Ok(())
}

const VARIAX_RECALL_CONSENT: &str = "Recall declined by default. Use --yes to allow device access and --confirm to select the stored sound.";

const VARIAX_SELECT_CONSENT: &str = "Selection declined by default. Use --yes for device access and --confirm to select the stored preset on your verified Variax 600 and PODxt Live rig.";

pub fn print_variax_select_help() -> Result<(), CommandError> {
    outputln!("{VARIAX_SELECT_CONSENT}")?;
    outputln!("Use a guitar bank name and slot 1–5. Quote bank names containing spaces.")?;
    outputln!("Banks: {}", variax::BANKS.join(", "))?;
    outputln!(
        "The command verifies the PODxt Live and Variax identities, then sends one Program Change and reports transport success. This path is closed pending its first owner rig test."
    )?;
    Ok(())
}

pub fn print_variax_recall_help(command: WorkbenchCommand) -> Result<(), CommandError> {
    outputln!("{VARIAX_RECALL_CONSENT}\nPress Ctrl+C to stop and allow checked cleanup.")?;
    if command == WorkbenchCommand::DeviceRecallVariax {
        outputln!("Use a guitar bank name and slot 1–5. Quote bank names that contain spaces.")?;
        outputln!("Banks: {}", variax::BANKS.join(", "))?;
        outputln!(
            "Native recall requires the Live switch, continuous selector evidence and verified program images."
        )?;
    } else {
        outputln!("Select the variax:… unit and a PODxt Live channel such as 1B.")?;
        outputln!(
            "Checked linked recall is disabled. Its diagnostic sequence includes a checked return if selection fails."
        )?;
    }
    Ok(())
}

const STORE_CONSENT: &str = "PODxt Live store is declined by default. Supply --yes for device access and --confirm to store the selected slot.";

fn store_refusal(request: &Request) -> Option<&'static str> {
    if !request.yes || !request.confirm {
        Some(STORE_CONSENT)
    } else if !crate::hardware_gates::STORE_OWNER_APPROVED {
        Some(crate::hardware_gates::PODXT_STORE_APPROVAL_REQUIRED)
    } else {
        None
    }
}

const PODXT_REVIEW_CONSENT: &str =
    "Supply --yes for device access and --confirm for the requested PODxt action.";

fn podxt_review_refusal(request: &Request, action: &PodxtReview) -> Option<&'static str> {
    if !request.yes || !request.confirm {
        Some(PODXT_REVIEW_CONSENT)
    } else if matches!(action, PodxtReview::Store(..))
        && !crate::hardware_gates::podxt_replacement_store_approved()
    {
        Some(crate::hardware_gates::PODXT_STORE_APPROVAL_REQUIRED)
    } else {
        None
    }
}

fn diagnostic_action(command: podxt::ReadCommand) -> PodxtAction {
    match command {
        podxt::ReadCommand::Current => PodxtAction::ReadDiagnosticTone,
        podxt::ReadCommand::Packs => PodxtAction::ReadDiagnosticPacks,
        podxt::ReadCommand::Globals => PodxtAction::ReadDiagnosticGlobals,
        _ => unreachable!("only PODxt diagnostic snapshots"),
    }
}

fn cancel_podxt(action: PodxtAction, trace: &crate::session_log::Operation) -> &'static str {
    use crate::session_log::{Disposition, Endpoint};
    let trace = trace.child(Endpoint::Podxt);
    trace.podxt_action(action, Disposition::Cancelled);
    trace.finished(true);
    match action {
        PodxtAction::CancelDiagnosticRead => "Diagnostic read cancelled.",
        PodxtAction::CancelChannelSwitch => "Kept the playing tone.",
        PodxtAction::DismissLockerChannelReview => "Channel review dismissed.",
        PodxtAction::CloseCurrentStore => "Current-tone store review closed.",
        _ => unreachable!("only PODxt cancellation actions"),
    }
}

pub fn print_store_help() -> Result<(), CommandError> {
    outputln!(
        "{STORE_CONSENT}\nUse a tone slot from 1A to 32D. The candidate comes from the saved slot, or from its own entry in an explicitly supplied backup.\nPress Ctrl+C to cancel before dispatch. After dispatch, wait for the result and checked release."
    )?;
    Ok(())
}

pub fn print_check_help() -> Result<(), CommandError> {
    outputln!(
        "Respond yes separately to each offered step. Enter defaults to No. Ctrl+C stops the check and allows checked release. Use --report to print the sanitized steps 1–2 report or --save-report FILE to save a new copy."
    )?;
    Ok(())
}

pub fn print_backup_help() -> Result<(), CommandError> {
    print_help_notes()?;
    outputln!(
        "Use --skip to decline the startup offer for that family. While a backup runs, progress goes to standard error. The result and saved folder go to standard output. Use --full with variax on Linux to read all program bytes in addition to the library metadata. Variax backups change presets and attempt to switch back."
    )?;
    Ok(())
}

pub fn print_startup_backup_help() -> Result<(), CommandError> {
    print_help_notes()?;
    outputln!(
        "The first verified connection can offer a library backup. Use --startup-backup [DIRECTORY] or --skip-startup-backup to choose without a prompt. Variax backups change presets and attempt to switch back."
    )?;
    Ok(())
}

pub fn print_help_notes() -> Result<(), CommandError> {
    outputln!(
        "{CONSENT}\nUse 'device list' and --unit ID to select a PODxt Live or standalone Variax USB Interface route. The standalone route is hardware untested.\nPress Ctrl+C to stop and allow checked release."
    )?;
    Ok(())
}

const STREAM_CONSENT: &str = "Supply --yes to open the selected device for Follow or the tuner.";

pub fn print_stream_help(command: WorkbenchCommand) -> Result<(), CommandError> {
    outputln!(
        "{STREAM_CONSENT} Use --json for one JSON object per line. Press Ctrl+C to stop and allow checked release."
    )?;
    if command == WorkbenchCommand::DeviceTuner {
        outputln!(
            "The tuner streams note and deviation until you stop it or the PODxt leaves tuner mode."
        )?;
    } else {
        outputln!(
            "For PODxt Live draft replay, provide --draft FILE.l6t --draft-channel CHANNEL --confirm. Follow sends the draft to the working buffer when the device selects that channel. Clean channels follow the device's Program Change without echoing it."
        )?;
        outputln!(
            "For Variax draft replay, provide --draft FILE.vwb or --draft FILE.vwm with --confirm. Modified .vwb slots replay without a prompt. A dirty standalone .vwm asks Save, Discard or Cancel; non-interactive use must supply --if-unsaved save|discard|cancel. Follow downloads the guitar library as the baseline; optionally use --backup DIR to supply a verified backup instead."
        )?;
    }
    Ok(())
}

pub fn run(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    let json =
        command.spec().arguments.contains("--json") && args.iter().any(|arg| arg == "--json");
    let result = run_device(command, args);
    if json
        && let Err(error) = &result
        && !error.reported
        && !error.is_stdout_error()
    {
        let message = Some(error.detail.as_str());
        if matches!(
            command,
            WorkbenchCommand::DeviceFollow
                | WorkbenchCommand::DeviceTuner
                | WorkbenchCommand::DeviceDownload
        ) {
            Envelope::new(error.status, message, Empty {}).print()?;
        } else {
            Envelope::new(error.status, message, ReportFields { units: &[] }).print()?;
        }
        return result.map_err(CommandError::reported);
    }
    result
}

fn require_native_devices() -> Result<(), CommandError> {
    if cfg!(any(test, feature = "test-support")) {
        return Err(CommandError::refused(TEST_DEVICE_REFUSAL));
    }
    Ok(())
}

fn run_device(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    use WorkbenchCommand as W;
    if matches!(
        command,
        W::DeviceVariaxWrite
            | W::DeviceVariaxReadUnmodified
            | W::DeviceVariaxRevert
            | W::DeviceVariaxSync
    ) {
        return variax_sync::run(command, args);
    }
    if matches!(
        command,
        W::DeviceBassReadCurrent | W::DeviceBassReadSlot | W::DeviceBassReadAll
    ) {
        return bass::run(command, args);
    }
    if matches!(command, W::DeviceBassStore | W::DeviceBassLiveEdit) {
        return bass::run_write(command, args);
    }
    if command == W::DeviceSpiderDiagnostic {
        return spider_diagnostic::run(args);
    }
    if command == W::DeviceVariaxConnectTest {
        return connect_test::run(args);
    }
    if command == W::DeviceStringVolume {
        return string_volume::run(args);
    }
    if command == W::DeviceTryCurrentTone {
        let _guard = crate::session_log::start(crate::output_paths::log());
        let trace = crate::session_log::Operation::begin(crate::session_log::Endpoint::Workbench);
        return try_tone::run(args, &trace);
    }

    if command == WorkbenchCommand::DeviceDownload {
        return download::standalone(args);
    }
    if command == W::DeviceBackup
        && let [family, skip] = args
        && skip == "--skip"
    {
        let family = family
            .to_str()
            .filter(|family| matches!(*family, "variax" | "podxt"))
            .ok_or_else(|| CommandError::usage("Choose variax or podxt."))?;
        let root = crate::session_log::default_data_root()
            .ok_or_else(|| CommandError::refused("No local application data directory."))?;
        let _guard = crate::session_log::start(crate::output_paths::log());
        if !crate::startup_backup_decided(&root, family) {
            let trace = crate::session_log::Operation::begin(
                startup_backup::family_action(family).endpoint(),
            );
            startup_backup::remember(&root, family, false, &trace)?;
        }
        outputln!("Startup backup offer skipped.")?;
        return Ok(());
    }
    let request = if command == WorkbenchCommand::DeviceCheck {
        #[cfg(test)]
        return require_native_devices();
        #[cfg(not(test))]
        {
            let _guard = crate::session_log::start(crate::output_paths::log());
            let trace =
                crate::session_log::Operation::begin(crate::session_log::Endpoint::Workbench);
            return check::run(args, &trace);
        }
    } else {
        parse(command, args).map_err(CommandError::usage)?
    };
    let confirmation_required = match request.action {
        Action::Follow => request.follow_draft.is_some(),
        _ => command.spec().arguments.contains("--confirm"),
    };
    if matches!(request.action, Action::List)
        || (request.yes && (request.confirm || !confirmation_required))
    {
        require_native_devices()?;
    }
    let _guard = crate::session_log::start(crate::output_paths::log());
    let trace = crate::session_log::Operation::begin(crate::session_log::Endpoint::Workbench);
    if let Action::CancelPodxt(action) = request.action {
        return output(
            Report::failed(CommandError::cancelled(cancel_podxt(action, &trace))),
            request.json,
        );
    }
    if matches!(request.action, Action::Follow | Action::Tuner) {
        #[cfg(all(
            not(test),
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        {
            let mut terminal = None;
            let result = startup_backup::run_stream(
                &request,
                &trace,
                system_inventory,
                &native::Native,
                crate::session_log::default_data_root().as_deref(),
                |unit| startup_backup::choose_at_terminal(unit, request.json),
                |unit, event| {
                    event.write(
                        unit,
                        request.json,
                        request.analog,
                        &mut std::io::stdout().lock(),
                    )?;
                    if let Some(detail) = event.error() {
                        terminal = Some(CommandError::new(event.status(), detail).reported());
                    }
                    Ok(())
                },
            );
            return match (terminal, result) {
                (Some(outcome), _) => Err(outcome),
                (_, result) => result,
            };
        }
        #[cfg(not(all(
            not(test),
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        return Err(CommandError::refused(if request.yes {
            "Follow and the tuner require a supported USB build."
        } else {
            STREAM_CONSENT
        }));
    }
    let report = match &request.action {
        Action::List => {
            #[cfg(not(any(test, feature = "test-support")))]
            {
                match passive_line6_inventory() {
                    Ok(passive) => {
                        let mut report = discover(&trace, system_inventory).map_or_else(
                            |detail| Report::failed(admission_error(detail)),
                            |found| list(&found),
                        );
                        for (id, product) in passive {
                            use crate::device_probe::{Line6Product, classify_line6_usb};
                            use crate::session_log::{
                                ConnectionOutcome, ConnectionReason, ConnectionRoute,
                                ConnectionStage,
                            };
                            let reason = match classify_line6_usb(0x0e41, product) {
                                Some(Line6Product::Admitted) => ConnectionReason::Line6Admitted,
                                Some(Line6Product::SupportedPendingRoute(_)) => {
                                    ConnectionReason::Line6SupportedPendingRoute
                                }
                                Some(Line6Product::Known(names)) if names.len() > 1 => {
                                    ConnectionReason::Line6Ambiguous
                                }
                                Some(Line6Product::Known(_)) => {
                                    ConnectionReason::Line6KnownUnsupported
                                }
                                Some(Line6Product::Unknown) => ConnectionReason::Line6Unknown,
                                None => continue,
                            };
                            trace.connection_reason(
                                ConnectionRoute::Unspecified,
                                ConnectionStage::Presence,
                                ConnectionOutcome::Observed,
                                reason,
                            );
                            #[cfg(not(target_os = "windows"))]
                            if matches!(product, 0x4650 | 0x534d) {
                                continue;
                            }
                            if let Some(unit) = passive_unit(id, 0x0e41, product) {
                                report.units.push(unit);
                            }
                        }
                        report
                    }
                    Err(error) => Report::failed(admission_error(error)),
                }
            }
            #[cfg(any(test, feature = "test-support"))]
            {
                discover(&trace, system_inventory).map_or_else(
                    |detail| Report::failed(admission_error(detail)),
                    |found| list(&found),
                )
            }
        }
        _ => {
            #[cfg(all(
                not(test),
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            ))]
            {
                startup_backup::run(
                    &request,
                    &trace,
                    system_inventory,
                    &native::Native,
                    crate::session_log::default_data_root().as_deref(),
                    |unit| startup_backup::choose_at_terminal(unit, request.json),
                )?
            }
            #[cfg(not(all(
                not(test),
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )))]
            {
                if let Action::PodxtEdit(edit) = request.action {
                    return output(
                        podxt_edit::unsupported(&request, edit, &trace),
                        request.json,
                    );
                }
                Report::failed(CommandError::refused(match &request.action {
                    Action::Recall(_) if !request.yes || !request.confirm => RECALL_CONSENT,
                    Action::Recall(_) => "Channel recall requires a supported USB build.",
                    Action::SelectPodxt(_) if !request.yes || !request.confirm => {
                        PODXT_SELECT_CONSENT
                    }
                    Action::SelectPodxt(_) => "Channel selection requires a supported USB build.",
                    Action::Store(..) => store_refusal(&request)
                        .unwrap_or("PODxt Live store requires a supported USB build."),
                    Action::PodxtReview(action) => {
                        use crate::session_log::{Disposition, Endpoint};
                        let trace = trace.child(Endpoint::Podxt);
                        trace.podxt_action(action.intent(), Disposition::Blocked);
                        trace.finished(false);
                        podxt_review_refusal(&request, action)
                            .unwrap_or("PODxt Live review requires a supported USB build.")
                    }
                    Action::SelectVariax(_) => {
                        use crate::{
                            hardware_gates::run_variax_preset_select,
                            session_log::{Disposition, Endpoint},
                        };
                        let trace = trace.child(Endpoint::Variax);
                        record_variax_select(&trace, Disposition::Blocked);
                        trace.finished(false);
                        let error = if request.yes && request.confirm {
                            run_variax_preset_select::<()>(|| {
                                Err("Variax preset selection requires a supported USB build."
                                    .into())
                            })
                            .unwrap_err()
                        } else {
                            VARIAX_SELECT_CONSENT.into()
                        };
                        return output(Report::failed(CommandError::refused(error)), request.json);
                    }
                    action if action.is_variax_recall() => {
                        if request.yes && request.confirm {
                            "Variax recall requires a supported USB build."
                        } else {
                            VARIAX_RECALL_CONSENT
                        }
                    }
                    Action::PodxtDiagnostic(command) => {
                        use crate::session_log::{Disposition, Endpoint};
                        let trace = trace.child(Endpoint::Podxt);
                        trace.podxt_action(diagnostic_action(*command), Disposition::Blocked);
                        trace.finished(false);
                        if request.yes {
                            crate::LIVE_READS_UNAVAILABLE
                        } else {
                            CONSENT
                        }
                    }
                    _ if request.yes => {
                        "Device verification and reads require a supported USB build."
                    }
                    _ => CONSENT,
                }))
            }
        }
    };
    output(report, request.json)
}

fn record_variax_select(
    trace: &crate::session_log::Operation,
    outcome: crate::session_log::Disposition,
) {
    use crate::session_log::{Command, EditorAction};
    trace.variax_editor(
        EditorAction::CommandResult {
            command: Command::SelectDevicePreset,
        },
        outcome,
    );
}

fn output(report: Report, json: bool) -> Result<(), CommandError> {
    outputln!("{}", report.render(json)?)?;
    let status = report.status();
    match report.error {
        Some(mut error) => {
            error.status = status;
            Err(error.reported())
        }
        None => Ok(()),
    }
}

fn admission_error(detail: String) -> CommandError {
    if (detail.starts_with("hardware gate ")
        && detail.ends_with("is locked; no device operation was attempted"))
        || matches!(
            detail.as_str(),
            "Stored Variax recall is closed by the editor Live switch."
                | "Checked linked recall uses a separate diagnostic sequence and is disabled."
                | "Several units match. Run 'device list' and specify --unit ID."
                | "No matching device unit. Run 'device list' to see available IDs."
                | "Device Check does not offer that backup on this platform."
                | "The library backup requires the USB feature."
        )
    {
        CommandError::refused(detail)
    } else {
        detail.into()
    }
}

fn discover(
    trace: &crate::session_log::Operation,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
) -> Result<Vec<Bridge>, String> {
    use crate::{
        hardware_gates::{Gate, run_if_unlocked},
        session_log::{ConnectionOutcome as Outcome, ConnectionRoute, ConnectionStage},
    };
    let record =
        |outcome| trace.connection(ConnectionRoute::Unspecified, ConnectionStage::Scan, outcome);
    record(Outcome::Started);
    let result = run_if_unlocked(Gate::OsDiscovery, inventory);
    record(match &result {
        Ok(bridges) if bridges.is_empty() => Outcome::NoDevice,
        Ok(_) => Outcome::Observed,
        Err(_) => Outcome::Failed,
    });
    result
}
