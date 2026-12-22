use crate::common;

use common::workbench_command;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use variax_workbench::{
    document::EditorDocument,
    edit::TUNING,
    pod_preset::{PodBundleLibrary, PodMetadata, PodTone},
    preset::{PresetFile, PresetText},
    session_log::{DEFAULT_LEVEL, Severity},
    variax_tuning::PITCH,
};

const MODEL: &[u8] = include_bytes!("../fixtures/synthetic-host-preset.vwm");
const COLLECTION: &[u8] = include_bytes!("../fixtures/synthetic-collection.l6c");

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("original model.vwm"), MODEL).unwrap();
        fs::write(dir.path().join("library.l6c"), COLLECTION).unwrap();
        fs::create_dir(dir.path().join("recovery")).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn command(&self) -> Command {
        let mut command = workbench_command!("variax-workbench", self.path("app-data"));
        command
            .arg("session")
            .current_dir(self.dir.path())
            .env("TMPDIR", self.path("recovery"))
            .env("TMP", self.path("recovery"))
            .env("TEMP", self.path("recovery"));
        command
    }

    fn script(&self, commands: &str) -> Output {
        fs::write(self.path("current session.txt"), commands).unwrap();
        self.command().arg("current session.txt").output().unwrap()
    }

    fn stdin(&self, commands: &str) -> Output {
        let mut child = self
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(commands.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

fn model(path: &Path) -> PresetFile {
    PresetFile::parse(fs::read(path).unwrap()).unwrap()
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failure(output: &Output) -> String {
    assert!(matches!(output.status.code(), Some(1 | 4)), "{output:?}");
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn podxt_session_tracks_attached_and_detached_browsers_by_source() {
    let fixture = Fixture::new();
    for name in ["first.l6c", "second.l6c"] {
        variax_workbench::pod_preset::new_empty_podxt_collection()
            .unwrap()
            .save_copy(&fixture.path(name))
            .unwrap();
    }
    let output = success(fixture.script(
        "new podxt tone editor.l6t\n\
         podxt library-browser open first.l6c\n\
         podxt library-browser open second.l6c\n\
         podxt library-browser open ./second.l6c\n\
         podxt library-browser detach 1\n\
         podxt library-browser close 2\n\
         podxt library-browser list\n\
         quit\n",
    ));
    assert!(output.contains("Library browser 1 opened attached."));
    assert!(output.contains("Library browser 2 opened detached."));
    assert!(output.contains("Library browser 2 is already open."));
    assert!(output.contains("Library browser 1 is detached."));
    assert!(output.contains("Library browser 2 closed."));
    assert!(output.contains("1  detached") && !output.contains("2  detached"));
}

#[test]
fn podxt_session_saves_the_initialized_drive_without_dirtying_the_source() {
    let fixture = Fixture::new();
    let mut bytes = PodTone::new_podxt_tone("Empty patch").unwrap().into_bytes();
    let patch = bytes.windows(4).position(|part| part == b"PATC").unwrap();
    let length = u32::from_be_bytes(bytes[patch - 4..patch].try_into().unwrap()) as usize;
    let removed = length - 4;
    bytes.drain(patch + 4..patch + length);
    bytes[patch - 4..patch].copy_from_slice(&4_u32.to_be_bytes());
    let root = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    bytes[4..8].copy_from_slice(&(root - removed as u32).to_be_bytes());
    fs::write(fixture.path("empty.l6t"), &bytes).unwrap();
    success(
        fixture.script("open podxt empty.l6t\npodxt controls\nsave-as initialized.l6t\nquit\n"),
    );
    assert_eq!(fs::read(fixture.path("empty.l6t")).unwrap(), bytes);
    let saved = PodTone::parse(fs::read(fixture.path("initialized.l6t")).unwrap()).unwrap();
    for slot in [
        0x0001_0000,
        0x0003_0001,
        0x0003_0003,
        0x0005_0000,
        0x0002_0000,
        0x0003_0004,
        0x0002_0001,
        0x0002_0002,
        0x0002_0003,
        0x0002_0004,
        0x0002_0005,
        0x0002_0006,
    ] {
        assert!(
            saved.models().iter().any(|model| model.slot == slot),
            "missing initialized model {slot:x}"
        );
    }
    for key in ["DRIVE", "BASS", "MID", "TREBLE", "PRESENCE", "CHANVOL"] {
        let control = saved.editor_control(key, 0).unwrap();
        assert_eq!(control.bits, Some(0), "{key}");
        assert!(!control.source_initialized, "{key} was not persisted");
    }
}

#[test]
fn podxt_session_reverts_the_selected_tone_and_the_locker_browser() {
    let fixture = Fixture::new();
    let original = PodTone::new_podxt_tone("Opened tone").unwrap();
    let bundle = variax_workbench::pod_preset::pod_bundle_from_tones(
        false,
        &[("Set", vec![original.clone()])],
    )
    .unwrap();
    bundle.save_copy(&fixture.path("locker.l6c")).unwrap();
    let output = success(fixture.script(
        "open podxt locker.l6c\n\
         podxt edit --name 'Temporary one'\n\
         podxt edit --name 'Temporary two'\n\
         undo\n\
         redo\n\
         revert-to-original\n\
         save-as restored.l6c\n\
         podxt library-browser open locker.l6c\n\
         podxt library-browser rename-tone 1 1:1 'Browser edit'\n\
         podxt library-browser history 1 undo\n\
         podxt library-browser history 1 redo\n\
         podxt library-browser save-copy 1 browser-edit.l6c\n\
         podxt library-browser history 1 revert-to-original\n\
         podxt library-browser save-copy 1 browser-restored.l6c\n\
         podxt library-browser close 1\n\
         quit\n",
    ));
    assert!(output.contains("Reverted to original."));
    assert_eq!(
        pod_bank(&fixture.path("restored.l6c")).tone(0, 0).unwrap(),
        original
    );
    assert_eq!(
        pod_bank(&fixture.path("browser-edit.l6c"))
            .tone(0, 0)
            .unwrap()
            .name(),
        "Browser edit"
    );
    assert_eq!(
        pod_bank(&fixture.path("browser-restored.l6c"))
            .tone(0, 0)
            .unwrap(),
        original
    );
}

#[test]
fn variax_session_restores_the_opened_file_and_keeps_history_after_live_cancel() {
    let fixture = Fixture::new();
    let output = success(fixture.script(
        "open variax 'original model.vwm'\n\
         variax edit --name 'First edit'\n\
         variax edit --name 'Second edit'\n\
         undo --live --cancel\n\
         undo\n\
         save-as first.vwm\n\
         redo\n\
         save-as second.vwm\n\
         revert-to-original\n\
         save-as restored.vwm\n\
         quit\n",
    ));
    assert!(output.contains("History restore cancelled."));
    assert!(output.contains("Reverted to original."));
    assert_eq!(model(&fixture.path("first.vwm")).name(), "First edit");
    assert_eq!(model(&fixture.path("second.vwm")).name(), "Second edit");
    assert_eq!(fs::read(fixture.path("restored.vwm")).unwrap(), MODEL);
}

#[test]
fn session_help_and_inventory_cover_close_and_family_actions() {
    let fixture = Fixture::new();
    let help = success(fixture.command().arg("--help").output().unwrap());
    for command in [
        "session [SCRIPT]",
        "open-downloaded-group FAMILY CAPTURE [FAMILY CAPTURE ...]",
        "close [--cancel",
        "quit  [--cancel",
        "variax paste BUFFER --confirm",
        "variax live-edit [--unit ID] --yes --confirm",
        "variax live-edit --cancel",
        "variax open FILE [OPEN OPTIONS] --audition --yes --confirm [--unit ID]",
        "podxt swap-settings [--confirm]",
        "podxt locker-open INDEX",
        "podxt locker-preview-drop",
        "variax return-library",
        "variax open-backup BACKUP",
    ] {
        assert!(help.contains(command), "Missing {command} in {help}");
    }
    let coverage = success(
        workbench_command!("variax-workbench", fixture.path("app-data"))
            .arg("coverage")
            .output()
            .unwrap(),
    );
    assert!(coverage.contains(
        "| `ShellAction::OpenConnectedEditors · completed captures via open-downloaded-group` | Implemented · `session` |"
    ));
    assert!(coverage.contains("| `ShellAction::OpenConnectedEditors` | Pending · [#316]"));
    for row in [
        "UiAction::ShellCloseTab",
        "ShellAction::Quit",
        "ShellAction::EditorEditMenu",
        "ShellAction::RevertToOriginal",
        "ShellAction::CloseTab",
        "ShellAction::CancelClose",
        "ShellAction::CloseAffectedTab",
        "ShellAction::DiscardClose",
        "ShellAction::SaveClose",
        "VariaxCommand::Undo",
        "VariaxCommand::Redo",
        "VariaxCommand::RevertToOriginal",
        "VariaxCommand::LiveEditUpdate",
        "EditorAction::LiveSubmit",
        "EditorAction::LiveDispatch",
        "VariaxTransfer::Copy",
        "VariaxTransfer::Paste",
        "VariaxTransfer::Swap",
        "VariaxTransferBuffer::BankClipboard",
        "VariaxTransferBuffer::ModelSwap",
        "PodxtAction::FileActions",
        "PodxtAction::RevertFileEdits",
        "PodxtAction::ConfirmFileRevert",
        "PodxtAction::CancelFileRevert",
        "PodxtAction::CaptureSwapBuffer",
        "PodxtAction::SwapToneSettings",
        "PodxtAction::UndoFileEdit",
        "PodxtAction::RedoFileEdit",
        "PodxtAction::SaveCopyAndOpen",
        "PodxtAction::DiscardAndOpen",
        "PodxtAction::CancelOpen",
        "PodxtAction::KeepEditingOnClose",
        "PodxtAction::SaveToneAndClose",
        "PodxtAction::DiscardToneOnClose",
        "PodxtAction::SaveBankAndClose",
        "PodxtAction::DiscardBankOnClose",
        "PodxtAction::ManageEntry",
        "PodxtAction::OpenToneLocker",
        "PodxtAction::CloseToneLocker",
        "PodxtAction::EditPlayingCopy",
        "PodxtAction::ExportDeviceList",
        "PodxtDropDirection::DeviceToFiles",
        "PodxtDropDirection::DeviceToDevice",
        "PodxtDropDirection::FileToDevice",
        "VariaxCommand::ReturnToLibrary",
        "VariaxDecision::KeepDocument",
        "VariaxDecision::ReplaceDocument",
        "VariaxDecision::Retry",
    ] {
        assert!(
            coverage.contains(&format!("| `{row}` | Implemented · `session` |")),
            "Missing row {row}"
        );
    }
    for row in ["OpenModelMenu", "OpenLibraryMenu", "OpenSlotMenu"] {
        assert!(coverage.contains(&format!("VariaxCommand::{row}` | Exempt · [#366]")));
    }
    assert!(coverage.contains("VariaxDecision::Acknowledge` | Exempt · [#366]"));
    assert!(coverage.contains("PODxt control/vol-pedal (offline file) | Implemented"));
    assert!(coverage.contains("PODxt control/mod-p5 (offline file) | Pending · [#369]"));
    assert!(coverage.contains("PODxt control/delay-p5 (offline file) | Pending · [#369]"));
    assert!(coverage.contains("`variax/ApplyFamilyMath` · Variax 600 | Implemented"));
    assert!(coverage.contains("`hd500x/TransformOfflineRecord` · POD HD500X | Implemented"));
}

#[test]
fn unconfirmed_or_cancelled_live_edit_leaves_the_draft_pending() {
    let fixture = Fixture::new();
    let output = fixture.script(
        r#"
open variax "original model.vwm"
variax edit --name "Studio Draft"
variax live-edit --yes
variax live-edit --confirm
variax live-edit --cancel
close
close --discard --confirm
quit
"#,
    );
    let errors = failure(&output);
    assert_eq!(errors.matches("Supply --yes").count(), 2, "{errors}");
    assert!(errors.contains("Variax model: Studio Draft"), "{errors}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Variax live edit cancelled."));
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
}

#[test]
fn script_edits_multiple_tabs_undoes_and_redoes_paste_and_saves() {
    let fixture = Fixture::new();
    let output = success(fixture.script(
        r#"
# This file uses shell-style quoting, with no expansion or shell execution.
open variax library.l6c
variax edit --slot 1 0 --name 'Studio Draft'
variax edit --slot 1 0 --tuning-preset 'Drop D'
variax edit --slot 1 0 --tuning on
variax copy model
open variax "original model.vwm"
variax edit --author 'Offline Author'
tab 1
variax select 2 1
variax paste model --confirm
undo
variax extract 2 1 undone.vwm
redo
variax extract 2 1 redone.vwm
close --save-as 'edited copy.l6c'
save --confirm
quit
"#,
    ));
    for status in [
        "Undo applied.",
        "Redo applied.",
        "Closed tab 1.",
        "Session closed.",
    ] {
        assert!(output.contains(status), "{output}");
    }
    let mut original = EditorDocument::open(&fixture.path("library.l6c")).unwrap();
    original.select(2, 1).unwrap();
    assert_eq!(
        model(&fixture.path("undone.vwm")).as_bytes(),
        original.preset().as_bytes()
    );
    let mut edited = EditorDocument::open(&fixture.path("edited copy.l6c")).unwrap();
    edited.select(2, 1).unwrap();
    let pasted = model(&fixture.path("redone.vwm"));
    assert_eq!(edited.preset().as_bytes(), pasted.as_bytes());
    assert_eq!(pasted.name(), "Studio Draft");
    assert!(pasted.model(TUNING).unwrap().enabled);
    assert_eq!(pasted.parameter(TUNING, PITCH).unwrap().bits as i32, -2);
    edited.select(1, 0).unwrap();
    assert_eq!(edited.preset().as_bytes(), pasted.as_bytes());
    assert_eq!(fs::read(fixture.path("library.l6c")).unwrap(), COLLECTION);
    assert_eq!(
        model(&fixture.path("original model.vwm"))
            .metadata(PresetText::Author)
            .unwrap(),
        "Offline Author"
    );
}

#[test]
fn close_and_quit_refuse_dirty_tabs_until_explicit_confirmation() {
    let fixture = Fixture::new();
    let output = fixture.stdin(
        r#"
open variax "original model.vwm"
variax edit --name 'Private Draft'
close
close --cancel
open variax library.l6c
variax edit --bank-name 1 'Private Bank'
quit
quit --cancel
quit --discard
tab
quit --discard --confirm
"#,
    );
    let errors = failure(&output);
    assert!(errors.contains("Line 4: Unsaved changes"), "{errors}");
    assert!(errors.contains("Line 8: Unsaved changes"), "{errors}");
    assert!(
        errors.contains("Tab 1: \"Variax model: Private Draft\""),
        "{errors}"
    );
    assert!(
        errors.contains("Tab 2: \"Bank 2 name: Private Bank\""),
        "{errors}"
    );
    assert!(
        errors.contains("Line 10: Use --cancel, --discard --confirm"),
        "{errors}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    for status in [
        "Close cancelled.",
        "Quit cancelled.",
        " * 1 variax",
        ">* 2 variax",
        "Session closed.",
    ] {
        assert!(stdout.contains(status), "{stdout}");
    }
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
    assert_eq!(fs::read(fixture.path("library.l6c")).unwrap(), COLLECTION);
    assert_eq!(fixture.path("recovery").read_dir().unwrap().count(), 0);

    let log_dir = fixture.path("app-data/test-home/Documents/Rig Check/log");
    let entries: Vec<_> = log_dir.read_dir().unwrap().map(Result::unwrap).collect();
    let log = entries
        .iter()
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .unwrap();
    let text = fs::read_to_string(log.path()).unwrap();
    for private in [
        "original model.vwm",
        "library.l6c",
        "Private Draft",
        "Private Bank",
        "--confirm",
    ] {
        assert!(!text.contains(private), "{text}");
    }
    assert!(text.contains("\"success\":false"), "{text}");
    if DEFAULT_LEVEL == Severity::Trace {
        for field in [
            "\"input\":\"cli\"",
            "\"id\":\"close_tab\"",
            "\"id\":\"close_affected_tab\"",
            "\"id\":\"discard_close\"",
            "\"id\":\"cancel_close\"",
            "\"disposition\":\"blocked\"",
            "\"endpoint\":\"variax\"",
            "\"parent_operation\":",
        ] {
            assert!(text.contains(field), "Missing {field} in {text}");
        }
    }
}

#[test]
fn dirty_eof_recovers_only_unsaved_tabs_without_modifying_sources() {
    let fixture = Fixture::new();
    let output = fixture.stdin(
        "open variax 'original model.vwm'\nvariax edit --name 'EOF Draft'\nopen variax library.l6c\nquit --cancel\n",
    );
    let errors = failure(&output);
    for expected in [
        "End of input.",
        "Tab 1: \"Variax model: EOF Draft\"",
        "Recovered tab 1 to ",
    ] {
        assert!(errors.contains(expected), "{errors}");
    }
    assert!(!errors.contains("Recovered tab 2"), "{errors}");
    let recovery_dir = fixture
        .path("recovery")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let recovered = recovery_dir.join("tab-1.vwm");
    assert_eq!(model(&recovered).name(), "EOF Draft");
    assert_eq!(recovery_dir.read_dir().unwrap().count(), 1);
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
    assert_eq!(fs::read(fixture.path("library.l6c")).unwrap(), COLLECTION);
}

#[test]
fn failed_close_save_keeps_tabs_and_save_as_adopts_the_new_source() {
    let fixture = Fixture::new();
    let output = fixture.script(
        r#"
open variax 'original model.vwm'
open variax 'original model.vwm'
tab 1
variax edit --name First
tab 2
variax edit --name Second
quit --save --confirm
tab
close --save --confirm
close --save-as 'original model.vwm'
save-as second
variax edit --notes 'Save As adopted'
quit --save --confirm
"#,
    );
    let errors = failure(&output);
    assert!(errors.contains("The original changed on disk"), "{errors}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    for status in ["   1 variax", ">* 2 variax", "Session closed."] {
        assert!(stdout.contains(status), "{stdout}");
    }
    assert_eq!(model(&fixture.path("original model.vwm")).name(), "First");
    let second = model(&fixture.path("second.vwm"));
    assert_eq!(second.name(), "Second");
    assert_eq!(
        second.metadata(PresetText::Notes).unwrap(),
        "Save As adopted"
    );
    assert_eq!(fixture.path("recovery").read_dir().unwrap().count(), 0);
}

#[test]
fn new_slot_transfers_and_clean_eof_follow_the_document_contract() {
    let fixture = Fixture::new();
    let output = success(fixture.stdin(
        r#"
new variax bank new.vwb --author 'New Author'
variax edit --slot 0 0 --name Template
variax copy model-swap
variax select 0 1
variax swap model-swap --confirm
variax extract 0 1 swapped.vwm
variax replace 0 1 'original model.vwm' --confirm
variax select 0 0
variax copy bank
variax select 1 0
variax paste bank --confirm
close --save --confirm
"#,
    ));
    assert!(output.contains("Closed tab 1."), "{output}");
    let swapped = model(&fixture.path("swapped.vwm"));
    assert_eq!(swapped.name(), "Template");
    assert_eq!(swapped.metadata(PresetText::Author).unwrap(), "New Author");
    let document = EditorDocument::open(&fixture.path("new.vwb")).unwrap();
    let banks = document.banks().unwrap();
    assert_eq!(banks[0].presets()[0].name(), "Template");
    assert_eq!(banks[0].presets()[1].as_bytes(), MODEL);
    for (source, destination) in banks[0].presets().iter().zip(banks[1].presets()) {
        assert_eq!(source.as_bytes(), destination.as_bytes());
    }
}

fn pod_tone(path: &Path) -> PodTone {
    PodTone::parse(fs::read(path).unwrap()).unwrap()
}

fn pod_bank(path: &Path) -> PodBundleLibrary {
    PodBundleLibrary::parse(fs::read(path).unwrap()).unwrap()
}

fn tempo(tone: &PodTone) -> f64 {
    let control = tone.editor_control("TEMPO", 0).unwrap();
    control.displayed(control.bits.unwrap()).unwrap()
}

#[test]
fn podxt_collection_keeps_per_tone_history_and_swaps_only_settings() {
    let fixture = Fixture::new();
    let output = success(fixture.script(
        r#"
new podxt collection 'original set.l6c'
podxt entry
podxt duplicate
podxt select 1:1
podxt edit --name First
podxt edit --set TEMPO 132
podxt swap-settings
podxt select 1:2
undo
podxt edit --name Second
podxt edit --metadata author 'Second author'
podxt edit --set TEMPO 143
podxt swap-settings --confirm
save-as exchanged.l6c
undo
save-as undone.l6c
redo
save-as redone.l6c
podxt select 1:1
podxt swap-settings --confirm
undo
podxt select 1:2
podxt block amp
podxt controls
close --save-as final.l6c
quit
"#,
    ));
    for status in [
        "Entry actions:",
        "Nothing to undo.",
        "Undo applied.",
        "Redo applied.",
        "AMP_MODEL\tamp",
        "Closed tab 1.",
    ] {
        assert!(output.contains(status), "{output}");
    }
    assert!(!output.contains("TEMPO\t"), "{output}");
    let original = pod_bank(&fixture.path("original set.l6c"));
    assert_eq!(original.entry_count(), 1);
    assert_eq!(original.tone(0, 0).unwrap().name(), "New Tone");
    let undone = pod_bank(&fixture.path("undone.l6c"));
    assert_eq!(tempo(&undone.tone(0, 1).unwrap()), 143.0);
    for file in ["exchanged.l6c", "redone.l6c", "final.l6c"] {
        let bundle = pod_bank(&fixture.path(file));
        let first = bundle.tone(0, 0).unwrap();
        let second = bundle.tone(0, 1).unwrap();
        assert_eq!(first.name(), "First");
        assert_eq!(second.name(), "Second");
        assert_eq!(
            second.metadata(PodMetadata::Author).unwrap().as_deref(),
            Some("Second author")
        );
        assert_eq!(tempo(&first), 132.0);
        assert_eq!(tempo(&second), 132.0);
    }
}

#[test]
fn podxt_fixed_bank_navigation_refuses_close_and_reverts_to_saved_copy() {
    let fixture = Fixture::new();
    let output = fixture.stdin(
        r#"new podxt bank original.l6b
podxt edit --entry 1:2 --name 'Bank draft'
podxt select 2:1
undo
podxt select 1:2
close
close --cancel
save --confirm
save-as baseline.l6b
podxt edit --name 'Discard this'
podxt revert --cancel
podxt revert --confirm
undo
podxt edit --name 'Quit copy'
quit --save-as final.l6b
"#,
    );
    let errors = failure(&output);
    assert!(
        errors.contains("Tab 1: \"Offline PODxt bank edits\""),
        "{errors}"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    for status in [
        "Close cancelled.",
        "Revert cancelled.",
        "Reverted PODxt file edits.",
        "Session closed.",
    ] {
        assert!(stdout.contains(status), "{stdout}");
    }
    assert_eq!(stdout.matches("Nothing to undo.").count(), 2, "{stdout}");
    let original = pod_bank(&fixture.path("original.l6b"));
    let baseline = pod_bank(&fixture.path("baseline.l6b"));
    let final_copy = pod_bank(&fixture.path("final.l6b"));
    assert_eq!(original.tone(0, 1).unwrap().name(), "Bank draft");
    assert_eq!(baseline.tone(0, 1).unwrap().name(), "Bank draft");
    assert_eq!(final_copy.tone(0, 1).unwrap().name(), "Quit copy");
    assert_eq!(original.tone(1, 0).unwrap(), final_copy.tone(1, 0).unwrap());
}

#[test]
fn podxt_pro_fx_loop_has_an_offline_cli_choice_and_typed_log() {
    use line6_devices::family::podxt::profile::SharcProduct;

    let mut bytes = PodTone::new_podxt_tone("Loop fixture")
        .unwrap()
        .into_bytes();
    let target = bytes.windows(4).position(|bytes| bytes == b"PINF").unwrap() + 12;
    for product in [
        SharcProduct::Podxt,
        SharcProduct::PodxtPro,
        SharcProduct::PodxtLive,
    ] {
        let fixture = Fixture::new();
        bytes[target..target + 4].copy_from_slice(&product.file_id().to_be_bytes());
        fs::write(fixture.path("source.l6t"), &bytes).unwrap();
        let output = fixture.script(
            "open podxt source.l6t\npodxt controls\npodxt edit --choice FXLOOP_ENABLE 1\nquit --discard --confirm\n",
        );
        let pro = product == SharcProduct::PodxtPro;
        let read_dispositions = || {
            let mut dispositions = Vec::new();
            let dir = fixture.path("app-data/test-home/Documents/Rig Check/log");
            for entry in dir.read_dir().unwrap().map(Result::unwrap) {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "jsonl") {
                    for line in fs::read_to_string(path).unwrap().lines() {
                        let event: serde_json::Value = serde_json::from_str(line).unwrap();
                        if event["podxt_file_control"] == "fx_loop_enable" {
                            dispositions.push(event["disposition"].as_str().unwrap().to_owned());
                        }
                    }
                }
            }
            dispositions
        };
        let mut first_session_dispositions = Vec::new();
        if pro {
            let text = success(output);
            assert!(text.contains("FXLOOP_ENABLE"));
            assert!(text.contains("Edited PODxt tone."));
            if DEFAULT_LEVEL == Severity::Trace {
                first_session_dispositions = read_dispositions();
            }
        } else {
            let errors = failure(&output);
            assert!(
                errors.contains("Control FXLOOP_ENABLE is unavailable"),
                "{errors}"
            );
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(!text.contains("FXLOOP_ENABLE"), "{text}");
        }

        let edit = |input: &str, output: &str, value: &str| {
            workbench_command!("variax-workbench", fixture.path("app-data"))
                .args([
                    "podxt",
                    "edit",
                    input,
                    output,
                    "--choice",
                    "FXLOOP_ENABLE",
                    value,
                ])
                .current_dir(fixture.dir.path())
                .output()
                .unwrap()
        };
        let output = edit("source.l6t", "enabled.l6t", "1");
        if pro {
            success(output);
            let on = pod_tone(&fixture.path("enabled.l6t"));
            assert_eq!(on.device_id(), SharcProduct::PodxtPro.file_id());
            assert_eq!(on.table_tone_field("FXLOOP_ENABLE"), Some(vec![(139, 127)]));
            success(edit("enabled.l6t", "disabled.l6t", "0"));
            let off = pod_tone(&fixture.path("disabled.l6t"));
            assert_eq!(off.table_tone_field("FXLOOP_ENABLE"), Some(vec![(139, 0)]));
        } else {
            let errors = failure(&output);
            assert!(
                errors.contains("Control FXLOOP_ENABLE is unavailable"),
                "{errors}"
            );
            assert!(!fixture.path("enabled.l6t").exists());
        }
        assert_eq!(fs::read(fixture.path("source.l6t")).unwrap(), bytes);

        if DEFAULT_LEVEL == Severity::Trace {
            let mut dispositions = first_session_dispositions;
            dispositions.extend(read_dispositions());
            let expected = if pro {
                &["applied"; 3][..]
            } else {
                &["blocked"; 2][..]
            };
            assert_eq!(dispositions, expected, "{product:?}");
        }
    }
}

#[test]
fn podxt_file_session_linked_panel_requires_the_live_tone_target() {
    use line6_devices::family::podxt::profile::SharcProduct;

    let mut bytes = PodTone::new_podxt_tone("Panel fixture")
        .unwrap()
        .into_bytes();
    let target = bytes.windows(4).position(|bytes| bytes == b"PINF").unwrap() + 12;
    for product in [
        SharcProduct::Podxt,
        SharcProduct::PodxtPro,
        SharcProduct::PodxtLive,
    ] {
        let fixture = Fixture::new();
        bytes[target..target + 4].copy_from_slice(&product.file_id().to_be_bytes());
        fs::write(fixture.path("panel.l6t"), &bytes).unwrap();
        let output = fixture.script(
            "open podxt panel.l6t\npodxt variax-panel electric\npodxt variax-panel electric\nquit\n",
        );

        let live = product == SharcProduct::PodxtLive;
        let expected_dispositions = if live {
            let text = success(output);
            assert_eq!(text.matches("Variax 300/500/700").count(), 2, "{text}");
            assert!(text.contains("VARIAX_FAMILY_0_MODEL:"), "{text}");
            ["applied", "no_op"]
        } else {
            let errors = failure(&output);
            assert_eq!(
                errors
                    .matches("Linked Variax panels require a PODxt Live tone.")
                    .count(),
                2
            );
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(!text.contains("Variax 300/500/700"), "{text}");
            ["blocked", "blocked"]
        };

        if DEFAULT_LEVEL == Severity::Trace {
            let path = fixture
                .path("app-data/test-home/Documents/Rig Check/log")
                .read_dir()
                .unwrap()
                .map(Result::unwrap)
                .map(|entry| entry.path())
                .find(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .unwrap();
            let log = fs::read_to_string(path).unwrap();
            let selections: Vec<_> = log
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .filter(|event| event["podxt_action"] == "select_linked_variax_panel")
                .collect();
            let dispositions: Vec<_> = selections
                .iter()
                .map(|event| event["disposition"].as_str().unwrap())
                .collect();
            assert_eq!(dispositions, expected_dispositions, "{product:?}");
        }
    }
}

#[test]
fn podxt_replace_and_close_require_decisions_and_keep_drafts_on_failed_save() {
    let fixture = Fixture::new();
    let output = fixture.script(
        r#"new podxt tone replacement.l6t Replacement
new podxt tone original.l6t Original
podxt edit --name 'Private POD draft'
podxt open replacement.l6t
podxt open missing.l6t --cancel
podxt open missing.l6t --discard --confirm
podxt locker .
podxt locker-open 3 --save-as original.l6t
podxt inspect selected
podxt locker-open 3 --save-as preserved.l6t
undo
podxt inspect selected
podxt locker-close
podxt edit --name 'Discarded text'
podxt open original.l6t --discard --confirm
podxt edit --name 'Close discard'
close --discard
close --discard --confirm
quit
"#,
    );
    let errors = failure(&output);
    for expected in [
        "Opening another file requires",
        "Tone 1: Private POD draft",
        "missing.l6t:",
        "original.l6t",
        "Use --cancel, --discard --confirm",
    ] {
        assert!(errors.contains(expected), "{errors}");
    }
    let stdout = String::from_utf8(output.stdout).unwrap();
    for status in [
        "Open cancelled.",
        "name\t\"Private POD draft\"",
        "Nothing to undo.",
        "name\t\"Replacement\"",
        "Closed tab 2.",
    ] {
        assert!(stdout.contains(status), "{stdout}");
    }
    assert_eq!(
        pod_tone(&fixture.path("preserved.l6t")).name(),
        "Private POD draft"
    );
    assert_eq!(pod_tone(&fixture.path("original.l6t")).name(), "Original");
    assert_eq!(
        pod_tone(&fixture.path("replacement.l6t")).name(),
        "Replacement"
    );

    let log = fixture
        .path("app-data/test-home/Documents/Rig Check/log")
        .read_dir()
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .unwrap();
    let log = fs::read_to_string(log.path()).unwrap();
    for private in [
        "missing.l6t",
        "original.l6t",
        "Private POD draft",
        "Discarded text",
    ] {
        assert!(!log.contains(private), "{log}");
    }
    if DEFAULT_LEVEL == Severity::Trace {
        for field in [
            "\"input\":\"cli\"",
            "\"podxt_action\":\"save_copy_and_open\"",
            "\"podxt_action\":\"discard_tone_on_close\"",
        ] {
            assert!(log.contains(field), "Missing {field} in {log}");
        }
    }
}

#[test]
fn mixed_session_quit_lists_each_dirty_tab_and_requires_confirmed_discard() {
    let fixture = Fixture::new();
    let output = fixture.stdin(
        r#"open variax 'original model.vwm'
variax edit --name 'Guitar draft'
new podxt collection set.l6c
podxt duplicate
quit
quit --cancel
quit --save-as only-one.l6c
tab
quit --discard --confirm
"#,
    );
    let errors = failure(&output);
    for expected in [
        "Tab 1: \"Variax model: Guitar draft\"",
        "Tab 2: \"Offline PODxt collection edits\"",
        "requires exactly one dirty tab",
    ] {
        assert!(errors.contains(expected), "{errors}");
    }
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Quit cancelled."), "{stdout}");
    assert!(stdout.contains(">* 2 podxt"), "{stdout}");
    assert!(stdout.contains("Session closed."), "{stdout}");
    assert_eq!(pod_bank(&fixture.path("set.l6c")).entry_count(), 1);
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
    assert!(!fixture.path("only-one.l6c").exists());
    assert_eq!(fixture.path("recovery").read_dir().unwrap().count(), 0);
}

#[test]
fn podxt_dirty_eof_recovers_tone_and_collection_with_pending_evidence() {
    let fixture = Fixture::new();
    let output = fixture.stdin(
        r#"new podxt tone original.l6t Original
podxt edit --name 'EOF Tone'
new podxt collection original.l6c
podxt edit --name 'EOF Entry'
podxt duplicate
open variax 'original model.vwm'
"#,
    );
    let errors = failure(&output);
    for expected in [
        "End of input.",
        "Tab 1: \"Tone 1: EOF Tone\"",
        "Tab 2: \"Offline PODxt collection edits\"",
        "Recovered tab 1 to ",
        "Recovered tab 2 to ",
    ] {
        assert!(errors.contains(expected), "{errors}");
    }
    let recovered = fixture
        .path("recovery")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(recovered.read_dir().unwrap().count(), 2);
    assert_eq!(pod_tone(&recovered.join("tab-1.l6t")).name(), "EOF Tone");
    let collection = pod_bank(&recovered.join("tab-2.l6c"));
    assert_eq!(collection.entry_count(), 2);
    assert_eq!(collection.tone(0, 1).unwrap().name(), "EOF Entry");
    assert_eq!(pod_tone(&fixture.path("original.l6t")).name(), "Original");
    assert_eq!(pod_bank(&fixture.path("original.l6c")).entry_count(), 1);
}

#[test]
fn podxt_live_session_dispatches_local_staging_and_discard_offline() {
    let fixture = Fixture::new();
    let command = || {
        let mut command = workbench_command!("variax-workbench", fixture.path("app-data"));
        command
            .args(["device", "edit-session"])
            .current_dir(fixture.dir.path());
        command
    };
    let help = success(command().arg("--help").output().unwrap());
    assert!(help.contains("apply --yes --confirm"));
    assert!(help.contains("discard locker-slot SLOT --confirm"));

    let script = [
        "stage drive 64 bass 55",
        "pending",
        "discard staged --confirm",
        "pending",
        "quit",
    ]
    .join("\n");
    fs::write(fixture.path("local podxt script.txt"), script).unwrap();
    let output = success(
        command()
            .args(["podxt", "local podxt script.txt"])
            .output()
            .unwrap(),
    );
    assert!(output.contains("2 PODxt controls staged"));
    assert!(output.contains("Staged PODxt working-buffer controls"));
    assert!(output.contains("No pending PODxt changes"));
}

#[test]
fn podxt_practice_documents_are_no_longer_available() {
    let fixture = Fixture::new();
    let failed = fixture.script("new podxt practice practice.l6t amp-effects\n");
    assert!(!failed.status.success());
    assert!(!fixture.path("practice.l6t").exists());
}

fn captured_podxt(fixture: &Fixture, list_playing_tone: bool) {
    use line6_devices::{
        backup::BackupFolder,
        family::podxt::{BankKind, Location, backup::podxt_entry_name},
    };

    let dump = |name| {
        let payload = PodTone::new_podxt_tone(name)
            .unwrap()
            .to_podxt_payload()
            .unwrap();
        let mut dump = vec![0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a];
        dump.extend(payload);
        dump.push(0xf7);
        dump
    };
    let mut folder = BackupFolder::create(fixture.dir.path(), "podxt-capture").unwrap();
    folder.record("PODxt Live library backup at 2024-01-01 00:00:00 UTC.".into());
    folder
        .file(
            "identity.syx",
            &variax_workbench::identity_stage::bridge_reply(),
        )
        .unwrap();
    if list_playing_tone {
        folder.file("current-before.syx", &dump("Playing")).unwrap();
    }
    let first = Location::new(BankKind::Tones, 0).unwrap();
    for slot in Location::all(&BankKind::ALL) {
        let bytes = dump(if slot == first {
            "Saved first"
        } else {
            "Stored"
        });
        folder.file(&podxt_entry_name(slot), &bytes).unwrap();
    }
    fs::rename(folder.finish(true).unwrap(), fixture.path("capture")).unwrap();
    if !list_playing_tone {
        fs::write(fixture.path("capture/current-before.syx"), dump("Unlisted")).unwrap();
    }
}

#[test]
fn podxt_capture_copies_locker_stage_and_html_use_offline_sources() {
    use variax_workbench::pod_preset::ContainerKind;

    let fixture = Fixture::new();
    captured_podxt(&fixture, true);
    let output = success(fixture.script(
        "new podxt tone seed.l6t Seed\n\
         podxt playing-copy capture\n\
         podxt edit --name Edited\n\
         podxt playing\n\
         podxt channel-view capture 1:1 --save-as edited.l6t\n\
         podxt inspect selected\n\
         podxt channel-open capture 2:1\n\
         podxt inspect selected\n\
         podxt export-device-list capture slots.html\n\
         podxt locker-save-copy capture 1:1 saved.l6t\n\
         podxt locker .\n\
         podxt locker-copy-file 2 twin.l6t\n\
         podxt locker-preview-drop file capture edited.l6t 1:2 staged-file.bin\n\
         podxt locker-preview-drop device capture 1:1 1:2 staged-slot.bin\n\
         podxt locker-preview-drop device capture 1:1 1:1 no-change.bin\n\
         podxt locker-cancel-drop file\n\
         podxt locker-cancel-drop device\n\
         quit\n",
    ));
    for expected in ["Playing", "Saved first", "Stored", "source matches"] {
        assert!(output.contains(expected), "{output}");
    }
    let read_tone = |path| PodTone::parse(fs::read(fixture.path(path)).unwrap()).unwrap();
    assert_eq!(read_tone("edited.l6t").name(), "Edited");
    assert_eq!(read_tone("saved.l6t").name(), "Saved first");
    // Alphabetic Tone Locker listing includes the Variax library candidate.
    assert_eq!(
        fs::read(fixture.path("twin.l6t")).unwrap(),
        fs::read(fixture.path("library.l6c")).unwrap()
    );
    for (file, name) in [
        ("staged-file.bin", "Edited"),
        ("staged-slot.bin", "Saved first"),
    ] {
        let bytes = fs::read(fixture.path(file)).unwrap().try_into().unwrap();
        assert_eq!(
            PodTone::from_podxt_payload(&bytes, ContainerKind::L6pa)
                .unwrap()
                .name(),
            name
        );
    }
    assert!(!fixture.path("no-change.bin").exists());
    assert!(
        fs::read_to_string(fixture.path("slots.html"))
            .unwrap()
            .contains("Saved first")
    );
    let before = fs::read(fixture.path("saved.l6t")).unwrap();
    let refusal = fixture.script(
        "open podxt seed.l6t\n\
         podxt locker-save-copy capture 1:2 saved.l6t\n\
         podxt locker-preview-drop file capture edited.l6t 2:1 wrong-kind.bin\n\
         podxt playing-copy /missing --cancel\n\
         quit\n",
    );
    let errors = failure(&refusal);
    assert!(errors.contains("accepts L6AS"), "{errors}");
    assert!(String::from_utf8_lossy(&refusal.stdout).contains("Open cancelled"));
    assert_eq!(fs::read(fixture.path("saved.l6t")).unwrap(), before);
    assert!(!fixture.path("wrong-kind.bin").exists());
}

#[test]
fn podxt_playing_copy_refuses_an_unlisted_playing_capture() {
    let fixture = Fixture::new();
    captured_podxt(&fixture, false);
    let output = fixture.script(
        "new podxt tone seed.l6t Seed\n\
         podxt playing-copy capture\n\
         podxt inspect selected\n\
         quit\n",
    );
    assert!(failure(&output).contains("absent from the verified manifest"));
    let printed = String::from_utf8(output.stdout).unwrap();
    assert!(printed.contains("Seed"), "{printed}");
    assert!(!printed.contains("Unlisted"), "{printed}");
}

#[test]
fn variax_parks_library_retries_collision_and_restores_the_selected_slot() {
    let fixture = Fixture::new();
    let output = fixture.script(
        "new variax bank library.vwb\n\
         variax select 1 2\n\
         variax edit --name 'Retained slot'\n\
         save-as marked.vwb\n\
         variax open missing.vwm --cancel\n\
         variax new-model 'original model.vwm'\n\
         variax new-model scratch.vwm --retry\n\
         variax edit --name 'Scratch draft'\n\
         variax return-library\n\
         variax return-library --cancel\n\
         variax return-library --save --confirm\n\
         variax return-library --save-as scratch-copy.vwm\n\
         variax copy model\n\
         variax select 0 0\n\
         variax paste model --confirm\n\
         variax extract 0 0 restored-slot.vwm\n\
         variax replace --cancel\n\
         save-as updated.vwb\n\
         quit\n",
    );
    let errors = failure(&output);
    assert!(errors.contains("filename already in use"), "{errors}");
    assert!(errors.contains("Unsaved Variax edits"), "{errors}");
    let printed = String::from_utf8(output.stdout).unwrap();
    for expected in [
        "Open cancelled",
        "Return cancelled",
        "Returned to library",
        "Copied to model buffer",
    ] {
        assert!(printed.contains(expected), "{printed}");
    }
    assert_eq!(
        model(&fixture.path("scratch-copy.vwm")).name(),
        "Scratch draft"
    );
    assert_eq!(
        model(&fixture.path("restored-slot.vwm")).name(),
        "Retained slot"
    );
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
}

#[test]
fn variax_render_writes_only_a_new_file_and_matches_the_shared_renderer() {
    use variax_workbench::{host::ModelLibrary, variax_live_buffer};

    let fixture = Fixture::new();
    let output = fixture.script(
        "open variax 'original model.vwm'\n\
         variax render rendered.bin\n\
         variax render rendered.bin\n\
         quit\n",
    );
    failure(&output);
    let expected = variax_live_buffer::render(
        &model(&fixture.path("original model.vwm")),
        ModelLibrary::built_in().unwrap(),
        false,
    )
    .unwrap();
    assert_eq!(fs::read(fixture.path("rendered.bin")).unwrap(), expected);
    assert_eq!(fs::read(fixture.path("original model.vwm")).unwrap(), MODEL);
}

#[test]
fn device_locker_scripts_stage_open_prepare_and_require_store_confirmation() {
    use line6_devices::{
        backup::{BackupFolder, podxt_entry_name},
        family::podxt::{BankKind, EDIT_BUFFER_LEN, Location},
    };
    let fixture = Fixture::new();
    let mut folder = BackupFolder::create(fixture.dir.path(), "locker-backup").unwrap();
    folder.record("PODxt Live library backup at 2024-01-01 00:00:00 UTC.".into());
    folder
        .file(
            "identity.syx",
            &variax_workbench::identity_stage::bridge_reply(),
        )
        .unwrap();
    let mut raw = [0; EDIT_BUFFER_LEN];
    raw[..7].copy_from_slice(&[0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a]);
    raw[7..39].fill(b' ');
    raw[7..13].copy_from_slice(b"Before");
    raw[167] = 0xf7;
    for slot in Location::all(&BankKind::ALL) {
        folder.file(&podxt_entry_name(slot), &raw).unwrap();
    }
    let backup = folder.finish(true).unwrap();
    let path = backup.file_name().unwrap().to_str().unwrap();
    // Keep the CLI integration test offline if the owner later approves stores.
    let store_closed = !variax_workbench::hardware_gates::podxt_replacement_store_approved();
    let closed_store = if store_closed {
        "podxt device-locker store 1A --yes --confirm"
    } else {
        ""
    };
    let output = fixture.script(&format!(
        r#"
podxt device-locker load-backup "{path}"
new podxt tone initial.l6t Initial
podxt edit --name 'Editor draft'
podxt device-locker stage-editor 1A
podxt device-locker open 1A
save-as copy.l6t
podxt device-locker select 1A
podxt device-locker queue selected
podxt device-locker backup "{path}"
podxt device-locker prepare 1A
podxt device-locker store 1A --yes
{closed_store}
podxt device-locker cancel
podxt device-locker discard staged --confirm
quit --discard --confirm
"#
    ));
    let errors = failure(&output);
    assert!(
        errors.contains("supply both --yes and --confirm"),
        "{errors}"
    );
    if store_closed {
        assert!(
            errors.contains(variax_workbench::hardware_gates::PODXT_STORE_APPROVAL_REQUIRED),
            "{errors}"
        );
    }
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("Prepared 1A: \"Before\" → \"Editor draft\"."),
        "{stdout}"
    );
    assert!(
        stdout.contains("Sync cancelled. Staged edits retained."),
        "{stdout}"
    );
    let copy = PodTone::parse(fs::read(fixture.path("copy.l6t")).unwrap()).unwrap();
    assert_eq!(copy.name(), "Editor draft");
    let original = PodTone::parse(fs::read(fixture.path("initial.l6t")).unwrap()).unwrap();
    assert_eq!(original.name(), "Initial");
}

#[test]
fn podxt_presentation_uses_verified_captures_for_read_only_views() {
    let fixture = Fixture::new();
    captured_podxt(&fixture, true);
    let run = |args: &[&str]| {
        workbench_command!("variax-workbench", fixture.path("app-data"))
            .current_dir(fixture.dir.path())
            .arg("podxt")
            .args(args)
            .output()
            .unwrap()
    };

    let menu = success(run(&["channel-actions", "capture", "1:1"]));
    assert!(menu.contains("1A · Saved first"), "{menu}");
    assert!(menu.contains("Open as file copy"), "{menu}");
    let diagnostics = success(run(&["live-diagnostics"]));
    assert!(diagnostics.contains("Read current tone (diagnostic snapshot)"));
    assert!(diagnostics.contains("Read globals"));
    let tone = success(run(&["live-diagnostics", "capture"]));
    assert!(tone.contains("Captured current tone · Playing"));
    let values = success(run(&["live-diagnostics", "capture", "--controls"]));
    assert!(values.starts_with(&tone));
    assert!(values.lines().count() > tone.lines().count());
    let comparison = success(run(&["recall-comparison", "capture", "1:1"]));
    assert!(comparison.contains("Captured saved slot 1A\nTone name differs."));
    let wrong_bank = run(&["recall-comparison", "capture", "2:1"]);
    assert_eq!(wrong_bank.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&wrong_bank.stderr).contains("tone channel"));

    let banks = success(run(&["store-destinations"]));
    assert!(banks.contains("2\tamp-setups\tAmp Setups"), "{banks}");
    let slots = success(run(&["store-destinations", "tones"]));
    assert_eq!(slots.lines().count(), 128);
    assert!(slots.ends_with("1:128\t32D\n"), "{slots}");
    let fx = success(run(&["backup-list", "capture", "--bank", "fx-setups"]));
    assert_eq!(fx.lines().count(), 64);
    assert!(fx.lines().all(|line| line.starts_with("3:")));

    let original = success(run(&["store-preview", "capture", "1:1"]));
    assert!(original.contains("Candidate · Saved first"));
    let playing = success(run(&["store-preview", "capture", "1:1", "--playing"]));
    assert!(playing.contains("Verified backup · Saved first\nCandidate · Playing"));
    assert!(playing.contains("Type STORE PODXT 1A to confirm the destination."));
    let wrong_destination = run(&["store-preview", "capture", "2:1", "--playing"]);
    assert_eq!(wrong_destination.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&wrong_destination.stderr).contains("tone channel"));

    let other = Fixture::new();
    captured_podxt(&other, false);
    let result = run(&["live-diagnostics", other.path("capture").to_str().unwrap()]);
    assert!(failure(&result).contains("absent from the verified manifest"));
}

#[test]
fn guitarport_import_protects_the_source_and_named_save_publishes_after_the_choice() {
    use variax_workbench::pod_preset::PodTone;

    let fixture = Fixture::new();
    let original = PodTone::new_podxt_tone("Original").unwrap();
    let mut legacy = original.as_bytes().to_vec();
    let target = legacy
        .windows(4)
        .position(|window| window == 0x0003_000au32.to_be_bytes())
        .unwrap();
    legacy[target..target + 4].copy_from_slice(&0x0008_0001u32.to_be_bytes());
    fs::write(fixture.path("legacy.l6t"), &legacy).unwrap();

    let output = fixture.script(
        "open podxt legacy.l6t\n\
         podxt edit --name Imported\n\
         save --confirm\n\
         save-as imported.l6t\n\
         podxt edit --name Renamed\n\
         podxt save-tone --cancel\n\
         podxt save-tone --rename\n\
         podxt edit --name 'Kept name'\n\
         podxt save-tone --keep-name --confirm\n\
         quit\n",
    );
    assert!(failure(&output).contains("no eligible tone source"));
    assert_eq!(fs::read(fixture.path("legacy.l6t")).unwrap(), legacy);
    let imported = PodTone::parse(fs::read(fixture.path("imported.l6t")).unwrap()).unwrap();
    assert_eq!(imported.name(), "Imported");
    assert_eq!(imported.device_id(), 0x0003_000a);
    let renamed = PodTone::parse(fs::read(fixture.path("Renamed.l6t")).unwrap()).unwrap();
    assert_eq!(renamed.name(), "Kept name");
}

#[test]
fn guitar_xt_session_open_save_and_save_as_keep_the_file_target() {
    for device_id in [0x0003_0002u32, 0x0003_0005] {
        let fixture = Fixture::new();
        let mut original = PodTone::new_podxt_tone("Original").unwrap().into_bytes();
        let pinf = original.windows(4).position(|tag| tag == b"PINF").unwrap() + 8;
        original[pinf + 4..pinf + 8].copy_from_slice(&device_id.to_be_bytes());
        fs::write(fixture.path("source.l6t"), &original).unwrap();

        let output = fixture.script(
            "open podxt source.l6t\n\
             save-as pristine.l6t\n\
             save-as copy.l6t\n\
             podxt edit --name Renamed\n\
             save --confirm\n\
             quit\n",
        );
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read(fixture.path("source.l6t")).unwrap(), original);
        assert_eq!(fs::read(fixture.path("pristine.l6t")).unwrap(), original);
        let mut renamed = PodTone::parse(original).unwrap();
        renamed.rename("Renamed").unwrap();
        assert_eq!(
            fs::read(fixture.path("copy.l6t")).unwrap(),
            renamed.as_bytes()
        );
    }
}

#[test]
fn podxt_bundle_close_yes_saves_the_opened_bundle_file() {
    let fixture = Fixture::new();
    let output = fixture.script(
        "new podxt bank library.l6b\n\
         podxt edit --entry 1:2 --name 'Bundle Update'\n\
         close --save --confirm\n\
         quit\n",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let file = pod_bank(&fixture.path("library.l6b"));
    assert_eq!(file.tone(0, 1).unwrap().name(), "Bundle Update");
}

#[test]
fn bass_live_open_warns_and_keeps_original_until_save_as() {
    let fixture = Fixture::new();
    let mut bytes = PodTone::new_podxt_tone("Bass").unwrap().into_bytes();
    let target = bytes.windows(4).position(|word| word == b"PINF").unwrap() + 12;
    bytes[target..target + 4].copy_from_slice(&0x3000bu32.to_be_bytes());
    fs::write(fixture.path("bass.l6t"), &bytes).unwrap();
    let text = success(fixture.script("open podxt bass.l6t\nsave-as converted.l6t\nquit\n"));
    assert!(
        text.contains("models in this tone are not supported"),
        "{text}"
    );
    assert_eq!(fs::read(fixture.path("bass.l6t")).unwrap(), bytes);
    let converted = PodTone::parse(fs::read(fixture.path("converted.l6t")).unwrap()).unwrap();
    assert_eq!(converted.device_id(), 0x3000a);
}

#[test]
fn bass_translation_warning_preference_can_be_hidden_and_restored() {
    let fixture = Fixture::new();
    let mut bytes = PodTone::new_podxt_tone("Bass").unwrap().into_bytes();
    let target = bytes.windows(4).position(|word| word == b"PINF").unwrap() + 12;
    bytes[target..target + 4].copy_from_slice(&0x3000bu32.to_be_bytes());
    fs::write(fixture.path("bass.l6t"), &bytes).unwrap();
    let text = success(fixture.script("open podxt bass.l6t\npodxt translation-warning hide\npodxt open bass.l6t\npodxt translation-warning show\npodxt open bass.l6t\nquit\n"));
    assert_eq!(
        text.matches("models in this tone are not supported")
            .count(),
        2,
        "{text}"
    );
    assert_eq!(fs::read(fixture.path("bass.l6t")).unwrap(), bytes);
}

#[test]
fn podxt_library_browser_saves_named_and_closes_with_each_decision() {
    let fixture = Fixture::new();
    for name in ["save.l6c", "close-save.vwb", "discard.l6c"] {
        let tone = PodTone::new_podxt_tone("Original").unwrap();
        let bundle =
            variax_workbench::pod_preset::pod_bundle_from_tones(false, &[("Set", vec![tone])])
                .unwrap();
        bundle.save_copy(&fixture.path(name)).unwrap();
    }
    let output = success(fixture.script(
        "new podxt tone editor.l6t\n\
         podxt library-browser open save.l6c\n\
         podxt library-browser rename-tone 1 1:1 'Saved'\n\
         podxt library-browser save 1 --confirm\n\
         podxt library-browser close 1\n\
         podxt library-browser open close-save.vwb\n\
         podxt library-browser rename-tone 2 1:1 'Closed saved'\n\
         podxt library-browser close 2 --cancel\n\
         podxt library-browser close 2 --save --confirm\n\
         podxt library-browser open discard.l6c\n\
         podxt library-browser rename-tone 3 1:1 'Discarded'\n\
         podxt library-browser close 3 --discard --confirm\n\
         quit\n",
    ));
    assert!(output.contains("remains open"));
    assert_eq!(
        pod_bank(&fixture.path("save.l6c"))
            .tone(0, 0)
            .unwrap()
            .name(),
        "Saved"
    );
    assert_eq!(
        pod_bank(&fixture.path("close-save.vwb"))
            .tone(0, 0)
            .unwrap()
            .name(),
        "Closed saved"
    );
    assert_eq!(
        pod_bank(&fixture.path("discard.l6c"))
            .tone(0, 0)
            .unwrap()
            .name(),
        "Original"
    );
}

#[test]
fn session_save_as_replacement_requires_the_flag_and_logs_without_paths() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.path("backup")).unwrap();
    fs::write(fixture.path("backup/private destination.vwm"), b"keep").unwrap();
    fs::write(fixture.path("existing output.vwm"), b"before").unwrap();
    let output = fixture.script(
        "open variax 'original model.vwm'
         variax edit --name 'Replacement draft'
         save-as 'existing output.vwm'
         save-as 'backup/private destination.vwm' --replace
         save-as 'existing output.vwm' --replace
         quit
",
    );
    let errors = failure(&output);
    assert!(
        errors.contains("Line 3") && errors.contains("Cannot replace"),
        "{errors}"
    );
    assert_eq!(
        model(&fixture.path("existing output.vwm")).name(),
        "Replacement draft"
    );
    assert_eq!(
        fs::read(fixture.path("backup/private destination.vwm")).unwrap(),
        b"keep"
    );
    if DEFAULT_LEVEL == Severity::Trace {
        let dir = fixture.path("app-data/test-home/Documents/Rig Check/log");
        let log = dir
            .read_dir()
            .unwrap()
            .map(Result::unwrap)
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .unwrap();
        let text = fs::read_to_string(log).unwrap();
        assert!(!text.contains("private destination.vwm") && !text.contains("existing output.vwm"));
        let decisions: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|row| row["action"]["kind"] == "save_replacement")
            .map(|row| row["action"]["decision"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(decisions, ["refused", "replaced"]);
    }
}
