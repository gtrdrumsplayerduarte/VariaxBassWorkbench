use super::*;
use crate::outputln;
use crate::{
    families::variax::diagnostics::{Command, Decision, Dialog, EditorAction},
    session_log::{Disposition, Endpoint, Operation, WidgetInput},
    variax_device_sync::Action,
};
use line6_devices::family::variax::Preset;
use std::path::PathBuf;

const CONSENT: &str = "Variax library actions are declined by default. Supply --yes for device access and --confirm for the named models or bank names.";

#[derive(Debug)]
pub(super) struct Request {
    pub action: Action,
    pub draft: PathBuf,
    pub destination: PathBuf,
    pub slots: Vec<Preset>,
    pub banks: Vec<u8>,
    pub playing_slot: Option<Preset>,
    pub playing_model: Option<PathBuf>,
    pub unit: Option<String>,
    pub json: bool,
    pub yes: bool,
    pub confirm: bool,
    pub cancel: bool,
}

pub(super) fn parse(command: WorkbenchCommand, args: &[OsString]) -> Result<Request, String> {
    use WorkbenchCommand as W;
    let action = match command {
        W::DeviceVariaxWrite => Action::WriteSelected,
        W::DeviceVariaxSync => Action::Sync,
        W::DeviceVariaxReadUnmodified | W::DeviceVariaxRevert => Action::ReadUnmodified,
        _ => unreachable!("Variax library command"),
    };
    let usage = || format!("Usage: variax-workbench {}", command.spec().usage());
    let mut args = args.iter();
    let read_slot = |args: &mut std::slice::Iter<'_, OsString>| {
        let index = |value: Option<&OsString>| value?.to_str()?.parse::<u8>().ok();
        index(args.next())
            .zip(index(args.next()))
            .and_then(|(bank, slot)| Preset::new(bank, slot))
    };
    let mut request = Request {
        action,
        draft: PathBuf::new(),
        destination: PathBuf::new(),
        slots: Vec::new(),
        banks: Vec::new(),
        playing_slot: None,
        playing_model: None,
        unit: None,
        json: false,
        yes: false,
        confirm: false,
        cancel: false,
    };
    if let [cancel, rest @ ..] = args.as_slice()
        && cancel == "--cancel"
        && matches!(rest, [] | [_])
        && rest.iter().all(|arg| arg == "--json")
    {
        request.cancel = true;
        request.json = !rest.is_empty();
        return Ok(request);
    }
    let path = |value: Option<&OsString>| {
        value
            .filter(|value| !value.is_empty() && !value.as_encoded_bytes().starts_with(b"-"))
            .map(PathBuf::from)
            .ok_or_else(usage)
    };
    request.draft = path(args.next())?;
    if !action.writes()
        || args
            .as_slice()
            .first()
            .is_some_and(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
    {
        request.destination = path(args.next())?;
    }
    while let Some(option) = args.next() {
        match option.to_str() {
            Some("--slot") => {
                let position = read_slot(&mut args)
                    .ok_or("Use --slot BANK SLOT with bank 0–11 and slot 0–4.")?;
                if request.slots.contains(&position) {
                    return Err("Each Variax slot may be specified only once.".into());
                }
                request.slots.push(position);
            }
            Some("--bank") => {
                let bank = args
                    .next()
                    .and_then(|value| value.to_str()?.parse::<u8>().ok())
                    .filter(|&bank| Preset::new(bank, 0).is_some())
                    .ok_or("Use --bank BANK with bank 0–11.")?;
                if request.banks.contains(&bank) {
                    return Err("Each Variax bank name may be specified only once.".into());
                }
                request.banks.push(bank);
            }
            Some("--playing-slot") if request.playing_slot.is_none() => {
                request.playing_slot = Some(
                    read_slot(&mut args)
                        .ok_or("Use --playing-slot BANK SLOT with bank 0–11 and slot 0–4.")?,
                );
            }
            Some("--playing-model") if request.playing_model.is_none() => {
                request.playing_model = Some(path(args.next())?);
            }
            Some("--unit") if request.unit.is_none() => {
                request.unit = Some(
                    args.next()
                        .and_then(|value| value.to_str())
                        .filter(|id| !id.is_empty() && !id.starts_with('-'))
                        .ok_or_else(usage)?
                        .to_owned(),
                );
            }
            Some("--yes") if !request.yes => request.yes = true,
            Some("--confirm") if !request.confirm => request.confirm = true,
            Some("--json") if !request.json => request.json = true,
            _ => return Err(usage()),
        }
    }
    if request.slots.is_empty() && request.banks.is_empty() {
        return Err(usage());
    }
    request
        .slots
        .sort_by_key(|position| (position.bank(), position.slot()));
    request.banks.sort_unstable();
    Ok(request)
}

impl Request {
    pub(super) fn refusal(&self) -> Option<&'static str> {
        if self.action.writes()
            && !self.banks.is_empty()
            && let Some(reason) = crate::variax_device_sync::bank_name_store_refusal()
        {
            return Some(reason);
        }
        self.action
            .refusal()
            .or_else(|| (!self.yes || !self.confirm).then_some(CONSENT))
    }
}

pub(super) fn run(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    let _guard = crate::session_log::start(crate::output_paths::log());
    let (report, json) = dispatch(
        command,
        args,
        super::require_native_devices,
        |request, trace| {
            #[cfg(all(not(test), feature = "usb", target_os = "linux"))]
            {
                let data_root = crate::session_log::default_data_root();
                workflow::variax_sync::run(
                    request,
                    trace,
                    system_inventory,
                    &native::Native,
                    data_root.as_deref(),
                )
            }
            #[cfg(not(all(not(test), feature = "usb", target_os = "linux")))]
            {
                let _ = (request, trace);
                Report::failed(CommandError::refused(
                    "Variax library device actions are unavailable in this build.",
                ))
            }
        },
    )?;
    if report.units.is_empty() && report.error.is_none() && !json {
        outputln!("No selected draft models need to be written.")?;
        return Ok(());
    }
    output(report, json)
}

fn dispatch(
    command: WorkbenchCommand,
    args: &[OsString],
    admit: impl FnOnce() -> Result<(), CommandError>,
    execute: impl FnOnce(&Request, &Operation) -> Report,
) -> Result<(Report, bool), CommandError> {
    let request = parse(command, args).map_err(CommandError::usage)?;
    if request.yes && request.confirm {
        admit()?;
    }
    let trace = Operation::begin(Endpoint::Variax);
    let record_command = |disposition| {
        let command = match command {
            WorkbenchCommand::DeviceVariaxRevert => Command::RevertSlot,
            _ => request.action.command(),
        };
        trace.variax_editor(
            EditorAction::Command {
                command,
                input: WidgetInput::Other,
            },
            disposition,
        );
    };
    let decision = |decision, disposition| {
        trace.variax_editor(
            EditorAction::Decision {
                dialog: Dialog::Sync,
                decision,
                input: WidgetInput::Other,
            },
            disposition,
        );
    };
    let report = if request.cancel {
        record_command(Disposition::Cancelled);
        decision(Decision::Cancel, Disposition::Cancelled);
        Report::failed(CommandError::cancelled("Variax library action cancelled."))
    } else if let Some(reason) = request.refusal() {
        record_command(Disposition::Blocked);
        decision(Decision::Confirm, Disposition::Blocked);
        Report::failed(CommandError::refused(reason))
    } else {
        record_command(Disposition::Accepted);
        for (bank, slot) in request.banks.iter().map(|&bank| (bank, None)).chain(
            request
                .slots
                .iter()
                .map(|position| (position.bank(), Some(position.slot()))),
        ) {
            trace.variax_editor(
                EditorAction::SyncRow {
                    command: Command::SelectSyncRow,
                    bank: usize::from(bank),
                    slot: slot.map(usize::from),
                    selected: true,
                    input: WidgetInput::Other,
                },
                Disposition::Accepted,
            );
        }
        decision(
            if request.action.writes() {
                Decision::Write
            } else {
                Decision::ReadUnmodified
            },
            Disposition::Accepted,
        );
        decision(Decision::Confirm, Disposition::Accepted);
        let report = execute(&request, &trace);
        #[cfg(any(
            test,
            all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )
        ))]
        let cancelled = report
            .units
            .iter()
            .any(|unit| unit.state == State::Cancelled);
        #[cfg(not(any(
            test,
            all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )
        )))]
        let cancelled = false;
        if cancelled {
            decision(Decision::Cancel, Disposition::Cancelled);
            record_command(Disposition::Cancelled);
        } else {
            record_command(if report.error.is_none() {
                Disposition::Applied
            } else {
                Disposition::Failed
            });
        }
        report
    };
    trace.finished(report.error.is_none());
    Ok((report, request.json))
}

#[derive(Debug, Serialize)]
pub(super) struct ResultRow {
    #[cfg(all(test, feature = "test-support"))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub electric: Option<serde_json::Value>,
    pub verified: Vec<(u8, u8)>,
    pub pending: Vec<(u8, u8)>,
    pub store_unknown: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reloaded_banks: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sent_banks: Vec<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bank_store_unknown: bool,
    pub output: Option<String>,
}

pub fn print_help() -> Result<(), CommandError> {
    outputln!(
        "{CONSENT}\nUse --slot BANK SLOT with zero-based indices (bank 0–11, slot 0–4). Use --bank BANK to select a bank name independently. Repeat either flag to select several rows. Use --unit ID from 'device list' when several guitars match. Ctrl+C stops remaining work and releases the route."
    )?;
    Ok(())
}

#[cfg(all(test, feature = "test-support"))]
fn read_electric_fake_json<L: line6_devices::session::Link>(
    request: &Request,
    source: line6_devices::family::variax::electric_read::Source,
    session: line6_devices::session::Session<'_, L>,
    identity: &line6_devices::identity::Identity,
    release: impl FnOnce(L) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    use line6_devices::family::variax::electric_read::ReadResult;

    if request.cancel
        || request.refusal().is_some()
        || request.slots.len() != 1
        || !request.banks.is_empty()
    {
        let close = release(session.link);
        return match close {
            Ok(()) => Err("A confirmed single Variax slot is required.".into()),
            Err(error) => Err(format!("Read refused; checked release failed: {error}")),
        };
    }
    let result = crate::variax_device_sync::read_electric_fake(
        request.action,
        session,
        identity,
        request.slots[0],
        source,
        release,
    )?;
    Ok(match result {
        ReadResult::Factory(words) => serde_json::json!({
            "kind": "factory_partial",
            "valid_span": { "start_word": 0, "word_count": words.len() },
            "words": words,
        }),
        ReadResult::Editable(bytes) => serde_json::json!({
            "kind": "editable_complete",
            "valid_span": { "start_word": 0, "word_count": 1092 },
            "program": bytes.as_slice(),
        }),
    })
}

#[cfg(all(test, feature = "test-support"))]
mod electric_read_tests {
    use super::*;
    use crate::variax_device_sync::electric_fixture::{Fake, identity};
    use line6_devices::{
        family::variax::electric_read::Source,
        session::{Quiet, Session},
    };

    #[test]
    fn cli_typed_read_reports_kind_and_span_only_after_checked_release() {
        let args = [
            "draft.vwb",
            "new.vwb",
            "--slot",
            "1",
            "0",
            "--yes",
            "--confirm",
            "--json",
        ]
        .map(OsString::from);
        for source in [Source::Factory, Source::Editable] {
            for fail in [false, true] {
                let (report, json) = dispatch(
                    WorkbenchCommand::DeviceVariaxReadUnmodified,
                    &args,
                    || Ok(()),
                    |request, _trace| {
                        assert_eq!(request.action, Action::ReadUnmodified);
                        let (link, closed) = Fake::new(source == Source::Factory, fail);
                        let mut log = Quiet;
                        let session = Session::new(link, &request.action, &mut log);
                        let result = read_electric_fake_json(
                            request,
                            source,
                            session,
                            &identity(),
                            Fake::finish,
                        );
                        assert!(closed.get());
                        match result {
                            Err(error) => Report::failed(error),
                            Ok(electric) => Report {
                                units: vec![UnitReport {
                                    id: "synthetic".into(),
                                    family: "variax",
                                    model: "synthetic 500/700",
                                    firmware: None,
                                    route: "fake",
                                    state: State::Verified,
                                    operations: vec!["read"],
                                    detail: None,
                                    settings: None,
                                    recall: None,
                                    tone: None,
                                    diagnostic: None,
                                    backup: None,
                                    edit: None,
                                    stored_slot: None,
                                    variax_recall: None,
                                    variax_sync: Some(ResultRow {
                                        electric: Some(electric),
                                        verified: vec![],
                                        pending: vec![],
                                        store_unknown: false,
                                        reloaded_banks: vec![],
                                        sent_banks: vec![],
                                        bank_store_unknown: false,
                                        output: None,
                                    }),
                                }],
                                error: None,
                            },
                        }
                    },
                )
                .unwrap();
                assert!(json);
                let rendered: serde_json::Value =
                    serde_json::from_str(&report.render(json).unwrap()).unwrap();
                if fail {
                    assert!(report.error.is_some());
                    assert!(rendered["units"].as_array().unwrap().is_empty());
                } else {
                    assert!(report.error.is_none());
                    let electric = &rendered["units"][0]["variax_sync"]["electric"];
                    match source {
                        Source::Factory => {
                            assert_eq!(electric["kind"], "factory_partial");
                            assert_eq!(electric["valid_span"]["word_count"], 873);
                            assert_eq!(electric["words"].as_array().unwrap().len(), 873);
                            assert!(electric.get("program").is_none());
                        }
                        Source::Editable => {
                            assert_eq!(electric["kind"], "editable_complete");
                            assert_eq!(electric["valid_span"]["word_count"], 1092);
                            assert_eq!(electric["program"].as_array().unwrap().len(), 3276);
                            assert!(electric.get("words").is_none());
                        }
                    }
                }
            }
        }
    }
}
