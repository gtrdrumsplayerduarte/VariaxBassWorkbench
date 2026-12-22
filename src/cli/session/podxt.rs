use line6_devices::family::podxt::profile::SharcLayout;
use std::{
    borrow::Cow,
    ffi::OsString,
    fmt::Write as _,
    path::{Path, PathBuf},
};
use variax_workbench::{
    document::{ask_save_write_error, continue_after_failed_named_ask_save},
    pod_preset::{
        BassPodCollection, Library, PodBundleLibrary, PodTone, PodxtBundleHistory,
        PodxtSettingsBuffer, PodxtSwap, PodxtToneHistory, ToneError, list_podxt_files,
        new_podxt_bundle_with_author, parse_podxt_draft, parse_podxt_editor_draft,
        podxt_bundle_tones, podxt_pending_file_changes, read_podxt_file, replace_podxt_draft_tone,
        revert_podxt_draft, save_open_podxt_tone,
    },
    podxt_live_actions::linked_variax::Panel,
    session_log::{
        Disposition, Operation, PodxtAction, PodxtCommandInput, PodxtSelection, PodxtStageBlock,
    },
};

use crate::cli::podxt::{
    Edit, EditOptions, Entry, describe_bundle, describe_controls, describe_tone, general_author,
    pack_mask, position,
};

mod copies;

use super::{Document, Family, Resolution, outcome, output_path};

pub(super) const HELP: &str = "PODxt commands for the active tab (positions are one-based):

  new podxt tone FILE [NAME]            Create and open a tone
  new podxt bank|collection FILE       Create and open a bank or collection
  podxt inspect [selected]             List file entries or inspect the selected tone
  podxt select BANK:TONE               Select a tone without editing
  podxt block BLOCK|all                Select a control group or show all
  podxt controls [--packs MASK]        List controls in the current block, or all blocks
  podxt variax-panel none|electric|acoustic|bass
                                       View linked Variax controls for a PODxt Live tone
  podxt edit [--entry BANK:TONE] EDIT  Apply one edit option from podxt edit --help
    --choice FXLOOP_ENABLE 0|1         Toggle the FX loop in a PODxt Pro file
  podxt save-tone --rename | --keep-name --confirm | --cancel
                                        Save the current tone after a filename choice
  podxt copy-settings | copy-settings-to-swap
  podxt paste-settings --confirm | paste-settings-from-swap --confirm
                                        Apply settings to the selected tone or setup
  podxt swap-settings [--confirm]     Capture settings, then exchange them with the buffer
  podxt file-actions                   List available document actions
  podxt revert --confirm | --cancel   Restore the last saved file state
  podxt entry                          List available actions for the selected entry
  podxt duplicate | remove --confirm | move POSITION
  podxt open FILE [--cancel | --discard --confirm | --save --confirm | --save-as FILE]
                                        Replace the active document
  podxt locker [DIRECTORY]             Open or refresh the offline Tone Locker
  podxt locker-open INDEX [--cancel | --discard --confirm | --save-as FILE]
  podxt locker-close
  podxt library-browser open FILE       Open attached, or in a new detached browser
  podxt library-browser list            List open browsers by ID
  podxt library-browser detach ID       Move the attached browser to its own window
  podxt library-browser close ID [--save --confirm | --discard --confirm | --cancel]
  podxt library-browser rename-tone ID BANK:TONE NAME
  podxt library-browser history ID undo|redo|revert-to-original
  podxt library-browser save ID --confirm
  podxt library-browser save-copy ID FILE [--replace]
  podxt playing-copy BACKUP [--cancel | --discard --confirm | --save-as FILE]
                                        Edit the captured playing tone in a file draft
  podxt playing                         Inspect the captured playing tone, retaining the draft
  podxt channel-view|channel-open BACKUP BANK:TONE [OPEN OPTIONS]
                                        Edit an offline copy of a stored tone
  podxt export-device-list BACKUP FILE  Save the captured library listing as HTML
  podxt locker-save-copy BACKUP BANK:TONE FILE
                                        Save an independent file copy of a stored tone
  podxt locker-copy-file INDEX FILE     Copy a listed file to a new path
  podxt collection-list FILE           List collection members
  podxt collection-open FILE BANK:TONE [--discard --confirm]  Open a translated member
  podxt collection-warning show|hide   Set the collection translation warning
  podxt translation-warning show|hide  Set optional translation warnings
  podxt locker-preview-drop file|device BACKUP SOURCE TARGET FILE
                                        Save the staged payload for offline inspection
  podxt locker-cancel-drop file|device  Cancel a drag without modifying its source

Use save-as FILE for a new copy. Close and Quit save copies through --save-as FILE.
";

const INPUT: PodxtCommandInput = PodxtCommandInput::Cli;
const TRANSLATION_WARNING: &str = "Warning: Some models in this tone are not supported by PODxt Live and were replaced with substitutes.\n";

const COLLECTION_WARNING: &str = "This tone needs translation. Changes affect the translated copy, not the original collection.\n";

fn show_warning(key: &str) -> bool {
    use variax_workbench::variax_preferences::{
        EditorFamily, default_data_root, optional_dialog_hidden,
    };
    let path = default_data_root().join("editor-preferences.txt");
    !optional_dialog_hidden(&path, EditorFamily::Podxt, key)
}

fn show_translation_warning() -> bool {
    show_warning("translation_warning")
}

struct Draft {
    source: PathBuf,
    device_document: bool,
    named_file: bool,
    bass_translation: bool,
    collection_translation: bool,
    library: Library,
    bundle: Option<PodBundleLibrary>,
    history: PodxtToneHistory,
    selected: Option<usize>,
    block: Option<PodxtStageBlock>,
    variax_panel: Panel,
    locker: Option<Locker>,
    playing_snapshot: Option<PodTone>,
    browsers: std::collections::BTreeMap<usize, LibraryBrowser>,
    next_browser: usize,
}

struct LibraryBrowser {
    source: PathBuf,
    detached: bool,
    library: PodBundleLibrary,
    history: PodxtBundleHistory,
}

struct Locker {
    directory: PathBuf,
    files: Vec<PathBuf>,
}

pub(super) fn downloaded(path: &Path, bytes: &[u8]) -> Result<Box<dyn Document>, String> {
    Draft::from_bytes(path, bytes.to_vec())
        .map(|mut draft| {
            draft.device_document = true;
            Box::new(draft) as Box<dyn Document>
        })
        .map_err(|error| error.detail())
}

pub(super) fn downloaded_initial(
    path: &Path,
    capture: &variax_workbench::cli_device::Download,
) -> Result<Box<dyn Document>, String> {
    if capture.selection.is_none() {
        return downloaded(path, &capture.bytes);
    }
    initial_download_draft(path, capture).map(|draft| Box::new(draft) as Box<dyn Document>)
}

fn initial_download_draft(
    path: &Path,
    capture: &variax_workbench::cli_device::Download,
) -> Result<Draft, String> {
    let mut draft =
        Draft::from_bytes(path, capture.bytes.clone()).map_err(|error| error.detail())?;
    draft.device_document = true;
    let (bank, tone) = capture.selection.expect("checked selection");
    let index = draft
        .bundle
        .as_ref()
        .and_then(|bundle| bundle.entry_index(bank, tone))
        .ok_or("The selected PODxt channel was missing from the capture.")?;
    draft.selected = Some(index);
    if let Some(bytes) = &capture.edited_tone {
        PodTone::parse(bytes.clone()).map_err(|error| error.detail())?;
        replace_podxt_draft_tone(&mut draft.library, &mut draft.bundle, index, bytes.clone())
            .map_err(|error| error.detail())?;
    }
    draft.playing_snapshot = Some(draft.tone()?.clone());
    Ok(draft)
}

impl Draft {
    fn open(path: &Path) -> Result<Self, ToneError> {
        let bytes = read_podxt_file(path)?;
        let bass_translation = PodTone::needs_bass_live_translation(&bytes);
        let (library, bundle, retagged) = parse_podxt_editor_draft(bytes)?;
        let mut draft = Self::from_document(path, library, bundle, !retagged);
        draft.bass_translation = bass_translation;
        Ok(draft)
    }

    fn from_collection_member(path: &Path, bytes: Vec<u8>) -> Result<Self, ToneError> {
        let (library, bundle, _) = parse_podxt_editor_draft(bytes)?;
        let mut draft = Self::from_document(path, library, bundle, false);
        draft.bass_translation = true;
        draft.collection_translation = true;
        Ok(draft)
    }

    fn from_bytes(path: &Path, bytes: Vec<u8>) -> Result<Self, ToneError> {
        let (library, bundle) = parse_podxt_draft(bytes)?;
        Ok(Self::from_document(path, library, bundle, false))
    }

    fn from_document(
        path: &Path,
        library: Library,
        bundle: Option<PodBundleLibrary>,
        named_file: bool,
    ) -> Self {
        let mut history = PodxtToneHistory::default();
        history.open_bundle(bundle.as_ref());
        Self {
            source: path.to_owned(),
            device_document: false,
            named_file,
            bass_translation: false,
            collection_translation: false,
            selected: (!library.is_empty()).then_some(0),
            library,
            bundle,
            history,
            block: None,
            variax_panel: Panel::default(),
            locker: None,
            playing_snapshot: None,
            browsers: Default::default(),
            next_browser: 1,
        }
    }

    fn selected(&self) -> Result<usize, String> {
        self.selected.ok_or_else(|| "Select a PODxt tone.".into())
    }

    fn tone(&self) -> Result<&PodTone, String> {
        self.library
            .tone(self.selected()?)
            .ok_or_else(|| "Select a PODxt tone.".into())
    }

    fn location(&self) -> Option<(usize, usize)> {
        let index = self.selected?;
        self.bundle
            .as_ref()
            .map_or(Some((0, index)), |bundle| bundle.entry_location(index))
    }

    fn entry_index(&self, entry: Entry) -> Result<usize, String> {
        self.bundle
            .as_ref()
            .and_then(|bundle| bundle.entry_index(entry.bank, entry.tone))
            .ok_or_else(|| "BANK:TONE must select an existing bank or collection entry.".into())
    }

    fn select(&mut self, index: usize, operation: &Operation) -> Result<(), String> {
        if self.bundle.is_some() {
            self.library
                .prepare_editor_tone(index)
                .map_err(|error| error.detail())?;
        }
        let old = self.location();
        let changed = self.selected != Some(index);
        self.selected = Some(index);
        let new = self.location();
        let ordinal = |value: Option<usize>| value.and_then(|value| u32::try_from(value).ok());
        let old_bank = old.map(|(bank, _)| bank);
        let new_bank = new.map(|(bank, _)| bank);
        if old_bank != new_bank {
            operation.podxt_selection(
                PodxtSelection::FileBank {
                    old: ordinal(old_bank),
                    new: ordinal(new_bank),
                },
                INPUT,
                Disposition::Applied,
            );
        }
        operation.podxt_selection(
            PodxtSelection::FileTone {
                old: ordinal(old.map(|(_, tone)| tone)),
                new: ordinal(new.map(|(_, tone)| tone)),
            },
            INPUT,
            if changed {
                Disposition::Applied
            } else {
                Disposition::NoOp
            },
        );
        Ok(())
    }

    fn edit(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        let options = EditOptions::parse(&args)?;
        options.require_confirmation()?;
        let [edit] = options.edits.as_slice() else {
            return Err("Supply one edit option per line.".into());
        };
        let index = match options.entry {
            Some(entry) => self.entry_index(entry)?,
            None => self.selected()?,
        };
        if self.bundle.is_some() {
            self.library
                .prepare_editor_tone(index)
                .map_err(|error| error.detail())?;
        }
        let tone = self
            .library
            .tone(index)
            .expect("selected tone exists")
            .clone();
        let result = self.history.edit(
            index,
            &tone,
            options.packs,
            |tone| options.apply_edit(tone, edit),
            |bytes| replace_podxt_draft_tone(&mut self.library, &mut self.bundle, index, bytes),
        );
        if let Some(fx_loop) = edit.fx_loop_edit(&tone) {
            fx_loop.record(operation, result.is_ok());
        }
        let changed = result.map_err(|error| error.detail())?;
        if options.entry.is_some() {
            self.select(index, operation)?;
        }
        let action = match edit {
            Edit::Name(_) => Some(PodxtAction::ApplyName),
            Edit::Metadata(..) => Some(PodxtAction::ApplyMetadata),
            Edit::ResetEq => Some(PodxtAction::ResetEq),
            _ => None,
        };
        if let Some(action) = action {
            record(
                operation,
                action,
                if changed {
                    Disposition::Applied
                } else {
                    Disposition::NoOp
                },
            );
        }
        Ok(if changed {
            "Edited PODxt tone.\n"
        } else {
            "Tone is unchanged.\n"
        }
        .into())
    }

    fn save_named_tone(&mut self, match_name: bool) -> Result<(), String> {
        if !self.named_file || self.bundle.is_some() {
            return Err("PODxt files use Save Copy when there is no eligible tone source. Supply a new path with save-as FILE.".into());
        }
        let index = self.selected()?;
        self.source = save_open_podxt_tone(&mut self.library, index, &self.source, match_name)
            .map_err(|error| error.detail())?;
        Ok(())
    }

    fn save_tone_choice(
        &mut self,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        let (action, match_name) = match args {
            [flag] if flag == "--rename" => (PodxtAction::MatchToneFilename, true),
            [flag, confirm] if flag == "--keep-name" && confirm == "--confirm" => {
                (PodxtAction::KeepToneFilename, false)
            }
            [flag] if flag == "--cancel" => {
                record(
                    operation,
                    PodxtAction::CancelToneFilename,
                    Disposition::Cancelled,
                );
                return Ok("Save cancelled.\n".into());
            }
            _ => {
                return Err(
                    "Use podxt save-tone --rename, --keep-name --confirm or --cancel.".into(),
                );
            }
        };
        record(operation, action, Disposition::Accepted);
        let result = self.save_named_tone(match_name);
        record(operation, PodxtAction::SaveNamedTone, outcome(&result));
        result.map(|()| "Saved tone.\n".into())
    }

    fn tone_settings(
        &mut self,
        command: &str,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        use PodxtSettingsBuffer::{Clipboard, Swap};
        let (action, buffer, paste) = match command {
            "copy-settings" => (PodxtAction::CopyCurrentSettings, Clipboard, false),
            "copy-settings-to-swap" => (PodxtAction::CaptureSwapBuffer, Swap, false),
            "paste-settings" => (PodxtAction::PasteCurrentSettings, Clipboard, true),
            "paste-settings-from-swap" => (PodxtAction::PasteSwapSettings, Swap, true),
            _ => unreachable!("PODxt settings command"),
        };
        let index = self.selected()?;
        let tone = self.tone()?.clone();
        if !paste && args.is_empty() {
            self.history.copy_settings(index, &tone, buffer);
            record(operation, action, Disposition::Applied);
            return Ok("Copied tone settings.\n".into());
        }
        if !paste || args != ["--confirm"] {
            return Err("Use --confirm for paste. Copy takes no options.".into());
        }
        let result = self.history.paste_settings(index, &tone, buffer, |bytes| {
            replace_podxt_draft_tone(&mut self.library, &mut self.bundle, index, bytes)
        });
        record(
            operation,
            action,
            match &result {
                Ok(true) => Disposition::Applied,
                Ok(false) => Disposition::NoOp,
                Err(_) => Disposition::Failed,
            },
        );
        result
            .map(|changed| {
                if changed {
                    "Applied tone settings.\n"
                } else {
                    "Tone is unchanged.\n"
                }
                .into()
            })
            .map_err(|error| error.detail())
    }

    fn swap(&mut self, flags: &[String], operation: &Operation) -> Result<String, String> {
        let action = if self.history.swap_buffer.is_some() {
            if flags != ["--confirm"] {
                return Err("Exchanging tone settings requires --confirm.".into());
            }
            PodxtAction::SwapToneSettings
        } else {
            if !flags.is_empty() && flags != ["--confirm"] {
                return Err("Use podxt swap-settings [--confirm].".into());
            }
            PodxtAction::CaptureSwapBuffer
        };
        let index = self.selected()?;
        let tone = self.tone()?.clone();
        let result = self.history.swap(index, &tone, |bytes| {
            replace_podxt_draft_tone(&mut self.library, &mut self.bundle, index, bytes)
        });
        let (message, disposition) = match result {
            Ok(PodxtSwap::Captured) => (
                "Captured settings in the Swap Buffer.\n",
                Disposition::Applied,
            ),
            Ok(PodxtSwap::Exchanged) => ("Swapped tone settings locally.\n", Disposition::Applied),
            Ok(PodxtSwap::NoChange) => (
                "This tone already matches the Swap Buffer.\n",
                Disposition::NoOp,
            ),
            Err(error) => {
                record(operation, action, Disposition::Failed);
                return Err(error.detail());
            }
        };
        record(operation, action, disposition);
        Ok(message.into())
    }

    fn revert(&mut self, operation: &Operation) -> Result<(), ToneError> {
        revert_podxt_draft(&mut self.library, self.bundle.as_mut())?;
        if self
            .selected
            .is_none_or(|index| index >= self.library.len())
        {
            self.selected = (!self.library.is_empty()).then_some(0);
        }
        if self.bundle.is_some()
            && let Some(index) = self.selected
        {
            self.library.prepare_editor_tone(index)?;
        }
        self.history.clear_history();
        record(
            operation,
            PodxtAction::ConfirmFileRevert,
            Disposition::Applied,
        );
        Ok(())
    }

    fn replace(
        &mut self,
        path: &Path,
        args: &[String],
        action: PodxtAction,
        operation: &Operation,
    ) -> Result<String, String> {
        if self.named_file
            && self.source == path
            && !matches!(Resolution::parse(args)?, Resolution::Cancel)
        {
            record(operation, action, Disposition::NoOp);
            return Ok("The selected tone is already open.\n".into());
        }
        self.replace_with(args, action, operation, || {
            Draft::open(path).map_err(|error| format!("{}: {}", path.display(), error.detail()))
        })
    }

    fn replace_with(
        &mut self,
        args: &[String],
        action: PodxtAction,
        operation: &Operation,
        candidate: impl FnOnce() -> Result<Self, String>,
    ) -> Result<String, String> {
        let resolution = Resolution::parse(args)?;
        if let Resolution::Cancel = resolution {
            record(operation, PodxtAction::CancelOpen, Disposition::Cancelled);
            return Ok("Open cancelled.\n".into());
        }
        let candidate = match candidate() {
            Ok(candidate) => candidate,
            Err(error) => {
                record(operation, action, Disposition::Failed);
                return Err(error);
            }
        };
        let collection =
            candidate.collection_translation && show_warning("collection_translation_warning");
        if collection {
            record(
                operation,
                PodxtAction::ConfirmTranslationWarning,
                Disposition::Accepted,
            );
        }
        let translated = candidate.bass_translation && show_translation_warning();
        if translated {
            record(
                operation,
                PodxtAction::ConfirmTranslationWarning,
                Disposition::Accepted,
            );
        }
        let warning = format!(
            "{}{}",
            if collection { COLLECTION_WARNING } else { "" },
            if translated { TRANSLATION_WARNING } else { "" }
        );
        if matches!(resolution, Resolution::Report) {
            let pending = self.pending_changes();
            if !pending.is_empty() {
                record(operation, action, Disposition::Blocked);
                return Err(format!(
                    "{warning}Opening another file requires --save --confirm, --save-as FILE, --discard --confirm, or --cancel.\n  {}",
                    pending.join("\n  ")
                ));
            }
        }
        match resolution {
            Resolution::Save(destination, replace) => {
                let result = self.save(destination, replace);
                let named = destination.is_none() && self.named_file;
                let save_action = if named {
                    PodxtAction::SaveNamedToneAndOpen
                } else {
                    PodxtAction::SaveCopyAndOpen
                };
                record(operation, save_action, outcome(&result));
                if !named || !continue_after_failed_named_ask_save() {
                    result.map_err(|error| format!("{warning}{}", ask_save_write_error(&error)))?;
                }
            }
            Resolution::Discard => {
                record(operation, PodxtAction::DiscardAndOpen, Disposition::Applied)
            }
            _ => {}
        }
        // As in the desktop editor, replacing the document clears its entry
        // history but keeps the Swap Buffer and the selected control block.
        self.source = candidate.source;
        self.named_file = candidate.named_file;
        self.library = candidate.library;
        self.bundle = candidate.bundle;
        self.selected = candidate.selected;
        self.history.open_bundle(self.bundle.as_ref());
        if let Some(snapshot) = candidate.playing_snapshot {
            self.playing_snapshot = Some(snapshot);
        }
        record(operation, action, Disposition::Applied);
        Ok(format!(
            "{warning}Opened {:?} in the active tab.\n",
            self.source
        ))
    }

    fn library_browser(
        &mut self,
        args: &[String],
        operation: &Operation,
    ) -> Result<String, String> {
        match args {
            [command, path] if command == "open" => {
                let path = output_path(path)?
                    .canonicalize()
                    .map_err(|error| error.to_string())?;
                if let Some((&id, _)) = self
                    .browsers
                    .iter()
                    .find(|(_, browser)| browser.source == path)
                {
                    record(
                        operation,
                        PodxtAction::OpenLibraryBrowser,
                        Disposition::NoOp,
                    );
                    return Ok(format!("Library browser {id} is already open.\n"));
                }
                let result = read_podxt_file(&path)
                    .and_then(PodBundleLibrary::parse)
                    .map_err(|error| error.detail());
                record(operation, PodxtAction::OpenLibraryBrowser, outcome(&result));
                let library = result?;
                let id = self.next_browser;
                self.next_browser += 1;
                let detached = self.browsers.values().any(|browser| !browser.detached);
                let history = PodxtBundleHistory::new(&library);
                self.browsers.insert(
                    id,
                    LibraryBrowser {
                        source: path,
                        detached,
                        library,
                        history,
                    },
                );
                let mode = if detached { "detached" } else { "attached" };
                Ok(format!("Library browser {id} opened {mode}.\n"))
            }
            [command] if command == "list" => {
                let mut output = String::new();
                for (id, browser) in &self.browsers {
                    let mode = if browser.detached {
                        "detached"
                    } else {
                        "attached"
                    };
                    writeln!(output, "{id}  {mode}  {}", browser.source.display()).unwrap();
                }
                Ok(output)
            }
            [command, id] if command == "detach" => {
                let browser = self.browser_mut(id)?;
                let disposition = if browser.detached {
                    Disposition::NoOp
                } else {
                    Disposition::Applied
                };
                browser.detached = true;
                record(operation, PodxtAction::DetachLibraryBrowser, disposition);
                Ok(format!("Library browser {id} is detached.\n"))
            }
            [command, id, flags @ ..] if command == "close" => {
                let id = id.parse().map_err(|_| "Use a library browser ID.")?;
                if !self.browsers.contains_key(&id) {
                    return Err("That library browser is closed.".into());
                }
                if flags == ["--cancel"] {
                    record(
                        operation,
                        PodxtAction::CancelLibraryClose,
                        Disposition::Cancelled,
                    );
                    return Ok(format!("Library browser {id} remains open.\n"));
                }
                let result = self
                    .browsers
                    .get_mut(&id)
                    .ok_or_else(|| "That library browser is closed.".to_string())
                    .and_then(|browser| match flags {
                        [] if !browser.library.is_dirty() => Ok(()),
                        [discard, confirm] if discard == "--discard" && confirm == "--confirm" => {
                            Ok(())
                        }
                        [save, confirm] if save == "--save" && confirm == "--confirm" => {
                            variax_workbench::pod_preset::save_open_podxt_bundle(
                                &mut browser.library,
                                &browser.source,
                            )
                            .map_err(|e| e.detail())
                        }
                        _ => Err(
                            "Use close ID --save --confirm, --discard --confirm, or --cancel."
                                .into(),
                        ),
                    });
                record(
                    operation,
                    PodxtAction::CloseLibraryBrowser,
                    if result.is_ok() {
                        Disposition::Applied
                    } else {
                        Disposition::Blocked
                    },
                );
                result?;
                self.browsers.remove(&id);
                Ok(format!("Library browser {id} closed.\n"))
            }
            [command, id, action] if command == "history" => {
                let action = super::parse_history_action(action)?;
                let browser = self.browser_mut(id)?;
                let result = browser
                    .history
                    .restore(&mut browser.library, action)
                    .map_err(|error| error.detail());
                record(
                    operation,
                    PodxtAction::browser_history(action),
                    match result {
                        Ok(false) => Disposition::NoOp,
                        _ => outcome(&result),
                    },
                );
                Ok(if result? {
                    "Library browser history restored.\n"
                } else {
                    "No library browser history step.\n"
                }
                .into())
            }
            [command, id, slot, name] if command == "rename-tone" => {
                let (bank, tone) = slot.split_once(':').ok_or("Use BANK:TONE.")?;
                let (bank, tone) = (position(bank)?, position(tone)?);
                let browser = self.browser_mut(id)?;
                let before = browser.library.as_bytes().into();
                let result = browser
                    .library
                    .rename_library_tone(bank, tone, name)
                    .map_err(|error| error.detail());
                record(operation, PodxtAction::RenameLibraryItem, outcome(&result));
                result?;
                browser.history.record(before, &browser.library);
                Ok("Renamed the tone in the library browser.\n".into())
            }
            [command, id, flag] if command == "save" && flag == "--confirm" => {
                let browser = self.browser_mut(id)?;
                let result = variax_workbench::pod_preset::save_open_podxt_bundle(
                    &mut browser.library,
                    &browser.source,
                )
                .map_err(|error| error.detail());
                record(operation, PodxtAction::SaveLibrary, outcome(&result));
                result?;
                Ok("Saved the library browser.\n".into())
            }
            [command, id, path, flags @ ..]
                if command == "save-copy"
                    && (flags.is_empty() || matches!(flags, [flag] if flag == "--replace")) =>
            {
                let path = output_path(path)?;
                let browser = self.browser_mut(id)?;
                let result = variax_workbench::document::save_editor_copy(
                    path,
                    browser.library.as_bytes(),
                    !flags.is_empty(),
                );
                record(operation, PodxtAction::SaveLibraryCopy, outcome(&result));
                result?;
                browser.source = path.canonicalize().unwrap_or_else(|_| path.to_owned());
                browser.library.note_saved();
                Ok("Saved a library browser copy.\n".into())
            }
            _ => Err("Use help for podxt library-browser commands.".into()),
        }
    }

    fn browser_mut(&mut self, id: &str) -> Result<&mut LibraryBrowser, String> {
        let id = id.parse().map_err(|_| "Use a library browser ID.")?;
        self.browsers
            .get_mut(&id)
            .ok_or_else(|| "That library browser is closed.".into())
    }

    fn entry_command(
        &mut self,
        action: PodxtAction,
        to: Option<usize>,
        operation: &Operation,
    ) -> Result<String, String> {
        let (bank, tone) = self.location().ok_or("Select an entry first.")?;
        let mut bundle = self
            .bundle
            .clone()
            .ok_or("Entry management requires a bank or collection.")?;
        let index = match action {
            PodxtAction::DuplicateEntry => bundle.duplicate_entry(bank, tone),
            PodxtAction::RemoveEntry => bundle.remove_entry(bank, tone),
            _ => bundle.move_entry(bank, tone, to.expect("move destination")),
        }
        .map_err(|error| error.detail())?;
        self.library = podxt_bundle_tones(&bundle).map_err(|error| error.detail())?;
        self.bundle = Some(bundle);
        self.history.clear_history();
        if index < self.library.len() {
            self.select(index, operation)?;
        } else {
            self.selected = None;
        }
        record(operation, action, Disposition::Applied);
        Ok("Updated PODxt library entries.\n".into())
    }

    fn locker(&mut self, directory: Option<&str>, operation: &Operation) -> Result<String, String> {
        let directory = directory
            .map(Path::new)
            .or_else(|| {
                self.locker
                    .as_ref()
                    .map(|locker| locker.directory.as_path())
            })
            .or_else(|| {
                self.source
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
            })
            .unwrap_or(Path::new("."));
        let files = list_podxt_files(directory).map_err(|error| error.to_string())?;
        let mut output = String::new();
        for (index, path) in files.iter().enumerate() {
            writeln!(
                output,
                "{}\t{:?}",
                index + 1,
                path.file_name().expect("listed file name")
            )
            .unwrap();
        }
        self.locker = Some(Locker {
            directory: directory.to_owned(),
            files,
        });
        record(operation, PodxtAction::OpenToneLocker, Disposition::Applied);
        Ok(output)
    }

    fn extension(&self) -> &'static str {
        match self.bundle.as_ref().map(PodBundleLibrary::as_bytes) {
            Some(bytes) if bytes.get(8..12) == Some(b"L6CO") => "l6c",
            Some(_) => "l6b",
            None => "l6t",
        }
    }
}

fn record(operation: &Operation, action: PodxtAction, disposition: Disposition) {
    operation.podxt_command(action, INPUT, disposition);
}

pub(super) fn open(path: &Path) -> Result<Box<dyn Document>, String> {
    Draft::open(path)
        .map(|draft| Box::new(draft) as Box<dyn Document>)
        .map_err(|error| format!("{}: {}", path.display(), error.detail()))
}

pub(super) fn device_copy(
    slot: line6_devices::family::podxt::Location,
    tone: PodTone,
) -> Result<Box<dyn Document>, String> {
    let name = format!("PODxt Live {}", slot.slot_name());
    Draft::from_bytes(Path::new(&name), tone.as_bytes().to_vec())
        .map(|mut draft| {
            draft.device_document = true;
            Box::new(draft) as Box<dyn Document>
        })
        .map_err(|error| error.detail())
}

pub(super) fn create(kind: &str, path: &Path, options: &[String]) -> Result<(), String> {
    let result = match (kind, options) {
        ("tone", []) => PodTone::new_podxt_tone_with_author("Default Tone", &general_author()?)
            .and_then(|tone| tone.save_copy(path)),
        ("tone", [name]) => PodTone::new_podxt_tone_with_author(name, &general_author()?)
            .and_then(|tone| tone.save_copy(path)),
        ("bank" | "collection", []) => {
            new_podxt_bundle_with_author(kind == "bank", &general_author()?)
                .and_then(|bundle| bundle.save_copy(path))
        }
        _ => {
            return Err("Use new podxt tone FILE [NAME] or new podxt bank|collection FILE.".into());
        }
    };
    result.map_err(|error| error.detail())
}

impl Document for Draft {
    fn open_notice(&self, operation: &Operation) -> Option<&'static str> {
        if self.bass_translation && show_translation_warning() {
            record(
                operation,
                PodxtAction::ConfirmTranslationWarning,
                Disposition::Accepted,
            );
            Some(TRANSLATION_WARNING)
        } else {
            None
        }
    }

    fn family(&self) -> Family {
        Family::Podxt
    }

    fn podxt_initial_dirty(&self) -> bool {
        !self.device_document
            && !podxt_pending_file_changes(&self.library, self.bundle.as_ref()).is_empty()
    }

    fn podxt_initial_named(&self) -> bool {
        self.named_file && self.bundle.is_none()
    }

    fn apply_podxt_startup(
        &mut self,
        capture: &variax_workbench::cli_device::Download,
    ) -> Result<(), String> {
        let draft = initial_download_draft(Path::new("PODxt Live"), capture)?;
        self.source = draft.source;
        self.named_file = draft.named_file;
        self.device_document = draft.device_document;
        self.library = draft.library;
        self.bundle = draft.bundle;
        self.selected = draft.selected;
        self.playing_snapshot = draft.playing_snapshot;
        self.history.open_bundle(self.bundle.as_ref());
        Ok(())
    }

    fn podxt_tone(&self) -> Result<PodTone, String> {
        self.tone().cloned()
    }

    fn apply_podxt_patch(&mut self, tone: PodTone) -> Result<(), String> {
        let index = self.selected()?;
        variax_workbench::pod_preset::replace_podxt_draft_tone(
            &mut self.library,
            &mut self.bundle,
            index,
            tone.into_bytes(),
        )
        .map_err(|error| error.detail())?;
        self.library.mark_models_applied(index);
        Ok(())
    }

    fn source(&self) -> &Path {
        &self.source
    }

    fn pending_changes(&self) -> Vec<String> {
        let mut changes = podxt_pending_file_changes(&self.library, self.bundle.as_ref());
        changes.extend(
            self.browsers
                .iter()
                .filter(|(_, browser)| browser.library.is_dirty())
                .map(|(id, _)| format!("Tone Locker library browser {id}")),
        );
        changes
    }

    fn save(&mut self, destination: Option<&Path>, replace: bool) -> Result<(), String> {
        let Some(path) = destination else {
            if self.named_file
                && let Some(bundle) = &mut self.bundle
            {
                return variax_workbench::pod_preset::save_open_podxt_draft_bundle(
                    &mut self.library,
                    bundle,
                    &self.source,
                )
                .map_err(|error| error.detail());
            }
            return self.save_named_tone(false);
        };
        let index = self.selected.unwrap_or(0);
        variax_workbench::pod_preset::save_podxt_draft_copy_with_replace(
            &mut self.library,
            self.bundle.as_mut(),
            index,
            path,
            replace,
        )
        .map_err(|error| error.detail())?;
        self.source = path.to_owned();
        self.named_file = true;
        Ok(())
    }

    fn save_close(
        &mut self,
        destination: Option<&Path>,
        _operation: &Operation,
        replace: bool,
    ) -> Result<(), String> {
        let result = if destination.is_none()
            && self.named_file
            && let Some(bundle) = &mut self.bundle
        {
            variax_workbench::pod_preset::save_open_podxt_draft_bundle(
                &mut self.library,
                bundle,
                &self.source,
            )
            .map_err(|error| error.detail())
        } else {
            self.save(destination, replace)
        };
        result.map_err(|error| ask_save_write_error(&error))
    }

    fn close_trace(
        &mut self,
        operation: &Operation,
        resolution: Resolution<'_>,
        disposition: Disposition,
    ) {
        let action = match (self.bundle.is_some(), resolution) {
            (_, Resolution::Cancel) => PodxtAction::KeepEditingOnClose,
            (true, Resolution::Save(..)) => PodxtAction::SaveBankAndClose,
            (false, Resolution::Save(..)) => PodxtAction::SaveToneAndClose,
            (true, Resolution::Discard) => PodxtAction::DiscardBankOnClose,
            (false, Resolution::Discard) => PodxtAction::DiscardToneOnClose,
            (_, Resolution::Report) => return,
        };
        record(operation, action, disposition);
    }

    fn history(&mut self, redo: bool, operation: &Operation) -> Result<Disposition, String> {
        self.restore_history(
            if redo {
                super::HistoryAction::Redo
            } else {
                super::HistoryAction::Undo
            },
            None,
            operation,
        )
    }

    fn restore_history(
        &mut self,
        action: super::HistoryAction,
        live: Option<&[String]>,
        operation: &Operation,
    ) -> Result<Disposition, String> {
        if live.is_some() {
            return Err("Use the PODxt device edit session for live history.".into());
        }
        let tone_step = action != super::HistoryAction::RevertToOriginal
            && self.selected.is_some_and(|index| {
                self.library
                    .tone(index)
                    .is_some_and(|tone| self.history.can_step(index, tone, action))
            });
        let result = if !tone_step && let Some(bundle) = &mut self.bundle {
            let result = self
                .history
                .restore_bundle(&mut self.library, bundle, action);
            if matches!(result, Ok(true)) {
                self.selected = self
                    .selected
                    .filter(|&index| index < self.library.len())
                    .or_else(|| (!self.library.is_empty()).then_some(0));
            }
            result
        } else if let Some(index) = self.selected {
            let tone = self.tone()?.clone();
            self.history.step(index, &tone, action, |bytes| {
                replace_podxt_draft_tone(&mut self.library, &mut self.bundle, index, bytes)
            })
        } else {
            Ok(false)
        };
        let disposition = match &result {
            Ok(true) => Disposition::Applied,
            Ok(false) => Disposition::NoOp,
            Err(_) => Disposition::Failed,
        };
        record(operation, PodxtAction::file_history(action), disposition);
        result.map(|_| disposition).map_err(|error| error.detail())
    }

    fn recovery(&self) -> (&str, &[u8]) {
        let bytes = self.bundle.as_ref().map_or_else(
            || self.library.tone(0).expect("tone document").as_bytes(),
            PodBundleLibrary::as_bytes,
        );
        (self.extension(), bytes)
    }

    fn recovery_files(&self, tab: super::TabId) -> Vec<(String, Cow<'_, [u8]>)> {
        let (extension, bytes) = self.recovery();
        let mut files = vec![(format!("tab-{tab}.{extension}"), Cow::Borrowed(bytes))];
        for (id, browser) in &self.browsers {
            if browser.library.is_dirty() {
                let extension = if browser.library.is_collection() {
                    "l6c"
                } else {
                    "l6b"
                };
                files.push((
                    format!("tab-{tab}-browser-{id}.{extension}"),
                    Cow::Borrowed(browser.library.as_bytes()),
                ));
            }
        }
        files
    }

    fn command(&mut self, words: &[String], operation: &Operation) -> Result<String, String> {
        match words {
            [command, args @ ..] if command == "save-tone" => {
                self.save_tone_choice(args, operation)
            }
            [command, args @ ..]
                if matches!(
                    command.as_str(),
                    "copy-settings"
                        | "copy-settings-to-swap"
                        | "paste-settings"
                        | "paste-settings-from-swap"
                ) =>
            {
                self.tone_settings(command, args, operation)
            }
            [command] if command == "inspect" => self
                .bundle
                .as_ref()
                .map_or_else(
                    || describe_tone(self.library.tone(0).expect("tone document")),
                    describe_bundle,
                )
                .map_err(|error| error.detail()),
            [command, selected] if command == "inspect" && selected == "selected" => {
                describe_tone(self.tone()?).map_err(|error| error.detail())
            }
            [command, selector] if command == "select" => {
                let index = self.entry_index(Entry::parse(selector)?)?;
                self.select(index, operation)?;
                Ok(format!("Selected PODxt entry {selector}.\n"))
            }
            [command, block] if command == "block" => {
                let new = if block.eq_ignore_ascii_case("all") {
                    None
                } else {
                    Some(PodxtStageBlock::ALL.into_iter()
                        .find(|candidate| candidate.group().eq_ignore_ascii_case(block))
                        .ok_or("Choose gate, wah, stomp, amp, compressor, eq, 'volume pedal', mod, delay, reverb or all.")?)
                };
                let old = std::mem::replace(&mut self.block, new);
                operation.podxt_selection(
                    PodxtSelection::StageBlock { old, new },
                    INPUT,
                    if old == new {
                        Disposition::NoOp
                    } else {
                        Disposition::Applied
                    },
                );
                Ok(format!(
                    "Selected {} controls.\n",
                    new.map_or("all", PodxtStageBlock::group)
                ))
            }
            [command, name] if command == "variax-panel" => {
                let panel = Panel::parse(name).ok_or("Choose none, electric, acoustic or bass.")?;
                let tone = self.tone()?;
                if tone.sharc_layout() != SharcLayout::Live {
                    record(
                        operation,
                        PodxtAction::SelectLinkedVariaxPanel,
                        Disposition::Blocked,
                    );
                    return Err(format!(
                        "Linked Variax panels require a PODxt Live tone. The selected tone targets {}.",
                        tone.target_label()
                    ));
                }
                let mut text = format!("{}\n", panel.label());
                for key in panel.fields() {
                    if let Some(row) = tone.editor_control(key, 0) {
                        let value = row.bits.map_or_else(
                            || "Not stored".into(),
                            |bits| {
                                row.choices
                                    .iter()
                                    .find(|(choice, _)| *choice == bits)
                                    .map_or_else(
                                        || bits.to_string(),
                                        |(_, label)| label.to_string(),
                                    )
                            },
                        );
                        writeln!(text, "{key}: {value}").expect("String is writable");
                    }
                }
                let old = std::mem::replace(&mut self.variax_panel, panel);
                record(
                    operation,
                    PodxtAction::SelectLinkedVariaxPanel,
                    if old == panel {
                        Disposition::NoOp
                    } else {
                        Disposition::Applied
                    },
                );
                Ok(text)
            }
            [command, args @ ..] if command == "controls" => {
                let packs = match args {
                    [] => 0,
                    [flag, mask] if flag == "--packs" => pack_mask(&OsString::from(mask))?,
                    _ => return Err("Use podxt controls [--packs MASK].".into()),
                };
                describe_controls(self.tone()?, packs, self.block.map(PodxtStageBlock::group))
                    .map_err(|error| error.detail())
            }
            [command, args @ ..] if command == "edit" => self.edit(args, operation),
            [command, args @ ..] if command == "swap-settings" => self.swap(args, operation),
            [command, path] if command == "collection-list" => {
                let path = output_path(path)?;
                let bytes = read_podxt_file(path).map_err(|error| error.detail())?;
                let collection =
                    BassPodCollection::parse(&bytes).map_err(|error| error.detail())?;
                let mut text = String::new();
                for (bank, group) in collection.banks().iter().enumerate() {
                    for (slot, tone) in group.entries.iter().enumerate() {
                        writeln!(text, "{}:{}  {}", bank + 1, slot + 1, tone.name).unwrap();
                    }
                }
                record(
                    operation,
                    PodxtAction::OpenLibraryBrowser,
                    Disposition::Applied,
                );
                Ok(text)
            }
            [command, path, slot, args @ ..] if command == "collection-open" => {
                let path = output_path(path)?;
                let (bank, tone) = slot.split_once(':').ok_or("Use BANK:TONE.")?;
                let (bank, tone) = (position(bank)?, position(tone)?);
                let bytes = read_podxt_file(path).map_err(|error| error.detail())?;
                let collection =
                    BassPodCollection::parse(&bytes).map_err(|error| error.detail())?;
                let member = collection
                    .member(bank, tone)
                    .ok_or("Select a Bass PODxt Live tone.")?
                    .to_vec();
                self.replace_with(args, PodxtAction::OpenLockerFile, operation, || {
                    Draft::from_collection_member(path, member).map_err(|error| error.detail())
                })
            }
            [command, setting]
                if command == "collection-warning"
                    && matches!(setting.as_str(), "show" | "hide") =>
            {
                use variax_workbench::variax_preferences::{
                    EditorFamily, default_data_root, set_optional_dialog_hidden,
                };
                let path = default_data_root().join("editor-preferences.txt");
                set_optional_dialog_hidden(
                    &path,
                    EditorFamily::Podxt,
                    "collection_translation_warning",
                    setting == "hide",
                )?;
                record(
                    operation,
                    PodxtAction::ToggleTranslationWarning,
                    Disposition::Applied,
                );
                Ok(format!("Collection warnings set to {setting}.\n"))
            }
            [command, setting]
                if command == "translation-warning"
                    && matches!(setting.as_str(), "show" | "hide") =>
            {
                use variax_workbench::variax_preferences::{
                    EditorFamily, default_data_root, set_optional_dialog_hidden,
                };
                let path = default_data_root().join("editor-preferences.txt");
                set_optional_dialog_hidden(
                    &path,
                    EditorFamily::Podxt,
                    "translation_warning",
                    setting == "hide",
                )?;
                record(
                    operation,
                    PodxtAction::ToggleTranslationWarning,
                    Disposition::Applied,
                );
                Ok(format!("Translation warnings set to {setting}.\n"))
            }
            [command] if command == "file-actions" => {
                record(operation, PodxtAction::FileActions, Disposition::Applied);
                Ok("File actions: inspect, edit, save, save-as, save-tone, copy-settings, paste-settings, copy-settings-to-swap, paste-settings-from-swap, swap-settings, undo, redo, revert, open and close.\n".into())
            }
            [command, flag] if command == "revert" && flag == "--confirm" => {
                record(
                    operation,
                    PodxtAction::RevertFileEdits,
                    Disposition::Accepted,
                );
                self.revert(operation).map_err(|error| error.detail())?;
                Ok("Reverted PODxt file edits.\n".into())
            }
            [command, flag] if command == "revert" && flag == "--cancel" => {
                record(
                    operation,
                    PodxtAction::CancelFileRevert,
                    Disposition::Cancelled,
                );
                Ok("Revert cancelled.\n".into())
            }
            [command, ..] if command == "revert" => {
                Err("Use podxt revert --confirm or --cancel.".into())
            }
            [command] if command == "entry" => {
                let (bank, _) = self.location().ok_or("Select an entry first.")?;
                let bundle = self
                    .bundle
                    .as_ref()
                    .ok_or("Entry management requires a bank or collection.")?;
                let actions = if bundle.membership_editable(bank) {
                    "duplicate, remove --confirm, move POSITION"
                } else if bundle.fixed_bank_reorder_editable(bank) {
                    "move POSITION"
                } else {
                    "none"
                };
                record(operation, PodxtAction::ManageEntry, Disposition::Applied);
                Ok(format!("Entry actions: {actions}.\n"))
            }
            [command] if command == "duplicate" => {
                self.entry_command(PodxtAction::DuplicateEntry, None, operation)
            }
            [command, flag] if command == "remove" && flag == "--confirm" => {
                self.entry_command(PodxtAction::RemoveEntry, None, operation)
            }
            [command, ..] if command == "remove" => {
                Err("Removing a collection entry requires --confirm.".into())
            }
            [command, target] if command == "move" => {
                let (_, from) = self.location().ok_or("Select an entry first.")?;
                let to = position(target)?;
                if to == from && self.bundle.is_some() {
                    return Ok("Entry is already at that position.\n".into());
                }
                let action = if to < from {
                    PodxtAction::MoveEntryUp
                } else {
                    PodxtAction::MoveEntryDown
                };
                self.entry_command(action, Some(to), operation)
            }
            [command, path, args @ ..] if command == "open" => self.replace(
                output_path(path)?,
                args,
                PodxtAction::OpenToneFile,
                operation,
            ),
            [command, directory @ ..] if command == "locker" && directory.len() <= 1 => {
                self.locker(directory.first().map(String::as_str), operation)
            }
            [command, index, args @ ..] if command == "locker-open" => {
                let index = position(index)?;
                let path = self
                    .locker
                    .as_ref()
                    .and_then(|locker| locker.files.get(index))
                    .cloned()
                    .ok_or("Open the Tone Locker and select a listed file.")?;
                operation.podxt_selection(
                    PodxtSelection::LockerFile {
                        old: None,
                        new: u32::try_from(index).ok(),
                    },
                    INPUT,
                    Disposition::Applied,
                );
                self.replace(&path, args, PodxtAction::OpenLockerFile, operation)
            }
            [command, args @ ..] if command == "library-browser" => {
                self.library_browser(args, operation)
            }
            [command] if command == "locker-close" => {
                let disposition = if self.locker.take().is_some() {
                    Disposition::Applied
                } else {
                    Disposition::NoOp
                };
                record(operation, PodxtAction::CloseToneLocker, disposition);
                Ok("Tone Locker closed.\n".into())
            }
            _ => self.copy_command(words, operation),
        }
    }
}
