use super::*;
use variax_workbench::document::{ask_save_write_error, continue_after_failed_named_ask_save};

pub(super) fn decision(
    operation: &Operation,
    dialog: Dialog,
    decision: Decision,
    disposition: Disposition,
) {
    operation.variax_editor(
        EditorAction::Decision {
            dialog,
            decision,
            input: INPUT,
        },
        disposition,
    );
}

pub(super) fn trace_resolution(
    operation: &Operation,
    resolution: Resolution<'_>,
    disposition: Disposition,
) {
    let choice = match resolution {
        Resolution::Cancel => Decision::Cancel,
        Resolution::Discard => Decision::Discard,
        Resolution::Save(None, _) => Decision::Save,
        Resolution::Save(Some(_), _) => Decision::SaveAs,
        Resolution::Report => return,
    };
    decision(operation, Dialog::UnsavedChanges, choice, disposition);
}

impl VariaxDocument {
    pub(super) fn save_name(
        &mut self,
        options: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let choice = match options {
            [flag] if flag == "--rename" => Decision::MatchFilename,
            [flag, confirm] if flag == "--keep-name" && confirm == "--confirm" => {
                Decision::KeepFilename
            }
            [flag] if flag == "--cancel" => {
                decision(
                    operation,
                    Dialog::MatchFilename,
                    Decision::Cancel,
                    Disposition::Cancelled,
                );
                return Ok("Save cancelled.\n".into());
            }
            _ => {
                return Err(
                    "Use variax save-name --rename, --keep-name --confirm or --cancel.".into(),
                );
            }
        };
        trace_command(operation, Command::Save);
        decision(
            operation,
            Dialog::MatchFilename,
            choice,
            Disposition::Accepted,
        );
        let result = if matches!(choice, Decision::MatchFilename) {
            self.document.save_matching_model_name()
        } else {
            self.save(None, false)
        };
        operation.variax_editor(
            EditorAction::CommandResult {
                command: Command::Save,
            },
            outcome(&result),
        );
        result.map(|()| "Saved model.\n".into())
    }

    pub(super) fn current_patch_settings(
        &mut self,
        command: &str,
        options: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        use CurrentPatchAction::{Copy, CopyToSwap, Paste, PasteSwap, Swap};
        let (command, action) = match command {
            "copy-settings" => (Command::CopyCurrentPatch, Copy),
            "paste-settings" => (Command::PasteCurrentPatch, Paste),
            "copy-settings-to-swap" => (Command::CopyCurrentPatchToSwap, CopyToSwap),
            "paste-settings-from-swap" => (Command::PasteCurrentPatchFromSwap, PasteSwap),
            "swap-settings" => (Command::SwapCurrentPatch, Swap),
            _ => unreachable!("current patch command"),
        };
        let confirmed = if matches!(action, Copy | CopyToSwap) {
            options.is_empty()
        } else {
            matches!(options, [flag] if flag == "--confirm")
        };
        if !confirmed {
            return Err("Use --confirm for paste and swap. Copy takes no options.".into());
        }
        trace_command(operation, command);
        let result = self.current_patch_buffers.apply(&mut self.document, action);
        let disposition = match result {
            Ok(true) => Disposition::Applied,
            Ok(false) => Disposition::NoOp,
            Err(_) => Disposition::Failed,
        };
        operation.variax_editor(EditorAction::CommandResult { command }, disposition);
        result.map(|applied| {
            if applied {
                "Model settings updated.\n"
            } else {
                "The buffer is empty.\n"
            }
            .into()
        })
    }

    fn resolve_dirty(
        &mut self,
        resolution: Resolution<'_>,
        operation: &Operation,
    ) -> Result<(), String> {
        if !self.document.is_dirty() {
            return Ok(());
        }
        let result = match resolution {
            Resolution::Report => Err(
                "Unsaved Variax edits. Use --cancel, --discard --confirm, --save --confirm or --save-as FILE.".into(),
            ),
            Resolution::Save(path, replace) => self.save(path, replace),
            Resolution::Discard => {
                self.document.discard_changes();
                Ok(())
            }
            Resolution::Cancel => unreachable!("caller handles cancellation"),
        };
        trace_resolution(operation, resolution, outcome(&result));
        if result.is_err()
            && matches!(resolution, Resolution::Save(None, _))
            && continue_after_failed_named_ask_save()
        {
            return Ok(());
        }
        if matches!(resolution, Resolution::Save(..)) {
            result.map_err(|error| ask_save_write_error(&error))
        } else {
            result
        }
    }

    pub(super) fn open_in_editor(
        &mut self,
        path: &str,
        options: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        self.open_in_editor_with(path, options, operation, VariaxLiveEdit::audition_open)
    }

    fn open_in_editor_with(
        &mut self,
        path: &str,
        options: &[String],
        operation: &Operation,
        audition_open: impl FnOnce(
            &mut VariaxLiveEdit,
            &EditorDocument,
            &[String],
            &Operation,
        ) -> Result<String, String>,
    ) -> Result<String, String> {
        let (options, audition) = match options.iter().position(|option| option == "--audition") {
            Some(index) => {
                let audition = &options[index + 1..];
                VariaxLiveEdit::validate_open_audition(audition)?;
                (&options[..index], Some(audition))
            }
            None => (options, None),
        };
        let resolution = Resolution::parse(options)?;
        let command = Command::OpenFile;
        trace_command(operation, command);
        let cancelled = matches!(resolution, Resolution::Cancel);
        if cancelled {
            trace_resolution(operation, resolution, Disposition::Cancelled);
        }
        let result = self.adopt_file(path, resolution, audition, operation, audition_open);
        let disposition = if cancelled && result.is_ok() {
            Disposition::Cancelled
        } else {
            outcome(&result)
        };
        operation.variax_editor(EditorAction::CommandResult { command }, disposition);
        result
    }

    fn adopt_file(
        &mut self,
        path: &str,
        resolution: Resolution<'_>,
        audition: Option<&[String]>,
        operation: &Operation,
        audition_open: impl FnOnce(
            &mut VariaxLiveEdit,
            &EditorDocument,
            &[String],
            &Operation,
        ) -> Result<String, String>,
    ) -> Result<String, String> {
        if matches!(resolution, Resolution::Cancel) {
            if let Some(options) = audition
                && self.document.banks().is_none()
                && self.document.is_dirty()
            {
                let path = output_path(path)?;
                if self.document.source != path {
                    let candidate = Self::open_file_candidate(path, operation)?;
                    require_audition_model(&candidate)?;
                    require_audition_model(&self.document)?;
                    audition_open(&mut self.live_edit, &self.document, options, operation)?;
                    return Ok(
                        "Open cancelled. Restored the retained guitar working buffer.\n".into(),
                    );
                }
            }
            return Ok("Open cancelled.\n".into());
        }
        let path = output_path(path)?;
        if self.document.source == path {
            return Ok("The selected model is already open.\n".into());
        }
        let candidate = Self::open_file_candidate(path, operation)?;
        if audition.is_some() {
            require_audition_model(&candidate)?;
        }
        let defer_discard = audition.is_some() && matches!(resolution, Resolution::Discard);
        if !defer_discard
            && (self.document.banks().is_none()
                || candidate.banks().is_some()
                || !matches!(resolution, Resolution::Report))
        {
            self.resolve_dirty(resolution, operation)?;
        }
        let live_edit = if let Some(options) = audition {
            audition_open(&mut self.live_edit, &candidate, options, operation)?;
            if defer_discard {
                self.resolve_dirty(resolution, operation)?;
            }
            Some(std::mem::take(&mut self.live_edit))
        } else {
            None
        };
        self.adopt(candidate, false);
        if let Some(live_edit) = live_edit {
            self.live_edit = live_edit;
        }
        Ok(format!("Opened {path:?} in the active tab.\n"))
    }

    fn open_file_candidate(path: &Path, operation: &Operation) -> Result<EditorDocument, String> {
        let command = Command::OpenFile;
        operation.variax_editor(
            EditorAction::PickerAdmission {
                command,
                stage: PickerStage::Selection,
            },
            Disposition::Accepted,
        );
        let candidate = EditorDocument::open(path);
        operation.variax_editor(
            EditorAction::PickerResult {
                command,
                stage: PickerStage::Selection,
            },
            outcome(&candidate),
        );
        candidate
    }

    fn adopt(&mut self, candidate: EditorDocument, has_library_origin: bool) {
        let is_library = candidate.banks().is_some();
        let previous = std::mem::replace(&mut self.document, candidate);
        let previous_has_library_origin =
            std::mem::replace(&mut self.has_library_origin, has_library_origin);
        if is_library {
            self.parked_library = None;
        } else if previous.banks().is_some() {
            self.parked_library = Some(ParkedLibrary {
                document: previous,
                has_library_origin: previous_has_library_origin,
            });
        }
        self.live_edit = VariaxLiveEdit::default();
        self.model_collision = false;
    }

    pub(super) fn new_model(
        &mut self,
        path: &str,
        options: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let (retry, replace, options) = match options {
            [flag, rest @ ..] if flag == "--retry" => (true, false, rest),
            [flag, rest @ ..] if flag == "--replace" => (false, true, rest),
            _ => (false, false, options),
        };
        let resolution = file_resolution(options)?;
        if retry && !self.model_collision {
            return Err("Retry is available after a model filename collision.".into());
        }
        let command = Command::NewModel;
        trace_command(operation, command);
        if path == "--cancel" || matches!(resolution, Resolution::Cancel) {
            if self.model_collision {
                decision(
                    operation,
                    Dialog::NewModelCollision,
                    Decision::Cancel,
                    Disposition::Cancelled,
                );
            }
            self.model_collision = false;
            operation.variax_editor(
                EditorAction::CommandResult { command },
                Disposition::Cancelled,
            );
            return Ok("Model creation cancelled.\n".into());
        }
        if retry {
            decision(
                operation,
                Dialog::NewModelCollision,
                Decision::Retry,
                Disposition::Accepted,
            );
        }
        let result = self.create_model(path, resolution, operation, replace);
        operation.variax_editor(EditorAction::CommandResult { command }, outcome(&result));
        result
    }

    fn create_model(
        &mut self,
        path: &str,
        resolution: Resolution<'_>,
        operation: &Operation,
        replace: bool,
    ) -> Result<String, String> {
        let path = output_path(path)?;
        if !replace && std::fs::symlink_metadata(path).is_ok() {
            self.model_collision = true;
            return Err("Model filename already in use. Use --replace to replace it, or choose a new path with --retry.".into());
        }
        // Defer discard until the new model has been written and parsed successfully.
        if !matches!(resolution, Resolution::Discard) {
            self.resolve_dirty(resolution, operation)?;
        }
        if let Err(error) = create_new("model", path, "", replace) {
            self.model_collision = std::fs::symlink_metadata(path).is_ok();
            return Err(error);
        }
        let candidate = EditorDocument::open(path)?;
        if matches!(resolution, Resolution::Discard) {
            self.resolve_dirty(resolution, operation)?;
        }
        self.adopt(candidate, false);
        Ok(format!("Created model {path:?} in the active tab.\n"))
    }

    pub(super) fn open_backup(
        &mut self,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let [source, destination, options @ ..] = args else {
            return Err(
                "Use variax open-backup BACKUP NEW_LIBRARY --keep or --replace --confirm.".into(),
            );
        };
        let choice = match options {
            [flag] if flag == "--keep" => Decision::KeepDocument,
            [flag, confirm] if flag == "--replace" && confirm == "--confirm" => {
                Decision::ReplaceDocument
            }
            [flag] if flag == "--cancel" => {
                decision(
                    operation,
                    Dialog::Download,
                    Decision::Cancel,
                    Disposition::Cancelled,
                );
                return Ok("Backup import cancelled.\n".into());
            }
            _ => return Err("Choose --keep, --replace --confirm or --cancel.".into()),
        };
        decision(operation, Dialog::Download, choice, Disposition::Accepted);
        let result = (|| {
            let destination = output_path(destination)?;
            let (_, backup) =
                variax_workbench::variax_library::open_verified_backup(Path::new(source))?;
            let destination = backup.destination(destination)?;
            let candidate = EditorDocument::from_bundle(backup.into_bundle(), destination.clone())?;
            save_new(&destination, candidate.as_bytes())?;
            if matches!(choice, Decision::ReplaceDocument) {
                self.adopt(candidate, true);
            }
            Ok(format!(
                "Imported the captured library to {destination:?}.\n"
            ))
        })();
        operation.variax_editor(
            EditorAction::CommandResult {
                command: Command::OpenLibraryBackup,
            },
            outcome(&result),
        );
        result
    }

    pub(super) fn return_library(
        &mut self,
        options: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let command = Command::ReturnToLibrary;
        let resolution = file_resolution(options)?;
        trace_command(operation, command);
        let (result, disposition) = if matches!(resolution, Resolution::Cancel) {
            trace_resolution(operation, resolution, Disposition::Cancelled);
            (Ok("Return cancelled.\n".into()), Disposition::Cancelled)
        } else if self.parked_library.is_none() {
            (
                Err("There is no parked library in this tab.".into()),
                Disposition::Blocked,
            )
        } else {
            let result = self.resolve_dirty(resolution, operation).map(|()| {
                let library = self.parked_library.take().expect("parked library");
                self.document = library.document;
                self.has_library_origin = library.has_library_origin;
                self.live_edit = VariaxLiveEdit::default();
                self.model_collision = false;
                format!("Returned to library {:?}.\n", self.document.source)
            });
            let disposition = outcome(&result);
            (result, disposition)
        };
        operation.variax_editor(EditorAction::CommandResult { command }, disposition);
        result
    }
}

fn trace_command(operation: &Operation, command: Command) {
    operation.variax_editor(
        EditorAction::Command {
            command,
            input: INPUT,
        },
        Disposition::Accepted,
    );
}

fn require_audition_model(document: &EditorDocument) -> Result<(), String> {
    if document.banks().is_none()
        && document
            .selected_preset()
            .is_some_and(|preset| preset.is_legacy_electric())
    {
        Ok(())
    } else {
        Err("Open audition requires an individual legacy electric Variax model.".into())
    }
}

fn file_resolution(options: &[String]) -> Result<Resolution<'_>, String> {
    match Resolution::parse(options)? {
        Resolution::Save(None, _) => Err("Use --save-as FILE to save a new copy.".into()),
        resolution => Ok(resolution),
    }
}

#[cfg(test)]
#[test]
fn connected_open_auditions_before_adopting_and_retains_the_document_on_failure() {
    const MODEL: &[u8] = include_bytes!("../../../../tests/fixtures/editor-preset.vwm");
    let dir = tempfile::tempdir_in(".").unwrap();
    let original = dir.path().join("original.vwm");
    let incoming = dir.path().join("incoming.vwm");
    save_new(&original, MODEL).unwrap();
    save_new(&incoming, MODEL).unwrap();
    let mut document = VariaxDocument {
        document: EditorDocument::open(&original).unwrap(),
        has_library_origin: false,
        live_edit: VariaxLiveEdit::default(),
        parked_library: None,
        model_collision: false,
        directory: None,
        current_patch_buffers: CurrentPatchBuffers::default(),
    };
    document
        .document
        .apply(|preset| preset.rename("Unsaved draft"))
        .unwrap();
    let path = incoming.to_str().unwrap();
    let trace = Operation::begin(variax_workbench::session_log::Endpoint::Variax);
    let args = |flags: &[&str]| {
        flags
            .iter()
            .map(|flag| (*flag).to_owned())
            .collect::<Vec<_>>()
    };
    let decline = ["--cancel", "--audition", "--yes", "--confirm"];
    let result = document
        .open_in_editor_with(path, &args(&decline), &trace, |_, retained, _, _| {
            assert_eq!(retained.source, original);
            assert_eq!(retained.preset().name(), "Unsaved draft");
            Ok("sent".into())
        })
        .unwrap();
    assert!(result.contains("Restored the retained"));
    assert!(document.document.is_dirty());
    assert!(document.document.can_undo());
    assert!(
        document
            .open_in_editor_with(
                path,
                &args(&["--audition", "--yes"]),
                &trace,
                |_, _, _, _| { panic!("unconfirmed admission reached the device") }
            )
            .is_err()
    );

    std::fs::write(&original, b"external change").unwrap();
    let save = ["--save", "--confirm", "--audition", "--yes", "--confirm"];
    assert!(
        document
            .open_in_editor_with(path, &args(&save), &trace, |_, _, _, _| {
                panic!("failed Save reached the device")
            })
            .is_err()
    );
    assert_eq!(document.document.preset().name(), "Unsaved draft");

    let discard = [
        "--discard",
        "--confirm",
        "--audition",
        "--yes",
        "--confirm",
        "--unit",
        "guitar",
    ];
    assert!(
        document
            .open_in_editor_with(path, &args(&discard), &trace, |_, candidate, options, _| {
                assert_eq!(candidate.source, incoming);
                assert_eq!(options, ["--yes", "--confirm", "--unit", "guitar"]);
                Err("checked release failed".into())
            })
            .is_err()
    );
    assert!(document.document.is_dirty());
    assert!(document.document.can_undo());
    assert_eq!(document.document.source, original);

    document
        .open_in_editor_with(path, &args(&discard), &trace, |_, candidate, _, _| {
            assert_eq!(candidate.source, incoming);
            assert_eq!(candidate.as_bytes(), MODEL);
            Ok("sent".into())
        })
        .unwrap();
    assert_eq!(document.document.source, incoming);
    assert!(!document.document.is_dirty());
    assert_eq!(std::fs::read(original).unwrap(), b"external change");
    assert_eq!(std::fs::read(incoming).unwrap(), MODEL);
}
