use std::{ffi::OsString, path::Path};
use variax_workbench::{
    HistoryAction,
    bundle::{LibraryDrop, LibraryRow},
    cli_device::VariaxLiveEdit,
    document::{
        CollectionEdit, CurrentPatchAction, CurrentPatchBuffers, EditorDocument, LibraryDirectory,
        LibraryTransfer, SlotBuffer, save_new, save_selected_variax_models,
    },
    host::ModelLibrary,
    rig::{RoleKind, Session},
    session_log::{
        Command, Decision, Dialog, Disposition, EditorAction, LiveStage, Operation, PickerStage,
        TextField, Transfer, WidgetInput,
    },
};

mod files;

use super::{Document, Family, Resolution, outcome, output_path};
use crate::cli::variax::{Edit, create_new, describe, index, parse_edit};

pub(super) const HELP: &str = "Variax commands for the active tab (BANK and SLOT are zero-based):

  variax inspect [--slot BANK SLOT]     Inspect the document or a model
  variax open FILE [--cancel | --discard --confirm | --save --confirm | --save-as FILE]
                                        Open in this tab, parking a library when opening a model
  variax open FILE [OPEN OPTIONS] --audition --yes --confirm [--unit ID]
                                        Play a compatible model on the guitar before opening it
  variax save-name --rename | --keep-name --confirm | --cancel
                                        Save after choosing how to handle a name mismatch
  variax copy-settings | copy-settings-to-swap
  variax paste-settings --confirm | paste-settings-from-swap --confirm | swap-settings --confirm
                                        Apply only model settings to the current patch
  variax new-model FILE [--replace | --retry] [OPEN OPTIONS]
                                        Create a standalone model at a new path
  variax open-backup BACKUP NEW_LIBRARY --keep | --replace --confirm | --cancel
                                        Import a verified library, optionally opening it here
  variax return-library [same choices]  Restore the parked library
  variax render FILE | --cancel         Save the selected model's offline program image
  variax select BANK SLOT               Select a model without editing
  variax edit [--slot BANK SLOT] [--keep-controls] [--body-definitions DIR] EDIT
                                        Apply one edit option from variax edit --help
  variax live-edit [--unit ID] --yes --confirm
  variax live-edit --cancel
  variax send-edit-buffer [--unit ID] --yes --confirm | --cancel
  variax extract BANK SLOT FILE [--replace]         Save a model to a new file
  variax save-selected DIRECTORY BANK:SLOT... | --cancel
  variax replace BANK SLOT FILE --confirm
  variax copy BUFFER
  variax paste BUFFER --confirm
  variax swap BUFFER --confirm
  variax get-from BANK [SLOT] --confirm | --cancel
  variax send-to BANK [SLOT] --confirm | --cancel
  variax library list | select-folder BANK | add-folder NAME
  variax library move model|folder TO
  variax library delete model|folder --confirm | --cancel
  variax library convert FILE --confirm | --cancel
  variax library unlock --confirm        Convert the current draft, then save-as
  variax library edit|preview BANK SLOT  Load a model from the active library
  variax library audition (BANK SLOT | --cancel) [--unit ID] --yes --confirm
  variax library rename BANK[:SLOT] NAME
  variax library delete-rows ROW... --confirm
  variax library drop [--from FILE] move|copy on|before|after ROW SOURCE... --confirm
  variax library files [home|up|DIRECTORY]
  variax library mkdir NAME | rename-file FROM TO
  variax library delete-file [--include-folders] NAME... --confirm

Open additional libraries with open variax FILE. Use tab ID to work on a different
library, save or save-as for its file, and close to resolve and close it separately.

Use new variax model|bank|collection FILE [--author NAME] to create a document.
Each tab owns its model, bank, model-swap and bank-swap buffers.
Confirmed audition Cancel restores the working buffer retained on the same
guitar route. Send Edit Buffer or live-edit first to establish that baseline.
Paste accepts any of these buffers. Swap requires a swap buffer.
Live edit sends the selected draft to the guitar working buffer only.
Ctrl+C requests a stop and checked release.
";

pub(super) fn open(path: &Path) -> Result<Box<dyn Document>, String> {
    Ok(Box::new(VariaxDocument {
        document: EditorDocument::open(path)?,
        has_library_origin: false,
        live_edit: VariaxLiveEdit::default(),
        parked_library: None,
        model_collision: false,
        directory: None,
        current_patch_buffers: CurrentPatchBuffers::default(),
    }))
}

pub(super) fn downloaded(
    path: &Path,
    bytes: &[u8],
    selection: Option<(usize, usize)>,
) -> Result<Box<dyn Document>, String> {
    let mut document = EditorDocument::from_file_bytes(bytes.to_vec(), path)?;
    if let Some((bank, slot)) = selection {
        document.select(bank, slot)?;
    }
    Ok(Box::new(VariaxDocument {
        has_library_origin: document.bundle().is_some(),
        document,
        live_edit: VariaxLiveEdit::default(),
        parked_library: None,
        model_collision: false,
        directory: None,
        current_patch_buffers: CurrentPatchBuffers::default(),
    }))
}

pub(super) fn create(kind: &str, path: &Path, options: &[String]) -> Result<(), String> {
    let (options, replace) = match options.split_last() {
        Some((flag, rest)) if flag == "--replace" => (rest, true),
        _ => (options, false),
    };
    let author = match options {
        [] => "",
        [flag, author] if flag == "--author" => author,
        _ => return Err("Use new variax KIND FILE [--author NAME] [--replace].".into()),
    };
    create_new(kind, path, author, replace)
}

const INPUT: WidgetInput = WidgetInput::Other;

struct VariaxDocument {
    document: EditorDocument,
    has_library_origin: bool,
    live_edit: VariaxLiveEdit,
    parked_library: Option<ParkedLibrary>,
    model_collision: bool,
    directory: Option<LibraryDirectory>,
    current_patch_buffers: CurrentPatchBuffers,
}

struct ParkedLibrary {
    document: EditorDocument,
    has_library_origin: bool,
}

impl Document for VariaxDocument {
    fn family(&self) -> Family {
        Family::Variax
    }

    fn source(&self) -> &Path {
        &self.document.source
    }

    fn pending_changes(&self) -> Vec<String> {
        self.document.pending_changes()
    }

    fn save(&mut self, destination: Option<&Path>, replace: bool) -> Result<(), String> {
        if let Some(path) = destination {
            self.document.save_as_with_replace(path, replace)
        } else {
            let source = self.document.source.clone();
            self.document.save_open_file(&source)
        }
    }

    fn save_close(
        &mut self,
        destination: Option<&Path>,
        _operation: &Operation,
        replace: bool,
    ) -> Result<(), String> {
        self.save(destination, replace)
            .map_err(|error| variax_workbench::document::ask_save_write_error(&error))
    }

    fn history(&mut self, redo: bool, operation: &Operation) -> Result<Disposition, String> {
        let action = if redo {
            HistoryAction::Redo
        } else {
            HistoryAction::Undo
        };
        self.restore_history(action, None, operation)
    }

    fn restore_history(
        &mut self,
        action: HistoryAction,
        live: Option<&[String]>,
        operation: &Operation,
    ) -> Result<Disposition, String> {
        let result = if let Some(options) = live {
            self.restore_live_history(action, options, operation)
        } else if self.document.restore(
            action,
            self.document
                .offline_history_preserves_selection(self.has_library_origin),
        ) {
            Ok(Disposition::Applied)
        } else {
            Ok(Disposition::NoOp)
        };
        operation.variax_editor(
            EditorAction::CommandResult {
                command: action.into(),
            },
            result.as_ref().copied().unwrap_or(Disposition::Failed),
        );
        result
    }

    fn close_trace(
        &mut self,
        operation: &Operation,
        resolution: Resolution<'_>,
        disposition: Disposition,
    ) {
        files::trace_resolution(operation, resolution, disposition);
    }

    fn recovery(&self) -> (&str, &[u8]) {
        (self.document.extension(), self.document.as_bytes())
    }

    fn command(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        if let [command, options @ ..] = args
            && command == "live-edit"
        {
            if matches!(options, [flag] if flag == "--help" || flag == "-h") {
                return Ok(format!("{}\n", VariaxLiveEdit::usage()));
            }
            return self.live_edit.send(&self.document, options, operation);
        }
        if let [command, options @ ..] = args
            && command == "send-edit-buffer"
        {
            if matches!(options, [flag] if flag == "--help" || flag == "-h") {
                return Ok(format!("{}\n", VariaxLiveEdit::manual_usage()));
            }
            return self
                .live_edit
                .send_edit_buffer(&self.document, options, operation);
        }
        match args {
            [command, options @ ..] if command == "save-name" => {
                return self.save_name(options, operation);
            }
            [command, options @ ..]
                if matches!(
                    command.as_str(),
                    "copy-settings"
                        | "paste-settings"
                        | "copy-settings-to-swap"
                        | "paste-settings-from-swap"
                        | "swap-settings"
                ) =>
            {
                return self.current_patch_settings(command, options, operation);
            }
            [command, path, options @ ..] if command == "open" => {
                return self.open_in_editor(path, options, operation);
            }
            [command, args @ ..] if command == "open-backup" => {
                return self.open_backup(args, operation);
            }
            [command, path, options @ ..] if command == "new-model" => {
                return self.new_model(path, options, operation);
            }
            [command, options @ ..] if command == "return-library" => {
                return self.return_library(options, operation);
            }
            _ => {}
        }
        if let [command, action, rest @ ..] = args
            && command == "library"
        {
            if matches!(
                action.as_str(),
                "files" | "mkdir" | "rename-file" | "delete-file"
            ) {
                return self.library_files(action, rest, operation);
            }
            if action == "audition" {
                return self.audition_library_model(rest, operation);
            }
        }
        let document = &mut self.document;
        let (action, result) = match args {
            [command] if command == "inspect" => {
                (EditorAction::OfflineInspect, Ok(describe(document, false)))
            }
            [command, flag, bank, slot] if command == "inspect" && flag == "--slot" => {
                let (bank, slot) = (index(bank)?, index(slot)?);
                let old = document.selection().map(Into::into);
                let result = document
                    .select(bank, slot)
                    .map(|()| describe(document, true));
                (
                    EditorAction::Selection {
                        old,
                        new: (bank, slot).into(),
                        input: INPUT,
                    },
                    result,
                )
            }
            [command, bank, slot] if command == "select" => {
                let (bank, slot) = (index(bank)?, index(slot)?);
                let old = document.selection().map(Into::into);
                let result = document.select(bank, slot).map(|()| {
                    self.live_edit.selection_changed();
                    format!("Selected slot {bank} {slot}.\n")
                });
                (
                    EditorAction::Selection {
                        old,
                        new: (bank, slot).into(),
                        input: INPUT,
                    },
                    result,
                )
            }
            [command, flag] if command == "render" && flag == "--cancel" => {
                return Ok("Render cancelled.\n".into());
            }
            [command, path] if command == "render" => {
                let path = output_path(path)?;
                let preset = document
                    .selected_preset()
                    .ok_or("Select a Variax model first.")?;
                Session::initial_rig()
                    .accept_family_math(RoleKind::Guitar, preset.device_id())
                    .map_err(|error| format!("Variax family math: {error:?}"))?;
                let program = variax_workbench::variax_live_buffer::render(
                    preset,
                    ModelLibrary::built_in()?,
                    false,
                )?;
                save_new(path, &program)?;
                return Ok(format!("Saved offline program image to {path:?}.\n"));
            }
            [command, options @ ..] if command == "edit" => (
                EditorAction::OfflineEdit,
                edit(document, options, operation),
            ),
            [command, bank, slot, output, flags @ ..]
                if command == "extract"
                    && (flags.is_empty() || matches!(flags, [flag] if flag == "--replace")) =>
            {
                let path = output_path(output)?;
                let result = (|| {
                    document.select(index(bank)?, index(slot)?)?;
                    variax_workbench::document::save_editor_copy(
                        path,
                        document.selected_slot_model()?.as_bytes(),
                        !flags.is_empty(),
                    )?;
                    Ok(format!("Extracted model to {path:?}.\n"))
                })();
                (
                    EditorAction::CommandResult {
                        command: Command::SaveSlot,
                    },
                    result,
                )
            }
            [command, flag] if command == "replace" && flag == "--cancel" => {
                files::decision(
                    operation,
                    Dialog::SlotReplacement,
                    Decision::Cancel,
                    Disposition::Cancelled,
                );
                return Ok("Replacement cancelled.\n".into());
            }
            [command, bank, slot, input, flag] if command == "replace" && flag == "--confirm" => {
                files::decision(
                    operation,
                    Dialog::SlotReplacement,
                    Decision::Confirm,
                    Disposition::Accepted,
                );
                let result = (|| {
                    let position = (index(bank)?, index(slot)?);
                    operation.variax_editor(
                        EditorAction::SlotCommand {
                            command: Command::ReplaceSlot,
                            previous: document.selection().map(Into::into),
                            position: position.into(),
                            input: INPUT,
                        },
                        Disposition::Accepted,
                    );
                    document.select(position.0, position.1)?;
                    let replacement = document.read_slot_replacement(Path::new(input))?;
                    document.replace_slot_model(replacement)?;
                    Ok("Replaced selected model.\n".into())
                })();
                (
                    EditorAction::CommandResult {
                        command: Command::ReplaceSlot,
                    },
                    result,
                )
            }
            [command, options @ ..] if command == "library" => {
                return library(document, options, operation);
            }
            [command, flag] if command == "save-selected" && flag == "--cancel" => {
                operation.variax_editor(
                    EditorAction::CommandResult {
                        command: Command::SaveSelectedModels,
                    },
                    Disposition::Cancelled,
                );
                return Ok("Save cancelled.\n".into());
            }
            [command, directory, items @ ..] if command == "save-selected" && !items.is_empty() => {
                let mut positions = std::collections::BTreeSet::new();
                for item in items {
                    let (bank, slot) = item.split_once(':').ok_or("Use zero-based BANK:SLOT.")?;
                    let position = (index(bank)?, index(slot)?);
                    positions.insert(position);
                    operation.variax_editor(
                        EditorAction::SlotCommand {
                            command: Command::SelectModelForExport,
                            position: position.into(),
                            previous: None,
                            input: INPUT,
                        },
                        Disposition::Accepted,
                    );
                }
                let result = document
                    .models_for_export(&positions.into_iter().collect::<Vec<_>>())
                    .and_then(|models| save_selected_variax_models(Path::new(directory), &models))
                    .map(|paths| format!("Saved {} models.\n", paths.len()));
                (
                    EditorAction::CommandResult {
                        command: Command::SaveSelectedModels,
                    },
                    result,
                )
            }
            [command, options @ ..] if matches!(command.as_str(), "get-from" | "send-to") => {
                let direction = if command == "get-from" {
                    LibraryTransfer::Get
                } else {
                    LibraryTransfer::Send
                };
                let (bank, slot) = match options {
                    [flag] if flag == "--cancel" => {
                        operation.variax_editor(
                            EditorAction::Decision {
                                dialog: Dialog::LibraryTransfer,
                                decision: Decision::Cancel,
                                input: INPUT,
                            },
                            Disposition::Cancelled,
                        );
                        return Ok("Transfer cancelled.\n".into());
                    }
                    [bank, flag] if flag == "--confirm" => (index(bank)?, None),
                    [bank, slot, flag] if flag == "--confirm" => (index(bank)?, Some(index(slot)?)),
                    _ => return Err(format!("{command} requires BANK [SLOT] and --confirm.")),
                };
                let action = EditorAction::LibraryTransfer {
                    direction: direction.into(),
                    bank,
                    slot,
                    input: INPUT,
                };
                operation.variax_editor(action, Disposition::Accepted);
                let result = document
                    .transfer_library_models(direction, bank, slot)
                    .map(|()| "Copied models in the library.\n".into());
                operation.variax_editor(
                    EditorAction::Decision {
                        dialog: Dialog::LibraryTransfer,
                        decision: Decision::Confirm,
                        input: INPUT,
                    },
                    outcome(&result),
                );
                (action, result)
            }
            [command, name] if command == "copy" => {
                let buffer = buffer(name)?;
                let result = document
                    .copy_to_slot_buffer(buffer)
                    .map(|()| format!("Copied to {name} buffer.\n"));
                (
                    EditorAction::Transfer {
                        action: Transfer::Copy,
                        buffer: buffer.into(),
                        input: INPUT,
                    },
                    result,
                )
            }
            [command, name, flag]
                if matches!(command.as_str(), "paste" | "swap") && flag == "--confirm" =>
            {
                let buffer = buffer(name)?;
                let exchange = command == "swap";
                let action = if exchange {
                    Transfer::Swap
                } else {
                    Transfer::Paste
                };
                let result = document.paste_from_slot_buffer(buffer, exchange).map(|()| {
                    if exchange {
                        "Swapped with buffer.\n"
                    } else {
                        "Pasted from buffer.\n"
                    }
                    .into()
                });
                operation.variax_editor(
                    EditorAction::Decision {
                        dialog: Dialog::SlotTransfer,
                        decision: Decision::Confirm,
                        input: INPUT,
                    },
                    outcome(&result),
                );
                (
                    EditorAction::Transfer {
                        action,
                        buffer: buffer.into(),
                        input: INPUT,
                    },
                    result,
                )
            }
            [command, ..] if matches!(command.as_str(), "replace" | "paste" | "swap") => {
                return Err(format!("{command} requires its arguments and --confirm."));
            }
            _ => {
                return Err(
                    "Invalid Variax session command. Enter help for the command list.".into(),
                );
            }
        };
        operation.variax_editor(action, outcome(&result));
        result
    }
}

impl VariaxDocument {
    fn restore_live_history(
        &mut self,
        action: HistoryAction,
        options: &[String],
        operation: &Operation,
    ) -> Result<Disposition, String> {
        if options == ["--cancel"] {
            return Ok(Disposition::Cancelled);
        }
        let mut restored = self.document.clone();
        if !restored.restore(action, true) {
            return Ok(Disposition::NoOp);
        }
        let before = self.document.selected_preset();
        let after = restored.selected_preset();
        if before.map(|preset| preset.as_bytes()) != after.map(|preset| preset.as_bytes()) {
            if self.document.selection() == restored.selection()
                && let (Some(before), Some(after)) = (before, after)
                && before.same_except_disabled_tuning_values(after)
            {
                operation.variax_editor(
                    EditorAction::LiveDispatch {
                        command: action.into(),
                        stage: LiveStage::Admission,
                    },
                    Disposition::NoOp,
                );
            } else {
                self.live_edit.send(&restored, options, operation)?;
            }
        }
        self.document = restored;
        Ok(Disposition::Applied)
    }

    fn library_files(
        &mut self,
        action: &str,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let directory = self.directory.get_or_insert_with(|| {
            use variax_workbench::variax_preferences::{
                EditorFamily, default_data_root, load, settings_path,
            };
            let settings = load(&settings_path(
                &default_data_root().join("editor-preferences.txt"),
            ))
            .unwrap_or_default();
            let home = EditorFamily::Variax
                .library_home(&settings)
                .unwrap_or_else(|| Path::new(".").to_owned());
            let mut directory = LibraryDirectory::new(home);
            if let Some(parent) = self.document.source.parent() {
                let parent = if parent.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    parent
                };
                let _ = directory.go_to(parent.to_owned());
            }
            directory
        });
        let (command, result) = match (action, args) {
            ("files", args @ ([] | [_])) => (
                Command::BrowseLibraryDirectory,
                (|| {
                    if let [destination] = args {
                        match destination.as_str() {
                            "home" => directory.go_home()?,
                            "up" => {
                                if let Some(parent) = directory.current().parent() {
                                    directory.go_to(parent.to_owned())?;
                                }
                            }
                            path => directory.go_to(Path::new(path).to_owned())?,
                        }
                    }
                    use std::fmt::Write;
                    let mut result = format!("{:?}\n", directory.current());
                    for entry in directory.entries()? {
                        writeln!(
                            result,
                            "{:?}{}",
                            entry.path.file_name().expect("entry name"),
                            if entry.directory { "/" } else { "" }
                        )
                        .unwrap();
                    }
                    Ok(result)
                })(),
            ),
            ("mkdir", [name]) => (
                Command::AddCollectionFolder,
                directory
                    .create_folder(name)
                    .map(|()| "Folder created.\n".into()),
            ),
            ("rename-file", [name, new_name]) => {
                let path = directory.current().join(name);
                let result = if self.document.source.canonicalize().ok().as_ref() == Some(&path) {
                    Err("Close the open file before renaming it.".into())
                } else {
                    directory
                        .rename(&path, new_name)
                        .map(|_| "Renamed library item.\n".into())
                };
                (Command::RenameLibraryFile, result)
            }
            ("delete-file", [names @ .., flag]) if flag == "--confirm" => {
                let (folders, names) = match names {
                    [flag, names @ ..] if flag == "--include-folders" => (true, names),
                    _ => (false, names),
                };
                let paths: Vec<_> = names
                    .iter()
                    .map(|name| directory.current().join(name))
                    .collect();
                let current = self.document.source.canonicalize().ok();
                let result = if paths.is_empty() {
                    Err("Choose one or more files or folders.".into())
                } else if paths.iter().any(|path| {
                    current
                        .as_ref()
                        .is_some_and(|source| source.starts_with(path))
                }) {
                    Err("Close the open file before moving it to the Trash.".into())
                } else if !folders && paths.iter().any(|path| path.is_dir()) {
                    Err("Moving folders and their contents to the Trash requires --include-folders.".into())
                } else {
                    directory
                        .delete(&paths)
                        .map(|()| "Moved the selected items to the Trash.\n".into())
                };
                (Command::DeleteLibraryFile, result)
            }
            _ => return Err("See help for library file commands and confirmation flags.".into()),
        };
        operation.variax_editor(EditorAction::CommandResult { command }, outcome(&result));
        result
    }

    fn audition_library_model(
        &mut self,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        if matches!(args, [flag, ..] if flag == "--cancel") {
            return self.live_edit.audition(&self.document, args, operation);
        }
        let [bank, slot, options @ ..] = args else {
            return Err(
                "Use library audition (BANK SLOT | --cancel) [--unit ID] --yes --confirm.".into(),
            );
        };
        if matches!(options, [flag, ..] if flag == "--cancel") {
            return self.live_edit.audition(&self.document, options, operation);
        }
        let (bank, slot) = (index(bank)?, index(slot)?);
        let preset = self
            .document
            .banks()
            .and_then(|banks| banks.get(bank))
            .and_then(|bank| bank.presets().get(slot))
            .ok_or("Model position is out of range.")?;
        let audition = EditorDocument::from_preset(preset.clone(), self.document.source.clone());
        let message = self.live_edit.audition(&audition, options, operation)?;
        self.document.select(bank, slot)?;
        Ok(message)
    }
}

fn library_row(value: &str) -> Result<LibraryRow, String> {
    if let Some((bank, model)) = value.split_once(':') {
        Ok(LibraryRow {
            bank: index(bank)?,
            slot: Some(index(model)?),
        })
    } else {
        Ok(LibraryRow {
            bank: index(value)?,
            slot: None,
        })
    }
}

fn drop_rows(document: &mut EditorDocument, args: &[String]) -> Result<String, String> {
    let (source, args) = match args {
        [flag, path, rest @ ..] if flag == "--from" => {
            (Some(EditorDocument::open(Path::new(path))?), rest)
        }
        _ => (None, args),
    };
    let [mode, placement, target, rows @ .., confirm] = args else {
        return Err(
            "Use library drop [--from FILE] move|copy on|before|after ROW SOURCE... --confirm."
                .into(),
        );
    };
    if confirm != "--confirm" || rows.is_empty() {
        return Err("A library drop requires source rows and --confirm.".into());
    }
    let copy = match mode.as_str() {
        "move" => false,
        "copy" => true,
        _ => return Err("Choose move or copy.".into()),
    };
    let row = library_row(target)?;
    let target = match placement.as_str() {
        "on" => LibraryDrop::On(row),
        "before" => LibraryDrop::Before(row),
        "after" => LibraryDrop::After(row),
        _ => return Err("Choose on, before or after.".into()),
    };
    let source = source
        .as_ref()
        .map(|source| {
            source
                .bundle()
                .ok_or("The drag source must be a bundle or collection.")
        })
        .transpose()?;
    let rows = rows
        .iter()
        .map(|row| library_row(row))
        .collect::<Result<Vec<_>, _>>()?;
    document.drop_library_rows(source, &rows, target, copy)?;
    Ok("Dropped the selected rows.\n".into())
}

fn library(
    document: &mut EditorDocument,
    args: &[String],
    operation: &Operation,
) -> Result<String, String> {
    let model = |item: &str| match item {
        "model" => Ok(true),
        "folder" => Ok(false),
        _ => Err("Choose model or folder."),
    };
    let (command, result) = match args {
        [action] if action == "list" => {
            let bundle = document.bundle().ok_or("Open a library first.")?;
            (Command::OpenCollectionMenu, Ok(bundle.summary()))
        }
        [action, bank] if action == "select-folder" => (
            Command::SelectCollectionFolder,
            document
                .select_bank(index(bank)?)
                .map(|()| "Folder selected.\n".into()),
        ),
        [action, name] if action == "add-folder" => (
            Command::AddCollectionFolder,
            document
                .edit_collection(CollectionEdit::AddFolder(name))
                .map(|()| "Folder added.\n".into()),
        ),
        [action, item, to] if action == "move" => (
            Command::MoveCollectionItem,
            document
                .edit_collection(CollectionEdit::Move {
                    model: model(item)?,
                    to: index(to)?,
                })
                .map(|()| "Moved the selection.\n".into()),
        ),
        [action, item, flag] if action == "delete" && flag == "--confirm" => (
            Command::DeleteCollectionItem,
            document
                .edit_collection(CollectionEdit::Delete {
                    model: model(item)?,
                })
                .map(|()| "Deleted the selection.\n".into()),
        ),
        [action, path, flag] if action == "convert" && flag == "--confirm" => (
            Command::ConvertLibrary,
            document
                .save_unlocked_collection(Path::new(path))
                .map(|()| "Saved an unlocked collection copy.\n".into()),
        ),
        [action, bank, slot] if matches!(action.as_str(), "edit" | "preview") => (
            if action == "edit" {
                Command::EditLibraryModel
            } else {
                Command::PreviewLibraryModel
            },
            document
                .select(index(bank)?, index(slot)?)
                .map(|()| describe(document, true)),
        ),
        [action, row, name] if action == "rename" => (
            Command::RenameLibraryRow,
            document
                .rename_library_row(library_row(row)?, name)
                .map(|()| "Renamed the row.\n".into()),
        ),
        [action, rows @ .., flag]
            if action == "delete-rows" && flag == "--confirm" && !rows.is_empty() =>
        {
            (
                Command::DeleteCollectionItem,
                document
                    .delete_library_rows(
                        &rows
                            .iter()
                            .map(|row| library_row(row))
                            .collect::<Result<Vec<_>, _>>()?,
                    )
                    .map(|()| "Deleted the selected rows.\n".into()),
            )
        }
        [action, flag] if action == "unlock" && flag == "--confirm" => (
            Command::ConvertLibrary,
            document
                .unlock_library()
                .map(|()| "Converted to a collection draft. Use save-as.\n".into()),
        ),
        [action, options @ ..] if action == "drop" => {
            (Command::DropLibraryRows, drop_rows(document, options))
        }
        [action, flag]
            if matches!(
                action.as_str(),
                "delete" | "delete-rows" | "convert" | "unlock" | "drop"
            ) && flag == "--cancel" =>
        {
            operation.variax_editor(
                EditorAction::Decision {
                    dialog: Dialog::CollectionEdit,
                    decision: Decision::Cancel,
                    input: INPUT,
                },
                Disposition::Cancelled,
            );
            return Ok("Cancelled.\n".into());
        }
        _ => return Err("See help for Variax library commands and confirmation flags.".into()),
    };
    if matches!(
        command,
        Command::DeleteCollectionItem | Command::ConvertLibrary
    ) {
        operation.variax_editor(
            EditorAction::Decision {
                dialog: Dialog::CollectionEdit,
                decision: Decision::Confirm,
                input: INPUT,
            },
            outcome(&result),
        );
    }
    operation.variax_editor(EditorAction::CommandResult { command }, outcome(&result));
    result
}

fn edit(
    document: &mut EditorDocument,
    options: &[String],
    operation: &Operation,
) -> Result<String, String> {
    let (slot, options) = match options {
        [flag, bank, slot, rest @ ..] if flag == "--slot" => {
            (Some((index(bank)?, index(slot)?)), rest)
        }
        _ => (None, options),
    };
    let (auto_controls, options) = match options {
        [flag, rest @ ..] if flag == "--keep-controls" => (false, rest),
        _ => (true, options),
    };
    let (definitions, options) = match options {
        [flag, directory, rest @ ..] if flag == "--body-definitions" => {
            (Some(Path::new(directory)), rest)
        }
        _ => (None, options),
    };
    let (option, args) = options.split_first().ok_or("Supply one edit option.")?;
    let args: Vec<_> = args.iter().map(OsString::from).collect();
    let mut args = args.iter();
    let edit = parse_edit(option, &mut args)?;
    if args.next().is_some() {
        return Err("Supply one edit option per line.".into());
    }
    if let Some((bank, slot)) = slot {
        if !matches!(edit, Edit::Model(_)) {
            return Err("Use --slot with model edits only.".into());
        }
        document.select(bank, slot)?;
    }
    let result = edit.apply(document, auto_controls, definitions);
    let field = match option.as_str() {
        "--name" => Some(TextField::ModelName),
        "--author" => Some(TextField::Author),
        "--notes" => Some(TextField::Notes),
        "--bank-name" => Some(TextField::BankName),
        _ => None,
    };
    if let Some(field) = field {
        operation.variax_editor(
            EditorAction::TextEdited {
                field,
                input: INPUT,
            },
            outcome(&result),
        );
    }
    result?;
    Ok("Edited document.\n".into())
}

fn buffer(name: &str) -> Result<SlotBuffer, String> {
    match name {
        "model" => Ok(SlotBuffer::ModelClipboard),
        "bank" => Ok(SlotBuffer::BankClipboard),
        "model-swap" => Ok(SlotBuffer::ModelSwap),
        "bank-swap" => Ok(SlotBuffer::BankSwap),
        _ => Err("Choose model, bank, model-swap or bank-swap.".into()),
    }
}

#[cfg(test)]
#[test]
fn live_history_restores_disabled_tuning_values_without_a_device_send() {
    use variax_workbench::{
        edit::TUNING,
        preset::PresetFile,
        session_log::{Endpoint, SessionLog, Severity},
        variax_tuning::PITCH,
    };

    let directory = tempfile::tempdir().unwrap();
    let mut original = PresetFile::default_legacy_model().unwrap();
    original.set_enabled(TUNING, false).unwrap();
    original.set_parameter(TUNING, PITCH, 0, 0).unwrap();
    let mut session = VariaxDocument {
        document: EditorDocument::from_preset(original, "model.vwm".into()),
        has_library_origin: false,
        live_edit: VariaxLiveEdit::default(),
        parked_library: None,
        model_collision: false,
        directory: None,
        current_patch_buffers: CurrentPatchBuffers::default(),
    };
    session
        .document
        .apply(|preset| preset.set_parameter(TUNING, PITCH, 0, 2))
        .unwrap();

    let (log, guard) = SessionLog::open(Some(directory.path().into()), Severity::Trace);
    let trace = Operation::with_log(&log, Endpoint::Variax);
    let options = ["--yes".into(), "--confirm".into()];
    let cases = [
        (HistoryAction::Undo, 0, "undo"),
        (HistoryAction::Redo, 2, "redo"),
        (HistoryAction::RevertToOriginal, 0, "revert_to_original"),
    ];
    for (action, shift, _) in cases {
        assert_eq!(
            session
                .restore_history(action, Some(&options), &trace)
                .unwrap(),
            Disposition::Applied
        );
        assert_eq!(
            session
                .document
                .preset()
                .parameter(TUNING, PITCH)
                .unwrap()
                .bits,
            shift
        );
    }
    drop(guard);
    let logged = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    let admissions: Vec<_> = logged
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["action"]["id"] == "live_dispatch")
        .map(|record| {
            assert_eq!(record["action"]["stage"], "admission");
            assert_eq!(record["disposition"], "no_op");
            record["action"]["command"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(admissions, cases.map(|(_, _, command)| command));
}

#[cfg(test)]
mod library_browser_tests {
    use super::*;
    use variax_workbench::{bundle::BundleFile, session_log::Endpoint};

    #[test]
    fn grouped_session_edits_save_a_native_collection_and_keep_the_bundle() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vwb");
        let output = directory.path().join("result.l6c");
        let bytes = BundleFile::new_default_bundle()
            .unwrap()
            .as_bytes()
            .to_vec();
        std::fs::write(&source, &bytes).unwrap();
        let mut session = open(&source).unwrap();
        let trace = Operation::begin(Endpoint::Variax);
        let mut command = |words: &[&str]| {
            session.command(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
                &trace,
            )
        };
        command(&["library", "rename", "0:0", "Bridge"]).unwrap();
        command(&["library", "rename", "0:2", "Neck"]).unwrap();
        assert!(command(&["library", "drop", "move", "on", "1:0", "0:0", "0:2"]).is_err());
        command(&[
            "library",
            "drop",
            "move",
            "on",
            "1:0",
            "0:0",
            "0:2",
            "--confirm",
        ])
        .unwrap();
        command(&["library", "unlock", "--confirm"]).unwrap();
        assert!(command(&["library", "delete-rows", "0"]).is_err());
        command(&["library", "delete-rows", "0", "--confirm"]).unwrap();
        assert!(
            command(&["library", "preview", "0", "1"])
                .unwrap()
                .contains("Neck")
        );
        assert!(
            command(&["library", "audition", "0", "0", "--confirm"])
                .unwrap_err()
                .contains("declined by default")
        );
        assert!(
            command(&["library", "audition", "--cancel", "--confirm"])
                .unwrap_err()
                .contains("declined by default")
        );
        assert!(
            command(&["library", "audition", "--cancel"])
                .unwrap()
                .contains("cancelled")
        );
        session.save(Some(&output), false).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
        let reopened = EditorDocument::open(&output).unwrap();
        assert!(!reopened.bundle().unwrap().fixed);
        assert_eq!(reopened.banks().unwrap()[0].presets()[0].name(), "Bridge");
    }
}
