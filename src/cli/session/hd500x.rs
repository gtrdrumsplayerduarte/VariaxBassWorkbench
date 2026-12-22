use std::{
    borrow::Cow,
    ffi::OsString,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use variax_workbench::{
    hd_editor::{ChoiceDecision, HdDocument, PendingChoice},
    pod_preset::{self as hd, HdEditFile, HdFxSlot},
    rig::Session,
    session_log::{
        Control, Disposition, Hd500xChoices, Hd500xDefaultGroup, Hd500xEdit, Hd500xField,
        Hd500xFileCommand, Hd500xFilePhase, Hd500xIntent, Hd500xSurface, Hd500xValue, Operation,
        UiAction, WidgetInput,
    },
};

use super::{Document, Family, Resolution, TabId, outcome};
use crate::cli::hd500x::{controls, describe, hex_word, number, preset, rejection, slot_arg};

pub(super) const HELP: &str = "HD500X commands for the active tab (indices are zero-based):

  open hd500x FILE                      Open an H5EP, H5ES or H5EB file
  hd500x inspect                        Show entries, drafts, staged choices and panel state
  hd500x entry INDEX                    Select a library entry
  hd500x slot SLOT                      Select an FX slot
  hd500x extract SETLIST PRESET          Open an independent child in this library
  hd500x controls                       Show controls for the selected slot
  hd500x edit EDIT                      Apply an edit from hd500x edit --help to the slot
  hd500x choice stage TYPE MODEL KEY INDEX
  hd500x choice apply TYPE MODEL KEY
  hd500x choice discard TYPE MODEL KEY --confirm
  hd500x choice keep-editing TYPE MODEL KEY
  hd500x menu type1|mapped|numeric|distortion|dynamics|reverb on|off
  hd500x menu choice TYPE MODEL KEY on|off
  hd500x panel reverb-defaults on|off

Changing entry or slot resets staged choices as in the desktop editor.
Use save-as FILE to save a new copy of the selected entry. Close with
--save-as FILE saves the pending entry, or the selection if clean.
Resolve staged choices before Save and Close. With multiple dirty entries,
select and save each separately before closing. HD500X has no Undo or Redo.
";

struct HdTab {
    document: HdDocument,
    source: PathBuf,
    menu: Option<Hd500xField>,
}

pub(super) fn open(path: &Path) -> Result<Box<dyn Document>, String> {
    let bytes =
        hd::read_regular_hd_editor_file(hd::path_facts(path), || hd::open_regular_file(path))
            .map_err(|error| format!("{}: {}", path.display(), error.detail()))?;
    let mut document = HdDocument::default();
    document.import_hd_bytes(bytes)?;
    Ok(Box::new(HdTab {
        document,
        source: path.to_owned(),
        menu: None,
    }))
}

fn record(operation: &Operation, intent: Hd500xIntent, disposition: Disposition) {
    operation.ui(
        Control::Hd500xEditor,
        UiAction::Hd500xEditor {
            input: WidgetInput::Other,
            intent,
        },
        disposition,
    );
}

fn edit_intent(
    edit: Hd500xEdit,
    field: Hd500xField,
    old: Hd500xValue,
    new: Hd500xValue,
) -> Hd500xIntent {
    Hd500xIntent::Edit {
        edit,
        surface: Hd500xSurface::Editor,
        field,
        old: Some(old),
        new: Some(new),
    }
}

fn extension(file: &HdEditFile) -> &'static str {
    match file {
        HdEditFile::H5ep(_) => "5xe",
        HdEditFile::H5es(_) => "5xs",
        HdEditFile::H5eb(_) => "5xb",
    }
}

impl Document for HdTab {
    fn family(&self) -> Family {
        Family::Hd500x
    }

    fn source(&self) -> &Path {
        &self.source
    }

    fn pending_changes(&self) -> Vec<String> {
        self.document.pending_changes()
    }

    fn save(&mut self, destination: Option<&Path>, replace: bool) -> Result<(), String> {
        let path = copy_path(destination)?;
        self.document
            .save_copy_with_replace(self.entry(), path, replace)
    }

    fn saved_path<'a>(&'a self, destination: Option<&'a Path>) -> &'a Path {
        destination.unwrap_or(&self.source)
    }

    fn save_close(
        &mut self,
        destination: Option<&Path>,
        operation: &Operation,
        replace: bool,
    ) -> Result<(), String> {
        let trace = |phase, disposition| {
            record(
                operation,
                Hd500xIntent::File {
                    command: Hd500xFileCommand::SaveAndClose,
                    phase,
                },
                disposition,
            );
        };
        trace(Hd500xFilePhase::Requested, Disposition::Accepted);
        let result = (|| {
            if self.document.has_staged_choice() {
                return Err(
                    "Apply or discard every staged HD Edit choice before Save and Close.".into(),
                );
            }
            if self.document.hd_library.dirty_count() > 1 {
                return Err("Select and save each pending HD Edit entry with save-as FILE, then retry close.".into());
            }
            let path = copy_path(destination)?;
            let index = self
                .document
                .hd_library
                .first_dirty()
                .unwrap_or_else(|| self.entry());
            self.document.save_copy_with_replace(index, path, replace)
        })();
        trace(Hd500xFilePhase::Completed, outcome(&result));
        result
    }

    fn close_trace(
        &mut self,
        operation: &Operation,
        resolution: Resolution<'_>,
        _result: Disposition,
    ) {
        match resolution {
            Resolution::Cancel => self.cancel_close(operation),
            Resolution::Discard => self.discard_close(operation),
            _ => {}
        }
    }

    fn history(&mut self, _redo: bool, _operation: &Operation) -> Result<Disposition, String> {
        Ok(Disposition::NoOp)
    }

    fn recovery(&self) -> (&str, &[u8]) {
        let file = self.selected_file();
        (extension(file), file.as_bytes())
    }

    fn recovery_files(&self, tab: TabId) -> Vec<(String, Cow<'_, [u8]>)> {
        let choices: Vec<_> = self.document.staged_choices().collect();
        let mut files = Vec::new();
        for index in 0..self.document.hd_library.len() {
            let mut stages: Vec<_> = choices
                .iter()
                .copied()
                .filter(|choice| choice.file_index() == index)
                .collect();
            if stages.is_empty() && !self.document.hd_library.is_dirty(index) {
                continue;
            }
            let file = self
                .document
                .hd_library
                .file(index)
                .expect("library entry exists");
            let name = format!("tab-{tab}-entry-{index}");
            let preset = format!("{name}.{}", extension(file));
            if let Some(first) = stages.first().and_then(|choice| choice.field())
                && let Hd500xField::Choice { slot, .. } = first
            {
                // A recovery script stages the choices again without committing them.
                let mut script = format!("open hd500x {preset}\nhd500x slot {slot}\n");
                stages.sort_by_key(|choice| choice_args(*choice));
                for choice in stages {
                    writeln!(
                        script,
                        "hd500x choice stage {} {}",
                        choice_args(choice),
                        choice.choice_index()
                    )
                    .unwrap();
                }
                files.push((format!("{name}.session"), Cow::Owned(script.into_bytes())));
            }
            files.push((preset, Cow::Borrowed(file.as_bytes())));
        }
        files
    }

    fn command(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        match args {
            [verb] if verb == "inspect" => Ok(self.inspect()),
            [verb, index] if verb == "entry" => {
                self.select_entry(number(index.as_ref(), "library index")?, operation)
            }
            [verb, slot] if verb == "slot" => self.select_slot(slot_arg(slot.as_ref())?, operation),
            [verb, setlist, preset] if verb == "extract" => self.extract(
                number(setlist.as_ref(), "setlist index")?,
                number(preset.as_ref(), "preset index")?,
                operation,
            ),
            [verb] if verb == "controls" => Ok(controls::describe(
                preset(&self.document.hd_library, self.entry())?,
                self.slot(),
            )),
            [verb, args @ ..] if verb == "edit" => self.edit(args, operation),
            [verb, args @ ..] if verb == "choice" => self.choice(args, operation),
            [verb, args @ ..] if verb == "menu" => self.menu(args, operation),
            [verb, panel, enabled] if verb == "panel" && panel == "reverb-defaults" => {
                self.panel(on_off(enabled)?, operation)
            }
            _ => Err("Invalid HD500X session command. Enter help for the command list.".into()),
        }
    }
}

fn copy_path(path: Option<&Path>) -> Result<&Path, String> {
    path.ok_or_else(|| {
        "HD Edit saves require a new copy path. Use save-as FILE or close --save-as FILE.".into()
    })
}

fn on_off(value: &str) -> Result<bool, String> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("Use on or off.".into()),
    }
}

fn choice_args(choice: PendingChoice) -> String {
    let Some(Hd500xField::Choice {
        model,
        key,
        choices,
        ..
    }) = choice.field()
    else {
        unreachable!("the parsed choice has a model and key")
    };
    let kind = match choices {
        Hd500xChoices::Type8 => 8,
        Hd500xChoices::Type9 => 9,
        Hd500xChoices::Type10 => 10,
        Hd500xChoices::Type11 => 11,
        Hd500xChoices::Type12 => 12,
        Hd500xChoices::Type13 => 13,
        Hd500xChoices::Type19 => 19,
    };
    format!("{kind} 0x{model:08x} 0x{key:08x}")
}

impl HdTab {
    fn cancel_close(&mut self, operation: &Operation) {
        let first = self.document.staged_choices().next();
        if let Some(choice) = first {
            self.resolve(
                choice,
                ChoiceDecision::KeepEditing,
                Hd500xSurface::CloseDialog,
                operation,
            );
        } else if self.document.hd_library.any_dirty() {
            record(operation, Hd500xIntent::KeepEditing, Disposition::Cancelled);
        }
    }

    fn discard_close(&mut self, operation: &Operation) {
        let choices: Vec<_> = self.document.staged_choices().collect();
        for choice in choices {
            self.resolve(
                choice,
                ChoiceDecision::Discard,
                Hd500xSurface::CloseDialog,
                operation,
            );
        }
        while let Some(index) = self.document.hd_library.first_dirty() {
            let discarded = self.document.discard_hd_at(index);
            record(
                operation,
                Hd500xIntent::DiscardUnsaved,
                if discarded {
                    Disposition::Applied
                } else {
                    Disposition::Failed
                },
            );
            if !discarded {
                // The shared session will drop the confirmed-discard tab.
                break;
            }
        }
    }

    fn entry(&self) -> usize {
        self.document
            .hd_selected
            .expect("an open HD500X tab has a selected entry")
    }

    fn selected_file(&self) -> &HdEditFile {
        self.document
            .hd_library
            .file(self.entry())
            .expect("the selected entry exists")
    }

    fn slot(&self) -> HdFxSlot {
        HdFxSlot::new(self.document.hd_effect_slot).expect("the FX slot is bounded")
    }

    fn inspect(&self) -> String {
        let mut output = describe(self.selected_file());
        for index in 0..self.document.hd_library.len() {
            let file = self
                .document
                .hd_library
                .file(index)
                .expect("library entry exists");
            let active = if index == self.entry() { ">" } else { " " };
            let dirty = if self.document.hd_library.is_dirty(index) {
                "*"
            } else {
                " "
            };
            writeln!(output, "{active}{dirty} {index} {}", file.kind()).unwrap();
        }
        let mut choices: Vec<_> = self
            .document
            .staged_choices()
            .map(|choice| {
                format!(
                    "staged\t{}\t{}\n",
                    choice_args(choice),
                    choice.choice_index()
                )
            })
            .collect();
        choices.sort_unstable();
        for choice in choices {
            output.push_str(&choice);
        }
        writeln!(output, "slot\t{}", self.slot().index()).unwrap();
        let menu = self
            .menu
            .map_or_else(|| "closed".into(), |field| format!("{field:?}"));
        writeln!(output, "menu\t{menu}").unwrap();
        writeln!(
            output,
            "reverb-defaults\t{}",
            if self.document.reverb_defaults_open {
                "on"
            } else {
                "off"
            }
        )
        .unwrap();
        output
    }

    fn select_entry(&mut self, index: usize, operation: &Operation) -> Result<String, String> {
        if self.document.hd_library.file(index).is_none() {
            return Err("The HD Edit library entry is outside this tab.".into());
        }
        let old = self.entry();
        self.document.select_hd_file(index);
        self.menu = None;
        record(
            operation,
            edit_intent(
                Hd500xEdit::Select,
                Hd500xField::LibraryEntry,
                Hd500xValue::Index(old as u32),
                Hd500xValue::Index(index as u32),
            ),
            Disposition::Applied,
        );
        Ok(format!("Selected HD Edit entry {index}.\n"))
    }

    fn select_slot(&mut self, slot: HdFxSlot, operation: &Operation) -> Result<String, String> {
        let entry = self.entry();
        let preset = preset(&self.document.hd_library, entry)?;
        let old = self.slot();
        let disposition = if old == slot {
            Disposition::NoOp
        } else {
            let preset = preset.clone();
            self.document.hd_effect_slot = slot.index();
            self.document.hd_slot_changed(&preset);
            self.menu = None;
            Disposition::Applied
        };
        record(
            operation,
            edit_intent(
                Hd500xEdit::Adjust,
                Hd500xField::EffectSlot,
                Hd500xValue::Index(old.index() as u32),
                Hd500xValue::Index(slot.index() as u32),
            ),
            disposition,
        );
        Ok(format!("Selected FX slot {}.\n", slot.index()))
    }

    fn extract(
        &mut self,
        setlist: usize,
        preset: usize,
        operation: &Operation,
    ) -> Result<String, String> {
        if matches!(self.selected_file(), HdEditFile::H5ep(_)) {
            return Err("Extract requires an H5ES setlist or H5EB bundle.".into());
        }
        let index = self.entry();
        let result = Session::initial_rig()
            .extract_hd_editor_preset(&mut self.document.hd_library, index, setlist, preset)
            .map_err(rejection);
        if let (Ok(setlist), Ok(preset)) = (u8::try_from(setlist), u8::try_from(preset)) {
            record(
                operation,
                Hd500xIntent::ExtractPreset { setlist, preset },
                outcome(&result),
            );
        }
        let child = result?;
        self.document.select_hd_file(child.index);
        self.menu = None;
        Ok(format!("Opened child as HD Edit entry {}.\n", child.index))
    }

    fn edit(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        let index = self.entry();
        let slot = self.slot();
        let applied = controls::edit(&mut self.document.hd_library, index, slot, &args)?;
        record(operation, applied.intent, applied.disposition);
        let after = preset(&self.document.hd_library, index)?.clone();
        self.document.clear_stale_choices(index, &after);
        if after.effect_model_id(slot.index()) != applied.original_model {
            self.menu = None;
        }
        Ok("Edited HD Edit draft.\n".into())
    }

    fn parse_choice(
        &self,
        kind: &str,
        model: &str,
        key: &str,
        index: u8,
    ) -> Result<PendingChoice, String> {
        PendingChoice::parse(
            &self.document.hd_library,
            self.entry(),
            self.slot(),
            hex_word(model.as_ref(), "model ID")?,
            hex_word(key.as_ref(), "control key")?,
            number(kind.as_ref(), "choice type")?,
            index,
        )
    }

    fn choice(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        if let [verb, kind, model, key, index] = args
            && verb == "stage"
        {
            let pending =
                self.parse_choice(kind, model, key, number(index.as_ref(), "choice index")?)?;
            let (intent, disposition) = self.document.stage_choice(pending)?;
            if self.menu == pending.field() {
                self.menu = None;
            }
            record(operation, intent, disposition);
            return Ok(if matches!(disposition, Disposition::NoOp) {
                "Choice unchanged.\n"
            } else {
                "Staged HD Edit choice.\n"
            }
            .into());
        }
        let (decision, kind, model, key) = match args {
            [verb, kind, model, key] if verb == "apply" => (ChoiceDecision::Apply, kind, model, key),
            [verb, kind, model, key] if verb == "keep-editing" => (ChoiceDecision::KeepEditing, kind, model, key),
            [verb, kind, model, key, flag] if verb == "discard" && flag == "--confirm" => (ChoiceDecision::Discard, kind, model, key),
            _ => return Err("Use choice stage, apply, discard with --confirm, or keep-editing. See help for selectors.".into()),
        };
        let field = self.parse_choice(kind, model, key, 0)?.field();
        let pending = self
            .document
            .staged_choices()
            .find(|choice| choice.file_index() == self.entry() && choice.field() == field)
            .ok_or("No choice is staged for that control.")?;
        let surface = if matches!(decision, ChoiceDecision::KeepEditing) {
            Hd500xSurface::CloseDialog
        } else {
            Hd500xSurface::Editor
        };
        match self.resolve(pending, decision, surface, operation) {
            Disposition::Failed | Disposition::Blocked => Err(self.document.hd_message.clone()),
            Disposition::Cancelled => Ok("Kept the staged choice.\n".into()),
            _ => Ok(format!("{}\n", self.document.hd_message)),
        }
    }

    fn resolve(
        &mut self,
        pending: PendingChoice,
        decision: ChoiceDecision,
        surface: Hd500xSurface,
        operation: &Operation,
    ) -> Disposition {
        let (intent, disposition) = self.document.resolve_hd_choice(pending, decision, surface);
        if let Some(intent) = intent {
            record(operation, intent, disposition);
        }
        disposition
    }

    fn menu(&mut self, args: &[String], operation: &Operation) -> Result<String, String> {
        let slot = self.slot().index() as u8;
        let (field, enabled) = match args {
            [menu, enabled] => {
                preset(&self.document.hd_library, self.entry())?;
                let field = match menu.as_str() {
                    "type1" => Hd500xField::Type1Selector { slot },
                    "mapped" => Hd500xField::MappedSelector { slot },
                    "numeric" => Hd500xField::NumericSelector { slot },
                    "distortion" | "dynamics" | "reverb" => {
                        self.require_fuzz_model()?;
                        let group = match menu.as_str() {
                            "distortion" => Hd500xDefaultGroup::Distortion,
                            "dynamics" => Hd500xDefaultGroup::Dynamics,
                            _ if self.document.reverb_defaults_open => Hd500xDefaultGroup::Reverb,
                            _ => return Err("Open the reverb defaults panel first.".into()),
                        };
                        Hd500xField::DefaultModel { group, slot }
                    }
                    _ => {
                        return Err("Unknown HD Edit menu. Enter help for the command list.".into());
                    }
                };
                (field, on_off(enabled)?)
            }
            [menu, kind, model, key, enabled] if menu == "choice" => (
                self.parse_choice(kind, model, key, 0)?
                    .field()
                    .expect("admitted choice field"),
                on_off(enabled)?,
            ),
            _ => return Err("Supply a menu selector and on or off.".into()),
        };
        let was_open = self.menu == Some(field);
        if enabled {
            if let Some(previous) = self.menu.filter(|previous| *previous != field) {
                record_toggle(operation, previous, true, false);
            }
            self.menu = Some(field);
        } else if was_open {
            self.menu = None;
        }
        record_toggle(operation, field, was_open, enabled);
        Ok(if enabled {
            "Opened HD Edit menu.\n"
        } else {
            "Closed HD Edit menu.\n"
        }
        .into())
    }

    fn panel(&mut self, open: bool, operation: &Operation) -> Result<String, String> {
        self.require_fuzz_model()?;
        let old = self.document.reverb_defaults_open;
        self.document.reverb_defaults_open = open;
        if !open
            && let Some(
                field @ Hd500xField::DefaultModel {
                    group: Hd500xDefaultGroup::Reverb,
                    ..
                },
            ) = self.menu
        {
            record_toggle(operation, field, true, false);
            self.menu = None;
        }
        record_toggle(operation, Hd500xField::ReverbDefaultsPanel, old, open);
        Ok(if open {
            "Opened reverb defaults panel.\n"
        } else {
            "Closed reverb defaults panel.\n"
        }
        .into())
    }

    fn require_fuzz_model(&self) -> Result<(), String> {
        let preset = preset(&self.document.hd_library, self.entry())?;
        let octave_fuzz = hd::HdType1Control::OctaveFuzz(hd::OctaveFuzzControl::Drive);
        if preset.effect_model_id(self.slot().index()) != Some(octave_fuzz.model_id()) {
            return Err("The defaults controls require Octave Fuzz in the selected slot.".into());
        }
        Ok(())
    }
}

fn record_toggle(operation: &Operation, field: Hd500xField, old: bool, open: bool) {
    record(
        operation,
        edit_intent(
            Hd500xEdit::ToggleMenu,
            field,
            Hd500xValue::Toggle(old),
            Hd500xValue::Toggle(open),
        ),
        if old == open {
            Disposition::NoOp
        } else {
            Disposition::Applied
        },
    );
}
