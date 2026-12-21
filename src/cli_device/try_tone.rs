use super::{CommandError, Status, startup_backup};
use crate::{
    device_probe::Consent,
    session_log::{DeviceCheckAuxAction, DeviceCheckAuxEvent, Disposition, Endpoint, Operation},
};
use std::ffi::OsString;

const ACTION: DeviceCheckAuxAction = DeviceCheckAuxAction::TryCurrentTone;

pub(super) fn run(args: &[OsString], trace: &Operation) -> Result<(), CommandError> {
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    return run_attached(
        args,
        trace,
        || {
            super::require_native_devices().map_err(|error| error.detail)?;
            super::system_inventory()
        },
        &super::native::Native,
        crate::session_log::default_data_root().as_deref(),
        |unit| startup_backup::choose_at_terminal(unit, false),
        &mut std::io::stdout().lock(),
    );

    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    run_with(args, trace, |_, _, _| {
        super::require_native_devices().map_err(|error| (Disposition::Blocked, error.detail))?;
        Err((
            Disposition::Blocked,
            "this build does not open a device for a tone check; nothing was sent".into(),
        ))
    })
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn run_attached<B: super::workflow::Backend>(
    args: &[OsString],
    trace: &Operation,
    inventory: impl FnOnce() -> Result<Vec<super::Bridge>, String>,
    backend: &B,
    root: Option<&std::path::Path>,
    choose: impl FnMut(&super::UnitReport) -> Result<Option<startup_backup::Choice>, CommandError>,
    terminal: &mut impl std::io::Write,
) -> Result<(), CommandError> {
    let (summary, bridge, choice) = run_with(args, trace, |unit, choice, trace| {
        super::workflow::try_tone::run(unit, trace, inventory, backend)
            .map(|(summary, bridge)| (summary, bridge, choice))
    })?;
    crate::cli_output::write_output(terminal, format_args!("{summary}\n"))?;
    if let Some(root) = root {
        let backup = startup_backup::after_verified(
            super::DeviceFamily::PodXt,
            &bridge,
            root,
            trace,
            choice.as_ref(),
            backend,
            choose,
        )?;
        startup_backup::write_alternate(backup, terminal)?;
    }
    Ok(())
}

pub(super) fn run_with<T>(
    args: &[OsString],
    trace: &Operation,
    execute: impl FnOnce(
        Option<&str>,
        Option<startup_backup::Choice>,
        &Operation,
    ) -> Result<T, (Disposition, String)>,
) -> Result<T, CommandError> {
    let trace = trace.child(Endpoint::Podxt);
    let record = |event, disposition| trace.device_check_aux(ACTION, event, disposition);
    record(DeviceCheckAuxEvent::OpenConsent, Disposition::Applied);
    if args == ["--cancel"] {
        record(
            DeviceCheckAuxEvent::Consent {
                choice: Consent::Cancel,
            },
            Disposition::Cancelled,
        );
        trace.finished(false);
        return Err(CommandError::cancelled("PODxt tone check cancelled."));
    }

    let result = (|| {
        let usage = || {
            CommandError::usage(format!(
                "Usage: variax-workbench {}",
                crate::cli_actions::WorkbenchCommand::DeviceTryCurrentTone
                    .spec()
                    .usage()
            ))
        };
        let (args, startup) = startup_backup::extract_choice(args)?;
        let mut unit = None;
        let mut yes = false;
        let mut confirm = false;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--yes") if !yes => yes = true,
                Some("--confirm") if !confirm => confirm = true,
                Some("--unit") if unit.is_none() => {
                    unit = Some(
                        args.next()
                            .and_then(|arg| arg.to_str())
                            .filter(|id| !id.is_empty() && !id.starts_with('-'))
                            .ok_or_else(usage)?
                            .to_owned(),
                    );
                }
                _ => return Err(usage()),
            }
        }
        if yes && confirm {
            Ok((unit, startup))
        } else {
            Err(CommandError::refused(
                "Trying the current tone requires --yes and --confirm.",
            ))
        }
    })();
    let (unit, startup) = match result {
        Ok(options) => options,
        Err(error) => {
            record(
                DeviceCheckAuxEvent::Consent {
                    choice: Consent::No,
                },
                Disposition::Blocked,
            );
            trace.finished(false);
            return Err(error);
        }
    };
    record(
        DeviceCheckAuxEvent::Consent {
            choice: Consent::Yes,
        },
        Disposition::Accepted,
    );
    let result = execute(unit.as_deref(), startup, &trace);
    if let Err((disposition, _)) = &result
        && *disposition == Disposition::Blocked
    {
        record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
    }
    trace.finished(result.is_ok());
    result.map_err(|(disposition, detail)| {
        let status = match disposition {
            Disposition::Blocked => Status::Refused,
            Disposition::Cancelled => Status::Cancelled,
            _ => Status::Failed,
        };
        CommandError::new(status, detail)
    })
}
