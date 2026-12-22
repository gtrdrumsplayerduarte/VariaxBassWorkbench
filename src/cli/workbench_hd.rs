use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use variax_workbench::{
    HistoryAction,
    cli_actions::WorkbenchCommand,
    cli_output::CommandError,
    open_candidate, outputln,
    session_log::{
        self, Control, Disposition, Endpoint, Operation, ShellInput, UiAction, WidgetInput,
    },
    workbench_hd_bank_bundle::{BANKS_PER_BUNDLE, PRESETS_PER_BANK},
    workbench_hd_editor::{
        Action, Drafts, LibrarianAction, ParameterKey, ParameterValue, PresetSlot, VerifiedGuitar,
    },
    workbench_hd_factory,
    workbench_hd_file::Document,
    workbench_hd_preview::FILE_BYTES_CEILING,
};

pub(super) fn dialog_view(args: &[OsString]) -> Result<(), CommandError> {
    use variax_workbench::workbench_hd_dialogs::ViewAction;
    let [action] = args else {
        return Err(CommandError::usage(
            "Use dialog-view pickups|strings|levels|tunings|close.",
        ));
    };
    let (action, label) = match action.to_str() {
        Some("pickups") => (ViewAction::Pickups, "Pickup controls"),
        Some("strings") => (ViewAction::Strings, "Strings: tuning, Pitch, Cents, Mix"),
        Some("levels") => (
            ViewAction::Levels,
            "String Levels: unavailable without a verified connection",
        ),
        Some("tunings") => (
            ViewAction::Tunings,
            "Alternate Tunings: guitar and user lists",
        ),
        Some("close") => (ViewAction::Close, "Dialog closed"),
        _ => {
            return Err(CommandError::usage(
                "Use dialog-view pickups|strings|levels|tunings|close.",
            ));
        }
    };
    let _log = session_log::start(variax_workbench::output_paths::log());
    action.record(&Operation::begin(Endpoint::WorkbenchHd), WidgetInput::Other);
    outputln!("{label}")?;
    Ok(())
}

pub(super) fn simulate_levels(mut args: &[OsString]) -> Result<(), CommandError> {
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_dialogs::{
        FakeLevelDialog, FakeLevelLink, LevelAction, level_word,
    };
    let usage = || {
        CommandError::usage(
            "Use simulate-levels [--set STRING DB]... --store|--cancel; STRING is 0 (Hi E) through 5 (Lo E). Simulation only.",
        )
    };
    let mut actions = Vec::new();
    let mut finished = false;
    while let Some((first, tail)) = args.split_first() {
        match first.to_str() {
            Some("--set") if !finished => {
                let [string, db, rest @ ..] = tail else {
                    return Err(usage());
                };
                let string = string
                    .to_str()
                    .and_then(|value| value.parse::<u8>().ok())
                    .ok_or_else(usage)?;
                let db = db
                    .to_str()
                    .and_then(|value| value.parse::<f32>().ok())
                    .ok_or_else(usage)?;
                if string >= 6 || level_word(db).is_err() {
                    return Err(usage());
                }
                actions.push(LevelAction::Set { string, db });
                args = rest;
            }
            Some("--store" | "--cancel") if !finished && tail.is_empty() => {
                let action = if first == "--store" {
                    LevelAction::Store
                } else {
                    LevelAction::Cancel
                };
                actions.push(action);
                finished = true;
                args = tail;
            }
            _ => return Err(usage()),
        }
    }
    if !finished {
        return Err(usage());
    }
    let mut reply = dialog_frames::set_levels([0x7fffff; 6]).expect("synthetic fixture");
    reply[6] = 0x57;
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    let mut dialog = FakeLevelDialog::open(FakeLevelLink::new(reply, None, false));
    for action in actions {
        dialog.apply(action, WidgetInput::Other, &operation)?;
    }
    outputln!("Synthetic only; checked fake release completed.")?;
    for frame in dialog.link().writes() {
        let bytes = frame
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        outputln!("{bytes}")?;
    }
    Ok(())
}

pub(super) fn upload(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    use variax_workbench::workbench_hd_upload::Kind;
    let kind = match command {
        WorkbenchCommand::Wb2SendEdit if args.is_empty() => Kind::Edit,
        WorkbenchCommand::Wb2Store if args == ["--confirm"] => Kind::Store,
        WorkbenchCommand::Wb2UploadAll if args == ["--confirm"] => Kind::All,
        _ => {
            return Err(CommandError::usage(format!(
                "Usage: variax-workbench {}",
                command.spec().usage()
            )));
        }
    };
    let _log = session_log::start(variax_workbench::output_paths::log());
    run_upload(None, Operation::begin(Endpoint::WorkbenchHd), kind, || {
        false
    })
}

fn run_upload(
    worker: Option<line6_devices::family::workbench_hd::upload_worker::UploadWorker>,
    operation: Operation,
    kind: variax_workbench::workbench_hd_upload::Kind,
    stop: impl FnMut() -> bool,
) -> Result<(), CommandError> {
    variax_workbench::workbench_hd_upload::run_cli(
        worker,
        operation,
        kind,
        stop,
        |completed, total| outputln!("{completed} of {total}"),
        || outputln!("Backup failed; upload continued."),
    )
}

pub(super) fn download_all() -> Result<(), CommandError> {
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    run_download(None, operation, || false)
}

pub(super) fn backup() -> Result<(), CommandError> {
    use session_log::{DeviceCheckAuxAction, DeviceCheckAuxEvent};
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    operation.device_check_aux(
        DeviceCheckAuxAction::WorkbenchHdBackup,
        DeviceCheckAuxEvent::WorkerAdmission,
        Disposition::Blocked,
    );
    Err(CommandError::refused(
        "Workbench HD backup is unavailable until a verified native download route exists (#560).",
    ))
}

fn run_download(
    worker: Option<line6_devices::family::workbench_hd::worker::DownloadWorker>,
    operation: Operation,
    mut stop: impl FnMut() -> bool,
) -> Result<(), CommandError> {
    let Some(worker) = worker else {
        variax_workbench::workbench_hd_download::unavailable(&operation, WidgetInput::Other);
        return Err(CommandError::refused(
            "Workbench HD library download is unavailable on native routes.",
        ));
    };
    let mut download = variax_workbench::workbench_hd_download::Download::start(
        worker,
        operation,
        WidgetInput::Other,
    );
    let mut displayed = 0;
    let mut output_error = None;
    loop {
        if stop() {
            download.cancel(WidgetInput::Other);
        }
        download.poll();
        if download.completed() != displayed {
            displayed = download.completed();
            if output_error.is_none()
                && let Err(error) = outputln!("{displayed} of 60")
            {
                output_error = Some(error);
                download.cancel(WidgetInput::Other);
            }
        }
        if let Some(outcome) = download.outcome() {
            if let Some(error) = output_error {
                return Err(error);
            }
            return match outcome {
                Ok(_) => {
                    outputln!("Synthetic download complete.")?;
                    Ok(())
                }
                Err(error) if error.starts_with("Checked release failed") => {
                    Err(CommandError::refused(
                        "Download stopped; checked release failed and guitar state is unverified.",
                    ))
                }
                Err(_) => Err(CommandError::refused(
                    "Download stopped; guitar state is unverified.",
                )),
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

pub(super) fn simulate_tunings(mut args: &[OsString]) -> Result<(), CommandError> {
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_tuning::{
        FakeTuningLink, FakeTuningSession, SelectionMode, TuningAction, UserTuningCollection,
        valid_dialog_name,
    };
    let usage = || {
        CommandError::usage(
            "Use simulate-tunings [--source WBAT] [--save-as NEW_WBAT] [--guitar INDEX | --user INDEX | --toggle-guitar INDEX | --toggle-user INDEX | --range-guitar INDEX | --range-user INDEX | --copy | --begin-rename | --rename NAME | --cancel-rename | --delete --confirm]... --close. Simulation only.",
        )
    };
    let mut actions = Vec::new();
    let mut closed = false;
    let mut source = None;
    let mut destination = None;
    while let Some((first, tail)) = args.split_first() {
        match first.to_str() {
            Some("--source" | "--save-as") => {
                let [path, rest @ ..] = tail else {
                    return Err(usage());
                };
                let slot = if first == "--source" {
                    &mut source
                } else {
                    &mut destination
                };
                if slot.replace(PathBuf::from(path)).is_some() {
                    return Err(usage());
                }
                args = rest;
            }
            Some(
                "--guitar" | "--user" | "--toggle-guitar" | "--toggle-user" | "--range-guitar"
                | "--range-user",
            ) => {
                let [index, rest @ ..] = tail else {
                    return Err(usage());
                };
                let index = index
                    .to_str()
                    .and_then(|value| value.parse::<usize>().ok())
                    .ok_or_else(usage)?;
                let toggle = first.to_string_lossy().starts_with("--toggle-");
                let mode = if first.to_string_lossy().starts_with("--range-") {
                    SelectionMode::Range
                } else if toggle {
                    SelectionMode::Toggle
                } else {
                    SelectionMode::Replace
                };
                let action = if first.to_string_lossy().ends_with("guitar") {
                    TuningAction::SelectGuitar { index, mode }
                } else {
                    TuningAction::SelectUser { index, mode }
                };
                actions.push(action);
                args = rest;
            }
            Some("--copy") => {
                actions.push(TuningAction::CopyToUser);
                args = tail;
            }
            Some("--begin-rename") => {
                actions.push(TuningAction::BeginRename);
                args = tail;
            }
            Some("--cancel-rename") => {
                actions.push(TuningAction::CancelRename);
                args = tail;
            }
            Some("--rename") => {
                let [name, rest @ ..] = tail else {
                    return Err(usage());
                };
                let name = name.to_str().ok_or_else(usage)?;
                if !valid_dialog_name(name) {
                    return Err(usage());
                }
                actions.push(TuningAction::RenameUser(name.as_bytes().to_vec()));
                args = rest;
            }
            Some("--delete") => {
                let [confirm, rest @ ..] = tail else {
                    return Err(usage());
                };
                if confirm != "--confirm" {
                    return Err(usage());
                }
                actions.push(TuningAction::DeleteUsers);
                args = rest;
            }
            Some("--close") if tail.is_empty() => {
                actions.push(TuningAction::Close);
                closed = true;
                args = tail;
            }
            _ => return Err(usage()),
        }
    }
    if !closed {
        return Err(usage());
    }
    let mut replies = Vec::new();
    for (index, name) in [b"Fixture A".as_slice(), b"Fixture B"]
        .into_iter()
        .enumerate()
    {
        let mut reply =
            dialog_frames::write_tuning(index as u8, [0; 6], name).expect("synthetic fixture");
        reply[6] = 0x1b;
        replies.push(Some(reply));
    }
    let has_source = source.is_some();
    let mut collection = if let Some(path) = source {
        let bytes = open_candidate(&path, FILE_BYTES_CEILING)?;
        UserTuningCollection::parse(&bytes)?
    } else {
        UserTuningCollection::default()
    };
    if collection.incomplete {
        return Err(CommandError::refused(
            "Tuning collection is incomplete; source was preserved.",
        ));
    }
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    let mut session = FakeTuningSession::open(
        FakeTuningLink::new(replies, None, false),
        collection.tunings.clone(),
    );
    for action in actions {
        if let Err(error) = session.apply(action, WidgetInput::Other, &operation) {
            let release = if session.active() {
                session
                    .apply(TuningAction::Close, WidgetInput::Other, &operation)
                    .err()
            } else {
                None
            };
            return Err(format!(
                "{error}{}",
                release.map_or_else(String::new, |release| format!("; {release}"))
            )
            .into());
        }
    }
    if let Some(path) = destination {
        collection.tunings = session.lists().user().to_vec();
        collection.save_new(&path)?;
    }
    if has_source {
        outputln!("Synthetic guitar only; checked fake release completed.")?;
    } else {
        outputln!("Synthetic only; checked fake release completed.")?;
    }
    outputln!(
        "Synthetic fixture: {} of 11 guitar tunings.",
        session.link().fixture_count()
    )?;
    for (index, tuning) in session.lists().user().iter().enumerate() {
        outputln!("user\t{index}\t{}", String::from_utf8_lossy(&tuning.name))?;
    }
    for frame in session.link().writes() {
        let bytes = frame
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        outputln!("{bytes}")?;
    }
    Ok(())
}

pub(super) fn factory(args: &[OsString]) -> Result<(), CommandError> {
    let [data_root] = args else {
        return Err(CommandError::usage(format!(
            "Usage: variax-workbench {}",
            WorkbenchCommand::Wb2Factory.spec().usage()
        )));
    };
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::Workbench);
    let path = workbench_hd_factory::path(Path::new(data_root));
    let Some(names) = workbench_hd_factory::load(&path, &operation, ShellInput::Cli)? else {
        return Err(CommandError::refused(format!(
            "No local Workbench HD factory bundle at {}.",
            path.display()
        )));
    };
    outputln!(
        "Workbench HD factory bundle: {BANKS_PER_BUNDLE} banks, {} presets.",
        names.len()
    )?;
    for (index, name) in names.iter().enumerate() {
        let bank = index / PRESETS_PER_BANK + 1;
        let slot = index % PRESETS_PER_BANK + 1;
        outputln!("preset\t{bank}\t{slot}\t{name:?}")?;
    }
    Ok(())
}

pub(super) fn device_info(args: &[OsString]) -> Result<(), CommandError> {
    if !args.is_empty() {
        return Err(CommandError::usage(format!(
            "Usage: variax-workbench {}",
            WorkbenchCommand::Wb2DeviceInfo.spec().usage()
        )));
    }
    let _log = session_log::start(variax_workbench::output_paths::log());
    Operation::begin(Endpoint::WorkbenchHd).ui(
        Control::ShellCommand,
        UiAction::ShellCommand {
            id: session_log::ShellAction::OpenWb2DeviceInfo,
            input: ShellInput::Cli,
        },
        Disposition::Applied,
    );
    let info = variax_workbench::cli_device::workbench_hd_passive_observation();
    outputln!(
        "{}",
        variax_workbench::workbench_hd_device_info::cli_text(&info)
    )?;
    Ok(())
}

pub(super) fn quit(args: &[OsString]) -> Result<(), CommandError> {
    use variax_workbench::workbench_hd_quit::{Decision, FileOutcome, SessionFiles};

    let usage = || {
        CommandError::usage(format!(
            "Usage: variax-workbench {}",
            WorkbenchCommand::Wb2Quit.spec().usage()
        ))
    };
    let (data_root, source_root, answer) = match args {
        [root, answer] => (root, root, answer),
        [root, option, source, answer] if option == "--source-dir" => {
            let same = |destination: &Path, source: &Path| {
                std::fs::canonicalize(destination)
                    .ok()
                    .zip(std::fs::canonicalize(source).ok())
                    .is_some_and(|(destination, source)| destination == source)
            };
            if same(Path::new(root), Path::new(source))
                || same(
                    &Path::new(root).join("workbench-hd"),
                    &Path::new(source).join("workbench-hd"),
                )
            {
                return Err(CommandError::refused(
                    "Import source and app data folders must be different.",
                ));
            }
            (root, source, answer)
        }
        _ => return Err(usage()),
    };
    let decision = match answer.to_str() {
        Some("--yes") => Decision::Save,
        Some("--decline") => Decision::Decline,
        _ => return Err(usage()),
    };
    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    let outcomes = SessionFiles::load(Path::new(source_root), Path::new(data_root)).resolve(
        decision,
        &operation,
        ShellInput::Cli,
    );
    for outcome in &outcomes {
        outputln!("{outcome}")?;
    }
    if matches!(decision, Decision::Save) && outcomes.iter().any(FileOutcome::failed) {
        return Err(CommandError::refused(
            "One or more Workbench HD quit files could not be saved.",
        ));
    }
    Ok(())
}

pub(super) fn print_help() -> Result<(), CommandError> {
    outputln!(
        "\nEdits and history run in order on the active preset in a WB2P, WB2K or WB2B file.\n\
         Use --slot BANK SLOT to select a zero-based bank and slot. The first preset is active on open.\n\
         Use --select-all to select all loaded rows and --copy to copy the selection in list order.\n\
         Use --paste to replace drafts starting at the active slot if every copy fits.\n\
         Append --list to show all 60 positions and their selection, active, modified and unsaved states.\n\
         The default output is tab-separated: group, zero-based index, type tag, raw value bits.\n\
         Use decimal or 0x-prefixed hexadecimal for uint, and a finite decimal for float.\n\
         Example: workbench-hd edit preset.whd --set BODY 5 float 0.25 --undo --redo\n\
         Append --save-as OUTPUT [--replace] to publish the current drafts. --replace is required to replace a file.\n\
         The source file is read-only. This command uses no device."
    )
}

pub(super) fn edit(path: &Path, edits: &[OsString]) -> Result<(), CommandError> {
    if path.as_os_str().as_encoded_bytes().starts_with(b"--") {
        return Err(CommandError::usage(
            "Supply a Workbench HD file first. Use ./ for file names starting with --.",
        ));
    }

    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::WorkbenchHd);
    let result = edit_document(path, edits, &operation);
    operation.finished(result.is_ok());
    result
}

fn edit_document(
    path: &Path,
    edits: &[OsString],
    operation: &Operation,
) -> Result<(), CommandError> {
    let bytes = open_candidate(path, FILE_BYTES_CEILING)?;
    let mut drafts = Drafts::parse(&bytes)?;
    edit_drafts(path, bytes, &mut drafts, edits, operation, None)
}

fn edit_drafts(
    path: &Path,
    bytes: Vec<u8>,
    drafts: &mut Drafts,
    mut edits: &[OsString],
    operation: &Operation,
    mut guitar: Option<&mut VerifiedGuitar<'_, '_, '_>>,
) -> Result<(), CommandError> {
    while let Some((first, tail)) = edits.split_first() {
        let child = operation.child(Endpoint::WorkbenchHd);
        let (action, rest) = match first.to_str() {
            Some("--save-as") => {
                let (destination, replace) = match tail {
                    [destination] => (destination, false),
                    [destination, flag] if flag == "--replace" => (destination, true),
                    _ => {
                        return Err(CommandError::usage(
                            "Use --save-as OUTPUT [--replace] after the edits.",
                        ));
                    }
                };
                if destination.as_encoded_bytes().starts_with(b"--") {
                    return Err(CommandError::usage(
                        "Supply a destination path after --save-as.",
                    ));
                }
                let mut document = Document::parse(path.to_path_buf(), bytes, None)?;
                return save_drafts(
                    drafts,
                    &mut document,
                    PathBuf::from(destination),
                    replace,
                    &child,
                );
            }
            Some("--list") if tail.is_empty() => return print_librarian(drafts),
            Some("--slot" | "--select-all" | "--copy" | "--paste") => {
                let (action, rest) = match first.to_str() {
                    Some("--slot") => {
                        let [bank, slot, rest @ ..] = tail else {
                            return Err(CommandError::usage("Use --slot BANK SLOT."));
                        };
                        let index = |arg: &OsString| {
                            arg.to_str()
                                .and_then(|value| value.parse().ok())
                                .ok_or("Use a zero-based bank and slot.")
                        };
                        (
                            LibrarianAction::Select(PresetSlot::new(index(bank)?, index(slot)?)?),
                            rest,
                        )
                    }
                    Some("--select-all") => (LibrarianAction::SelectAll, tail),
                    Some("--copy") => (LibrarianAction::Copy, tail),
                    Some("--paste") => (LibrarianAction::Paste, tail),
                    _ => unreachable!("matched librarian flag"),
                };
                drafts.librarian_with_guitar(
                    action,
                    WidgetInput::Other,
                    &child,
                    guitar.as_deref_mut(),
                )?;
                edits = rest;
                continue;
            }
            Some("--set") => {
                let [group, index, kind, value, rest @ ..] = tail else {
                    return Err(CommandError::usage(
                        "Use --set GROUP INDEX uint|float VALUE.",
                    ));
                };
                let key = ParameterKey::new(
                    group.to_str().ok_or("Use a WB2P parameter group code.")?,
                    index
                        .to_str()
                        .and_then(|value| value.parse().ok())
                        .ok_or("Use a zero-based parameter index.")?,
                )?;
                (
                    Action::SetParameter {
                        key,
                        value: parameter_value(kind.to_str(), value.to_str())?,
                    },
                    rest,
                )
            }
            Some("--undo") => (Action::History(HistoryAction::Undo), tail),
            Some("--redo") => (Action::History(HistoryAction::Redo), tail),
            Some("--revert-to-original") => {
                (Action::History(HistoryAction::RevertToOriginal), tail)
            }
            _ => {
                return Err(CommandError::usage(
                    "Use --slot, --select-all, --copy, --paste, --set, --undo, --redo, --revert-to-original, or finish with --list or --save-as.",
                ));
            }
        };
        drafts
            .active_mut()
            .expect("a WB2 file has a preset")
            .apply(action, WidgetInput::Other, &child)?;
        edits = rest;
    }
    for parameter in drafts
        .active()
        .expect("a WB2 file has a preset")
        .parameters()
    {
        outputln!(
            "{}\t{}\t{}\t0x{:08x}",
            String::from_utf8_lossy(&parameter.group),
            parameter.index,
            parameter.type_tag,
            parameter.value_bits,
        )?;
    }
    Ok(())
}

fn print_librarian(drafts: &Drafts) -> Result<(), CommandError> {
    outputln!("bank\tslot\tselected\tactive\tmodified\tunsaved\tname")?;
    for bank in 0..BANKS_PER_BUNDLE {
        for slot in 0..PRESETS_PER_BANK {
            let key = PresetSlot::new(bank, slot).expect("visible WB2 slot");
            let (name, unsaved) = drafts.entry(key).unwrap_or(("", false));
            outputln!(
                "{bank}\t{slot}\t{}\t{}\t{}\t{unsaved}\t{name:?}",
                drafts.is_selected(key),
                drafts.selected() == Some(key),
                drafts.is_modified(key),
            )?;
        }
    }
    Ok(())
}

fn save_drafts(
    drafts: &mut Drafts,
    document: &mut Document,
    destination: PathBuf,
    replace: bool,
    operation: &Operation,
) -> Result<(), CommandError> {
    let action = UiAction::ShellCommand {
        id: document.kind().save_action(),
        input: ShellInput::Cli,
    };
    operation.ui(Control::ShellCommand, action, Disposition::Accepted);
    let result = drafts.save_as_with_replace(document, destination, replace);
    let outcome = if result.is_ok() {
        Disposition::Applied
    } else {
        Disposition::Failed
    };
    operation.ui(Control::ShellCommand, action, outcome);
    operation.finished(result.is_ok());
    Ok(result?)
}

fn parameter_value(kind: Option<&str>, value: Option<&str>) -> Result<ParameterValue, String> {
    let value = value.ok_or("Use a numeric parameter value.")?;
    match kind {
        Some("uint") => {
            let bits = match value.strip_prefix("0x") {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => value.parse(),
            };
            bits.map(ParameterValue::Integer).map_err(|_| {
                "Use an unsigned 32-bit decimal or 0x-prefixed hexadecimal value.".into()
            })
        }
        Some("float") => value
            .parse()
            .map(ParameterValue::Float)
            .map_err(|_| "Use a finite decimal float value.".into()),
        _ => Err("Use uint or float for the parameter type.".into()),
    }
}

pub(super) fn simulate_pitch_fx(mut args: &[OsString]) -> Result<(), CommandError> {
    use variax_workbench::workbench_hd_pitch_fx::{PitchFx, PitchFxAction, pitch_display};
    let usage = || {
        CommandError::usage(
            "Use simulate-pitch-fx [--octave STRING on|off | --cents STRING VALUE | --mix STRING VALUE | --cents-lock on|off | --mix-lock on|off | --preset PITCH1..6 MIX1..6]...; STRING is 0 (Hi E) through 5 (Lo E). Simulation only.",
        )
    };
    let parse_bool = |s: &OsString| match s.to_str() {
        Some("on") => Some(true),
        Some("off") => Some(false),
        _ => None,
    };
    let mut actions = Vec::new();
    while let Some((first, tail)) = args.split_first() {
        let (action, rest) = match first.to_str() {
            Some("--octave" | "--cents" | "--mix") => {
                let [string, value, rest @ ..] = tail else {
                    return Err(usage());
                };
                let string = string
                    .to_str()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|s| *s < 6)
                    .ok_or_else(usage)?;
                let action = match first.to_str() {
                    Some("--octave") => PitchFxAction::Octave {
                        string,
                        enabled: parse_bool(value).ok_or_else(usage)?,
                    },
                    Some("--cents") => PitchFxAction::Cents {
                        string,
                        cents: value
                            .to_str()
                            .and_then(|s| s.parse().ok())
                            .ok_or_else(usage)?,
                    },
                    _ => PitchFxAction::Mix {
                        string,
                        percent: value
                            .to_str()
                            .and_then(|s| s.parse().ok())
                            .ok_or_else(usage)?,
                    },
                };
                (action, rest)
            }
            Some("--cents-lock" | "--mix-lock") => {
                let [value, rest @ ..] = tail else {
                    return Err(usage());
                };
                let value = parse_bool(value).ok_or_else(usage)?;
                (
                    if first == "--cents-lock" {
                        PitchFxAction::CentsLock(value)
                    } else {
                        PitchFxAction::MixLock(value)
                    },
                    rest,
                )
            }
            Some("--preset") => {
                if tail.len() < 12 {
                    return Err(usage());
                }
                let values = tail[..12]
                    .iter()
                    .map(|value| {
                        value
                            .to_str()
                            .and_then(|s| s.parse::<f32>().ok())
                            .filter(|value| value.is_finite())
                            .ok_or_else(usage)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let mut pitch = [0.0; 6];
                let mut mix = [0.0; 6];
                pitch.copy_from_slice(&values[..6]);
                mix.copy_from_slice(&values[6..]);
                (PitchFxAction::Preset { pitch, mix }, &tail[12..])
            }
            _ => return Err(usage()),
        };
        actions.push(action);
        args = rest;
    }
    let _log = session_log::start(variax_workbench::output_paths::log());
    PitchFx::record_start(WidgetInput::Other, &Operation::begin(Endpoint::WorkbenchHd));
    let mut model = PitchFx::new([0.0; 6], [0.0; 6]).expect("finite fixtures");
    for action in actions {
        model
            .apply(
                action,
                WidgetInput::Other,
                &Operation::begin(Endpoint::WorkbenchHd),
            )
            .map_err(|e| CommandError::usage(e.to_owned()))?;
    }
    for (string, value) in model.pitch().iter().enumerate() {
        let view = pitch_display(*value);
        outputln!(
            "string {string}: +12={} cents={} mix={}%",
            view.octave,
            view.cents,
            model.mix_percent(string)
        )?;
    }
    for send in model.sends() {
        outputln!("synthetic {send:?}")?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/common/workbench_hd_link.rs"]
mod workbench_hd_link;

#[cfg(test)]
#[path = "../../tests/common/workbench_hd_download.rs"]
mod workbench_hd_download_fake;

#[cfg(test)]
mod tests {
    use super::*;
    use line6_devices::{
        family::workbench_hd::Guitar,
        session::{Link, Quiet, RouteClass, Session},
    };
    use std::time::Duration;
    use variax_workbench::workbench_hd_bank_bundle::{Wb2Bank, Wb2PresetRecord};
    use workbench_hd_link::{Fake, FakePolicy, IDENTITY, MODEL, SETUP, Step};

    #[test]
    fn upload_cli_uses_fake_worker_and_enforces_store_confirmation() {
        use line6_devices::family::workbench_hd::{
            PresetSlot,
            upload::{PROGRAM_WORDS, Reply, Transfer, fake::Wire},
            upload_worker::{Mode, UploadWorker},
        };
        use variax_workbench::workbench_hd_upload::Kind;
        assert!(upload(WorkbenchCommand::Wb2Store, &[]).is_err());
        assert!(upload(WorkbenchCommand::Wb2UploadAll, &[]).is_err());
        assert!(upload(WorkbenchCommand::Wb2Store, &["--confirm".into()]).is_err());
        let transfer = Transfer::store(
            &[0; PROGRAM_WORDS],
            PresetSlot::new(0, 0).unwrap(),
            0x0200_006a,
        )
        .unwrap();
        let worker = UploadWorker::start(
            Mode::Store,
            vec![transfer],
            Wire {
                replies: vec![Reply::Ack, Reply::Ack, Reply::Ack].into(),
                ..Wire::default()
            },
            None,
            || Ok(()),
        );
        assert!(
            run_upload(
                Some(worker),
                Operation::begin(Endpoint::WorkbenchHd),
                Kind::Store,
                || false
            )
            .is_ok()
        );
    }

    #[test]
    fn download_cli_runs_fake_worker_and_waits_for_checked_release() {
        use std::sync::atomic::Ordering;
        let (worker, _, releases) = workbench_hd_download_fake::worker_after(None, false);
        let operation = Operation::begin(Endpoint::WorkbenchHd);
        assert!(run_download(Some(worker), operation, || false).is_ok());
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn download_cli_cancel_stops_the_fake_worker_and_checks_release() {
        use std::sync::atomic::Ordering;
        let (worker, reads, releases) = workbench_hd_download_fake::worker_after(Some(1), false);
        let operation = Operation::begin(Endpoint::WorkbenchHd);
        assert!(
            run_download(Some(worker), operation, || reads.load(Ordering::SeqCst) > 0).is_err()
        );
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn download_cli_release_failure_does_not_report_success() {
        use std::sync::atomic::Ordering;
        let (worker, _, releases) = workbench_hd_download_fake::worker_after(None, true);
        let operation = Operation::begin(Endpoint::WorkbenchHd);
        assert!(run_download(Some(worker), operation, || false).is_err());
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn slot_flag_uses_verified_send_and_keeps_prior_selection_on_error() {
        let preset = Wb2PresetRecord::parse(
            b"FORM\0\0\0\x24WB2PPINF\0\0\0\x0c\0\0\0\x03\0\0\0\0\0\0\0\0LIST\0\0\0\x04PRST",
        )
        .unwrap();
        let bank = Wb2Bank::new(&[0; 12], std::array::from_fn(|_| preset.clone()))
            .unwrap()
            .to_bytes()
            .unwrap();
        let mut drafts = Drafts::parse(&bank).unwrap();
        let mut fake = Fake::new(RouteClass::LinuxVariaxUsbInterface);
        fake.fail_program = Some(2);
        let steps = fake.steps.clone();
        let mut log = Quiet;
        let mut session = Session::new(&mut fake as &mut dyn Link, &FakePolicy, &mut log);
        let mut guitar = Guitar::identify(&mut session).unwrap();
        let operation = Operation::begin(Endpoint::WorkbenchHd);
        let run = |drafts: &mut Drafts, guitar: &mut VerifiedGuitar<'_, '_, '_>, bank_arg, slot| {
            edit_drafts(
                Path::new("synthetic.bnk"),
                bank.clone(),
                drafts,
                &["--slot", bank_arg, slot].map(OsString::from),
                &operation,
                Some(guitar),
            )
        };
        run(&mut drafts, &mut guitar, "0", "1").unwrap();
        let selected = Some(PresetSlot::new(0, 1).unwrap());
        assert_eq!(drafts.selected(), selected);
        for (bank, slot) in [("0", "2"), ("0", "5"), ("1", "0"), ("12", "0")] {
            assert!(run(&mut drafts, &mut guitar, bank, slot).is_err());
            assert_eq!(drafts.selected(), selected);
        }
        assert_eq!(
            *steps.borrow(),
            [
                Step::Write(IDENTITY.to_vec()),
                Step::Write(SETUP.to_vec()),
                Step::Write(MODEL.to_vec()),
                Step::Write(vec![0xc0, 1]),
                Step::Pause(Duration::from_millis(500)),
                Step::Write(vec![0xc0, 2]),
            ]
        );
    }

    #[test]
    fn wrong_identity_never_supplies_a_verified_guitar_to_the_slot_action() {
        let mut fake = Fake::new(RouteClass::PodHdVdi);
        fake.member = 4;
        let steps = fake.steps.clone();
        let mut log = Quiet;
        let mut session = Session::new(&mut fake as &mut dyn Link, &FakePolicy, &mut log);
        assert!(Guitar::identify(&mut session).is_err());
        assert_eq!(*steps.borrow(), [Step::Write(IDENTITY.to_vec())]);
    }
}
