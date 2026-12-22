use variax_workbench::cli_output::{CommandError, Status};
use variax_workbench::{HistoryAction, outputln};
mod hd500x;
mod podxt;
mod variax;

use std::{
    borrow::Cow,
    cell::Cell,
    collections::BTreeMap,
    ffi::OsString,
    fmt::Write as _,
    io::{self, BufRead, BufReader, IsTerminal, Write},
    path::Path,
};
use variax_workbench::{
    cli_actions::WorkbenchCommand,
    cli_device::locker::{self, Locker},
    cli_device::{Download, DownloadOutcome, DownloadTerminal, Downloads, InitialRefreshDocument},
    document::save_new,
    open_regular_file,
    pod_preset::PodTone,
    session_log::{
        self, Control, Disposition, Endpoint, Operation, ShellAction, ShellInput, UiAction,
    },
};

const HELP: &str = "One UTF-8 command per line. Use quotes for spaces and # for comments.
Paths are relative to the working directory. Use single quotes around Windows paths.

  device download FAMILY ...            Capture a checked editor document
    --startup-backup [DIRECTORY] | --skip-startup-backup
  open-downloaded FAMILY [CAPTURE]      Open an in-memory capture as a new tab
  open-downloaded-group FAMILY CAPTURE [FAMILY CAPTURE ...]
                                        Open completed captures in order and focus the first success
  open FAMILY FILE                      Open a new tab
  new FAMILY KIND FILE [OPTIONS]        Create and open a file (Variax replacement requires --replace)
  tab [ID]                              List tabs or select one
  window [editor | librarian | hide-librarian]  Inspect or change the active editor and librarian view
  save --confirm                        Save an active Variax tab to its source
  save-as FILE [--replace]              Save a copy (preset replacement requires --replace)
  undo | redo | revert-to-original      Use the active tab's history
  undo | redo | revert-to-original --live [--unit ID] --yes --confirm
                                        Restore the Variax working buffer before updating the tab
  close [--cancel | --discard --confirm | --save --confirm | --save-as FILE [--replace]]
  quit  [--cancel | --discard --confirm | --save --confirm | --save-as FILE [--replace]]
  help

Close affects the active tab. Quit checks every tab. With pending changes,
use the listed evidence to decide how to save or explicitly discard them.
For different decisions per tab, use tab ID and close on each affected tab.
PODxt and HD500X use Save Copy. Quit with --save-as FILE requires one dirty tab.
Dirty EOF is an error and reports the location of private recovery copies.
";

fn parse_history_action(command: &str) -> Result<HistoryAction, String> {
    match command {
        "undo" => Ok(HistoryAction::Undo),
        "redo" => Ok(HistoryAction::Redo),
        "revert-to-original" => Ok(HistoryAction::RevertToOriginal),
        _ => Err("Use undo, redo or revert-to-original.".into()),
    }
}

trait Document {
    fn family(&self) -> Family;
    fn open_notice(&self, _operation: &Operation) -> Option<&'static str> {
        None
    }
    fn podxt_initial_dirty(&self) -> bool {
        false
    }
    fn podxt_initial_named(&self) -> bool {
        false
    }
    fn apply_podxt_startup(&mut self, _capture: &Download) -> Result<(), String> {
        Err("Select a PODxt editor tab first.".into())
    }
    fn resolve_podxt_initial(
        &mut self,
        choice: variax_workbench::podxt_initial_refresh::Choice,
        path: Option<&Path>,
        operation: &Operation,
    ) -> variax_workbench::cli_device::InitialRefreshResult {
        use variax_workbench::{
            podxt_initial_refresh::Choice,
            session_log::{PodxtAction, PodxtCommandInput},
        };
        let named = path.is_none() && self.podxt_initial_named();
        let action = match choice {
            Choice::Save if named => PodxtAction::SaveNamedBeforeInitialRefresh,
            Choice::Save => PodxtAction::SaveCopyBeforeInitialRefresh,
            Choice::Discard => PodxtAction::DiscardBeforeInitialRefresh,
            Choice::Cancel => PodxtAction::CancelInitialRefresh,
        };
        let result = match choice {
            Choice::Save => match self.save(path, false) {
                Ok(()) => Ok((true, None, None)),
                Err(error)
                    if named
                        && variax_workbench::document::continue_after_failed_named_ask_save() =>
                {
                    Ok((true, None, Some(error)))
                }
                Err(error) => self
                    .podxt_tone()
                    .and_then(|tone| variax_workbench::podxt_edit_buffer::encode(&tone))
                    .map(|tone| (false, Some(tone), Some(error))),
            },
            Choice::Discard => Ok((true, None, None)),
            Choice::Cancel => self
                .podxt_tone()
                .and_then(|tone| variax_workbench::podxt_edit_buffer::encode(&tone))
                .map(|tone| (false, Some(tone), None)),
        };
        operation.podxt_command(
            action,
            PodxtCommandInput::Cli,
            if result
                .as_ref()
                .is_ok_and(|(_, _, warning)| warning.is_none())
            {
                Disposition::Applied
            } else {
                Disposition::Failed
            },
        );
        result
    }
    fn podxt_tone(&self) -> Result<PodTone, String> {
        Err("Select a PODxt editor tab first.".into())
    }
    fn apply_podxt_patch(&mut self, _tone: PodTone) -> Result<(), String> {
        Err("Select a PODxt editor tab first.".into())
    }
    fn source(&self) -> &Path;
    fn pending_changes(&self) -> Vec<String>;
    fn save(&mut self, destination: Option<&Path>, replace: bool) -> Result<(), String>;
    fn saved_path<'a>(&'a self, _destination: Option<&'a Path>) -> &'a Path {
        self.source()
    }
    fn save_close(
        &mut self,
        destination: Option<&Path>,
        _operation: &Operation,
        replace: bool,
    ) -> Result<(), String> {
        self.save(destination, replace)
    }
    fn history(&mut self, redo: bool, operation: &Operation) -> Result<Disposition, String>;
    fn restore_history(
        &mut self,
        action: HistoryAction,
        live: Option<&[String]>,
        operation: &Operation,
    ) -> Result<Disposition, String> {
        if live.is_some() {
            return Err("Live history is unavailable for this tab.".into());
        }
        match action {
            HistoryAction::Undo => self.history(false, operation),
            HistoryAction::Redo => self.history(true, operation),
            HistoryAction::RevertToOriginal => {
                Err("Revert to original is unavailable for this tab.".into())
            }
        }
    }
    fn close_trace(
        &mut self,
        _operation: &Operation,
        _resolution: Resolution<'_>,
        _result: Disposition,
    ) {
    }
    fn recovery(&self) -> (&str, &[u8]);
    fn recovery_files(&self, tab: TabId) -> Vec<(String, Cow<'_, [u8]>)> {
        let (extension, bytes) = self.recovery();
        vec![(format!("tab-{tab}.{extension}"), Cow::Borrowed(bytes))]
    }
    fn command(&mut self, words: &[String], operation: &Operation) -> Result<String, String>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Hd500x,
    Variax,
    Podxt,
}

impl Family {
    fn find(id: &str) -> Result<Self, String> {
        match id {
            "hd500x" => Ok(Self::Hd500x),
            "variax" => Ok(Self::Variax),
            "podxt" => Ok(Self::Podxt),
            _ => Err(format!(
                "Family {id:?} is unavailable in offline sessions. Use variax, podxt or hd500x."
            )),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Variax => "variax",
            Self::Podxt => "podxt",
            Self::Hd500x => "hd500x",
        }
    }

    fn endpoint(self) -> Endpoint {
        match self {
            Self::Variax => Endpoint::Variax,
            Self::Podxt => Endpoint::Podxt,
            Self::Hd500x => Endpoint::Hd500x,
        }
    }

    fn open(self, path: &Path) -> Result<Box<dyn Document>, String> {
        match self {
            Self::Variax => variax::open(path),
            Self::Podxt => podxt::open(path),
            Self::Hd500x => hd500x::open(path),
        }
    }

    fn create(self, kind: &str, path: &Path, options: &[String]) -> Result<(), String> {
        match self {
            Self::Variax => variax::create(kind, path, options),
            Self::Podxt => podxt::create(kind, path, options),
            Self::Hd500x => Err("Open an existing H5EP, H5ES or H5EB file for HD500X.".into()),
        }
    }
}

pub(super) fn run(args: &[OsString]) -> Result<(), CommandError> {
    match args {
        [flag] if flag == "--help" || flag == "-h" => {
            outputln!(
                "Usage: variax-workbench {}\n\n{}",
                WorkbenchCommand::Session.spec().usage(),
                help()
            )?;
            return Ok(());
        }
        [] => {}
        [path] if !path.as_encoded_bytes().starts_with(b"--") => {}
        _ => {
            return Err(CommandError::usage(
                "Usage: variax-workbench session [SCRIPT]",
            ));
        }
    }
    let input = args
        .first()
        .map(|path| {
            open_regular_file(Path::new(path))
                .map(BufReader::new)
                .map_err(|error| format!("Cannot open session script {path:?}: {error}"))
        })
        .transpose()?;
    let _log = session_log::start(variax_workbench::output_paths::log());
    let mut session = Session::default();
    let operation = Operation::begin(Endpoint::Workbench);
    let output = io::stdout().lock();
    let errors = io::stderr().lock();
    let result = if let Some(input) = input {
        session.run(input, output, errors, &operation, false)
    } else {
        let input = io::stdin();
        let interactive = input.is_terminal() && io::stderr().is_terminal();
        session.run(input.lock(), output, errors, &operation, interactive)
    };
    operation.finished(result.is_ok());
    result
}

fn help() -> String {
    format!(
        "{HELP}\n{}\n{}\n{}\n{}\n{}",
        variax::HELP,
        podxt::HELP,
        hd500x::HELP,
        locker::HELP,
        locker::PATCH_TRANSFER_HELP
    )
}

type TabId = u64;

#[derive(Default)]
struct Session {
    tabs: BTreeMap<TabId, Box<dyn Document>>,
    active: Option<TabId>,
    last_id: TabId,
    librarian_visible: std::collections::BTreeSet<TabId>,
    device_locker: Locker,
    downloads: Downloads,
    captures: BTreeMap<u64, Download>,
}

#[derive(Clone, Copy)]
enum Resolution<'a> {
    Report,
    Cancel,
    Discard,
    Save(Option<&'a Path>, bool),
}

impl<'a> Resolution<'a> {
    fn parse(args: &'a [String]) -> Result<Self, String> {
        match args {
            [] => Ok(Self::Report),
            [option] if option == "--cancel" => Ok(Self::Cancel),
            [option, confirm] if option == "--discard" && confirm == "--confirm" => Ok(Self::Discard),
            [option, confirm] if option == "--save" && confirm == "--confirm" => Ok(Self::Save(None, false)),
            [option, path] if option == "--save-as" => {
                Ok(Self::Save(Some(output_path(path)?), false))
            }
            [option, path, flag] if option == "--save-as" && flag == "--replace" => {
                Ok(Self::Save(Some(output_path(path)?), true))
            }
            _ => Err("Use --cancel, --discard --confirm or --save --confirm. You can also use --save-as FILE [--replace].".into()),
        }
    }
}

pub(super) fn output_path(value: &str) -> Result<&Path, String> {
    if value.is_empty() || value.starts_with("--") {
        return Err("Expected an output path. Use ./ for filenames starting with --.".into());
    }
    Ok(Path::new(value))
}

fn record_shell(operation: &Operation, id: ShellAction, disposition: Disposition) {
    operation.ui(
        Control::ShellCommand,
        UiAction::ShellCommand {
            id,
            input: ShellInput::Cli,
        },
        disposition,
    );
}

fn record_target(operation: &Operation, tab: TabId, id: ShellAction, disposition: Disposition) {
    operation.ui(
        Control::ShellCommand,
        UiAction::ShellCloseTab { id, tab },
        disposition,
    );
}

fn outcome<T>(result: &Result<T, String>) -> Disposition {
    if result.is_ok() {
        Disposition::Applied
    } else {
        Disposition::Failed
    }
}

impl Session {
    fn run(
        &mut self,
        mut input: impl BufRead,
        mut output: impl Write,
        mut errors: impl Write,
        operation: &Operation,
        interactive: bool,
    ) -> Result<(), CommandError> {
        let mut failures = 0;
        let mut input_error = None;
        let mut broken_pipe = None;
        let mut index = 0;
        let mut line = String::new();
        loop {
            index += 1;
            line.clear();
            match input.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => (),
                Err(error) => {
                    input_error = Some(format!("Cannot read command on line {index}: {error}"));
                    break;
                }
            }
            let command_line = line.strip_suffix('\n').map_or(line.as_str(), |line| {
                line.strip_suffix('\r').unwrap_or(line)
            });
            let words = shlex::split(command_line);
            if matches!(&words, Some(words) if words.is_empty()) {
                continue;
            }
            let command = operation.child(Endpoint::Workbench);
            let mut quit = false;
            let result = match words {
                Some(words) => self.command(
                    &words,
                    &command,
                    &mut quit,
                    &mut output,
                    DownloadTerminal {
                        initial: None,
                        input: interactive.then_some(&mut input as &mut dyn BufRead),
                        errors: &mut errors,
                    },
                ),
                None => Err("Invalid quoting or trailing escape.".into()),
            };
            command.finished(result.is_ok());
            let displayed = match result {
                Ok(text) => output
                    .write_all(text.as_bytes())
                    .and_then(|()| output.flush())
                    .map_err(CommandError::stdout),
                Err(error) if error.is_stdout_error() => Err(error),
                Err(error) => {
                    failures += 1;
                    writeln!(errors, "Line {index}: {error}")
                        .map_err(|error| CommandError::from(error.to_string()))
                }
            };
            if let Err(error) = displayed {
                if error.is_broken_pipe() {
                    broken_pipe = Some(error);
                } else {
                    input_error = Some(format!("Cannot display the session result: {error}"));
                }
                break;
            }
            if quit {
                return Ok(finish(failures)?);
            }
        }

        let final_check = operation.child(Endpoint::Workbench);
        let pending = self.pending(&self.tabs.keys().copied().collect::<Vec<_>>());
        let locker_dirty = self.device_locker.dirty();
        record_shell(
            &final_check,
            ShellAction::Quit,
            if pending.is_empty() && !locker_dirty {
                Disposition::Applied
            } else {
                Disposition::Blocked
            },
        );
        final_check.finished(
            pending.is_empty() && !locker_dirty && input_error.is_none() && broken_pipe.is_none(),
        );
        if let Some(error) = broken_pipe {
            if !pending.is_empty() {
                self.recover(&pending);
            }
            return Err(error);
        }
        if !pending.is_empty() {
            return Err(CommandError::new(
                Status::Incomplete,
                format!(
                    "{}\n{}\n{}",
                    input_error.as_deref().unwrap_or("End of input."),
                    Self::describe_pending(&pending),
                    self.recover(&pending)
                ),
            ));
        }
        if self.device_locker.dirty() {
            return Err(CommandError::new(
                Status::Incomplete,
                "End of session with volatile Tone Locker edits. Finish Sync or explicitly revert them before Quit.",
            ));
        }
        Ok(input_error.map_or_else(|| finish(failures), Err)?)
    }

    fn command(
        &mut self,
        words: &[String],
        operation: &Operation,
        quit: &mut bool,
        output: &mut impl Write,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<String, CommandError> {
        let args = &words[1..];
        match (words[0].as_str(), args) {
            ("help", []) => {
                record_shell(operation, ShellAction::Help, Disposition::Applied);
                Ok(help())
            }
            ("device", [command, args @ ..]) if command == "download" => {
                let keep_active = Cell::new(false);
                let outcome = {
                    let mut active = self.active.and_then(|id| self.tabs.get_mut(&id));
                    let dirty = active.as_ref().is_some_and(|doc| doc.podxt_initial_dirty());
                    let mut resolve = |choice, path: Option<&Path>| {
                        use variax_workbench::podxt_initial_refresh::Choice;
                        let doc = active.as_deref_mut().ok_or("No PODxt editor is open.")?;
                        let result = doc.resolve_podxt_initial(choice, path, operation);
                        if let Ok((saved, _, _)) = &result {
                            keep_active.set(
                                choice == Choice::Cancel || (choice == Choice::Save && !saved),
                            );
                        }
                        result
                    };
                    let terminal = DownloadTerminal {
                        input: terminal.input,
                        errors: terminal.errors,
                        initial: Some(InitialRefreshDocument {
                            dirty,
                            resolve: &mut resolve,
                        }),
                    };
                    self.downloads.run(args, operation, output, terminal)?
                };
                if args.iter().any(|arg| arg == "--startup-refresh")
                    && !keep_active.get()
                    && let Some(id) = self.active
                    && self
                        .tabs
                        .get(&id)
                        .is_some_and(|doc| doc.family() == Family::Podxt)
                    && let Some(capture) = outcome
                        .capture
                        .as_ref()
                        .filter(|capture| capture.selection.is_some())
                {
                    self.tabs
                        .get_mut(&id)
                        .expect("checked active tab")
                        .apply_podxt_startup(capture)
                        .map_err(CommandError::from)?;
                }
                self.retain_download(outcome, args.iter().any(|arg| arg == "--json"), output)
            }
            ("open-downloaded", [family]) => Ok(self.open_downloaded(family, None, operation)?),
            ("open-downloaded", [family, id]) => Ok(self.open_downloaded(
                family,
                Some(id.parse().map_err(|_| "Expected a capture number.")?),
                operation,
            )?),
            ("open-downloaded-group", _) => Ok(self.open_downloaded_group(args, operation)?),
            ("open", [family, path]) => Ok(self.open(family, Path::new(path), None, operation)?),
            ("new", [family, kind, path, options @ ..]) => {
                Ok(self.open(family, output_path(path)?, Some((kind, options)), operation)?)
            }
            ("tab", []) => {
                record_shell(operation, ShellAction::SelectTab, Disposition::NoOp);
                Ok(self.list_tabs())
            }
            ("tab", [id]) => Ok(self.select_tab(id, operation)?),
            ("window", _) => Ok(self.editor_window(args, operation)?),
            ("save", [flag]) if flag == "--confirm" => Ok(self.save(None, false, operation)?),
            ("save", _) => Err("Save requires --confirm.".into()),
            ("save-as", [path]) => Ok(self.save(Some(output_path(path)?), false, operation)?),
            ("save-as", [path, flag]) if flag == "--replace" => {
                Ok(self.save(Some(output_path(path)?), true, operation)?)
            }
            (command @ ("undo" | "redo" | "revert-to-original"), args) => {
                let action = parse_history_action(command)?;
                let live = match args {
                    [] => None,
                    [flag, options @ ..] if flag == "--live" => Some(options),
                    _ => return Err("Use undo, redo or revert-to-original with optional --live [--unit ID] --yes --confirm or --live --cancel.".into()),
                };
                Ok(self.history(action, live, operation)?)
            }
            ("close", _) => Ok(self.close(false, args, operation)?),
            ("quit", _) => {
                let result = self.close(true, args, operation);
                *quit = result.is_ok() && self.tabs.is_empty() && args != ["--cancel"];
                if *quit {
                    self.device_locker.discard();
                }
                Ok(result?)
            }
            ("podxt", [command, args @ ..]) if command == "device-locker" => {
                let trace = operation.child(Endpoint::Podxt);
                let result = self.device_locker_command(args, &trace, terminal);
                trace.finished(result.is_ok());
                Ok(result?)
            }
            ("variax", [command, rest @ ..])
                if command == "live-edit"
                    && rest != ["--cancel"]
                    && self.device_locker.device_blocker().is_some() =>
            {
                Err(self.device_locker.device_blocker().unwrap().into())
            }
            (family, _) => {
                let family = Family::find(family).map_err(|_| {
                    "Unknown session command. Enter help for the command list.".to_string()
                })?;
                let document = self.active_document()?;
                if family != document.family() {
                    return Err("Select a tab of the requested family first.".into());
                }
                let operation = operation.child(family.endpoint());
                let result = document.command(args, &operation);
                operation.finished(result.is_ok());
                Ok(result?)
            }
        }
    }

    fn device_locker_command(
        &mut self,
        args: &[String],
        trace: &Operation,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<String, String> {
        if args == ["help"] || args == ["--help"] {
            return Ok(format!("{}\n{}", locker::HELP, locker::PATCH_TRANSFER_HELP));
        }
        let mut active = self.active.and_then(|id| self.tabs.get_mut(&id));
        match self.device_locker.command_with_terminal(
            args,
            || {
                active
                    .as_ref()
                    .ok_or("Open or select a PODxt editor tab first.")?
                    .podxt_tone()
            },
            trace,
            terminal,
        )? {
            locker::Output::Text(text) => Ok(text),
            locker::Output::ApplyPatch {
                tone,
                sent,
                unavailable_models,
            } => {
                active
                    .take()
                    .ok_or("Open or select a PODxt editor tab first.")?
                    .apply_podxt_patch(tone)?;
                sent?;
                let mut message = String::from("Applied cached models to the current patch.\n");
                if !unavailable_models.is_empty() {
                    message.push_str(&format!(
                        "Replaced unavailable setup models: {}.\n",
                        unavailable_models.join(", ")
                    ));
                }
                Ok(message)
            }
            locker::Output::Open(slot, tone) => {
                let document = podxt::device_copy(slot, tone)?;
                self.last_id += 1;
                self.tabs.insert(self.last_id, document);
                self.active = Some(self.last_id);
                Ok(format!(
                    "Opened tab {} (podxt device copy {}).\n",
                    self.last_id,
                    slot.slot_name()
                ))
            }
        }
    }

    fn retain_download(
        &mut self,
        outcome: DownloadOutcome,
        json: bool,
        output: &mut impl Write,
    ) -> Result<String, CommandError> {
        let mut message = String::new();
        if let Some(capture) = outcome.capture {
            let id = self
                .captures
                .last_key_value()
                .map_or(1, |(last, _)| last + 1);
            self.captures.insert(id, capture);
            if !json {
                message = format!("Retained capture {id}. Use open-downloaded FAMILY {id}.\n");
            }
        }
        if let Err(error) = outcome.startup {
            if !message.is_empty() {
                output
                    .write_all(message.as_bytes())
                    .and_then(|()| output.flush())
                    .map_err(CommandError::stdout)?;
            }
            return Err(error);
        }
        Ok(message)
    }

    fn open_downloaded(
        &mut self,
        family: &str,
        id: Option<u64>,
        operation: &Operation,
    ) -> Result<String, String> {
        let (tab, message) = self.adopt_downloaded(Family::find(family)?, id, operation)?;
        self.active = Some(tab);
        Ok(message)
    }

    fn open_downloaded_group(
        &mut self,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let (pairs, remainder) = args.as_chunks::<2>();
        if pairs.is_empty() || !remainder.is_empty() {
            return Err("Use open-downloaded-group FAMILY CAPTURE [FAMILY CAPTURE ...].".into());
        }
        let captures = pairs
            .iter()
            .map(|[family, id]| {
                Ok((
                    Family::find(family)?,
                    id.parse::<u64>()
                        .map_err(|_| "Expected a capture number.")?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut first = None;
        let mut message = String::new();
        for (family, id) in captures {
            match self.adopt_downloaded(family, Some(id), operation) {
                Ok((tab, opened)) => {
                    first.get_or_insert(tab);
                    message.push_str(&opened);
                }
                Err(error) => {
                    writeln!(message, "Cannot open {} capture {id}: {error}", family.id()).unwrap();
                }
            }
        }
        self.active = first;
        let result = if first.is_some() {
            Ok(message)
        } else {
            Err(message.trim_end().to_owned())
        };
        record_shell(
            operation,
            ShellAction::OpenConnectedEditors,
            outcome(&result),
        );
        result
    }

    fn adopt_downloaded(
        &mut self,
        family: Family,
        id: Option<u64>,
        operation: &Operation,
    ) -> Result<(TabId, String), String> {
        let operation = operation.child(family.endpoint());
        let result = (|| {
            let (id, capture) = self
                .captures
                .iter()
                .rev()
                .find(|(number, capture)| {
                    id.is_none_or(|id| **number == id)
                        && variax_workbench::cli_actions::family_id(capture.family) == family.id()
                })
                .ok_or("No completed capture for that family in this session.")?;
            // Keep the synthetic source extensionless for the normal Save policy.
            let label = format!("Downloaded {} capture {id}", family.id());
            let path = Path::new(&label);
            let document = match family {
                Family::Variax => variax::downloaded(path, &capture.bytes, capture.selection),
                Family::Podxt => podxt::downloaded_initial(path, capture),
                Family::Hd500x => return Err("HD500X connected downloads are unavailable.".into()),
            }?;
            self.last_id += 1;
            self.tabs.insert(self.last_id, document);
            Ok((
                self.last_id,
                format!(
                    "Opened tab {} ({}) from capture {id}.\n",
                    self.last_id,
                    family.id()
                ),
            ))
        })();
        let disposition = outcome(&result);
        record_shell(&operation, ShellAction::OpenConnectedEditor, disposition);
        if family == Family::Variax {
            use variax_workbench::session_log::{Command, EditorAction, WidgetInput};
            operation.variax_editor(
                EditorAction::Command {
                    command: Command::OpenDownloadedLibrary,
                    input: WidgetInput::Other,
                },
                disposition,
            );
        }
        operation.finished(result.is_ok());
        result
    }

    fn open(
        &mut self,
        family: &str,
        path: &Path,
        new: Option<(&str, &[String])>,
        operation: &Operation,
    ) -> Result<String, String> {
        let action = if new.is_some() {
            ShellAction::NewOfflineTab
        } else {
            ShellAction::OpenFile
        };
        let family = Family::find(family)?;
        let operation = operation.child(family.endpoint());
        let result = (|| {
            if let Some((kind, options)) = new {
                family.create(kind, path, options)?;
            }
            let document = family.open(path)?;
            let notice = document.open_notice(&operation).unwrap_or("");
            self.last_id += 1;
            self.tabs.insert(self.last_id, document);
            self.active = Some(self.last_id);
            Ok(format!(
                "{notice}Opened tab {} ({}) {path:?}\n",
                self.last_id,
                family.id()
            ))
        })();
        record_shell(&operation, action, outcome(&result));
        result
    }

    fn editor_window(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        let action = match args {
            [] => ShellAction::EditorWindowMenu,
            [view] if view == "editor" => ShellAction::ShowEditorWindow,
            [view] if view == "librarian" => ShellAction::ShowLibrarian,
            [view] if view == "hide-librarian" => ShellAction::HideLibrarian,
            _ => return Err("Use window [editor | librarian | hide-librarian].".into()),
        };
        let Some(id) = self
            .active
            .filter(|id| self.tabs[id].family() != Family::Hd500x)
        else {
            record_shell(operation, action, Disposition::Blocked);
            return Err("Select a Variax or PODxt editor tab first.".into());
        };
        let changed = match action {
            ShellAction::ShowLibrarian => self.librarian_visible.insert(id),
            ShellAction::HideLibrarian => self.librarian_visible.remove(&id),
            ShellAction::ShowEditorWindow => true,
            _ => false,
        };
        let trace = operation.child(self.tabs[&id].family().endpoint());
        record_shell(
            &trace,
            action,
            if changed {
                Disposition::Applied
            } else {
                Disposition::NoOp
            },
        );
        Ok(format!(
            "Editor tab {id}. Tone Locker {}.\n",
            if self.librarian_visible.contains(&id) {
                "shown"
            } else {
                "hidden"
            }
        ))
    }

    fn list_tabs(&self) -> String {
        let mut output = String::new();
        for (&id, document) in &self.tabs {
            let active = if self.active == Some(id) { ">" } else { " " };
            let dirty = if document.pending_changes().is_empty() {
                " "
            } else {
                "*"
            };
            writeln!(
                output,
                "{active}{dirty} {id} {} {:?}",
                document.family().id(),
                document.source()
            )
            .unwrap();
        }
        output
    }

    fn select_tab(&mut self, id: &str, operation: &Operation) -> Result<String, String> {
        let id = id.parse::<TabId>().map_err(|_| "Expected a tab ID.")?;
        let result = if self.tabs.contains_key(&id) {
            self.active = Some(id);
            Ok(self.list_tabs())
        } else {
            Err(format!("Tab {id} is closed or unknown."))
        };
        record_shell(operation, ShellAction::SelectTab, outcome(&result));
        result
    }

    fn active_document(&mut self) -> Result<&mut dyn Document, String> {
        let id = self.active.ok_or("Open a document first.")?;
        Ok(self.tabs.get_mut(&id).expect("active tab exists").as_mut())
    }

    fn save(
        &mut self,
        destination: Option<&Path>,
        replace: bool,
        operation: &Operation,
    ) -> Result<String, String> {
        let action = if destination.is_some() {
            ShellAction::SaveAs
        } else {
            ShellAction::Save
        };
        let document = self.active_document()?;
        let result = document.save(destination, replace);
        record_shell(
            &operation.child(document.family().endpoint()),
            action,
            outcome(&result),
        );
        result.map(|()| format!("Saved {:?}\n", document.saved_path(destination)))
    }

    fn history(
        &mut self,
        action: HistoryAction,
        live: Option<&[String]>,
        operation: &Operation,
    ) -> Result<String, String> {
        let document = self.active_document()?;
        let trace = operation.child(document.family().endpoint());
        let result = document.restore_history(action, live, &trace);
        record_shell(
            &trace,
            action.into(),
            result.as_ref().copied().unwrap_or(Disposition::Failed),
        );
        let disposition = result?;
        Ok(match (action, disposition) {
            (_, Disposition::Cancelled) => "History restore cancelled.\n",
            (HistoryAction::Redo, Disposition::NoOp) => "Nothing to redo.\n",
            (HistoryAction::Undo, Disposition::NoOp) => "Nothing to undo.\n",
            (HistoryAction::RevertToOriginal, Disposition::NoOp) => "Already at the original.\n",
            (HistoryAction::Redo, _) => "Redo applied.\n",
            (HistoryAction::Undo, _) => "Undo applied.\n",
            (HistoryAction::RevertToOriginal, _) => "Reverted to original.\n",
        }
        .into())
    }

    fn close(
        &mut self,
        all_tabs: bool,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let action = if all_tabs {
            ShellAction::Quit
        } else {
            ShellAction::CloseTab
        };
        record_shell(operation, action, Disposition::Accepted);
        let ids: Vec<_> = if all_tabs {
            self.tabs.keys().copied().collect()
        } else {
            vec![self.active.ok_or("Open a document first.")?]
        };
        let targets: Vec<_> = ids
            .iter()
            .map(|id| (*id, operation.child(self.tabs[id].family().endpoint())))
            .collect();
        for (id, trace) in &targets {
            record_target(
                trace,
                *id,
                ShellAction::CloseAffectedTab,
                Disposition::Accepted,
            );
        }
        let resolution = Resolution::parse(args).inspect_err(|_| {
            record_shell(operation, action, Disposition::Blocked);
        })?;
        if let Resolution::Cancel = resolution {
            record_shell(operation, ShellAction::CancelClose, Disposition::Cancelled);
            for (id, trace) in &targets {
                if !self.tabs[id].pending_changes().is_empty() {
                    self.tabs
                        .get_mut(id)
                        .expect("close target exists")
                        .close_trace(trace, resolution, Disposition::Cancelled);
                }
            }
            return Ok(if all_tabs {
                "Quit cancelled.\n"
            } else {
                "Close cancelled.\n"
            }
            .into());
        }
        if all_tabs && self.device_locker.dirty() && !matches!(resolution, Resolution::Discard) {
            record_shell(operation, action, Disposition::Blocked);
            return Err(
                "The Tone Locker has staged edits. Revert them or use quit --discard --confirm."
                    .into(),
            );
        }
        let pending = self.pending(&ids);
        match resolution {
            Resolution::Report if !pending.is_empty() => {
                record_shell(operation, action, Disposition::Blocked);
                return Err(Self::describe_pending(&pending));
            }
            Resolution::Save(destination, replace) => {
                if destination.is_some() && all_tabs && pending.len() != 1 {
                    record_shell(operation, action, Disposition::Blocked);
                    return Err("Quit with --save-as requires exactly one dirty tab. Save each dirty tab with save-as FILE, then quit.".into());
                }
                for (id, trace) in &targets {
                    if (destination.is_none() || all_tabs) && !pending.contains_key(id) {
                        continue;
                    }
                    let document = self.tabs.get_mut(id).expect("close target exists");
                    let result = document.save_close(destination, trace, replace);
                    document.close_trace(trace, resolution, outcome(&result));
                    record_target(trace, *id, ShellAction::SaveClose, outcome(&result));
                    result.map_err(|error| format!("Tab {id}: {error}"))?;
                }
                let pending = self.pending(&ids);
                if !pending.is_empty() {
                    record_shell(operation, action, Disposition::Blocked);
                    return Err(Self::describe_pending(&pending));
                }
            }
            Resolution::Discard => {
                for (id, trace) in &targets {
                    if pending.contains_key(id) {
                        record_target(trace, *id, ShellAction::DiscardClose, Disposition::Applied);
                        self.tabs
                            .get_mut(id)
                            .expect("close target exists")
                            .close_trace(trace, resolution, Disposition::Applied);
                    }
                }
            }
            _ => {}
        }
        for id in &ids {
            self.tabs.remove(id);
            self.librarian_visible.remove(id);
        }
        self.active = self.tabs.last_key_value().map(|(&id, _)| id);
        record_shell(operation, action, Disposition::Applied);
        Ok(if all_tabs {
            "Session closed.\n".into()
        } else {
            format!("Closed tab {}.\n", ids[0])
        })
    }

    fn pending(&self, ids: &[TabId]) -> BTreeMap<TabId, Vec<String>> {
        ids.iter()
            .filter_map(|id| {
                let items = self.tabs[id].pending_changes();
                (!items.is_empty()).then_some((*id, items))
            })
            .collect()
    }

    fn describe_pending(pending: &BTreeMap<TabId, Vec<String>>) -> String {
        let mut description = String::from("Unsaved changes require a Save or confirmed Discard.");
        for (id, items) in pending {
            for item in items {
                write!(description, "\n  Tab {id}: {item:?}").unwrap();
            }
        }
        description
    }

    fn recover(&self, pending: &BTreeMap<TabId, Vec<String>>) -> String {
        let directory = match tempfile::Builder::new()
            .prefix("variax-workbench-recovery-")
            .tempdir()
        {
            Ok(directory) => directory,
            Err(error) => return format!("Cannot create the private recovery directory: {error}"),
        };
        let mut report = String::new();
        let mut saved = false;
        for id in pending.keys() {
            for (name, bytes) in self.tabs[id].recovery_files(*id) {
                let path = directory.path().join(name);
                match save_new(&path, &bytes) {
                    Ok(()) => {
                        saved = true;
                        writeln!(report, "Recovered tab {id} to {path:?}").unwrap();
                    }
                    Err(error) => writeln!(report, "Cannot recover tab {id}: {error}").unwrap(),
                }
            }
        }
        if saved {
            let _ = directory.keep();
        }
        report
    }
}

fn finish(failures: usize) -> Result<(), String> {
    if failures == 0 {
        Ok(())
    } else {
        Err(format!("{failures} session command(s) failed."))
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;
    use variax_workbench::{bundle::BundleFile, rig::DeviceFamily};

    #[test]
    fn initial_refresh_choices_save_discard_or_encode_the_open_file() {
        use variax_workbench::podxt_initial_refresh::Choice;
        for choice in [Choice::Save, Choice::Discard, Choice::Cancel] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("original.l6t");
            let original = PodTone::new_podxt_tone_with_author("Original", "")
                .unwrap()
                .as_bytes()
                .to_vec();
            std::fs::write(&path, &original).unwrap();
            let mut doc = podxt::open(&path).unwrap();
            let trace = Operation::begin(Endpoint::Workbench);
            doc.command(&["edit".into(), "--name".into(), "Edited".into()], &trace)
                .unwrap();
            assert!(doc.podxt_initial_dirty());
            let (continue_switch, payload, warning) =
                doc.resolve_podxt_initial(choice, None, &trace).unwrap();
            assert!(warning.is_none());
            assert_eq!(continue_switch, choice != Choice::Cancel);
            assert_eq!(payload.is_some(), choice == Choice::Cancel);
            assert_eq!(
                std::fs::read(&path).unwrap() == original,
                choice != Choice::Save
            );
        }
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("original.l6t");
        let copy = folder.path().join("existing.l6t");
        let original = PodTone::new_podxt_tone_with_author("Original", "")
            .unwrap()
            .as_bytes()
            .to_vec();
        std::fs::write(&path, &original).unwrap();
        std::fs::write(&copy, b"keep").unwrap();
        let mut doc = podxt::open(&path).unwrap();
        let trace = Operation::begin(Endpoint::Workbench);
        doc.command(&["edit".into(), "--name".into(), "Edited".into()], &trace)
            .unwrap();
        let (continue_switch, payload, warning) = doc
            .resolve_podxt_initial(Choice::Save, Some(&copy), &trace)
            .unwrap();
        assert!(!continue_switch && payload.is_some() && warning.is_some());
        assert_eq!(std::fs::read(copy).unwrap(), b"keep");
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    fn opening_a_startup_capture_selects_the_program_and_edited_copy() {
        let first = PodTone::new_podxt_tone_with_author("First", "").unwrap();
        let second = PodTone::new_podxt_tone_with_author("Second", "").unwrap();
        let edited = PodTone::new_podxt_tone_with_author("Working copy", "").unwrap();
        let bundle = variax_workbench::pod_preset::pod_bundle_from_tones(
            false,
            &[("Tones", vec![first, second])],
        )
        .unwrap();
        let capture = Download {
            family: DeviceFamily::PodXt,
            bytes: bundle.as_bytes().to_vec(),
            selection: Some((0, 1)),
            edited_tone: Some(edited.as_bytes().to_vec()),
        };
        let document = podxt::downloaded_initial(Path::new("captured"), &capture).unwrap();
        assert_eq!(document.podxt_tone().unwrap().name(), "Working copy");
        assert!(!document.pending_changes().is_empty());
    }

    #[test]
    fn startup_capture_preserves_dirty_library_browser() {
        let folder = tempfile::tempdir().unwrap();
        let tone = PodTone::new_podxt_tone_with_author("Original", "").unwrap();
        let file = folder.path().join("tone.l6t");
        std::fs::write(&file, tone.as_bytes()).unwrap();
        let bundle =
            variax_workbench::pod_preset::pod_bundle_from_tones(false, &[("Tones", vec![tone])])
                .unwrap();
        let browser = folder.path().join("browser.l6c");
        std::fs::write(&browser, bundle.as_bytes()).unwrap();
        let mut document = podxt::open(&file).unwrap();
        let trace = Operation::begin(Endpoint::Workbench);
        document
            .command(
                &[
                    "library-browser".into(),
                    "open".into(),
                    browser.to_string_lossy().into_owned(),
                ],
                &trace,
            )
            .unwrap();
        document
            .command(
                &[
                    "library-browser".into(),
                    "rename-tone".into(),
                    "1".into(),
                    "1:1".into(),
                    "Changed".into(),
                ],
                &trace,
            )
            .unwrap();
        assert!(
            document
                .pending_changes()
                .iter()
                .any(|item| item.contains("browser 1"))
        );
        let capture = Download {
            family: DeviceFamily::PodXt,
            bytes: bundle.as_bytes().to_vec(),
            selection: Some((0, 0)),
            edited_tone: None,
        };
        document.apply_podxt_startup(&capture).unwrap();
        assert!(
            document
                .pending_changes()
                .iter()
                .any(|item| item.contains("browser 1"))
        );
    }

    #[test]
    fn downloaded_group_opens_in_order_and_focuses_the_first_success() {
        let root = tempfile::tempdir().unwrap();
        let (log, guard) = session_log::SessionLog::open(
            Some(root.path().to_owned()),
            session_log::Severity::Trace,
        );
        let trace = Operation::with_log(&log, Endpoint::Workbench);
        let mut session = Session::default();
        let variax = include_bytes!("../../tests/fixtures/editor-preset.vwm").to_vec();
        let podxt = PodTone::new_podxt_tone_with_author("Offline tone", "")
            .unwrap()
            .as_bytes()
            .to_vec();
        for (id, family, bytes) in [
            (2, DeviceFamily::VariaxWorkbench, vec![0]),
            (4, DeviceFamily::PodXt, podxt),
            (9, DeviceFamily::VariaxWorkbench, variax),
        ] {
            session.captures.insert(
                id,
                Download {
                    family,
                    bytes,
                    selection: None,
                    edited_tone: None,
                },
            );
        }
        let mut output = Vec::new();
        let mut errors = Vec::new();
        session
            .run(
                b"open-downloaded-group variax 99 podxt 4 variax 2 variax 9\n".as_slice(),
                &mut output,
                &mut errors,
                &trace,
                false,
            )
            .unwrap();
        assert!(errors.is_empty());
        let output = String::from_utf8(output).unwrap();
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines.len(), 4, "{output}");
        assert!(lines[0].starts_with("Cannot open variax capture 99:"));
        assert_eq!(lines[1], "Opened tab 1 (podxt) from capture 4.");
        assert!(lines[2].starts_with("Cannot open variax capture 2:"));
        assert_eq!(lines[3], "Opened tab 2 (variax) from capture 9.");
        assert_eq!(session.active, Some(1));
        assert_eq!(session.captures.len(), 3);

        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let events: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|row| {
                matches!(
                    row["action"]["id"].as_str(),
                    Some("open_connected_editor" | "open_connected_editors")
                )
            })
            .collect();
        assert_eq!(events.len(), 5, "{text}");
        let group = &events[4];
        assert_eq!(group["action"]["id"], "open_connected_editors");
        assert_eq!(group["disposition"], "applied");
        for (event, expected) in events[..4]
            .iter()
            .zip(["failed", "applied", "failed", "applied"])
        {
            assert_eq!(event["action"]["id"], "open_connected_editor");
            assert_eq!(event["disposition"], expected);
            assert_eq!(event["parent_operation"], group["operation"]);
        }
        assert!(events.iter().all(|row| row["action"]["input"] == "cli"));

        assert_eq!(
            session.open_downloaded("variax", None, &trace).unwrap(),
            "Opened tab 3 (variax) from capture 9.\n"
        );
        assert_eq!(session.active, Some(3));
        let invalid = ["variax", "9", "podxt", "bad"].map(str::to_owned);
        assert!(session.open_downloaded_group(&invalid, &trace).is_err());
        assert_eq!(session.active, Some(3));
        assert_eq!(session.tabs.len(), 3);

        let missing = ["podxt", "9", "variax", "99"].map(str::to_owned);
        let error = session.open_downloaded_group(&missing, &trace).unwrap_err();
        assert!(error.contains("Cannot open podxt capture 9:"));
        assert!(error.contains("Cannot open variax capture 99:"));
        assert_eq!(session.active, None);
        assert_eq!(session.tabs.len(), 3);
    }

    #[test]
    fn offline_history_keeps_the_selected_slot_in_a_downloaded_library() {
        let library = BundleFile::new_default_bundle().unwrap();
        let original_name = library.banks()[0].presets()[0].name();
        let trace = Operation::begin(Endpoint::Workbench);

        // #516: each history snapshot points at a different slot from the
        // current selection. Mark the selection through a subsequent edit.
        for (action, history, expected_name) in [
            ("undo", "variax select 0 2\nundo", original_name),
            (
                "redo",
                "variax select 0 1\nundo\nvariax select 0 2\nredo",
                "Edited",
            ),
            (
                "revert",
                "variax select 0 2\nrevert-to-original",
                original_name,
            ),
        ] {
            let mut session = Session::default();
            session.captures.insert(
                1,
                Download {
                    edited_tone: None,
                    family: DeviceFamily::VariaxWorkbench,
                    bytes: library.as_bytes().to_vec(),
                    selection: Some((0, 0)),
                },
            );
            let commands = format!(
                "open-downloaded variax 1\nvariax edit --name Edited\n{history}\nvariax edit --name Selected"
            );
            for line in commands.lines() {
                session
                    .command(
                        &shlex::split(line).unwrap(),
                        &trace,
                        &mut false,
                        &mut Vec::new(),
                        DownloadTerminal {
                            initial: None,
                            input: None,
                            errors: &mut Vec::new(),
                        },
                    )
                    .unwrap();
            }
            let (_, bytes) = session.active_document().unwrap().recovery();
            let restored = BundleFile::parse(bytes.to_vec()).unwrap();
            let presets = restored.banks()[0].presets();
            assert_eq!(presets[2].name(), "Selected", "{action}");
            assert_eq!(presets[0].name(), expected_name, "{action}");
        }
    }

    #[test]
    fn session_download_parses_startup_flags_without_consuming_the_next_command() {
        let mut session = Session::default();
        let mut output = Vec::new();
        let mut errors = Vec::new();
        session.run(
            b"device download podxt --skip --skip-startup-backup --json\ndevice download variax --skip --startup-backup --json\nquit\n".as_slice(),
            &mut output,
            &mut errors,
            &Operation::begin(Endpoint::Workbench),
            false,
        ).unwrap();
        assert!(errors.is_empty());
        assert!(session.captures.is_empty());
        let output = String::from_utf8(output).unwrap();
        let mut lines = output.lines();
        for _ in 0..2 {
            let line = lines.next().unwrap();
            assert!(serde_json::from_str::<serde_json::Value>(line).is_ok());
            assert!(line.contains("skipped"));
        }
        assert_eq!(lines.next(), Some("Session closed."));
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn failed_startup_backup_preserves_the_download_and_its_capture_number() {
        let mut session = Session::default();
        let mut output = Vec::new();
        let result = session.retain_download(
            DownloadOutcome {
                execution: variax_workbench::cli_device::DownloadExecution::Completed,
                capture: Some(Download {
                    edited_tone: None,
                    family: DeviceFamily::VariaxWorkbench,
                    bytes: include_bytes!("../../tests/fixtures/editor-preset.vwm").to_vec(),
                    selection: None,
                }),
                startup: Err(CommandError::refused("Backup directory unavailable.")),
            },
            false,
            &mut output,
        );
        assert_eq!(result.unwrap_err().status, Status::Refused);
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("Retained capture 1")
        );
        session
            .open_downloaded("variax", Some(1), &Operation::begin(Endpoint::Workbench))
            .unwrap();
        assert!(session.active_document().is_ok());
    }

    #[test]
    fn retained_capture_is_a_separate_editable_document_with_save_as() {
        let bytes = include_bytes!("../../tests/fixtures/editor-preset.vwm").to_vec();
        let mut session = Session::default();
        session.captures.insert(
            1,
            Download {
                edited_tone: None,
                family: DeviceFamily::VariaxWorkbench,
                bytes,
                selection: None,
            },
        );
        let directory = tempfile::tempdir().unwrap();
        let saved = directory.path().join("captured.vwm");
        let commands = format!(
            "open-downloaded variax 1\nvariax edit --name 'Retained edit'\nundo\nredo\nsave-as '{}'\nquit\n",
            saved.display()
        );
        let trace = Operation::begin(Endpoint::Workbench);
        let mut output = Vec::new();
        let mut errors = Vec::new();
        session
            .run(commands.as_bytes(), &mut output, &mut errors, &trace, false)
            .unwrap();
        assert!(errors.is_empty(), "{:?}", String::from_utf8_lossy(&errors));
        assert_eq!(
            variax_workbench::document::EditorDocument::open(&saved)
                .unwrap()
                .preset()
                .name(),
            "Retained edit"
        );
        assert!(
            String::from_utf8(output)
                .unwrap()
                .contains("Opened tab 1 (variax) from capture 1")
        );
        assert!(session.captures.contains_key(&1));
        session.open_downloaded("variax", Some(1), &trace).unwrap();
        let error = session.save(None, false, &trace).unwrap_err();
        assert!(error.contains("Use Save As"), "{error}");
    }
}
