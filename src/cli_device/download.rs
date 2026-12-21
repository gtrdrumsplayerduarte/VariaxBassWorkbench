//! Terminal interface for a checked editor read and its progress stream.
use crate::outputln;
use std::{
    ffi::OsString,
    io::{self, BufRead, IsTerminal, Write},
    path::PathBuf,
};

use serde::Serialize;

use super::{CONSENT, CommandError, DeviceFamily, Envelope, Status, WorkbenchCommand, family_id};
use crate::session_log::{
    Control, Disposition, Endpoint, Operation, ShellAction, ShellInput, UiAction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    VariaxLibrary,
    VariaxRefresh,
    VariaxBackupBundle,
    EditBuffer,
    AdoptEditBuffer,
    ToneBank,
    PodxtLibrary,
    PodxtRefresh { initial: bool },
    StartupTone,
    RetryGuitar,
    RecoverDriver,
}

impl Kind {
    fn has_document(self) -> bool {
        !matches!(self, Self::RetryGuitar | Self::RecoverDriver)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Decline,
    Yes,
    Skip,
}

pub(super) struct Request {
    pub(super) family: DeviceFamily,
    pub(super) kind: Kind,
    pub(super) unit: Option<String>,
    pub(super) retry: bool,
    choice: Choice,
    json: bool,
    pub(super) output: Option<PathBuf>,
    pub(super) playing_model: Option<PathBuf>,
    pub(super) playing_slot: Option<line6_devices::family::variax::Preset>,
    edited_output: Option<PathBuf>,
    pub(super) initial_choice: Option<crate::podxt_initial_refresh::Choice>,
    pub(super) initial_save_as: Option<PathBuf>,
}

impl Request {
    pub(super) fn parse(args: &[OsString]) -> Result<Self, String> {
        let usage = || {
            format!(
                "Usage: variax-workbench {}",
                WorkbenchCommand::DeviceDownload.spec().usage()
            )
        };
        let [family, args @ ..] = args else {
            return Err(usage());
        };
        let (family, default_kind) = match family.to_str() {
            Some("variax") => (DeviceFamily::VariaxWorkbench, Kind::VariaxLibrary),
            Some("podxt") => (DeviceFamily::PodXt, Kind::ToneBank),
            _ => return Err(usage()),
        };
        let mut request = Self {
            family,
            kind: default_kind,
            unit: None,
            retry: false,
            choice: Choice::Decline,
            json: false,
            output: None,
            playing_model: None,
            playing_slot: None,
            edited_output: None,
            initial_choice: None,
            initial_save_as: None,
        };
        let mut kind = None;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--yes" | "--skip") if request.choice == Choice::Decline => {
                    request.choice = match arg.to_str() {
                        Some("--yes") => Choice::Yes,
                        _ => Choice::Skip,
                    };
                }
                Some("--json") if !request.json => request.json = true,
                Some("--if-dirty") if request.initial_choice.is_none() => {
                    request.initial_choice = Some(match args.next().and_then(|arg| arg.to_str()) {
                        Some("save") => crate::podxt_initial_refresh::Choice::Save,
                        Some("discard") => crate::podxt_initial_refresh::Choice::Discard,
                        Some("cancel") => crate::podxt_initial_refresh::Choice::Cancel,
                        _ => return Err(usage()),
                    });
                }
                Some("--dirty-save-as") if request.initial_save_as.is_none() => {
                    request.initial_save_as = Some(
                        args.next()
                            .filter(|path| {
                                !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-")
                            })
                            .ok_or_else(usage)?
                            .into(),
                    );
                }
                Some("--retry") if !request.retry => request.retry = true,
                Some("--unit") if request.unit.is_none() => {
                    request.unit = Some(
                        args.next()
                            .and_then(|id| id.to_str())
                            .filter(|id| !id.is_empty() && !id.starts_with('-'))
                            .ok_or_else(usage)?
                            .into(),
                    );
                }
                Some("--output" | "--edited-output") => {
                    let target = if arg == "--output" {
                        &mut request.output
                    } else {
                        &mut request.edited_output
                    };
                    if target.is_some() {
                        return Err(usage());
                    }
                    *target = Some(
                        args.next()
                            .filter(|path| {
                                !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-")
                            })
                            .ok_or_else(usage)?
                            .into(),
                    );
                }
                Some("--playing-model") if request.playing_model.is_none() => {
                    request.playing_model = Some(
                        args.next()
                            .filter(|path| {
                                !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-")
                            })
                            .ok_or_else(usage)?
                            .into(),
                    );
                }
                Some("--playing-slot") if request.playing_slot.is_none() => {
                    let mut index = || {
                        args.next()
                            .and_then(|arg| arg.to_str()?.parse::<u8>().ok())
                            .ok_or_else(usage)
                    };
                    request.playing_slot = Some(
                        line6_devices::family::variax::Preset::new(index()?, index()?)
                            .ok_or_else(usage)?,
                    );
                }
                command if kind.is_none() => {
                    kind = Some(match (family, command) {
                        (_, Some("--library")) => {
                            if family == DeviceFamily::PodXt {
                                Kind::PodxtLibrary
                            } else {
                                Kind::VariaxLibrary
                            }
                        }
                        (DeviceFamily::VariaxWorkbench, Some("--edit-buffer")) => Kind::EditBuffer,
                        (DeviceFamily::VariaxWorkbench, Some("--adopt-edit-buffer")) => {
                            Kind::AdoptEditBuffer
                        }
                        (DeviceFamily::VariaxWorkbench, Some("--refresh")) => Kind::VariaxRefresh,
                        (DeviceFamily::VariaxWorkbench, Some("--backup-bundle")) => {
                            Kind::VariaxBackupBundle
                        }
                        (DeviceFamily::VariaxWorkbench, Some("--retry-guitar")) => {
                            Kind::RetryGuitar
                        }
                        (DeviceFamily::VariaxWorkbench, Some("--recover-driver")) => {
                            Kind::RecoverDriver
                        }
                        (DeviceFamily::PodXt, Some("--tone-bank")) => Kind::ToneBank,
                        (DeviceFamily::PodXt, Some("--startup-refresh")) => {
                            Kind::PodxtRefresh { initial: true }
                        }
                        (DeviceFamily::PodXt, Some("--refresh")) => {
                            Kind::PodxtRefresh { initial: false }
                        }
                        (DeviceFamily::PodXt, Some("--startup-tone")) => Kind::StartupTone,
                        _ => return Err(usage()),
                    });
                }
                _ => return Err(usage()),
            }
        }
        request.kind = kind.unwrap_or(default_kind);
        let transfer = matches!(request.kind, Kind::VariaxRefresh | Kind::VariaxBackupBundle);
        if (!transfer && (request.playing_model.is_some() || request.playing_slot.is_some()))
            || ((request.initial_choice.is_some() || request.initial_save_as.is_some())
                && !matches!(request.kind, Kind::PodxtRefresh { initial: true }))
            || (request.initial_save_as.is_some()
                && request.initial_choice != Some(crate::podxt_initial_refresh::Choice::Save))
            || (request.initial_save_as.is_some()
                && (request.initial_save_as == request.output
                    || request.initial_save_as == request.edited_output))
            || (request.kind == Kind::VariaxBackupBundle
                && request.choice == Choice::Yes
                && request.output.is_none())
            || (transfer && request.choice == Choice::Yes && request.playing_model.is_none())
            || (request.retry && request.kind != Kind::VariaxLibrary)
            || (request.output.is_some() && !request.kind.has_document())
            || (request.edited_output.is_some()
                && (!matches!(request.kind, Kind::PodxtRefresh { initial: true })
                    || request.output == request.edited_output
                    || request.choice != Choice::Yes))
            || (request.choice == Choice::Skip
                && (request.retry
                    || request.initial_choice.is_some()
                    || request.initial_save_as.is_some()
                    || request.output.is_some()
                    || request.playing_model.is_some()
                    || request.playing_slot.is_some()))
        {
            return Err(usage());
        }
        Ok(request)
    }
}

#[derive(Debug)]
pub struct Download {
    pub family: DeviceFamily,
    pub bytes: Vec<u8>,
    pub selection: Option<(usize, usize)>,
    pub edited_tone: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct Downloads {
    #[cfg(all(
        feature = "usb",
        any(test, target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) rearm: Vec<(super::Location, DeviceFamily)>,
}

#[derive(Serialize)]
pub(super) struct Progress<'a> {
    #[serde(skip)]
    outcome: Status,
    pub(super) state: &'static str,
    pub(super) read: usize,
    pub(super) total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'a str>,
}

impl<'a> Progress<'a> {
    pub(super) fn new(
        state: &'static str,
        read: usize,
        total: usize,
        detail: Option<&'a str>,
    ) -> Self {
        Self {
            outcome: Status::Ok,
            state,
            read,
            total,
            detail,
        }
    }

    pub(super) fn with_outcome(mut self, outcome: Status) -> Self {
        self.outcome = outcome;
        self
    }

    fn render_json(&self) -> Result<String, CommandError> {
        let error = if self.outcome == Status::Ok {
            None
        } else {
            self.detail
        };
        Envelope::new(self.outcome, error, self).render()
    }

    pub(super) fn write(
        &self,
        family: DeviceFamily,
        json: bool,
        output: &mut impl Write,
    ) -> Result<(), CommandError> {
        let family = family_id(family);
        let result = if json {
            let line = self.render_json()?;
            writeln!(output, "{line}")
        } else {
            write!(
                output,
                "{family}: {} ({}/{})",
                self.state, self.read, self.total
            )
            .and_then(|()| match self.detail {
                Some(detail) => writeln!(output, " · {detail}"),
                None => writeln!(output),
            })
        };
        result
            .and_then(|()| output.flush())
            .map_err(CommandError::stdout)
    }
}

pub(super) fn shell(trace: &Operation, id: ShellAction, disposition: Disposition) {
    trace.ui(
        Control::ShellCommand,
        UiAction::ShellCommand {
            id,
            input: ShellInput::Cli,
        },
        disposition,
    );
}

pub fn print_download_help() -> Result<(), CommandError> {
    outputln!(
        "{}\nProvide --output FILE for a standalone capture, or use device download within session and open-downloaded FAMILY.\nPODxt --startup-refresh reads the saved bundle and imports a working-buffer copy only if edited. If the active PODxt file is dirty, supply --if-dirty save|discard|cancel; save can use --dirty-save-as FILE. Cancel sends the open buffer before the edited-state read. Use --edited-output FILE to export the working copy. --refresh reads the saved bundle.\nVariax library reads select presets and verify return to the original. --retry retries only preflight misses after checked release.\n--recover-driver explicitly allows Linux guitar-interface recovery before verification.\n--skip exits before discovery. Ctrl+C stops an active read and allows checked release.",
        WorkbenchCommand::DeviceDownload.spec().usage()
    )?;
    Ok(())
}

pub struct DownloadTerminal<'a, 'd> {
    pub input: Option<&'a mut dyn BufRead>,
    pub errors: &'a mut dyn Write,
    pub initial: Option<InitialRefreshDocument<'d>>,
}

pub type InitialRefreshResult = Result<
    (
        bool,
        Option<line6_devices::family::podxt::TonePayload>,
        Option<String>,
    ),
    String,
>;
pub type InitialRefreshResolver<'a> = dyn FnMut(crate::podxt_initial_refresh::Choice, Option<&std::path::Path>) -> InitialRefreshResult
    + 'a;

pub struct InitialRefreshDocument<'a> {
    pub dirty: bool,
    pub resolve: &'a mut InitialRefreshResolver<'a>,
}

pub struct DownloadOutcome {
    pub capture: Option<Download>,
    pub startup: Result<(), CommandError>,
    pub execution: DownloadExecution,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DownloadExecution {
    Completed,
    Skipped,
    Cancelled,
}

pub(super) fn standalone(args: &[OsString]) -> Result<(), CommandError> {
    let _log = crate::session_log::start(crate::output_paths::log());
    let root = Operation::begin(Endpoint::Workbench);
    let stdin = io::stdin();
    let stderr = io::stderr();
    let interactive = stdin.is_terminal() && stderr.is_terminal();
    let mut input = stdin.lock();
    let result = Downloads::default()
        .execute(
            args,
            &root,
            &mut io::stdout().lock(),
            true,
            DownloadTerminal {
                initial: None,
                input: interactive.then_some(&mut input),
                errors: &mut stderr.lock(),
            },
        )
        .and_then(|outcome| outcome.startup);
    root.finished(result.is_ok());
    result
}

impl Downloads {
    pub fn run(
        &mut self,
        args: &[String],
        root: &Operation,
        output: &mut impl Write,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<DownloadOutcome, CommandError> {
        let args = args.iter().map(OsString::from).collect::<Vec<_>>();
        self.execute(&args, root, output, false, terminal)
    }

    fn execute(
        &mut self,
        args: &[OsString],
        root: &Operation,
        output: &mut impl Write,
        standalone: bool,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<DownloadOutcome, CommandError> {
        self.execute_with(
            args,
            root,
            output,
            standalone,
            (terminal, super::require_native_devices),
            |downloads, request, trace, output, startup_choice, terminal| {
                #[cfg(all(
                    not(test),
                    feature = "usb",
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                ))]
                {
                    let _cancellation =
                        super::native::Cancellation::install().map_err(|error| error.detail)?;
                    downloads.execute_approved(
                        request,
                        trace,
                        output,
                        startup_choice,
                        terminal,
                        (
                            super::system_inventory,
                            &super::native::Native,
                            crate::session_log::default_data_root,
                        ),
                    )
                }
                #[cfg(not(all(
                    not(test),
                    feature = "usb",
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                )))]
                {
                    let _ = (downloads, startup_choice, terminal);
                    let error = "Connected editor reads require a supported USB build.";
                    Progress::new("unavailable", 0, 0, Some(error))
                        .with_outcome(Status::Refused)
                        .write(request.family, request.json, output)?;
                    let _ = trace;
                    Err(CommandError::refused(error).reported())
                }
            },
        )
    }

    pub(super) fn execute_with<W: Write>(
        &mut self,
        args: &[OsString],
        root: &Operation,
        output: &mut W,
        standalone: bool,
        (terminal, available): (
            DownloadTerminal<'_, '_>,
            impl FnOnce() -> Result<(), CommandError>,
        ),
        run: impl FnOnce(
            &mut Self,
            &Request,
            &Operation,
            &mut W,
            Option<&super::startup_backup::Choice>,
            DownloadTerminal<'_, '_>,
        ) -> Result<DownloadOutcome, CommandError>,
    ) -> Result<DownloadOutcome, CommandError> {
        let (args, startup_choice) = super::startup_backup::extract_choice(args)?;
        let request = Request::parse(&args).map_err(CommandError::usage)?;
        let trace = root.child(match request.family {
            DeviceFamily::PodXt => Endpoint::Podxt,
            _ => Endpoint::Variax,
        });
        let result = self.execute_request(
            &request,
            &trace,
            output,
            (standalone, startup_choice.as_ref()),
            (terminal, available),
            run,
        );
        trace.finished(result.as_ref().is_ok_and(|outcome| outcome.startup.is_ok()));
        result
    }

    fn execute_request<W: Write>(
        &mut self,
        request: &Request,
        trace: &Operation,
        output: &mut W,
        (standalone, startup_choice): (bool, Option<&super::startup_backup::Choice>),
        (terminal, available): (
            DownloadTerminal<'_, '_>,
            impl FnOnce() -> Result<(), CommandError>,
        ),
        run: impl FnOnce(
            &mut Self,
            &Request,
            &Operation,
            &mut W,
            Option<&super::startup_backup::Choice>,
            DownloadTerminal<'_, '_>,
        ) -> Result<DownloadOutcome, CommandError>,
    ) -> Result<DownloadOutcome, CommandError> {
        let emit = |progress: Progress<'_>, output: &mut _| {
            progress.write(request.family, request.json, output)
        };
        match request.choice {
            Choice::Skip => {
                shell(trace, ShellAction::SkipDownload, Disposition::Cancelled);
                emit(Progress::new("skipped", 0, 0, None), output)?;
                return Ok(DownloadOutcome {
                    capture: None,
                    startup: Ok(()),
                    execution: DownloadExecution::Skipped,
                });
            }
            Choice::Decline => {
                shell(trace, ShellAction::AllowDownload, Disposition::Blocked);
                emit(
                    Progress::new("refused", 0, 0, Some(CONSENT)).with_outcome(Status::Refused),
                    output,
                )?;
                return Err(CommandError::refused(CONSENT).reported());
            }
            Choice::Yes => shell(trace, ShellAction::AllowDownload, Disposition::Accepted),
        }
        if standalone && request.kind.has_document() && request.output.is_none() {
            return Err(CommandError::usage(
                "Use --output FILE to save the capture, or use device download within session.",
            ));
        }
        available()?;
        for path in [&request.output, &request.edited_output]
            .into_iter()
            .flatten()
        {
            match std::fs::symlink_metadata(path) {
                Ok(_) => return Err(format!("Output already exists: {}", path.display()).into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => {
                    return Err(format!("Cannot check output {}: {error}", path.display()).into());
                }
            }
        }
        run(self, request, trace, output, startup_choice, terminal)
    }

    #[cfg(all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) fn execute_approved<B: super::workflow::Backend>(
        &mut self,
        request: &Request,
        trace: &Operation,
        output: &mut impl Write,
        startup_choice: Option<&super::startup_backup::Choice>,
        mut terminal: DownloadTerminal<'_, '_>,
        (inventory, backend, root): (
            impl FnOnce() -> Result<Vec<super::Bridge>, String>,
            &B,
            impl FnOnce() -> Option<PathBuf>,
        ),
    ) -> Result<DownloadOutcome, CommandError> {
        let emit = |progress: Progress<'_>, output: &mut _| {
            progress.write(request.family, request.json, output)
        };
        let result = super::workflow::downloads::run(
            self,
            request,
            trace,
            inventory,
            backend,
            terminal.initial.take(),
            |progress| emit(progress, output),
        )?;
        if request.kind != Kind::VariaxBackupBundle
            && let Some(capture) = &result.download
        {
            let library = request
                .output
                .as_ref()
                .map(|path| (path, capture.bytes.as_slice()));
            let edited = request
                .edited_output
                .as_ref()
                .zip(capture.edited_tone.as_deref());
            for (path, bytes) in library.into_iter().chain(edited) {
                if let Err(error) = crate::document::save_new(path, bytes) {
                    emit(
                        Progress::new("save_failed", result.count, result.count, Some(&error))
                            .with_outcome(Status::Failed),
                        output,
                    )?;
                    return Err(CommandError::from(error).reported());
                }
            }
        }
        let detail = match &result.download {
            Some(capture) if matches!(request.kind, Kind::PodxtRefresh { initial: true }) => {
                capture.selection.map(|(_, index)| {
                    let channel = line6_devices::family::podxt::Location::new(
                        line6_devices::family::podxt::BankKind::Tones,
                        index.try_into().expect("PODxt channel index"),
                    )
                    .expect("valid PODxt channel");
                    let state = if capture.edited_tone.is_some() {
                        " · working-buffer copy imported"
                    } else {
                        ""
                    };
                    format!("Playing channel {}{state}", channel.label())
                })
            }
            _ => None,
        };
        emit(
            Progress::new("complete", result.count, result.count, detail.as_deref()),
            output,
        )?;
        Ok(finish_completed(
            request,
            result,
            trace,
            startup_choice,
            root().as_deref(),
            backend,
            terminal,
        ))
    }
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn finish_completed<B: super::workflow::Backend>(
    request: &Request,
    completed: super::workflow::downloads::Completed,
    trace: &Operation,
    decision: Option<&super::startup_backup::Choice>,
    root: Option<&std::path::Path>,
    backend: &B,
    terminal: DownloadTerminal<'_, '_>,
) -> DownloadOutcome {
    use super::startup_backup;
    let mut input = if request.json { None } else { terminal.input };
    let startup = match root {
        Some(root) if !backend.stopping() => startup_backup::after_verified(
            request.family,
            &completed.bridge,
            root,
            trace,
            decision,
            backend,
            |unit| {
                startup_backup::prompt(unit, input.take(), terminal.errors, || backend.stopping())
            },
        )
        .and_then(|report| startup_backup::write_alternate(report, terminal.errors)),
        _ => Ok(()),
    };
    DownloadOutcome {
        capture: completed.download,
        startup,
        execution: DownloadExecution::Completed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn initial_refresh_dirty_choice_is_explicit_and_scoped() {
        use crate::podxt_initial_refresh::Choice;
        for (word, choice) in [
            ("save", Choice::Save),
            ("discard", Choice::Discard),
            ("cancel", Choice::Cancel),
        ] {
            let args =
                ["podxt", "--startup-refresh", "--yes", "--if-dirty", word].map(OsString::from);
            assert_eq!(Request::parse(&args).unwrap().initial_choice, Some(choice));
        }
        for args in [
            vec!["podxt", "--refresh", "--yes", "--if-dirty", "discard"],
            vec![
                "podxt",
                "--startup-refresh",
                "--yes",
                "--if-dirty",
                "unknown",
            ],
            vec![
                "podxt",
                "--startup-refresh",
                "--yes",
                "--dirty-save-as",
                "tone.l6t",
            ],
            vec![
                "podxt",
                "--startup-refresh",
                "--yes",
                "--if-dirty",
                "cancel",
                "--dirty-save-as",
                "tone.l6t",
            ],
        ] {
            assert!(
                Request::parse(&args.into_iter().map(OsString::from).collect::<Vec<_>>()).is_err()
            );
        }
    }

    #[test]
    fn progress_and_terminal_records_match_schema_one() {
        let records = [
            Progress::new("discovering", 0, 60, None),
            Progress::new("waiting_for_rig", 0, 60, None),
            Progress::new("reading", 1, 60, None),
            Progress::new("retry_wait", 0, 60, Some("Retry pending.")),
            Progress::new("partial", 1, 60, Some("No document was published.")),
            Progress::new("complete", 60, 60, None),
            Progress::new("skipped", 0, 0, None),
            Progress::new("cancelled", 1, 60, Some("Cancelled.")).with_outcome(Status::Cancelled),
            Progress::new("refused", 0, 0, Some("Consent required.")).with_outcome(Status::Refused),
            Progress::new("unavailable", 0, 0, Some("USB unavailable."))
                .with_outcome(Status::Refused),
            Progress::new("unverified", 0, 60, Some("Unverified device."))
                .with_outcome(Status::Incomplete),
            Progress::new("incomplete", 1, 60, Some("Read interrupted."))
                .with_outcome(Status::Incomplete),
            Progress::new("disconnected", 1, 60, Some("Device detached."))
                .with_outcome(Status::Incomplete),
            Progress::new("cleanup_failed", 1, 60, Some("Release failed."))
                .with_outcome(Status::Failed),
            Progress::new("save_failed", 60, 60, Some("File already exists."))
                .with_outcome(Status::Failed),
        ];
        let actual = records
            .iter()
            .map(|record| {
                let mut output = Vec::new();
                record
                    .write(DeviceFamily::VariaxWorkbench, true, &mut output)
                    .unwrap();
                assert_eq!(output.iter().filter(|&&byte| byte == b'\n').count(), 1);
                serde_json::from_slice::<Value>(&output).unwrap()
            })
            .collect::<Vec<_>>();
        let expected = include_str!("../../tests/fixtures/cli-json/download-v1.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
}
