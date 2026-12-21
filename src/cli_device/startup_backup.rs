//! Terminal presentation of the shared first-connection library backup offer.

use super::*;
use crate::session_log::{DeviceCheckAuxAction, DeviceCheckAuxEvent, Disposition, Operation};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Choice {
    Backup(Option<PathBuf>),
    Skip,
}

/// Parse the startup decision independently of each command's own consent flags.
pub(super) fn extract_choice(
    args: &[OsString],
) -> Result<(Vec<OsString>, Option<Choice>), CommandError> {
    let mut rest = Vec::new();
    let mut choice = None;
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        let selection = match arg.to_str() {
            Some("--skip-startup-backup") => Choice::Skip,
            Some("--startup-backup") => {
                let has_folder = args.peek().is_some_and(|value| {
                    !value.is_empty() && !value.as_encoded_bytes().starts_with(b"-")
                });
                Choice::Backup(has_folder.then(|| args.next().expect("peeked folder").into()))
            }
            _ => {
                rest.push(arg.clone());
                continue;
            }
        };
        if choice.replace(selection).is_some() {
            return Err(CommandError::usage(
                "Choose either --startup-backup [DIRECTORY] or --skip-startup-backup once.",
            ));
        }
    }
    Ok((rest, choice))
}

pub(super) fn family_action(family: &str) -> DeviceCheckAuxAction {
    match family {
        "variax" => DeviceCheckAuxAction::VariaxBackup,
        "podxt" => DeviceCheckAuxAction::PodxtBackup,
        _ => unreachable!("supported library backup family"),
    }
}

pub(super) fn remember(
    root: &Path,
    family: &str,
    accepted: bool,
    trace: &Operation,
) -> Result<(), CommandError> {
    let action = family_action(family);
    trace.device_check_aux(
        action,
        DeviceCheckAuxEvent::StartupSelection { selected: accepted },
        Disposition::Applied,
    );
    let saved = crate::remember_startup_backup_offer(root, &[(family, accepted)]);
    trace.device_check_aux(
        action,
        DeviceCheckAuxEvent::StartupChoice { accepted },
        match (&saved, accepted) {
            (Err(_), _) => Disposition::Failed,
            (Ok(()), true) => Disposition::Accepted,
            (Ok(()), false) => Disposition::Cancelled,
        },
    );
    saved.map_err(CommandError::refused)
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn run<B: super::workflow::Backend>(
    request: &Request,
    trace: &Operation,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    root: Option<&Path>,
    choose: impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
) -> Result<Report, CommandError> {
    let Some(root) = root.filter(|_| request.action.admits_startup_backup()) else {
        return Ok(super::workflow::run(request, trace, inventory, backend));
    };
    let mut observed = Vec::new();
    let mut report = super::workflow::run(
        request,
        trace,
        || {
            let bridges = inventory()?;
            observed.clone_from(&bridges);
            Ok(bridges)
        },
        backend,
    );
    if request.action.admits_podxt_one_shot_backup() {
        finish_one_shot(
            request,
            &mut report,
            &observed,
            root,
            trace,
            backend,
            choose,
        );
        return Ok(report);
    }
    offer(
        request.startup_backup.as_ref(),
        &mut report,
        root,
        trace,
        choose,
        |backup, trace| {
            // Reuse the verified attachment coordinates. The native opener
            // checks that the attachment is still current before opening it.
            super::workflow::run(backup, trace, || Ok(observed.clone()), backend)
        },
    )?;
    Ok(report)
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn finish_one_shot<B: super::workflow::Backend>(
    request: &Request,
    report: &mut Report,
    observed: &[Bridge],
    root: &Path,
    trace: &Operation,
    backend: &B,
    choose: impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
) {
    let [unit] = report.units.as_mut_slice() else {
        return;
    };
    // These action-specific success states are published after verified
    // identity and checked release, including for sends and previews.
    let expected = match request.action {
        Action::SelectPodxt(_) => State::Sent,
        Action::PodxtEdit(podxt_edit::Request::Stage(_)) => State::Staged,
        _ => State::Verified,
    };
    if report.error.is_some() || backend.stopping() || unit.state != expected {
        return;
    }
    let Some(id) = unit.id.strip_prefix("podxt:") else {
        return;
    };
    let Some(bridge) = observed
        .iter()
        .find(|bridge| bridge.id == id && bridge.location.is_some() && !bridge.standalone_variax)
    else {
        return;
    };
    match after_verified(
        DeviceFamily::PodXt,
        bridge,
        root,
        trace,
        request.startup_backup.as_ref(),
        backend,
        choose,
    ) {
        Ok(Some(mut backup)) => {
            if let Some(backup_unit) = backup.units.pop() {
                unit.backup = backup_unit.backup;
                if let Some(detail) = backup_unit.detail {
                    match (&mut backup.error, &mut unit.detail) {
                        (Some(error), _) => error.detail = detail,
                        (None, Some(primary)) => {
                            primary.push('\n');
                            primary.push_str(&detail);
                        }
                        (None, None) => unit.detail = Some(detail),
                    }
                }
            }
            report.error = backup.error;
        }
        Ok(None) => {}
        Err(error) => report.error = Some(error),
    }
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn offer(
    decision: Option<&Choice>,
    report: &mut Report,
    root: &Path,
    trace: &Operation,
    mut choose: impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
    mut backup: impl FnMut(&Request, &Operation) -> Report,
) -> Result<(), CommandError> {
    if report
        .units
        .iter()
        .any(|unit| matches!(unit.state, State::CleanupFailed | State::Cancelled))
    {
        return Ok(());
    }
    // Report rows describe the exact units that passed identity and checked
    // release. A parent verified solely to reach a guitar is not a selected unit.
    for unit in &mut report.units {
        if unit.state != State::Verified {
            continue;
        }
        let Some(request) = resolve(unit, decision, root, trace, &mut choose)? else {
            continue;
        };
        let trace = trace.child(family_action(unit.family).endpoint());
        let result = backup(&request, &trace);
        let status = result.status();
        if let Some(backup_unit) = result.units.into_iter().next() {
            unit.backup = backup_unit.backup;
            unit.detail = backup_unit.detail;
            unit.state = backup_unit.state;
        }
        if let Some(mut error) = result.error {
            error.status = status;
            if unit.detail.is_none() {
                unit.detail = Some(error.detail.clone());
            }
            report.error = Some(error);
            break;
        }
    }
    Ok(())
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn resolve(
    unit: &UnitReport,
    decision: Option<&Choice>,
    root: &Path,
    trace: &Operation,
    choose: &mut impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
) -> Result<Option<Request>, CommandError> {
    let family = match unit.family {
        "variax" => DeviceFamily::VariaxWorkbench,
        "podxt" => DeviceFamily::PodXt,
        _ => return Ok(None),
    };
    if !super::workflow::backup::offered(Some(family), false)
        || crate::startup_backup_decided(root, unit.family)
    {
        return Ok(None);
    }
    let action = family_action(unit.family);
    let trace = trace.child(action.endpoint());
    trace.device_check_aux(
        action,
        DeviceCheckAuxEvent::StartupOffer,
        Disposition::Accepted,
    );
    let Some(choice) = (match decision {
        Some(choice) => Some(choice.clone()),
        None => choose(unit)?,
    }) else {
        return Ok(None);
    };
    remember(
        root,
        unit.family,
        matches!(choice, Choice::Backup(_)),
        &trace,
    )?;
    let Choice::Backup(destination) = choice else {
        return Ok(None);
    };
    let mut request = Request::new(Action::Backup, Some(family));
    request.unit = Some(unit.id.clone());
    request.output = destination;
    request.yes = true;
    Ok(Some(request))
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn run_stream<B: super::workflow::Backend>(
    request: &Request,
    trace: &Operation,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    root: Option<&Path>,
    mut choose: impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
    emit: impl FnMut(&str, super::workflow::stream::Event) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    super::workflow::stream::run_with_offer(request, trace, inventory, backend, emit, |unit| {
        match root {
            Some(root) => resolve(
                unit,
                request.startup_backup.as_ref(),
                root,
                trace,
                &mut choose,
            ),
            None => Ok(None),
        }
    })
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn after_verified<B: super::workflow::Backend>(
    family: DeviceFamily,
    bridge: &Bridge,
    root: &Path,
    trace: &Operation,
    decision: Option<&Choice>,
    backend: &B,
    choose: impl FnMut(&UnitReport) -> Result<Option<Choice>, CommandError>,
) -> Result<Option<Report>, CommandError> {
    let mut report = super::list(std::slice::from_ref(bridge));
    report.units.retain(|unit| unit.family == family_id(family));
    let Some(unit) = report.units.first_mut() else {
        return Ok(None);
    };
    unit.state = State::Verified;
    offer(
        decision,
        &mut report,
        root,
        trace,
        choose,
        |request, trace| super::workflow::run(request, trace, || Ok(vec![bridge.clone()]), backend),
    )?;
    Ok(
        (report.error.is_some() || report.units.iter().any(|unit| unit.backup.is_some()))
            .then_some(report),
    )
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn write_alternate(
    report: Option<Report>,
    terminal: &mut dyn std::io::Write,
) -> Result<(), CommandError> {
    if let Some(report) = report {
        let execution = if report
            .units
            .iter()
            .any(|unit| unit.state == State::CleanupFailed)
        {
            crate::cli_output::ExecutionFailure::CleanupFailed
        } else if report
            .units
            .iter()
            .any(|unit| unit.state == State::Cancelled)
        {
            crate::cli_output::ExecutionFailure::Cancelled
        } else {
            crate::cli_output::ExecutionFailure::Failed
        };
        let rendered = report
            .render(false)
            .map_err(|error| error.with_execution_failure(execution))?;
        writeln!(terminal, "{rendered}").map_err(|error| {
            CommandError::from(error.to_string()).with_execution_failure(execution)
        })?;
        let status = report.status();
        if let Some(mut error) = report.error {
            error.status = status;
            return Err(error.with_execution_failure(execution).reported());
        }
    }
    Ok(())
}

#[cfg(all(
    not(test),
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn choose_at_terminal(
    unit: &UnitReport,
    json: bool,
) -> Result<Option<Choice>, CommandError> {
    use std::io::{self, IsTerminal};

    let interactive = !json && io::stdin().is_terminal() && io::stderr().is_terminal();
    let stopping = || super::native::STOP.load(std::sync::atomic::Ordering::Relaxed);
    let mut errors = io::stderr().lock();
    if !interactive {
        return prompt(unit, None::<&mut io::StdinLock<'_>>, &mut errors, stopping);
    }
    prompt(unit, Some(&mut io::stdin().lock()), &mut errors, stopping)
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn prompt(
    unit: &UnitReport,
    input: Option<&mut (impl std::io::BufRead + ?Sized)>,
    output: &mut (impl std::io::Write + ?Sized),
    stopping: impl Fn() -> bool,
) -> Result<Option<Choice>, CommandError> {
    let io_error = |error: std::io::Error| {
        if error.kind() == std::io::ErrorKind::Interrupted && stopping() {
            CommandError::cancelled("Startup backup choice cancelled.")
        } else {
            format!("Startup backup prompt: {error}").into()
        }
    };
    let Some(input) = input else {
        writeln!(
            output,
            "First connection to {} ({}). To back up or skip, run device status --unit {} --yes with --startup-backup [DIRECTORY] or --skip-startup-backup.",
            unit.model, unit.id, unit.id,
        )
        .map_err(io_error)?;
        return Ok(None);
    };
    write!(
        output,
        "Back up the {} library? [y/n, Enter to decide later] ",
        unit.model
    )
    .and_then(|()| output.flush())
    .map_err(io_error)?;
    let answer = read_answer(input, &stopping).map_err(io_error)?;
    match answer.trim().to_ascii_lowercase().as_str() {
        "n" | "no" => Ok(Some(Choice::Skip)),
        "y" | "yes" => {
            if unit.family == "variax" {
                writeln!(output, "The guitar changes presets while it is backed up.")
                    .map_err(io_error)?;
            }
            write!(output, "Backup destination folder [Enter for default]: ")
                .and_then(|()| output.flush())
                .map_err(io_error)?;
            let answer = read_answer(input, &stopping).map_err(io_error)?;
            let path = answer.trim();
            Ok(Some(Choice::Backup(
                (!path.is_empty()).then(|| path.into()),
            )))
        }
        _ => Ok(None),
    }
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn read_answer(
    input: &mut (impl std::io::BufRead + ?Sized),
    stopping: impl Fn() -> bool,
) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};
    let mut answer = Vec::new();
    loop {
        if stopping() {
            return Err(Error::new(
                ErrorKind::Interrupted,
                "Backup choice cancelled.",
            ));
        }
        match input.fill_buf() {
            Ok([]) => break,
            Ok(bytes) => {
                let newline = bytes.iter().position(|byte| *byte == b'\n');
                let used = newline.map_or(bytes.len(), |index| index + 1);
                answer.extend_from_slice(&bytes[..used]);
                input.consume(used);
                if newline.is_some() {
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    String::from_utf8(answer).map_err(|error| Error::new(ErrorKind::InvalidData, error))
}
