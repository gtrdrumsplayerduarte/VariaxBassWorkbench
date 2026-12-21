//! Stateful PODxt Tone Locker commands for the tabbed editor CLI.

use super::{DownloadTerminal, startup_backup};
use crate::{
    hardware_gates::{PODXT_STORE_APPROVAL_REQUIRED, podxt_replacement_store_approved},
    pod_preset::{
        PodBundleLibrary, PodTone, load_complete_podxt_backup, read_podxt_file,
        save_selected_podxt_tones,
    },
    podxt_live_drafts::{LockerDrafts, stage_bundle},
    session_log::{
        Disposition, Operation, PodxtAction, PodxtCommandInput, PodxtDropDirection, PodxtSelection,
    },
};
use line6_devices::family::podxt::{BankKind, EditBuffer, Location as Slot, PreparedStore};
use std::{collections::BTreeMap, fmt::Write as _, path::Path};

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
mod device;
mod patch_transfer;
pub const PATCH_TRANSFER_HELP: &str = patch_transfer::HELP;

pub const HELP: &str = "PODxt Tone Locker in an editor session (podxt device-locker COMMAND):

  read SLOT... --yes --confirm [--unit ID]  Read explicitly named slots
    [--startup-backup [DIRECTORY] | --skip-startup-backup]
  load-backup DIRECTORY                    Load an offline library baseline
  status                                   List loaded, staged and queued slots
  bank tones|amp-setups|fx-setups            Select the store bank
  select SLOT                              Select a loaded device slot
  stage-editor SLOT                        Stage the active editor tone
  stage-clipboard SLOT...                  Stage into the first selected slot
  drop-file PATH SLOT                      Stage a tone file at a destination
  drop-device SOURCE DESTINATION           Stage a swap between slots
  drop-device-bank SOURCE DESTINATION      Drop a device bank onto a bank
  drop-device-group DESTINATION SOURCE...  Swap in source-selection order
  drop-device-reorder before|after DESTINATION SOURCE...
  drop-device-copy DESTINATION SOURCE...   Copy in source-selection order
  drop-browser-tones PATH SLOT BANK:TONE...
  drop-browser-banks PATH BANK SOURCE_BANK...
                                           Stage a grouped browser drop
  get-browser-tones INPUT OUTPUT BANK:TONE copy|insert SLOT...
                                           Copy a group into a new library file
  get-bank BANK OUTPUT                     Save a bank as a collection
  audition-file PATH --yes --confirm [--unit ID]
  audition-browser PATH BANK:TONE --yes --confirm [--unit ID]
  apply-setup-file PATH --yes --confirm [--unit ID] [--packs MASK]
  apply-setup-browser PATH BANK:TONE --yes --confirm [--unit ID] [--packs MASK]
  stage-bundle PATH --confirm              Stage every slot from a fixed L6BA
  replace-bundle PATH PLAYING --yes --confirm [--unit ID]
                                           Stage the bundle and audition its playing tone
  send-file PATH SLOT                      Stage a selected tone file
  send-browser PATH BANK[:TONE] SLOT|BANK  Stage a browser tone or fixed bank
  get-browser SLOT|BANK INPUT OUTPUT [BANK[:TONE]] --confirm
                                           Copy selection into a new library file
  save-selected DIRECTORY SLOT...          Save selected tones as separate files
  save-bundle OUTPUT                       Export the current (including staged) bundle
  export-html OUTPUT                       Export the full current library as HTML
  rename SLOT NAME                         Stage a nonempty slot name
  copy SLOT...                             Copy the first selected slot to the Locker clipboard
  open SLOT                                Open a device copy in a new editor tab
  queue selected | queue sync               Queue one selected slot or all staged slots
  queue slots SLOT... --confirm             Queue an explicit multi-selection
  revert selected|staged --yes --confirm [--unit ID]
  revert slots SLOT... --yes --confirm [--unit ID]
    [--startup-backup [DIRECTORY] | --skip-startup-backup]
                                           Read unmodified slots from the device
  discard selected|staged --confirm        Discard local edits using the cached baseline
  backup-device OUTPUT --yes --confirm [--unit ID]
                                           Read all banks into a new backup bundle
  prepare SLOT|batch                        Prepare the queued block from its stored baseline
  store SLOT|batch --yes --confirm [--unit ID] [--current TONE-SLOT]
                                           Confirm and store the whole prepared block
  cancel                                   Cancel Sync and retain staged edits

Use 1A–32D, amp:N or fx:N. After bank selection, bare positive numbers select
positions in that setup bank. Use the slot name for one queued slot or batch
for the entire queue. Store sends a single commit per confirmation.
";

const INPUT: PodxtCommandInput = PodxtCommandInput::Cli;
const CONSENT: &str = "Name the device slots and supply both --yes and --confirm.";
const STOPPED: &str =
    "Tone Locker device access stopped. Check the device before starting a new session.";

#[derive(Default)]
pub struct Locker {
    library: BTreeMap<u16, EditBuffer>,
    staging: LockerDrafts,
    selected: Option<Slot>,
    bank: Option<BankKind>,
    clipboard: Option<PodTone>,
    prepared: Option<Vec<PreparedStore>>,
    batch: Option<(Operation, PodxtAction)>,
    stopped: bool,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    attachment: Option<(String, super::Location)>,
}

pub enum Output {
    Text(String),
    Open(Slot, PodTone),
    ApplyPatch {
        tone: PodTone,
        sent: Result<(), String>,
        unavailable_models: Vec<&'static str>,
    },
}

impl Locker {
    pub fn device_blocker(&self) -> Option<&'static str> {
        self.stopped.then_some(STOPPED)
    }

    pub fn dirty(&self) -> bool {
        !self.staging.slots.is_empty()
    }

    pub fn discard(&mut self) {
        self.end(Disposition::Cancelled);
        self.staging.revert(None);
    }

    fn idle(&self) -> Result<(), String> {
        if self.staging.queue.is_empty() {
            Ok(())
        } else {
            Err("Finish or cancel the queued Sync first.".into())
        }
    }

    fn end(&mut self, disposition: Disposition) {
        self.prepared = None;
        self.staging.cancel();
        if let Some((batch, action)) = self.batch.take() {
            batch.podxt_command(action, INPUT, disposition);
            batch.finished(disposition == Disposition::Applied);
        }
    }

    fn slot(&self, label: &str) -> Result<Slot, String> {
        let setup = |bank, value: &str| Slot::new(bank, value.parse::<u16>().ok()?.checked_sub(1)?);
        let slot = match label.split_once(':') {
            Some(("amp", n)) => setup(BankKind::AmpSetups, n),
            Some(("fx", n)) => setup(BankKind::FxSetups, n),
            _ => crate::families::podxt::parse_channel(label)
                .ok()
                .or_else(|| {
                    self.bank
                        .filter(|bank| *bank != BankKind::Tones)
                        .and_then(|bank| setup(bank, label))
                }),
        };
        slot.ok_or_else(|| format!("Invalid PODxt slot {label:?}. Use 1A–32D, amp:N or fx:N."))
    }

    fn tone(&self, slot: Slot) -> Result<PodTone, String> {
        self.staging.tone(slot, &self.library)
    }

    fn first_selected_slot(&self, labels: &[String]) -> Result<Slot, String> {
        let slots = labels
            .iter()
            .map(|label| self.slot(label))
            .collect::<Result<Vec<_>, _>>()?;
        if slots
            .iter()
            .any(|slot| !self.library.contains_key(&slot.address()))
        {
            return Err("Read each selected slot first.".into());
        }
        slots
            .first()
            .copied()
            .ok_or_else(|| "Select a slot first.".into())
    }

    fn stage(&mut self, slot: Slot, tone: &PodTone) -> Result<String, String> {
        self.staging.revise(slot, tone, &self.library)?;
        Ok(format!(
            "{} reviewed. {} staged.\n",
            slot.slot_name(),
            self.staging.slots.len()
        ))
    }

    fn status(&self) -> String {
        let mut output = String::new();
        for slot in
            Slot::all(&BankKind::ALL).filter(|slot| self.library.contains_key(&slot.address()))
        {
            let selected = if self.selected == Some(slot) {
                ">"
            } else {
                " "
            };
            let staged = if self.staging.slots.contains_key(&slot.address()) {
                " · staged"
            } else {
                ""
            };
            let name = self
                .staging
                .cached_name(slot)
                .map_or_else(|| self.library[&slot.address()].name(), str::to_owned);
            writeln!(output, "{selected} {}{staged} · {name:?}", slot.slot_name()).unwrap();
        }
        writeln!(
            output,
            "{} staged, {} queued.",
            self.staging.slots.len(),
            self.staging.queue.len()
        )
        .unwrap();
        if let Some(slot) = self.staging.queue.front() {
            writeln!(output, "Next queued slot: {}.", slot.slot_name()).unwrap();
        }
        if self.stopped {
            writeln!(output, "{STOPPED}").unwrap();
        }
        output
    }

    pub fn command(
        &mut self,
        args: &[String],
        editor: impl FnOnce() -> Result<PodTone, String>,
        trace: &Operation,
    ) -> Result<Output, String> {
        self.command_with_terminal(
            args,
            editor,
            trace,
            DownloadTerminal {
                initial: None,
                input: None,
                errors: &mut std::io::stderr(),
            },
        )
    }

    pub fn command_with_terminal(
        &mut self,
        args: &[String],
        editor: impl FnOnce() -> Result<PodTone, String>,
        trace: &Operation,
        terminal: DownloadTerminal<'_, '_>,
    ) -> Result<Output, String> {
        if let [command, args @ ..] = args
            && command == "apply-setup"
        {
            return self.apply_locker_setup(args, editor, trace);
        }
        if let [command, args @ ..] = args
            && matches!(command.as_str(), "apply-setup-file" | "apply-setup-browser")
        {
            return self.apply_locker_file_setup(
                command == "apply-setup-browser",
                args,
                editor,
                trace,
            );
        }
        if let Some((command, args)) = args.split_first()
            && let Some(action) = patch_transfer::action(command)
        {
            return self.patch_transfer(action, args, editor, trace);
        }
        match args {
            [cmd] if cmd == "status" => return Ok(Output::Text(self.status())),
            [cmd, label] if cmd == "bank" => {
                let bank = BankKind::ALL
                    .into_iter()
                    .find(|bank| bank.slug() == label)
                    .ok_or("Use tones, amp-setups or fx-setups.")?;
                let old = self.bank.replace(bank);
                trace.podxt_selection(
                    PodxtSelection::StoreBank {
                        old,
                        new: Some(bank),
                    },
                    INPUT,
                    changed(old != Some(bank)),
                );
                return Ok(Output::Text(format!("Selected {}.\n", bank.name())));
            }
            [cmd, label] if cmd == "select" => {
                let slot = self.slot(label)?;
                self.staging.payload(slot, &self.library)?;
                let old = self.selected.replace(slot);
                trace.podxt_selection(
                    PodxtSelection::DeviceSlot {
                        old,
                        new: Some(slot),
                    },
                    INPUT,
                    changed(old != Some(slot)),
                );
                return Ok(Output::Text(format!("Selected {}.\n", slot.slot_name())));
            }
            [cmd, label] if cmd == "open" => {
                return logged(trace, PodxtAction::OpenDeviceCopy, || {
                    let slot = self.slot(label)?;
                    Ok(Output::Open(slot, self.tone(slot)?))
                });
            }
            [cmd, label, dest] if cmd == "drop-file" || cmd == "drop-device" => {
                let direction = if cmd == "drop-file" {
                    PodxtDropDirection::FileToDevice
                } else {
                    PodxtDropDirection::DeviceToDevice
                };
                trace.podxt_drop(direction, INPUT, Disposition::Accepted);
                let result = (|| {
                    self.idle()?;
                    let dest = self.slot(dest)?;
                    if cmd == "drop-file" {
                        self.staging.stage_locker_patch_marked(
                            dest,
                            &file_tone(label)?,
                            &self.library,
                        )?;
                        Ok(format!(
                            "{} reviewed. {} staged.\n",
                            dest.slot_name(),
                            self.staging.slots.len()
                        ))
                    } else {
                        self.staging
                            .swap_group(&[self.slot(label)?], dest, &self.library)?;
                        Ok("Swapped slots in the staged library.\n".into())
                    }
                })();
                trace.podxt_drop(direction, INPUT, outcome(&result));
                return result.map(Output::Text);
            }
            [cmd, source, target] if cmd == "drop-device-bank" => {
                let direction = PodxtDropDirection::DeviceToDevice;
                trace.podxt_drop(direction, INPUT, Disposition::Accepted);
                let result = (|| {
                    self.idle()?;
                    self.staging
                        .drop_device_bank(locker_bank(source)?, locker_bank(target)?)
                })();
                trace.podxt_drop(
                    direction,
                    INPUT,
                    if result.is_ok() {
                        Disposition::NoOp
                    } else {
                        Disposition::Failed
                    },
                );
                return result.map(|()| Output::Text("Bank unchanged.\n".into()));
            }
            [cmd, target, sources @ ..] if cmd == "drop-device-group" && !sources.is_empty() => {
                let direction = PodxtDropDirection::DeviceToDevice;
                trace.podxt_drop(direction, INPUT, Disposition::Accepted);
                let result = (|| {
                    self.idle()?;
                    let target = self.slot(target)?;
                    let mut sources = sources
                        .iter()
                        .map(|slot| self.slot(slot))
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut seen = std::collections::BTreeSet::new();
                    sources.retain(|slot| seen.insert(slot.address()));
                    self.staging.swap_group(&sources, target, &self.library)
                })();
                trace.podxt_drop(direction, INPUT, outcome(&result));
                return result.map(|()| Output::Text("Changes staged for Sync.\n".into()));
            }
            [cmd, args @ ..]
                if matches!(cmd.as_str(), "drop-device-copy" | "drop-device-reorder") =>
            {
                let (edge, target, sources) = match (cmd.as_str(), args) {
                    ("drop-device-copy", [target, sources @ ..]) if !sources.is_empty() => {
                        (None, target, sources)
                    }
                    ("drop-device-reorder", [edge, target, sources @ ..])
                        if !sources.is_empty() && matches!(edge.as_str(), "before" | "after") =>
                    {
                        (Some(edge.as_str()), target, sources)
                    }
                    _ => return Err(HELP.into()),
                };
                let direction = PodxtDropDirection::DeviceToDevice;
                trace.podxt_drop(direction, INPUT, Disposition::Accepted);
                let result = (|| {
                    self.idle()?;
                    let target = self.slot(target)?;
                    let mut sources = sources
                        .iter()
                        .map(|slot| self.slot(slot))
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut seen = std::collections::BTreeSet::new();
                    sources.retain(|slot| seen.insert(slot.address()));
                    if let Some(edge) = edge {
                        self.staging
                            .reorder_group(&sources, target, edge == "after", &self.library)
                    } else {
                        let tones = sources
                            .iter()
                            .map(|&slot| self.tone(slot))
                            .collect::<Result<Vec<_>, _>>()?;
                        self.staging.drop_tones(&tones, target, &self.library)
                    }
                })();
                trace.podxt_drop(direction, INPUT, outcome(&result));
                return result.map(|()| Output::Text("Changes staged for Sync.\n".into()));
            }
            [cmd, path, target, sources @ ..]
                if matches!(cmd.as_str(), "drop-browser-tones" | "drop-browser-banks")
                    && !sources.is_empty() =>
            {
                return logged(trace, PodxtAction::SendDeviceSelectionFromBrowser, || {
                    self.idle()?;
                    let bundle = bundle_file(path)?;
                    if cmd == "drop-browser-tones" {
                        let tones = sources
                            .iter()
                            .map(|source| {
                                let (bank, slot) = browser_item(source)?;
                                bundle
                                    .tone(bank, slot.ok_or("Use BANK:TONE.")?)
                                    .map_err(|error| error.detail())
                            })
                            .collect::<Result<Vec<_>, String>>()?;
                        let slot = self.slot(target)?;
                        self.staging.drop_tones(&tones, slot, &self.library)?;
                    } else {
                        let banks = sources
                            .iter()
                            .map(|source| {
                                let (bank, slot) = browser_item(source)?;
                                if slot.is_some() {
                                    return Err("Use a bank number.".into());
                                }
                                Ok(bank)
                            })
                            .collect::<Result<Vec<_>, String>>()?;
                        self.staging.drop_banks(
                            &bundle,
                            &banks,
                            locker_bank(target)?,
                            &self.library,
                        )?;
                    }
                    Ok(Output::Text("Changes staged for Sync.\n".into()))
                });
            }
            [cmd, input, output, target, mode, sources @ ..]
                if cmd == "get-browser-tones"
                    && !sources.is_empty()
                    && matches!(mode.as_str(), "copy" | "insert") =>
            {
                return logged(trace, PodxtAction::GetDeviceSelectionToBrowser, || {
                    let mut bundle = bundle_file(input)?;
                    let (bank, slot) = browser_item(target)?;
                    let tones = sources
                        .iter()
                        .map(|slot| self.tone(self.slot(slot)?))
                        .collect::<Result<Vec<_>, _>>()?;
                    bundle
                        .drop_external_tones(
                            bank,
                            slot.ok_or("Use BANK:TONE.")?,
                            mode == "copy",
                            &tones,
                        )
                        .and_then(|()| bundle.save_copy(Path::new(output)))
                        .map_err(|error| error.detail())?;
                    Ok(Output::Text("Saved a new library file.\n".into()))
                });
            }
            [cmd, bank, output] if cmd == "get-bank" => {
                let direction = PodxtDropDirection::DeviceToFiles;
                trace.podxt_drop(direction, INPUT, Disposition::Accepted);
                let result = (|| {
                    let bank = locker_bank(bank)?;
                    let tones = Slot::all(&[bank])
                        .map(|slot| self.tone(slot))
                        .collect::<Result<Vec<_>, _>>()?;
                    crate::pod_preset::pod_bundle_from_tones(false, &[(bank.name(), tones)])
                        .and_then(|bundle| bundle.save_copy(Path::new(output)))
                        .map_err(|error| error.detail())
                })();
                trace.podxt_drop(direction, INPUT, outcome(&result));
                return result.map(|()| Output::Text("Saved a bank collection.\n".into()));
            }
            [cmd, args @ ..] if matches!(cmd.as_str(), "audition-file" | "audition-browser") => {
                return self.audition_locker_tone(cmd == "audition-browser", args, trace);
            }
            [cmd, path, playing, flags @ ..] if cmd == "replace-bundle" => {
                return self.audition_bundle(path, playing, flags, trace);
            }
            [cmd, labels @ ..] if cmd == "read" => {
                self.idle()?;
                return self
                    .read_native(ReadSlots::Direct(labels), trace, terminal)
                    .map(Output::Text);
            }
            [cmd, label, flags @ ..] if cmd == "store" => {
                let slot = self.store_target(label)?;
                return self.store(slot, flags, trace).map(Output::Text);
            }
            [cmd, scope, targets @ ..]
                if cmd == "revert"
                    && scope == "slots"
                    && targets
                        .first()
                        .is_some_and(|target| !target.starts_with("--")) =>
            {
                self.idle()?;
                return self
                    .read_native(ReadSlots::Revert(targets), trace, terminal)
                    .map(Output::Text);
            }
            [cmd, scope, targets @ ..] if cmd == "revert" => {
                self.idle()?;
                let split = targets
                    .iter()
                    .position(|arg| arg.starts_with("--"))
                    .unwrap_or(targets.len());
                let (labels, flags) = targets.split_at(split);
                let unit = consent(flags)?;
                let selected = if labels.is_empty() {
                    self.discard_scope(scope)?.map(|slot| vec![slot])
                } else {
                    return Err("Choose selected, staged or slots SLOT….".into());
                };
                let action = if selected.is_some() {
                    PodxtAction::RevertSelectedSlot
                } else {
                    PodxtAction::RevertStagedSlots
                };
                let slots = self.staging.modified_slots(|slot| {
                    selected
                        .as_ref()
                        .is_none_or(|selected| selected.contains(&slot))
                });
                if slots.is_empty() {
                    return Err("No modified slots in the requested selection.".into());
                }
                return self
                    .revert_native(&slots, action, unit, trace)
                    .map(Output::Text);
            }
            [cmd, path, flags @ ..] if cmd == "backup-device" => {
                let unit = consent(flags)?;
                self.idle()?;
                return logged(trace, PodxtAction::SaveDeviceBackup, || {
                    self.backup_native(Path::new(path), unit, trace)
                })
                .map(Output::Text);
            }
            _ => {}
        }
        let result = match args {
            [cmd] if cmd == "model-packs" => {
                logged(trace, PodxtAction::LockerSetupModelPacksLink, || {
                    Ok(format!("{}\n", crate::podxt_edit_buffer::MODEL_PACKS_URL))
                })
            }
            [cmd, path] if cmd == "load-backup" => self.load_backup(Path::new(path)),
            [cmd, labels @ ..] if cmd == "copy" && !labels.is_empty() => {
                logged(trace, PodxtAction::CopyDeviceTone, || {
                    let slot = self.first_selected_slot(labels)?;
                    self.clipboard = Some(self.tone(slot)?);
                    Ok(format!("Copied {}.\n", slot.slot_name()))
                })
            }
            [cmd, label] if cmd == "stage-editor" => {
                logged(trace, PodxtAction::StageEditorTone, || {
                    self.idle()?;
                    self.stage(self.slot(label)?, &editor()?)
                })
            }
            [cmd, labels @ ..] if cmd == "stage-clipboard" && !labels.is_empty() => {
                logged(trace, PodxtAction::StageClipboardTone, || {
                    self.idle()?;
                    let tone = self.clipboard.clone().ok_or("Copy a device tone first.")?;
                    let slot = self.first_selected_slot(labels)?;
                    self.staging
                        .stage_locker_patch_marked(slot, &tone, &self.library)?;
                    Ok(format!(
                        "{} reviewed. {} staged.\n",
                        slot.slot_name(),
                        self.staging.slots.len()
                    ))
                })
            }
            [cmd, path, flag] if cmd == "stage-bundle" && flag == "--confirm" => {
                logged(trace, PodxtAction::StageDeviceBundle, || {
                    self.idle()?;
                    let bytes = read_podxt_file(Path::new(path)).map_err(|error| error.detail())?;
                    let bundle = PodBundleLibrary::parse(bytes).map_err(|error| error.detail())?;
                    self.staging
                        .replace_staged(stage_bundle(&bundle, &self.library)?);
                    Ok(format!("{} slots staged.\n", self.staging.slots.len()))
                })
            }
            [cmd, path, slot] if cmd == "send-file" => {
                logged(trace, PodxtAction::SendDeviceSelectionFromFile, || {
                    self.idle()?;
                    self.stage(self.slot(slot)?, &file_tone(path)?)
                })
            }
            [cmd, path, source, target] if cmd == "send-browser" => {
                logged(trace, PodxtAction::SendDeviceSelectionFromBrowser, || {
                    self.idle()?;
                    let bundle = bundle_file(path)?;
                    let (bank, slot) = browser_item(source)?;
                    if let Some(slot) = slot {
                        let tone = bundle.tone(bank, slot).map_err(|error| error.detail())?;
                        self.stage(self.slot(target)?, &tone)
                    } else {
                        let target = locker_bank(target)?;
                        self.staging
                            .stage_bank(&bundle, bank, target, &self.library)?;
                        Ok("Browser bank staged.\n".into())
                    }
                })
            }
            [cmd, source, input, output, destination @ .., flag]
                if cmd == "get-browser" && flag == "--confirm" && destination.len() <= 1 =>
            {
                logged(trace, PodxtAction::GetDeviceSelectionToBrowser, || {
                    let mut bundle = bundle_file(input)?;
                    let target = destination
                        .first()
                        .map(|value| browser_item(value))
                        .transpose()?;
                    if let Ok(bank) = locker_bank(source) {
                        let source = self.staging.bundle(&self.library)?;
                        let bank = BankKind::ALL
                            .iter()
                            .position(|kind| *kind == bank)
                            .expect("known bank");
                        if target.is_some_and(|(_, slot)| slot.is_some()) {
                            return Err("Select a bank as the destination.".into());
                        }
                        bundle
                            .copy_bank_from(target.map(|(bank, _)| bank), &source, bank)
                            .map_err(|error| error.detail())?;
                    } else {
                        let (bank, index) =
                            target.ok_or("Select a tone or folder as the destination.")?;
                        let tone = self.tone(self.slot(source)?)?;
                        if let Some(index) = index {
                            bundle.copy_tone_to(bank, index, &tone)
                        } else {
                            bundle.insert_tone(
                                bank,
                                bundle.preset_count(bank).unwrap_or_default(),
                                &tone,
                            )
                        }
                        .map_err(|error| error.detail())?;
                    }
                    bundle
                        .save_copy(Path::new(output))
                        .map_err(|error| error.detail())?;
                    Ok("Saved a new library copy.\n".into())
                })
            }
            [cmd, directory, slots @ ..] if cmd == "save-selected" && !slots.is_empty() => {
                logged(trace, PodxtAction::SaveDeviceSelected, || {
                    let tones = slots
                        .iter()
                        .map(|slot| self.tone(self.slot(slot)?))
                        .collect::<Result<Vec<_>, _>>()?;
                    let paths = save_selected_podxt_tones(Path::new(directory), &tones)
                        .map_err(|error| error.detail())?;
                    Ok(format!("Saved {} tones.\n", paths.len()))
                })
            }
            [cmd, output] if cmd == "save-bundle" || cmd == "export-html" => {
                let action = if cmd == "save-bundle" {
                    PodxtAction::SaveCurrentLockerBundle
                } else {
                    PodxtAction::ExportDeviceList
                };
                logged(trace, action, || {
                    let bundle = self.staging.bundle(&self.library)?;
                    if cmd == "save-bundle" {
                        bundle.save_copy(Path::new(output))
                    } else {
                        bundle.save_html(Path::new(output))
                    }
                    .map_err(|error| error.detail())?;
                    Ok("Saved the current library.\n".into())
                })
            }
            [cmd, label, name] if cmd == "rename" => {
                logged(trace, PodxtAction::StageSlotRename, || {
                    self.idle()?;
                    let slot = self.slot(label)?;
                    if slot.kind() == BankKind::AmpSetups {
                        return Err("Amp setup names cannot be changed.".into());
                    }
                    self.staging.rename(slot, name, &self.library)?;
                    Ok(format!("{} staged.\n", self.staging.slots.len()))
                })
            }
            [cmd, target] if cmd == "queue" && matches!(target.as_str(), "selected" | "sync") => {
                let slots = if target == "selected" {
                    Some(vec![self.selected.ok_or("Select a device slot first.")?])
                } else {
                    None
                };
                self.queue(slots.as_deref(), trace)
            }
            [cmd, target, slots @ .., flag]
                if cmd == "queue"
                    && target == "slots"
                    && flag == "--confirm"
                    && !slots.is_empty() =>
            {
                let slots = slots
                    .iter()
                    .map(|slot| self.slot(slot))
                    .collect::<Result<Vec<_>, _>>()?;
                self.queue(Some(&slots), trace)
            }
            [cmd, target, confirm]
                if cmd == "discard"
                    && confirm == "--confirm"
                    && matches!(target.as_str(), "selected" | "staged") =>
            {
                let selected = target == "selected";
                let action = if selected {
                    PodxtAction::RevertSelectedSlot
                } else {
                    PodxtAction::RevertStagedSlots
                };
                logged(trace, action, || {
                    self.idle()?;
                    let slot = if selected {
                        Some(self.selected.ok_or("Select a device slot first.")?)
                    } else {
                        None
                    };
                    self.staging.revert(slot);
                    Ok(format!(
                        "{} slots still staged.\n",
                        self.staging.slots.len()
                    ))
                })
            }
            [cmd, label] if cmd == "prepare" => {
                let trace = self.step()?;
                let result = logged(&trace, PodxtAction::PrepareSyncSlot, || {
                    let slot = self.store_target(label)?;
                    if !self.matches_store_target(slot) {
                        return Err(
                            "Name the queued slot, or use batch for the whole queue.".into()
                        );
                    }
                    let prepared = self.staging.prepare_block(&self.library)?;
                    let mut summary = String::new();
                    for (slot, item) in self.staging.queue.iter().zip(&prepared) {
                        writeln!(
                            summary,
                            "Prepared {}: {:?} → {:?}.",
                            slot.slot_name(),
                            item.original_name(),
                            item.candidate_name()
                        )
                        .unwrap();
                    }
                    self.prepared = Some(prepared);
                    Ok(summary)
                });
                trace.finished(result.is_ok());
                result
            }
            [cmd] if cmd == "cancel" => {
                let trace = self.step()?;
                trace.podxt_command(PodxtAction::CancelSync, INPUT, Disposition::Cancelled);
                trace.finished(false);
                self.end(Disposition::Cancelled);
                Ok("Sync cancelled. Staged edits retained.\n".into())
            }
            _ => Err("Invalid Tone Locker command. Enter help for the command list.".into()),
        };
        result.map(Output::Text)
    }

    fn load_backup(&mut self, path: &Path) -> Result<String, String> {
        self.idle()?;
        if self.dirty() {
            return Err("Revert staged changes before replacing the library baseline.".into());
        }
        let library = load_complete_podxt_backup(path)?;
        self.library = library
            .entries
            .into_iter()
            .map(|tone| (tone.location.address(), tone.tone))
            .collect();
        self.staging.clear_retained();
        self.selected = None;
        Ok(format!(
            "Loaded {} slots from backup.\n",
            self.library.len()
        ))
    }

    fn queue(&mut self, selected: Option<&[Slot]>, trace: &Operation) -> Result<String, String> {
        let action = if selected.is_some() {
            PodxtAction::QueueSelectedSlot
        } else {
            PodxtAction::QueueSync
        };
        let batch = trace.child(crate::session_log::Endpoint::Podxt);
        let result = (|| {
            self.staging.enqueue_matching(|slot| {
                selected.is_none_or(|selected| selected.contains(&slot))
            })?;
            Ok(format!(
                "{} queued. Next: {}.\n",
                self.staging.queue.len(),
                self.staging
                    .queue
                    .front()
                    .expect("non-empty queue")
                    .slot_name()
            ))
        })();
        batch.podxt_command(
            action,
            INPUT,
            if result.is_ok() {
                Disposition::Queued
            } else {
                Disposition::Blocked
            },
        );
        if result.is_ok() {
            self.batch = Some((batch, action));
        } else {
            batch.finished(false);
        }
        result
    }

    fn step(&self) -> Result<Operation, String> {
        self.batch
            .as_ref()
            .map(|(batch, _)| batch.child(crate::session_log::Endpoint::Podxt))
            .ok_or_else(|| "Queue the staged slots first.".into())
    }

    fn read_request(&self, command: ReadSlots<'_>) -> Result<ReadRequest, String> {
        let (args, revert) = match command {
            ReadSlots::Direct(args) => (args, None),
            ReadSlots::Revert(args) => (args, Some(PodxtAction::RevertSelectedSlot)),
        };
        let split = args
            .iter()
            .position(|arg| arg.starts_with("--"))
            .unwrap_or(args.len());
        let (labels, flags) = args.split_at(split);
        let flags: Vec<_> = flags.iter().map(std::ffi::OsString::from).collect();
        let (flags, startup) =
            startup_backup::extract_choice(&flags).map_err(|error| error.detail)?;
        let flags: Vec<_> = flags
            .into_iter()
            .map(|flag| flag.into_string().expect("session arguments are UTF-8"))
            .collect();
        let unit = consent(&flags)?.map(str::to_owned);
        if revert.is_none() && self.stopped {
            return Err(STOPPED.into());
        }
        let mut slots = Vec::new();
        for label in labels {
            let slot = self.slot(label)?;
            if revert.is_none() && slots.contains(&slot) {
                return Err(format!("Duplicate slot {}.", slot.slot_name()));
            }
            slots.push(slot);
        }
        if revert.is_some() {
            slots = self.staging.modified_slots(|slot| slots.contains(&slot));
            if slots.is_empty() {
                return Err("No modified slots in the requested selection.".into());
            }
        }
        if slots.is_empty() {
            return Err(CONSENT.into());
        }
        Ok(ReadRequest {
            slots,
            revert,
            unit,
            startup,
        })
    }

    fn discard_scope(&self, scope: &str) -> Result<Option<Slot>, String> {
        match scope {
            "selected" => self
                .selected
                .map(Some)
                .ok_or_else(|| "Select a device slot first.".into()),
            "staged" => Ok(None),
            _ => Err("Choose selected or staged.".into()),
        }
    }

    fn store_target(&self, label: &str) -> Result<Option<Slot>, String> {
        if label == "batch" {
            Ok(None)
        } else {
            self.slot(label).map(Some)
        }
    }

    fn matches_store_target(&self, slot: Option<Slot>) -> bool {
        match slot {
            Some(slot) => {
                self.staging.queue.len() == 1 && self.staging.queue.front() == Some(&slot)
            }
            None => !self.staging.queue.is_empty(),
        }
    }

    fn store(
        &mut self,
        slot: Option<Slot>,
        flags: &[String],
        trace: &Operation,
    ) -> Result<String, String> {
        let result: Result<_, String> = (|| {
            let (unit, current) = device_options(flags, true)?;
            let current = current.map(|label| self.slot(label)).transpose()?;
            if self.stopped {
                return Err(STOPPED.into());
            }
            if !podxt_replacement_store_approved() {
                return Err(PODXT_STORE_APPROVAL_REQUIRED.into());
            }
            Ok((unit, current))
        })();
        let step = self.step();
        let store_trace = step.as_ref().unwrap_or(trace);
        let result = match result {
            Ok((unit, current)) => self.store_native(slot, current, unit, store_trace),
            Err(reason) => {
                store_trace.podxt_command(PodxtAction::StoreSyncSlot, INPUT, Disposition::Blocked);
                Err(reason)
            }
        };
        if step.is_ok() {
            store_trace.finished(result.is_ok());
        }
        result
    }

    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    fn read_native(
        &mut self,
        command: ReadSlots<'_>,
        _: &Operation,
        _: DownloadTerminal<'_, '_>,
    ) -> Result<String, String> {
        let ReadRequest {
            slots,
            revert,
            unit,
            startup,
        } = self.read_request(command)?;
        let _ = (slots, revert, unit, startup);
        Err("Tone Locker device reads require a supported USB build.".into())
    }

    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    fn store_native(
        &mut self,
        _: Option<Slot>,
        _: Option<Slot>,
        _: Option<&str>,
        _: &Operation,
    ) -> Result<String, String> {
        Err("Tone Locker device stores require a supported USB build.".into())
    }
    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    fn revert_native(
        &mut self,
        _: &[Slot],
        _: PodxtAction,
        _: Option<&str>,
        _: &Operation,
    ) -> Result<String, String> {
        Err("Tone Locker device reads require a supported USB build.".into())
    }

    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    fn backup_native(
        &mut self,
        _: &Path,
        _: Option<&str>,
        _: &Operation,
    ) -> Result<String, String> {
        Err("Tone Locker device reads require a supported USB build.".into())
    }
}

pub(in crate::cli_device) enum ReadSlots<'a> {
    Direct(&'a [String]),
    Revert(&'a [String]),
}

struct ReadRequest {
    slots: Vec<Slot>,
    revert: Option<PodxtAction>,
    unit: Option<String>,
    startup: Option<startup_backup::Choice>,
}

fn consent(flags: &[String]) -> Result<Option<&str>, String> {
    device_options(flags, false).map(|(unit, _)| unit)
}

fn device_options(
    flags: &[String],
    allow_current: bool,
) -> Result<(Option<&str>, Option<&str>), String> {
    let mut yes = false;
    let mut confirm = false;
    let mut unit = None;
    let mut current = None;
    let mut flags = flags.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        match flag {
            "--yes" if !yes => yes = true,
            "--confirm" if !confirm => confirm = true,
            "--unit" if unit.is_none() => {
                unit = Some(
                    flags
                        .next()
                        .filter(|id| !id.is_empty() && !id.starts_with("--"))
                        .ok_or("Supply --unit ID.")?,
                );
            }
            "--current" if allow_current && current.is_none() => {
                current = Some(
                    flags
                        .next()
                        .filter(|slot| !slot.starts_with("--"))
                        .ok_or("Supply --current TONE-SLOT.")?,
                );
            }
            _ => return Err(format!("Unexpected device argument {flag:?}.")),
        }
    }
    if yes && confirm {
        Ok((unit, current))
    } else {
        Err(CONSENT.into())
    }
}

fn locker_bank(label: &str) -> Result<BankKind, String> {
    BankKind::ALL
        .into_iter()
        .find(|bank| bank.slug() == label)
        .ok_or_else(|| "Use tones, amp-setups or fx-setups.".into())
}

fn browser_item(label: &str) -> Result<(usize, Option<usize>), String> {
    let position = |value: &str| {
        value
            .parse::<usize>()
            .ok()
            .and_then(|value| value.checked_sub(1))
            .ok_or_else(|| "Use one-based BANK or BANK:TONE.".to_owned())
    };
    if let Some((bank, slot)) = label.split_once(':') {
        Ok((position(bank)?, Some(position(slot)?)))
    } else {
        Ok((position(label)?, None))
    }
}

fn bundle_file(path: &str) -> Result<PodBundleLibrary, String> {
    read_podxt_file(Path::new(path))
        .and_then(PodBundleLibrary::parse)
        .map_err(|error| error.detail())
}

fn file_tone(path: &str) -> Result<PodTone, String> {
    read_podxt_file(Path::new(path))
        .and_then(PodTone::parse)
        .map_err(|error| error.detail())
}

fn changed(changed: bool) -> Disposition {
    if changed {
        Disposition::Applied
    } else {
        Disposition::NoOp
    }
}

fn outcome<T>(result: &Result<T, String>) -> Disposition {
    if result.is_ok() {
        Disposition::Applied
    } else {
        Disposition::Failed
    }
}

fn logged<T>(
    trace: &Operation,
    action: PodxtAction,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    trace.podxt_command(action, INPUT, Disposition::Accepted);
    let result = run();
    trace.podxt_command(action, INPUT, outcome(&result));
    result
}
