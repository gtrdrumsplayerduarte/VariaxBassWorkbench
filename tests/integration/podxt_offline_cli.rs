use crate::common;
#[path = "../podxt_offline_cli/tone_edit_matrix.rs"]
mod tone_edit_matrix;

use common::workbench_command;
use std::{ffi::OsStr, fs, path::Path, process::Output};
use variax_workbench::pod_preset::{PodBundleLibrary, PodMetadata, PodTone};

fn cli<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let data = tempfile::tempdir().unwrap();
    workbench_command!("variax-workbench", data.path())
        .arg("podxt")
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn refusal(output: Output, message: &str) {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains(message), "{text:?}");
}

#[test]
fn cli_new_tone_keeps_original_starter_link_and_hidden_predelay() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.l6t");
    success(cli(["new-tone", path.to_str().unwrap(), "CLI Tone"]));
    let tone = PodTone::parse(fs::read(&path).unwrap()).unwrap();
    assert_eq!(tone.name(), "CLI Tone");
    let payload = tone.to_podxt_payload().unwrap();
    assert_eq!(
        (payload[32 + 40], payload[32 + 101], payload[32 + 120]),
        (64, 0, 0)
    );
    assert!(
        tone.table_controls(0)
            .iter()
            .all(|row| row.parameter.key != "REVERB_PREDELAY")
    );
    refusal(
        cli(["new-tone", path.to_str().unwrap(), "Another"]),
        "exist",
    );
}

#[test]
fn mod_note_cli_synchronizes_active_delay() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    let delay = dir.path().join("delay.l6t");
    let result = dir.path().join("result.l6t");
    success(cli(["new-tone", source.to_str().unwrap()]));
    success(cli([
        "edit",
        source.to_str().unwrap(),
        delay.to_str().unwrap(),
        "--set",
        "TEMPO",
        "120",
        "--choice",
        "DELAY_NOTE",
        "6",
    ]));
    let mut expected = PodTone::parse(fs::read(&delay).unwrap()).unwrap();
    expected
        .set_mod_note_choice(variax_workbench::pod_preset::ModNoteChoice::Quarter)
        .unwrap();
    success(cli([
        "edit",
        delay.to_str().unwrap(),
        result.to_str().unwrap(),
        "--choice",
        "MOD_NOTE",
        "6",
    ]));
    assert_eq!(fs::read(&result).unwrap(), expected.as_bytes());
    for (index, choice) in [
        variax_workbench::pod_preset::DelayNoteChoice::Quarter,
        variax_workbench::pod_preset::DelayNoteChoice::Off,
    ]
    .into_iter()
    .enumerate()
    {
        let output = dir.path().join(format!("delay-choice-{index}.l6t"));
        let mut expected = PodTone::parse(fs::read(&result).unwrap()).unwrap();
        expected.set_delay_note_choice(choice).unwrap();
        success(cli([
            "edit",
            result.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "DELAY_NOTE",
            if index == 0 { "6" } else { "0" },
        ]));
        assert_eq!(fs::read(output).unwrap(), expected.as_bytes());
    }
    let off_input = dir.path().join("delay-choice-1.l6t");
    for (index, choice) in [
        variax_workbench::pod_preset::DelayNoteChoice::Quarter,
        variax_workbench::pod_preset::DelayNoteChoice::Off,
    ]
    .into_iter()
    .enumerate()
    {
        let output = dir.path().join(format!("delay-from-off-{index}.l6t"));
        let mut expected = PodTone::parse(fs::read(&off_input).unwrap()).unwrap();
        expected.set_delay_note_choice(choice).unwrap();
        success(cli([
            "edit",
            off_input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "DELAY_NOTE",
            if index == 0 { "6" } else { "0" },
        ]));
        assert_eq!(fs::read(output).unwrap(), expected.as_bytes());
    }
    for (index, input) in [&result, &delay].into_iter().enumerate() {
        let output = dir.path().join(format!("off-{index}.l6t"));
        let mut expected = PodTone::parse(fs::read(input).unwrap()).unwrap();
        expected
            .set_mod_note_choice(variax_workbench::pod_preset::ModNoteChoice::Off)
            .unwrap();
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "MOD_NOTE",
            "0",
        ]));
        assert_eq!(fs::read(output).unwrap(), expected.as_bytes());
    }
}

#[test]
fn podxt_help_matches_registry_and_describes_file_safety() {
    use variax_workbench::cli_actions::{Section, WorkbenchCommand};
    let help = success(cli(["--help"]));
    for command in WorkbenchCommand::ALL {
        let spec = command.spec();
        if spec.section == Section::Podxt {
            assert!(help.contains(&spec.usage()), "{help}");
            let command_help = success(cli([spec.path[1], "--help"]));
            assert!(command_help.contains(spec.description), "{command_help}");
        }
    }
    assert!(help.contains("--cancel"));
    assert!(help.contains("require --confirm"));
    for args in [&["--help"][..], &["edit", "--help"][..]] {
        let help = success(cli(args));
        assert!(help.contains("Offline amp model changes preserve stored controls"));
        assert!(help.contains("--load-amp-defaults"));
        assert!(help.contains("--keep-amp-settings"));
        assert!(help.contains("no effect on file edits"));
    }
}

#[test]
fn offline_amp_default_flags_preserve_the_same_model_change_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    let original = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t");
    fs::write(&source, original).unwrap();
    let model = original
        .windows(8)
        .position(|w| w == [0, 2, 0, 0x1a, 0, 3, 0, 0])
        .unwrap();
    let mut expected = original.to_vec();
    expected[model..model + 4].copy_from_slice(&0x0002_0001u32.to_be_bytes());
    let mut outputs = Vec::new();
    for flag in ["--load-amp-defaults", "--keep-amp-settings"] {
        let output = dir.path().join(format!("{}.l6t", &flag[2..]));
        success(cli([
            "edit",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            flag,
            "--choice",
            "AMP_MODEL",
            "0x20001",
        ]));
        let bytes = fs::read(output).unwrap();
        assert_eq!(bytes, expected);
        outputs.push(bytes);
    }
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
fn create_edit_copy_and_report_a_tone_through_the_shared_editor() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original.L6T");
    let output = temp.path().join("draft.tone");
    let copy = temp.path().join("copy.l6t");
    let html = temp.path().join("list.html");
    let input = original.to_str().unwrap();
    let draft = output.to_str().unwrap();

    success(cli(["new-tone", input]));
    let mut original_bytes = fs::read(&original).unwrap();
    // Unknown IFF payload with its original odd-byte padding.
    let opaque = b"JUNK\0\0\0\x03abc\xa5";
    original_bytes.extend(opaque);
    let form_size = (original_bytes.len() - 8) as u32;
    original_bytes[4..8].copy_from_slice(&form_size.to_be_bytes());
    fs::write(&original, &original_bytes).unwrap();
    assert!(success(cli(["inspect", input])).contains("name\t\"New Tone\""));
    assert!(success(cli(["controls", input])).contains("TEMPO\t"));
    let amp = success(cli(["controls", input, "--block", "amp"]));
    assert!(amp.contains("AMP_MODEL\tamp\t"));
    assert!(!amp.contains("TEMPO\t"));
    assert!(amp.contains("0x2002f="));
    assert!(amp.find("0x20001=") < amp.find("0x2002f="));
    let packed = success(cli(["controls", input, "--packs", "1", "--block", "amp"]));
    assert!(packed.contains("0x2002f="));

    success(cli([
        "edit",
        input,
        draft,
        "--name",
        "Take <2>",
        "--metadata",
        "author",
        "A & B",
        "--set",
        "TEMPO",
        "137.5",
        "--choice",
        "AMP_MODEL",
        "0x20014",
        "--keep-amp-settings",
    ]));

    let bytes = fs::read(&output).unwrap();
    assert!(bytes.windows(opaque.len()).any(|window| window == opaque));
    let edited = PodTone::parse(bytes.clone()).unwrap();
    assert_eq!(edited.name(), "Take <2>");
    assert_eq!(
        edited.metadata(PodMetadata::Author).unwrap().as_deref(),
        Some("A & B")
    );
    let tempo = edited.editor_control("TEMPO", 0).unwrap();
    assert_eq!(tempo.displayed(tempo.bits.unwrap()), Some(137.5));
    assert_eq!(edited.amp_model_id(), Some(0x20_014));
    let reset = temp.path().join("eq-reset.l6t");
    success(cli([
        "edit",
        draft,
        reset.to_str().unwrap(),
        "--reset-eq",
        "--confirm",
    ]));
    let mut expected = edited;
    expected.reset_podxt_eq().unwrap();
    assert_eq!(fs::read(reset).unwrap(), expected.as_bytes());
    assert!(success(cli(["inspect", draft])).contains("Author\t\"A & B\""));

    success(cli(["copy", draft, copy.to_str().unwrap()]));
    assert_eq!(fs::read(copy).unwrap(), bytes);
    success(cli(["export", draft, html.to_str().unwrap()]));
    assert!(
        fs::read_to_string(&html)
            .unwrap()
            .contains("Take &lt;2&gt;")
    );
    refusal(
        cli(["export", draft, html.to_str().unwrap()]),
        html.to_str().unwrap(),
    );
    assert_eq!(fs::read(&original).unwrap(), original_bytes);

    let files = success(cli(["files", temp.path().to_str().unwrap()]));
    assert!(files.contains("original.L6T"));
    assert!(files.contains("draft.tone"));
    assert!(!files.contains("list.html"));
}

#[test]
fn multi_delete_decisions_preflight_before_any_trash_operation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    std::fs::create_dir(dir.path().join("first")).unwrap();
    std::fs::create_dir(dir.path().join("second")).unwrap();
    std::fs::write(dir.path().join("tone.l6c"), b"synthetic").unwrap();
    assert!(
        !cli(["files", "delete", root, "tone.l6c", "first", "--confirm"])
            .status
            .success()
    );
    assert!(dir.path().join("tone.l6c").exists());
    success(cli([
        "files",
        "delete",
        root,
        "first",
        "second",
        "--confirm",
        "--folder-decisions",
        "no-all",
    ]));
    assert!(dir.path().join("first").exists());
    assert!(dir.path().join("second").exists());
    success(cli([
        "files",
        "delete",
        root,
        "first",
        "tone.l6c",
        "--confirm",
        "--folder-decisions",
        "cancel",
    ]));
    assert!(dir.path().join("tone.l6c").exists());
    assert!(
        !cli([
            "files",
            "delete",
            root,
            "first",
            "second",
            "--confirm",
            "--folder-decisions",
            "no"
        ])
        .status
        .success()
    );
    assert!(dir.path().join("first").exists());
}

#[test]
fn file_management_creates_and_renames_without_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    let source = dir.path().join("source.l6c");
    let occupied = dir.path().join("occupied.l6c");
    fs::write(&source, b"synthetic source").unwrap();
    fs::write(&occupied, b"keep").unwrap();
    success(cli(["files", "mkdir", path, "New Folder"]));
    assert!(dir.path().join("New Folder").is_dir());
    assert!(!cli(["files", "mkdir", path, "New Folder"]).status.success());
    assert!(
        !cli(["files", "rename", path, "source.l6c", "occupied"])
            .status
            .success()
    );
    assert_eq!(fs::read(&source).unwrap(), b"synthetic source");
    assert_eq!(fs::read(&occupied).unwrap(), b"keep");
    success(cli(["files", "rename", path, "source.l6c", "renamed"]));
    assert_eq!(
        fs::read(dir.path().join("renamed.l6c")).unwrap(),
        b"synthetic source"
    );
    assert!(
        !cli(["files", "delete", path, "New Folder", "--confirm"])
            .status
            .success()
    );
    assert!(dir.path().join("New Folder").is_dir());
}

#[test]
fn file_listing_sorts_names_or_types_without_changing_files() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["z.l6c", "A.vwb", "b.L6C"] {
        fs::write(dir.path().join(name), b"synthetic").unwrap();
    }
    let path = dir.path().to_str().unwrap();
    let names = success(cli(["files", path]));
    assert!(names.find("A.vwb").unwrap() < names.find("b.L6C").unwrap());
    let types = success(cli(["files", path, "--sort-type"]));
    assert!(types.find("b.L6C").unwrap() < types.find("z.l6c").unwrap());
    assert!(types.find("z.l6c").unwrap() < types.find("A.vwb").unwrap());
    assert_eq!(fs::read(dir.path().join("A.vwb")).unwrap(), b"synthetic");
}

#[test]
fn empty_and_starter_collection_commands_remain_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty.l6c");
    let starter = dir.path().join("starter.l6c");
    success(cli(["library", "new", empty.to_str().unwrap()]));
    success(cli(["new-collection", starter.to_str().unwrap()]));
    let empty = PodBundleLibrary::parse(fs::read(empty).unwrap()).unwrap();
    let starter = PodBundleLibrary::parse(fs::read(starter).unwrap()).unwrap();
    assert_eq!(empty.bank_name(0), Some("New Folder"));
    assert_eq!(empty.preset_count(0), Some(0));
    assert_eq!(starter.bank_name(0), Some("Tones"));
    assert_eq!(starter.preset_count(0), Some(1));
}

#[test]
fn collection_and_bank_commands_edit_and_manage_exact_copies() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name: &str| {
        temp.path()
            .join(name)
            .into_os_string()
            .into_string()
            .unwrap()
    };
    let collection = path("collection.l6c");
    let duplicated = path("duplicated.l6c");
    let edited = path("edited.l6c");
    let moved = path("moved.l6c");
    let removed = path("removed.l6c");
    let extracted = path("extracted.l6t");
    let fixed = path("fixed.l6b");
    let fixed_move = path("fixed-moved.l6b");
    let open = |path: &str| PodBundleLibrary::parse(fs::read(path).unwrap()).unwrap();

    success(cli(["new-collection", &collection]));
    assert!(success(cli(["inspect", &collection])).contains("format\tFORM/L6CO"));
    success(cli(["duplicate", &collection, &duplicated, "1:1"]));
    let duplicate = open(&duplicated);
    assert_eq!(duplicate.entry_count(), 2);
    assert_eq!(
        duplicate.tone(0, 0).unwrap().as_bytes(),
        duplicate.tone(0, 1).unwrap().as_bytes(),
    );
    success(cli([
        "edit",
        &duplicated,
        &edited,
        "--entry",
        "1:2",
        "--name",
        "Second",
    ]));
    assert!(success(cli(["inspect", &edited, "1:2"])).contains("name\t\"Second\""));
    success(cli(["move", &edited, &moved, "1:2", "1"]));
    assert_eq!(open(&moved).tone(0, 0).unwrap().name(), "Second");
    success(cli(["remove", &moved, &removed, "1:2", "--confirm"]));
    assert_eq!(open(&removed).entry_count(), 1);
    success(cli(["extract", &removed, &extracted, "1:1"]));
    assert_eq!(
        fs::read(extracted).unwrap(),
        open(&removed).tone(0, 0).unwrap().as_bytes()
    );
    assert_eq!(open(&collection).entry_count(), 1);

    success(cli(["new-bank", &fixed]));
    let fixed_original = fs::read(&fixed).unwrap();
    let original = open(&fixed);
    assert_eq!(original.bank_count(), 3);
    assert_eq!(original.entry_count(), 299);
    success(cli(["move", &fixed, &fixed_move, "1:1", "2"]));
    let changed = open(&fixed_move);
    assert_eq!(
        changed.tone(0, 0).unwrap().as_bytes(),
        original.tone(0, 1).unwrap().as_bytes()
    );
    assert_eq!(
        changed.tone(0, 1).unwrap().as_bytes(),
        original.tone(0, 0).unwrap().as_bytes()
    );
    assert_eq!(fs::read(fixed).unwrap(), fixed_original);
}

#[test]
fn validation_confirmation_collisions_and_cancellation_leave_inputs_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name: &str| {
        temp.path()
            .join(name)
            .into_os_string()
            .into_string()
            .unwrap()
    };
    let tone = path("tone.l6t");
    let collection = path("collection.l6c");
    let missing = path("missing");
    let output = path("must-not-exist");
    let wrong_target = path("guitar.vwm");
    fs::write(
        &wrong_target,
        include_bytes!("../fixtures/editor-preset.vwm"),
    )
    .unwrap();
    success(cli(["new-tone", &tone]));
    success(cli(["new-collection", &collection]));
    let original = fs::read(&tone).unwrap();

    refusal(cli(["copy", &tone, &tone]), &tone);
    refusal(cli(["copy", &wrong_target, &output]), "is not PODxt Live");
    refusal(
        cli(["copy", temp.path().to_str().unwrap(), &output]),
        "regular file",
    );
    refusal(
        cli(["edit", &tone, &output, "--reset-eq"]),
        "requires --confirm",
    );
    refusal(
        cli([
            "edit", &tone, &output, "--name", "Draft", "--set", "TEMPO", "NaN",
        ]),
        "Stored tempo is outside 30–240 BPM",
    );
    let unavailable = temp.path().join("unavailable.l6t");
    success(cli([
        "edit",
        &tone,
        unavailable.to_str().unwrap(),
        "--choice",
        "AMP_MODEL",
        "0x2002f",
    ]));
    let fallback = PodTone::parse(fs::read(unavailable).unwrap()).unwrap();
    assert_eq!(
        fallback.editor_control("AMP_MODEL", 0).unwrap().bits,
        Some(0x0002_0000)
    );
    refusal(
        cli(["remove", &collection, &output, "1:1"]),
        "requires --confirm",
    );
    refusal(
        cli(["remove", &collection, &output, "1:1", "--confirm"]),
        "cannot remove the last",
    );
    refusal(
        cli(["extract", &collection, &output, "0:1"]),
        "positive integers",
    );
    refusal(cli(["extract", &collection, &output, "1:2"]), "outside");
    refusal(cli(["controls", &collection]), "Select a bank");

    for args in [
        vec!["new-bank", "--cancel"],
        vec!["copy", &missing, "--cancel"],
        vec!["edit", &missing, "--cancel", "--reset-eq"],
        vec!["remove", &missing, "--cancel", "1:1"],
        vec!["backup-extract", &missing, "--cancel", "1:1"],
        vec!["export", &missing, "--cancel"],
    ] {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(130), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "Cancelled.\n");
    }
    assert!(!fs::exists(output).unwrap());
    assert_eq!(fs::read(tone).unwrap(), original);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 4);
}

#[test]
fn saved_library_backup_is_verified_and_extracts_the_right_file_type() {
    use line6_devices::{
        backup::BackupFolder,
        family::podxt::{BankKind, Location, backup::podxt_entry_name},
    };

    let temp = tempfile::tempdir().unwrap();
    let mut folder = BackupFolder::create(temp.path(), "podxt").unwrap();
    folder.record("PODxt Live library backup at 2024-01-01 00:00:00 UTC.".into());
    folder
        .file(
            "identity.syx",
            &variax_workbench::identity_stage::bridge_reply(),
        )
        .unwrap();
    let payload = PodTone::new_podxt_tone("Saved tone")
        .unwrap()
        .to_podxt_payload()
        .unwrap();
    let mut dump = vec![0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a];
    dump.extend(payload);
    dump.push(0xf7);
    let slots = Location::all(&BankKind::ALL);
    for slot in slots {
        folder.file(&podxt_entry_name(slot), &dump).unwrap();
    }
    let directory = folder.finish(true).unwrap();
    let backup = directory.to_str().unwrap();
    let extract = temp.path().join("saved.l6a");
    let output = extract.to_str().unwrap();
    let list = success(cli(["backup-list", backup]));
    assert_eq!(list.lines().count(), 299);
    assert!(list.contains("Saved tone"));
    let slot = success(cli(["backup-list", backup, "2:1"]));
    assert_eq!(slot.lines().count(), 1);
    assert!(slot.starts_with("2:1\t"));

    success(cli(["backup-extract", backup, output, "2:1"]));
    let saved = PodTone::parse(fs::read(&extract).unwrap()).unwrap();
    assert_eq!(saved.container().tag(), "L6AS");
    assert_eq!(saved.name(), "Saved tone");

    let damaged = temp.path().join("damaged-backup");
    let manifest = fs::read_to_string(directory.join("MANIFEST.sha256")).unwrap();
    let first_slot = podxt_entry_name(Location::new(BankKind::Tones, 0).unwrap());
    for line in manifest.lines() {
        let (_, name) = line.split_once("  ").unwrap();
        let destination = damaged.join(name);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        let bytes = if name == first_slot {
            b"damaged".to_vec()
        } else {
            fs::read(directory.join(name)).unwrap()
        };
        fs::write(destination, bytes).unwrap();
    }
    fs::write(damaged.join("MANIFEST.sha256"), manifest).unwrap();
    refusal(
        cli(["backup-list", damaged.to_str().unwrap()]),
        "does not match MANIFEST.sha256",
    );
}

#[test]
fn volume_pedal_edits_the_file_value_and_reserved_p5_rows_are_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.l6t");
    let edited = temp.path().join("edited.l6t");
    let input = input.to_str().unwrap();
    let edited = edited.to_str().unwrap();
    success(cli(["new-tone", input]));
    let controls = success(cli(["controls", input]));
    assert!(controls.contains("VOL_PEDAL_LEVEL"), "{controls}");
    success(cli([
        "edit",
        input,
        edited,
        "--set",
        "VOL_PEDAL_LEVEL",
        "42",
    ]));
    let tone = PodTone::parse(fs::read(edited).unwrap()).unwrap();
    let level = tone.editor_control("VOL_PEDAL_LEVEL", 0).unwrap();
    assert_eq!(level.displayed(level.bits.unwrap()), Some(42.0));
    assert_eq!(tone.to_podxt_payload().unwrap()[39], 127);
    for key in ["MOD_PARAM5", "DELAY_PARAM5"] {
        assert!(!controls.contains(key), "{controls}");
        let rejected = temp.path().join(format!("{key}.l6t"));
        let result = cli([
            "edit",
            input,
            rejected.to_str().unwrap(),
            "--set",
            key,
            "42",
        ]);
        assert!(!result.status.success(), "{result:?}");
        assert!(!rejected.exists());
    }
}

#[test]
fn podxt_global_popups_have_offline_views() {
    assert!(!cli(["practice"]).status.success());
    let globals = success(cli(["global-settings"]));
    assert!(globals.contains("18\tUI mode"));
    assert_eq!(
        success(cli(["global-settings", "18=65535", "1=-"])),
        "clip status · No reply\nUI mode · -1\n"
    );
    for (args, expected) in [
        (&["global-settings", "255=0"][..], "Unknown global ID"),
        (
            &["global-settings", "1=0", "1=-"][..],
            "Duplicate global ID",
        ),
        (&["global-settings", "1=65536"][..], "unsigned 16-bit"),
        (&["live-diagnostics", "--controls"][..], "Usage:"),
        (&["store-destinations", "4"][..], "Choose tones"),
        (
            &["backup-list", "capture", "--bank"][..],
            "one-based BANK:TONE",
        ),
    ] {
        let output = cli(args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        refusal(output, expected);
    }
}

#[test]
fn locker_library_cli_copies_a_selected_tone_and_exports_original_columns() {
    let temp = tempfile::tempdir().unwrap();
    let file = |name: &str| temp.path().join(name).to_str().unwrap().to_owned();
    let empty = file("empty.l6c");
    let tone = file("source.l6t");
    let set = file("set.l6c");
    let renamed = file("renamed.l6c");
    let html = file("set.html");

    success(cli(["library", "new", &empty]));
    success(cli(["new-tone", &tone, "Stage Tone"]));
    let source = fs::read(&tone).unwrap();
    success(cli(["library", "insert", &empty, &set, "1:1", &tone]));
    success(cli([
        "library",
        "rename",
        &set,
        &renamed,
        "1",
        "Set & guests",
    ]));
    assert!(success(cli(["library", "preview", &renamed, "1:1"])).contains("Stage Tone"));
    success(cli([
        "save-selected",
        &renamed,
        temp.path().to_str().unwrap(),
        "1:1",
    ]));
    assert_eq!(fs::read(file("Stage Tone.l6t")).unwrap(), source);
    success(cli(["library", "export", &renamed, &html]));
    let text = fs::read_to_string(html).unwrap();
    assert!(text.contains("Set &amp; guests"));
    assert!(text.contains("<th>Name</th><th>Notes</th>"));
    assert_eq!(fs::read(tone).unwrap(), source);
}

#[test]
fn podxt_file_export_keeps_notes_in_standalone_and_ordered_library_html() {
    use variax_workbench::pod_preset::{new_podxt_bundle, pod_bundle_from_tones};

    let temp = tempfile::tempdir().unwrap();
    let file = |name: &str| temp.path().join(name).to_str().unwrap().to_owned();
    let mut tone = PodTone::new_podxt_tone("Open & <tone>").unwrap();
    tone.set_metadata(
        PodMetadata::Notes,
        "First & <note>\rSecond line\r\nThird line\nFourth line",
    )
    .unwrap();
    let collection = pod_bundle_from_tones(
        false,
        &[
            ("First & set", vec![tone.clone()]),
            ("Empty folder", vec![]),
            ("Second <set>", vec![tone.clone(), tone.clone()]),
        ],
    )
    .unwrap();
    let fixed = new_podxt_bundle(true).unwrap();
    tone.save_copy(Path::new(&file("tone.l6t"))).unwrap();
    collection.save_copy(Path::new(&file("set.l6c"))).unwrap();
    fixed.save_copy(Path::new(&file("fixed.l6b"))).unwrap();

    for (input, output) in [
        ("tone.l6t", "tone.html"),
        ("set.l6c", "set.html"),
        ("fixed.l6b", "fixed.html"),
    ] {
        let (input, output) = (file(input), file(output));
        let source = fs::read(&input).unwrap();
        success(cli(["export", &input, &output]));
        let html = fs::read(&output).unwrap();
        assert!(
            String::from_utf8_lossy(&html).contains("<th>Location</th><th>Name</th><th>Notes</th>")
        );
        refusal(cli(["export", &input, &output]), "exist");
        assert_eq!(fs::read(&output).unwrap(), html);
        refusal(cli(["export", &input, &input]), "exist");
        assert_eq!(fs::read(input).unwrap(), source);
    }

    let tone_row = "<td>1</td><td>Open &amp; &lt;tone&gt;</td><td>First &amp; &lt;note&gt;<br>Second line<br>Third line<br>Fourth line</td>";
    let standalone = fs::read_to_string(file("tone.html")).unwrap();
    assert!(standalone.contains(tone_row));
    assert_eq!(standalone.matches("<tr><td>").count(), 1);
    assert!(!standalone.contains("colspan"));

    let collection = fs::read_to_string(file("set.html")).unwrap();
    let ordered = [
        "First &amp; set",
        tone_row,
        "Empty folder",
        "Second &lt;set&gt;",
        tone_row,
        "<td>2</td>",
    ];
    let mut remaining = collection.as_str();
    for expected in ordered {
        remaining = remaining
            .split_once(expected)
            .unwrap_or_else(|| panic!("missing {expected}"))
            .1;
    }

    let fixed = fs::read_to_string(file("fixed.html")).unwrap();
    for label in ["<td>1A</td>", "<td>Amp 0</td>", "<td>FX1</td>"] {
        assert!(fixed.contains(label), "{label}");
    }
    assert_eq!(fixed.matches("colspan").count(), 3);
}

#[test]
fn guitar_xt_file_commands_preserve_bytes_and_only_translate_on_request() {
    let temp = tempfile::tempdir().unwrap();
    let path = |name: &str| temp.path().join(name).to_str().unwrap().to_owned();
    let input = path("Private-source.l6t");
    let copy = path("copy.l6t");
    let live = path("Private-converted.l6t");
    let generated = PodTone::new_podxt_tone("Private Tone")
        .unwrap()
        .into_bytes();
    let target = generated.windows(4).position(|tag| tag == b"PINF").unwrap() + 12;
    let mut expected_live = generated;
    expected_live[target + 68..target + 72].copy_from_slice(&[3, 6, 5, 4]);
    expected_live.extend_from_slice(b"XTRA\0\0\0\x03abc\xa5");
    let length = (expected_live.len() - 8) as u32;
    expected_live[4..8].copy_from_slice(&length.to_be_bytes());

    for (device_id, label) in [
        (0x0003_0002u32, "PODxt"),
        (0x0003_0005, "PODxt Pro"),
        (0x0003_000a, "PODxt Live"),
    ] {
        let mut source = expected_live.clone();
        source[target..target + 4].copy_from_slice(&device_id.to_be_bytes());
        fs::write(&input, &source).unwrap();
        let report = success(cli(["inspect", &input]));
        assert!(report.contains(&format!("family\t{label}\n")));
        assert!(report.contains(&format!("device\t{device_id:08x}\n")));
        assert!(report.contains("version\t03060504\n"));
        success(cli(["copy", &input, &copy]));
        assert_eq!(fs::read(&copy).unwrap(), source);
        success(cli(["convert-to-live", &input, &live]));
        assert_eq!(fs::read(&live).unwrap(), expected_live);
        refusal(cli(["convert-to-live", &input, &live]), &live);
        refusal(cli(["convert-to-live", &input, &input]), &input);
        assert_eq!(fs::read(&input).unwrap(), source);
        assert_eq!(fs::read(&live).unwrap(), expected_live);
        fs::remove_file(&copy).unwrap();
        fs::remove_file(&live).unwrap();
    }

    expected_live[target..target + 4].copy_from_slice(&0x0003_0006u32.to_be_bytes());
    fs::write(&input, expected_live).unwrap();
    refusal(cli(["inspect", &input]), "00030006");
    refusal(cli(["copy", &input, &copy]), "00030006");
    refusal(cli(["convert-to-live", &input, &live]), "00030006");
    refusal(
        cli(["convert-to-live", "missing.l6t", "--cancel"]),
        "Cancelled.",
    );
    assert!(!Path::new(&copy).exists());
    assert!(!Path::new(&live).exists());
}

#[test]
fn explicit_live_conversion_logs_redacted_file_action_and_outcome() {
    use variax_workbench::session_log::{DEFAULT_LEVEL, Severity};

    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("Private-input.l6t");
    let output = temp.path().join("Private-output.l6t");
    let run = || {
        workbench_command!("variax-workbench", temp.path())
            .args(["podxt", "convert-to-live"])
            .arg(&input)
            .arg(&output)
            .output()
            .unwrap()
    };

    fs::write(
        &input,
        PodTone::new_podxt_tone("Private Tone").unwrap().as_bytes(),
    )
    .unwrap();
    success(run());
    refusal(run(), "Private-output.l6t");
    let logs = temp.path().join("test-home/Documents/Variax Workbench/log");
    let log: String = fs::read_dir(logs)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| fs::read_to_string(entry.path()).unwrap())
        .collect();
    assert!(!log.contains("Private"), "{log}");
    assert!(log.contains("\"success\":false"), "{log}");
    if DEFAULT_LEVEL == Severity::Trace {
        assert!(
            log.contains("\"podxt_action\":\"convert_tone_to_live\""),
            "{log}"
        );
        assert!(log.contains("\"disposition\":\"applied\""), "{log}");
        assert!(log.contains("\"disposition\":\"failed\""), "{log}");
    }
}

#[test]
fn delay_heads_cli_inspection_shows_fuzzy_choice_without_writing() {
    use variax_workbench::pod_preset::DelayHeadsSelection;
    let dir = tempfile::tempdir().unwrap();
    for model in [0x0202_0005u32, 0x0202_000c] {
        let mut bytes = include_bytes!("../fixtures/podxt-delay-heads-synthetic.l6t").to_vec();
        let model_pos = bytes
            .windows(4)
            .position(|w| w == 0x0202_0005u32.to_be_bytes())
            .unwrap();
        bytes[model_pos..model_pos + 4].copy_from_slice(&model.to_be_bytes());
        let record = [0x3f, 0x10, 0, 2, 0, 0, 0, 1];
        let offset = bytes
            .windows(record.len())
            .rposition(|w| w == record)
            .unwrap();
        bytes[offset + 8..offset + 12].copy_from_slice(&0.6f32.to_bits().to_be_bytes());
        let source = dir.path().join(format!("{model:x}.l6t"));
        let output = dir.path().join(format!("{model:x}-out.l6t"));
        fs::write(&source, &bytes).unwrap();
        let variax_workbench::pod_preset::DelayHeadsDisplay::Unique(display) =
            DelayHeadsSelection::display_for_bits(0.6f32.to_bits())
        else {
            panic!("expected unique selection")
        };
        let listing = success(cli([
            "controls",
            source.to_str().unwrap(),
            "--block",
            "delay",
        ]));
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with("DELAY_PARAM3\t")
                    && line.contains(&format!("0x3f19999a ({})", display.label()))),
            "{listing}"
        );
        assert_eq!(fs::read(&source).unwrap(), bytes);
        refusal(
            cli([
                "edit",
                source.to_str().unwrap(),
                "--cancel",
                "--choice",
                "DELAY_PARAM3",
                &format!("0x{:x}", display.float_bits()),
            ]),
            "Cancelled",
        );
        assert_eq!(fs::read(&source).unwrap(), bytes);
        success(cli([
            "edit",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "DELAY_PARAM3",
            &format!("0x{:x}", display.float_bits()),
        ]));
        let edited = PodTone::parse(fs::read(output).unwrap()).unwrap();
        assert_eq!(
            edited.delay_heads_selection().unwrap(),
            variax_workbench::pod_preset::DelayAssociationValue::Known(display)
        );
        assert_eq!(fs::read(source).unwrap(), bytes);
        for raw in [f32::INFINITY.to_bits(), f32::MAX.to_bits()] {
            let mut tied = bytes.clone();
            tied[offset + 8..offset + 12].copy_from_slice(&raw.to_be_bytes());
            let path = dir.path().join(format!("{model:x}-{raw:x}.l6t"));
            fs::write(&path, &tied).unwrap();
            let listing = success(cli([
                "controls",
                path.to_str().unwrap(),
                "--block",
                "delay",
            ]));
            assert!(
                listing
                    .lines()
                    .any(|line| line.starts_with("DELAY_PARAM3\t")
                        && line.contains(&format!("{raw:#x} (ambiguous HEADS)"))),
                "{listing}"
            );
            assert_eq!(fs::read(path).unwrap(), tied);
        }
    }
}

#[test]
fn echo_platter_heads_cli_changes_only_the_last_matching_value_word() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("echo-platter.l6t");
    let output = dir.path().join("edited.l6t");
    let mut original = include_bytes!("../fixtures/podxt-delay-heads-synthetic.l6t").to_vec();
    let model_offset = original
        .windows(4)
        .position(|word| word == 0x0202_0005_u32.to_be_bytes())
        .unwrap();
    original[model_offset..model_offset + 4].copy_from_slice(&0x0202_000c_u32.to_be_bytes());
    let marker = [0x3f, 0x10, 0, 2, 0, 0, 0, 1];
    let value_offset = original
        .windows(marker.len())
        .rposition(|window| window == marker)
        .unwrap()
        + marker.len();
    fs::write(&source, &original).unwrap();
    success(cli([
        "edit",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--choice",
        "DELAY_PARAM3",
        "0x3f7efdfc",
    ]));
    let mut expected = original.clone();
    expected[value_offset..value_offset + 4].copy_from_slice(&0x3f7e_fdfc_u32.to_be_bytes());
    assert_eq!(fs::read(&output).unwrap(), expected);
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn delay_heads_cli_matches_editor_setter_and_preserves_files() {
    use variax_workbench::pod_preset::DelayHeadsSelection;
    let original = include_bytes!("../fixtures/podxt-delay-heads-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    let output = dir.path().join("output.l6t");
    fs::write(&source, original).unwrap();
    let mut expected = PodTone::parse(original.to_vec()).unwrap();
    let choice = DelayHeadsSelection::OneTwoThreeFour;
    expected.set_delay_heads_selection(choice).unwrap();
    let bits = format!("0x{:x}", choice.float_bits());
    let args = || {
        [
            "edit",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "DELAY_PARAM3",
            bits.as_str(),
        ]
    };
    success(cli(args()));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
    let noop = dir.path().join("noop.l6t");
    success(cli([
        "edit",
        output.to_str().unwrap(),
        noop.to_str().unwrap(),
        "--choice",
        "DELAY_PARAM3",
        bits.as_str(),
    ]));
    assert_eq!(fs::read(&noop).unwrap(), expected.as_bytes());
    refusal(cli(args()), "exists");
    assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
    fs::remove_file(&output).unwrap();
    let mut invalid = original.to_vec();
    let marker = [0x3f, 0x10, 0, 2, 0, 0, 0, 1];
    let offset = invalid
        .windows(marker.len())
        .rposition(|part| part == marker)
        .unwrap()
        + marker.len();
    invalid[offset..offset + 4].copy_from_slice(&f32::NAN.to_bits().to_be_bytes());
    fs::write(&source, &invalid).unwrap();
    refusal(cli(args()), "non-finite");
    assert!(!output.exists());
    assert_eq!(fs::read(&source).unwrap(), invalid);
}

#[test]
fn delay_bits_cli_inspection_and_cancel_preserve_raw_values() {
    use variax_workbench::pod_preset::{DelayAssociationValue, DelayBitsSelection};
    let dir = tempfile::tempdir().unwrap();
    let mut original = include_bytes!("../fixtures/podxt-delay-bits-synthetic.l6t").to_vec();
    let marker = [0x3f, 0x10, 0, 3, 0, 0, 0, 1];
    let offset = original
        .windows(marker.len())
        .rposition(|w| w == marker)
        .unwrap()
        + marker.len();
    for (raw, expected) in [
        (0.6f32.to_bits(), "0x3f19999a (8)"),
        (f32::INFINITY.to_bits(), "0x7f800000 (ambiguous BITS)"),
        (f32::MAX.to_bits(), "0x7f7fffff (ambiguous BITS)"),
    ] {
        original[offset..offset + 4].copy_from_slice(&raw.to_be_bytes());
        let input = dir.path().join(format!("{raw:x}.l6t"));
        fs::write(&input, &original).unwrap();
        let listing = success(cli([
            "controls",
            input.to_str().unwrap(),
            "--block",
            "delay",
        ]));
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with("DELAY_PARAM4\t") && line.contains(expected)),
            "{listing}"
        );
        refusal(
            cli([
                "edit",
                input.to_str().unwrap(),
                "--cancel",
                "--choice",
                "DELAY_PARAM4",
                &format!("0x{:x}", DelayBitsSelection::Eight.float_bits()),
            ]),
            "Cancelled",
        );
        assert_eq!(fs::read(&input).unwrap(), original);
        if raw == 0.6f32.to_bits() {
            let output = dir.path().join("edited.l6t");
            success(cli([
                "edit",
                input.to_str().unwrap(),
                output.to_str().unwrap(),
                "--choice",
                "DELAY_PARAM4",
                &format!("0x{:x}", DelayBitsSelection::Eight.float_bits()),
            ]));
            assert_eq!(
                PodTone::parse(fs::read(output).unwrap())
                    .unwrap()
                    .delay_bits_selection()
                    .unwrap(),
                DelayAssociationValue::Known(DelayBitsSelection::Eight)
            );
        }
    }
}

#[test]
fn delay_bits_all_cli_choices_match_gui_setter_and_preserve_files() {
    use variax_workbench::pod_preset::DelayBitsSelection;
    let original = include_bytes!("../fixtures/podxt-delay-bits-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    fs::write(&source, original).unwrap();
    for choice in DelayBitsSelection::ALL {
        let output = dir.path().join(format!("{}.l6t", choice.label()));
        let noop = dir.path().join(format!("noop-{}.l6t", choice.label()));
        let bits = format!("0x{:x}", choice.float_bits());
        let args = |input: &Path, target: &Path| {
            [
                "edit".to_owned(),
                input.display().to_string(),
                target.display().to_string(),
                "--choice".to_owned(),
                "DELAY_PARAM4".to_owned(),
                bits.clone(),
            ]
        };
        let mut expected = PodTone::parse(original.to_vec()).unwrap();
        expected.set_delay_bits_selection(choice).unwrap();
        success(cli(args(&source, &output)));
        assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        success(cli(args(&output, &noop)));
        assert_eq!(fs::read(&noop).unwrap(), expected.as_bytes());
        refusal(cli(args(&source, &output)), "exists");
        assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    let mut invalid = original.to_vec();
    let marker = [0x3f, 0x10, 0, 3, 0, 0, 0, 1];
    let offset = invalid
        .windows(marker.len())
        .rposition(|part| part == marker)
        .unwrap()
        + marker.len();
    for bits in [
        f32::NAN.to_bits(),
        f32::INFINITY.to_bits(),
        f32::NEG_INFINITY.to_bits(),
    ] {
        invalid[offset..offset + 4].copy_from_slice(&bits.to_be_bytes());
        fs::write(&source, &invalid).unwrap();
        let output = dir.path().join("rejected.l6t");
        refusal(
            cli([
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                "--choice",
                "DELAY_PARAM4",
                "0x3f7efdfc",
            ]),
            "non-finite",
        );
        assert!(!output.exists());
        assert_eq!(fs::read(&source).unwrap(), invalid);
    }
}

#[test]
fn delay_bits_cli_rejects_wrong_model_target_and_version() {
    let original = include_bytes!("../fixtures/podxt-delay-bits-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    for case in ["model", "target", "version"] {
        let mut bytes = original.to_vec();
        let pinf = bytes.windows(4).position(|part| part == b"PINF").unwrap();
        match case {
            "model" => {
                let offset = bytes
                    .windows(4)
                    .position(|part| part == 0x0202_000du32.to_be_bytes())
                    .unwrap();
                bytes[offset..offset + 4].copy_from_slice(&0x0202_0005u32.to_be_bytes());
            }
            "target" => bytes[pinf + 12..pinf + 16].copy_from_slice(&0x0003_0005u32.to_be_bytes()),
            "version" => bytes[pinf + 80..pinf + 84].copy_from_slice(&0u32.to_be_bytes()),
            _ => unreachable!(),
        }
        let source = dir.path().join(format!("{case}.l6t"));
        let target = dir.path().join(format!("{case}-output.l6t"));
        fs::write(&source, &bytes).unwrap();
        let result = cli([
            "edit",
            source.to_str().unwrap(),
            target.to_str().unwrap(),
            "--choice",
            "DELAY_PARAM4",
            "0x3f7efdfc",
        ]);
        assert!(!result.status.success(), "{case}: {result:?}");
        assert!(!target.exists(), "{case}");
        assert_eq!(fs::read(source).unwrap(), bytes);
    }
}

#[test]
fn delay_bits_dispatch_keeps_other_models_numeric_control() {
    let original = include_bytes!("../fixtures/podxt-delay-heads-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("other-model.l6t");
    let output = dir.path().join("edited.l6t");
    fs::write(&source, original).unwrap();
    success(cli([
        "edit",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--set",
        "DELAY_PARAM4",
        "42",
    ]));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(output.exists());
}

#[test]
fn stomp_wave_cli_fuzzy_display_preserves_all_eight_models_and_cancel() {
    use variax_workbench::pod_preset::{STOMP_SYNTH_WAVE_MODEL_IDS, StompWaveSelection};
    let dir = tempfile::tempdir().unwrap();
    for model in STOMP_SYNTH_WAVE_MODEL_IDS {
        let mut bytes = include_bytes!("../fixtures/podxt-stomp-wave-synthetic.l6t").to_vec();
        let model_pos = bytes
            .windows(8)
            .position(|part| part == [0x02, 0x0a, 0, 1, 0, 2, 0, 3])
            .unwrap();
        bytes[model_pos..model_pos + 4].copy_from_slice(&model.to_be_bytes());
        let marker = [0x3f, 0x10, 0, 1, 0, 0, 0, 1];
        let offset = model_pos
            + bytes[model_pos..]
                .windows(marker.len())
                .position(|part| part == marker)
                .unwrap()
            + marker.len();
        bytes[offset..offset + 4].copy_from_slice(&0.6f32.to_bits().to_be_bytes());
        let input = dir.path().join(format!("{model:x}.l6t"));
        let output = dir.path().join(format!("{model:x}-out.l6t"));
        fs::write(&input, &bytes).unwrap();
        let listing = success(cli([
            "controls",
            input.to_str().unwrap(),
            "--block",
            "stomp",
        ]));
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with("STOMP_PARAM2\t")
                    && line.contains("0x3f19999a (WAVE 5)")),
            "{listing}"
        );
        refusal(
            cli([
                "edit",
                input.to_str().unwrap(),
                "--cancel",
                "--choice",
                "STOMP_PARAM2",
                &format!("0x{:x}", StompWaveSelection::Wave5.float_bits()),
            ]),
            "Cancelled",
        );
        assert_eq!(fs::read(&input).unwrap(), bytes);
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "STOMP_PARAM2",
            &format!("0x{:x}", StompWaveSelection::Wave5.float_bits()),
        ]));
        let edited = PodTone::parse(fs::read(output).unwrap()).unwrap();
        assert_eq!(
            edited.stomp_wave_selection().unwrap(),
            variax_workbench::pod_preset::StompWaveValue::Known(StompWaveSelection::Wave5)
        );
        for raw in [f32::INFINITY.to_bits(), f32::MAX.to_bits()] {
            let mut tied = bytes.clone();
            tied[offset..offset + 4].copy_from_slice(&raw.to_be_bytes());
            let tied_path = dir.path().join(format!("{model:x}-{raw:x}.l6t"));
            fs::write(&tied_path, &tied).unwrap();
            let listing = success(cli([
                "controls",
                tied_path.to_str().unwrap(),
                "--block",
                "stomp",
            ]));
            assert!(
                listing
                    .lines()
                    .any(|line| line.starts_with("STOMP_PARAM2\t")
                        && line.contains(&format!("{raw:#x} (ambiguous SYNWAVE)"))),
                "{listing}"
            );
            assert_eq!(fs::read(tied_path).unwrap(), tied);
        }
    }
}

#[test]
fn stomp_wave_all_cli_choices_match_gui_setter_and_preserve_files() {
    use variax_workbench::pod_preset::StompWaveSelection;
    let original = include_bytes!("../fixtures/podxt-stomp-wave-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    fs::write(&source, original).unwrap();
    for choice in StompWaveSelection::ALL {
        let output = dir.path().join(format!("{}.l6t", choice.label()));
        let noop = dir.path().join(format!("noop-{}.l6t", choice.label()));
        let bits = format!("0x{:x}", choice.float_bits());
        let args = |input: &Path, target: &Path| {
            [
                "edit".to_owned(),
                input.display().to_string(),
                target.display().to_string(),
                "--choice".to_owned(),
                "STOMP_PARAM2".to_owned(),
                bits.clone(),
            ]
        };
        let mut expected = PodTone::parse(original.to_vec()).unwrap();
        expected.set_stomp_wave_selection(choice).unwrap();
        success(cli(args(&source, &output)));
        assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        success(cli(args(&output, &noop)));
        assert_eq!(fs::read(&noop).unwrap(), expected.as_bytes());
        refusal(cli(args(&source, &output)), "exists");
        assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    let mut invalid = original.to_vec();
    let marker = [0x3f, 0x10, 0, 1, 0, 0, 0, 1, 0x3e, 0xcc, 0xcc, 0xcd];
    let offset = invalid
        .windows(marker.len())
        .rposition(|part| part == marker)
        .unwrap()
        + 8;
    for bits in [
        f32::NAN.to_bits(),
        f32::INFINITY.to_bits(),
        f32::NEG_INFINITY.to_bits(),
    ] {
        invalid[offset..offset + 4].copy_from_slice(&bits.to_be_bytes());
        fs::write(&source, &invalid).unwrap();
        let output = dir.path().join("rejected.l6t");
        refusal(
            cli([
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                "--choice",
                "STOMP_PARAM2",
                "0x3f60c183",
            ]),
            "non-finite",
        );
        assert!(!output.exists());
        assert_eq!(fs::read(&source).unwrap(), invalid);
    }
}

#[test]
fn stomp_wave_cli_rejects_wrong_model_target_and_version() {
    let original = include_bytes!("../fixtures/podxt-stomp-wave-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    for case in ["model", "target", "version"] {
        let mut bytes = original.to_vec();
        let pinf = bytes.windows(4).position(|part| part == b"PINF").unwrap();
        match case {
            "model" => {
                let offset = bytes
                    .windows(4)
                    .position(|part| part == 0x020a_0001u32.to_be_bytes())
                    .unwrap();
                bytes[offset..offset + 4].copy_from_slice(&0x020a_0000u32.to_be_bytes());
            }
            "target" => bytes[pinf + 12..pinf + 16].copy_from_slice(&0x0003_0005u32.to_be_bytes()),
            "version" => bytes[pinf + 80..pinf + 84].copy_from_slice(&0u32.to_be_bytes()),
            _ => unreachable!(),
        }
        let source = dir.path().join(format!("{case}.l6t"));
        let target = dir.path().join(format!("{case}-output.l6t"));
        fs::write(&source, &bytes).unwrap();
        let result = cli([
            "edit",
            source.to_str().unwrap(),
            target.to_str().unwrap(),
            "--choice",
            "STOMP_PARAM2",
            "0x3f60c183",
        ]);
        assert!(!result.status.success(), "{case}: {result:?}");
        assert!(!target.exists(), "{case}");
        assert_eq!(fs::read(source).unwrap(), bytes);
    }
}

#[test]
fn stomp_wave_accepts_eight_models_and_preserves_percent_and_harmony_dispatch() {
    use variax_workbench::pod_preset::{STOMP_SYNTH_WAVE_MODEL_IDS, StompWaveSelection};
    let original = include_bytes!("../fixtures/podxt-stomp-wave-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    for model in STOMP_SYNTH_WAVE_MODEL_IDS {
        let mut bytes = original.to_vec();
        let offset = bytes
            .windows(8)
            .position(|part| part == [0x02, 0x0a, 0, 1, 0, 2, 0, 3])
            .unwrap();
        bytes[offset..offset + 4].copy_from_slice(&model.to_be_bytes());
        let source = dir.path().join(format!("{model:x}.l6t"));
        let output = dir.path().join(format!("{model:x}-out.l6t"));
        fs::write(&source, &bytes).unwrap();
        let mut expected = PodTone::parse(bytes.clone()).unwrap();
        expected
            .set_stomp_wave_selection(StompWaveSelection::Wave8)
            .unwrap();
        success(cli([
            "edit",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            "STOMP_PARAM2",
            "0x3f60c183",
        ]));
        assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        assert_eq!(fs::read(&source).unwrap(), bytes);
    }
    let mut harmony = original.to_vec();
    let offset = harmony
        .windows(8)
        .position(|part| part == [0x02, 0x0a, 0, 1, 0, 2, 0, 3])
        .unwrap();
    harmony[offset..offset + 4].copy_from_slice(&0x020a_0009u32.to_be_bytes());
    let source = dir.path().join("harmony.l6t");
    let edited = dir.path().join("harmony-edit.l6t");
    let percent = dir.path().join("percent-edit.l6t");
    fs::write(&source, &harmony).unwrap();
    let listing = success(cli([
        "controls",
        source.to_str().unwrap(),
        "--block",
        "stomp",
    ]));
    let wave = listing
        .lines()
        .find(|line| line.starts_with("STOMP_PARAM4\t"))
        .unwrap();
    assert!(wave.contains("Wave"), "{wave}");
    assert!(
        !wave.contains("SYNWAVE") && !wave.contains("WAVE 5"),
        "{wave}"
    );
    success(cli([
        "edit",
        source.to_str().unwrap(),
        edited.to_str().unwrap(),
        "--choice",
        "STOMP_PARAM2",
        "0x3f7efdfc",
    ]));
    success(cli([
        "edit",
        source.to_str().unwrap(),
        percent.to_str().unwrap(),
        "--set",
        "STOMP_PARAM4",
        "42",
    ]));
    assert_eq!(fs::read(&source).unwrap(), harmony);
    assert_ne!(fs::read(&edited).unwrap(), harmony);
    assert_ne!(fs::read(&percent).unwrap(), harmony);
}

#[test]
fn stomp_harmony_cli_displays_fuzzy_values_and_preserves_cancelled_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut original = include_bytes!("../fixtures/podxt-stomp-harmony-synthetic.l6t").to_vec();
    let model = original
        .windows(8)
        .position(|w| w == [2, 10, 0, 9, 0, 2, 0, 3])
        .unwrap();
    let mut offsets = Vec::new();
    for id in [1u8, 2] {
        let marker = [0x3f, 0x10, 0, id, 0, 0, 0, 1];
        let offset = model
            + original[model..]
                .windows(marker.len())
                .position(|w| w == marker)
                .unwrap()
            + marker.len();
        original[offset..offset + 4].copy_from_slice(&0.7f32.to_bits().to_be_bytes());
        offsets.push(offset);
    }
    let source = dir.path().join("source.l6t");
    fs::write(&source, &original).unwrap();
    let listing = success(cli([
        "controls",
        source.to_str().unwrap(),
        "--block",
        "stomp",
    ]));
    for (key, label) in [("STOMP_PARAM2", "MIN3RD"), ("STOMP_PARAM3", "4TH")] {
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with(&format!("{key}\t"))
                    && line.contains(&format!("0x3f333333 ({label})"))),
            "{listing}"
        );
        refusal(
            cli([
                "edit",
                source.to_str().unwrap(),
                "--cancel",
                "--choice",
                key,
                "0x3f204081",
            ]),
            "Cancelled",
        );
        let output = dir.path().join(format!("{key}.l6t"));
        success(cli([
            "edit",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            "--choice",
            key,
            "0x3f204081",
        ]));
        assert_ne!(fs::read(output).unwrap(), original);
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    for raw in [f32::INFINITY.to_bits(), f32::MAX.to_bits()] {
        let mut tied = original.clone();
        for &offset in &offsets {
            tied[offset..offset + 4].copy_from_slice(&raw.to_be_bytes());
        }
        let input = dir.path().join(format!("{raw:x}.l6t"));
        fs::write(&input, &tied).unwrap();
        let listing = success(cli([
            "controls",
            input.to_str().unwrap(),
            "--block",
            "stomp",
        ]));
        for key in ["STOMP_PARAM2", "STOMP_PARAM3"] {
            assert!(
                listing
                    .lines()
                    .any(|line| line.starts_with(&format!("{key}\t"))
                        && line.contains("ambiguous HARMONY")),
                "{listing}"
            );
        }
        assert_eq!(fs::read(input).unwrap(), tied);
    }
}

#[test]
fn stomp_harmony_all_cli_choices_match_gui_setters() {
    use variax_workbench::pod_preset::{StompHarmony1M335Selection, StompHarmony1457Selection};
    let original = include_bytes!("../fixtures/podxt-stomp-harmony-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    fs::write(&source, original).unwrap();
    for control in 0..2 {
        for position in 0..9 {
            let mut expected = PodTone::parse(original.to_vec()).unwrap();
            let (key, bits) = if control == 0 {
                let choice = StompHarmony1M335Selection::ALL[position];
                expected.set_stomp_harmony_1m335_selection(choice).unwrap();
                ("STOMP_PARAM2", choice.float_bits())
            } else {
                let choice = StompHarmony1457Selection::ALL[position];
                expected.set_stomp_harmony_1457_selection(choice).unwrap();
                ("STOMP_PARAM3", choice.float_bits())
            };
            let value = format!("0x{bits:x}");
            let output = dir.path().join(format!("{control}-{position}.l6t"));
            let noop = dir.path().join(format!("{control}-{position}-noop.l6t"));
            let args = |input: &Path, target: &Path| {
                [
                    "edit".to_owned(),
                    input.display().to_string(),
                    target.display().to_string(),
                    "--choice".to_owned(),
                    key.to_owned(),
                    value.clone(),
                ]
            };
            success(cli(args(&source, &output)));
            assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
            success(cli(args(&output, &noop)));
            assert_eq!(fs::read(&noop).unwrap(), expected.as_bytes());
            refusal(cli(args(&source, &output)), "exists");
            assert_eq!(fs::read(&source).unwrap(), original);
            assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
        }
    }
}

#[test]
fn stomp_harmony_cli_rejects_nonfinite_duplicate_and_invalid_admission() {
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(0xa5);
        }
        out
    }
    fn parm(id: u32, bits: u32) -> Vec<u8> {
        let mut data = (0x3f10_0000 | id).to_be_bytes().to_vec();
        data.extend_from_slice(&1u32.to_be_bytes());
        data.extend_from_slice(&bits.to_be_bytes());
        chunk(b"PARM", &data)
    }
    let original = include_bytes!("../fixtures/podxt-stomp-harmony-synthetic.l6t");
    let pinf = original
        .windows(4)
        .position(|part| part == b"PINF")
        .unwrap();
    let info = &original[pinf + 8..pinf + 88];
    let dir = tempfile::tempdir().unwrap();
    for target in 1u32..=2 {
        for case in ["nan", "infinity", "duplicate", "model", "target", "version"] {
            let mut info = info.to_vec();
            if case == "target" {
                info[4..8].copy_from_slice(&0x0003_0005u32.to_be_bytes());
            }
            if case == "version" {
                info[72..76].copy_from_slice(&0u32.to_be_bytes());
            }
            let model_id = if case == "model" {
                0x020a_0000u32
            } else {
                0x020a_0009u32
            };
            let mut minf = model_id.to_be_bytes().to_vec();
            minf.extend_from_slice(&0x0002_0003u32.to_be_bytes());
            minf.extend_from_slice(&[1, 2, 3, 4]);
            let mut model = b"MODL".to_vec();
            model.extend(chunk(b"MINF", &minf));
            for id in 1..=2 {
                let bits = if id == target && case == "nan" {
                    f32::NAN.to_bits()
                } else if id == target && case == "infinity" {
                    f32::INFINITY.to_bits()
                } else {
                    0x3f00_0000
                };
                model.extend(parm(id, bits));
            }
            if case == "duplicate" {
                model.extend(parm(target, 0x3f00_0000));
            }
            let mut patch = b"PATC".to_vec();
            patch.extend(chunk(b"LIST", &model));
            let mut form = b"L6AS".to_vec();
            form.extend(chunk(b"PINF", &info));
            form.extend(chunk(b"LIST", &patch));
            let bytes = chunk(b"FORM", &form);
            let source = dir.path().join(format!("{target}-{case}.l6t"));
            let output = dir.path().join(format!("{target}-{case}-out.l6t"));
            fs::write(&source, &bytes).unwrap();
            let key = if target == 1 {
                "STOMP_PARAM2"
            } else {
                "STOMP_PARAM3"
            };
            let result = cli([
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                "--choice",
                key,
                "0x3f60c183",
            ]);
            assert!(!result.status.success(), "{target} {case}: {result:?}");
            assert!(!output.exists());
            assert_eq!(fs::read(source).unwrap(), bytes);
        }
    }
}

#[test]
fn whammy_cli_inspects_source_labels_without_changing_tone() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t").to_vec();
    let model = bytes
        .windows(8)
        .position(|w| w == [2, 10, 0, 14, 0, 2, 0, 3])
        .unwrap();
    let mut offsets = Vec::new();
    for (id, value) in [(2u8, 0.75f32), (3, 0.25)] {
        let marker = [0x3f, 0x10, 0, id, 0, 0, 0, 1];
        let offset = model
            + bytes[model..]
                .windows(marker.len())
                .position(|w| w == marker)
                .unwrap()
            + marker.len();
        bytes[offset..offset + 4].copy_from_slice(&value.to_bits().to_be_bytes());
        offsets.push(offset);
    }
    let input = dir.path().join("whammy.l6t");
    fs::write(&input, &bytes).unwrap();
    let listing = success(cli([
        "controls",
        input.to_str().unwrap(),
        "--block",
        "stomp",
    ]));
    for (key, label) in [("STOMP_PARAM3", "+16"), ("STOMP_PARAM4", "-16")] {
        assert!(
            listing
                .lines()
                .any(|line| line.starts_with(&format!("{key}\t"))
                    && line.contains(&format!("Line6Edit: {label}"))),
            "{listing}"
        );
        refusal(
            cli([
                "edit",
                input.to_str().unwrap(),
                "--cancel",
                "--set",
                key,
                "0.5",
            ]),
            "Cancelled",
        );
        assert_eq!(fs::read(&input).unwrap(), bytes);
    }
    for raw in [
        f32::NAN.to_bits(),
        f32::INFINITY.to_bits(),
        1.5f32.to_bits(),
    ] {
        let mut invalid = bytes.clone();
        invalid[offsets[0]..offsets[0] + 4].copy_from_slice(&raw.to_be_bytes());
        let path = dir.path().join(format!("{raw:x}.l6t"));
        fs::write(&path, &invalid).unwrap();
        let listing = success(cli([
            "controls",
            path.to_str().unwrap(),
            "--block",
            "stomp",
        ]));
        assert!(
            !listing
                .lines()
                .filter(|line| line.starts_with("STOMP_PARAM3\t"))
                .any(|line| line.contains("Line6Edit:")),
            "{listing}"
        );
        assert_eq!(fs::read(path).unwrap(), invalid);
    }
}

#[test]
fn whammy_normalized_cli_uses_checked_knob_setter() {
    use variax_workbench::pod_preset::StompWhammyKnob;
    let original = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    fs::write(&source, original).unwrap();
    for (knob, flag) in [
        (StompWhammyKnob::Heel, "--whammy-heel"),
        (StompWhammyKnob::Toe, "--whammy-toe"),
    ] {
        for (i, position) in [
            0.0f32,
            0.25,
            0.5,
            0.75,
            1.0,
            f32::from_bits(0x3c80_8080),
            f32::from_bits(0x3c80_8081),
            f32::from_bits(0x3c80_8082),
        ]
        .into_iter()
        .enumerate()
        {
            let output = dir.path().join(format!("{flag}-{i}.l6t"));
            let position = position.to_string();
            let mut expected = PodTone::parse(original.to_vec()).unwrap();
            expected
                .set_stomp_whammy_knob_position(knob, position.parse().unwrap())
                .unwrap();
            let args = [
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                flag,
                &position,
            ];
            success(cli(args));
            assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
            let noop = dir.path().join(format!("{flag}-{i}-noop.l6t"));
            success(cli([
                "edit",
                output.to_str().unwrap(),
                noop.to_str().unwrap(),
                flag,
                &position,
            ]));
            assert_eq!(fs::read(noop).unwrap(), expected.as_bytes());
            refusal(cli(args), "exists");
            assert_eq!(fs::read(&output).unwrap(), expected.as_bytes());
            assert_eq!(fs::read(&source).unwrap(), original);
        }
        for invalid in ["NaN", "inf", "-0.01", "1.01"] {
            let output = dir.path().join("invalid.l6t");
            let result = cli([
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                flag,
                invalid,
            ]);
            assert!(!result.status.success(), "{flag} {invalid}: {result:?}");
            assert!(!output.exists());
        }
    }
}

#[test]
fn whammy_normalized_cli_rejects_invalid_existing_and_admission() {
    let original = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    for (parm, flag) in [(2u32, "--whammy-heel"), (3u32, "--whammy-toe")] {
        for case in [
            "nan",
            "infinity",
            "out-of-range",
            "model",
            "target",
            "version",
        ] {
            let mut bytes = original.to_vec();
            let pinf = bytes.windows(4).position(|part| part == b"PINF").unwrap();
            let model = bytes
                .windows(8)
                .position(|part| part == [2, 10, 0, 14, 0, 2, 0, 3])
                .unwrap();
            let marker = (0x3f10_0000 | parm).to_be_bytes();
            let value = model
                + bytes[model..]
                    .windows(4)
                    .position(|part| part == marker)
                    .unwrap()
                + 8;
            match case {
                "nan" => bytes[value..value + 4].copy_from_slice(&f32::NAN.to_bits().to_be_bytes()),
                "infinity" => {
                    bytes[value..value + 4].copy_from_slice(&f32::INFINITY.to_bits().to_be_bytes())
                }
                "out-of-range" => {
                    bytes[value..value + 4].copy_from_slice(&1.5f32.to_bits().to_be_bytes())
                }
                "model" => bytes[model..model + 4].copy_from_slice(&0x020a_0009u32.to_be_bytes()),
                "target" => {
                    bytes[pinf + 12..pinf + 16].copy_from_slice(&0x0003_0005u32.to_be_bytes())
                }
                "version" => bytes[pinf + 80..pinf + 84].copy_from_slice(&0u32.to_be_bytes()),
                _ => unreachable!(),
            }
            let source = dir.path().join(format!("{parm}-{case}.l6t"));
            let output = dir.path().join(format!("{parm}-{case}-out.l6t"));
            fs::write(&source, &bytes).unwrap();
            let result = cli([
                "edit",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
                flag,
                "0.5",
            ]);
            assert!(!result.status.success(), "{flag} {case}: {result:?}");
            assert!(!output.exists());
            assert_eq!(fs::read(source).unwrap(), bytes);
        }
    }
}

#[test]
fn whammy_formatted_cli_remains_distinct_from_normalized_position() {
    let original = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6t");
    let formatted = dir.path().join("formatted.l6t");
    let normalized = dir.path().join("normalized.l6t");
    fs::write(&source, original).unwrap();
    success(cli([
        "edit",
        source.to_str().unwrap(),
        formatted.to_str().unwrap(),
        "--set",
        "STOMP_PARAM3",
        "0.5",
    ]));
    success(cli([
        "edit",
        source.to_str().unwrap(),
        normalized.to_str().unwrap(),
        "--whammy-heel",
        "0.5",
    ]));
    let formatted = PodTone::parse(fs::read(formatted).unwrap()).unwrap();
    let normalized = PodTone::parse(fs::read(normalized).unwrap()).unwrap();
    use variax_workbench::pod_preset::StompWhammyKnob;
    assert_eq!(
        formatted
            .stomp_whammy_knob_position(StompWhammyKnob::Heel)
            .unwrap()
            .to_bits(),
        0x3f00_8081
    );
    assert_eq!(
        normalized
            .stomp_whammy_knob_position(StompWhammyKnob::Heel)
            .unwrap()
            .to_bits(),
        0x3ef8_f8fa
    );
    assert_eq!(fs::read(source).unwrap(), original);
}

#[test]
fn librarian_fixed_bank_move_matches_editor_move_and_preserves_bytes() {
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(0xa5);
        }
        out
    }
    fn tone(name: u8, extras: usize) -> Vec<u8> {
        let mut bytes = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t").to_vec();
        bytes[8..12].copy_from_slice(b"L6PA");
        let pinf = bytes.windows(4).position(|part| part == b"PINF").unwrap() + 8;
        bytes[pinf + 8..pinf + 10].copy_from_slice(&u16::from(name).to_be_bytes());
        for _ in 0..extras {
            bytes.extend_from_slice(&chunk(b"EXTR", &[name, 0x55, 0x77]));
        }
        let length = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&length.to_be_bytes());
        bytes
    }
    fn bank(kind: &[u8; 4], name: u16, children: &[Vec<u8>]) -> Vec<u8> {
        let mut data = kind.to_vec();
        let mut info = vec![0; 68];
        info[4..6].copy_from_slice(&name.to_be_bytes());
        data.extend(chunk(b"BINF", &info));
        for child in children {
            data.extend_from_slice(child);
        }
        chunk(b"LIST", &data)
    }
    fn bundle(root: &[u8; 4], first_kind: &[u8; 4], children: &[Vec<u8>], other: &[u8]) -> Vec<u8> {
        let mut data = root.to_vec();
        data.extend(chunk(b"JUNK", &[1, 2, 3]));
        data.extend(bank(first_kind, 65, children));
        data.extend(bank(b"BANK", 66, &[other.to_vec()]));
        chunk(b"FORM", &data)
    }
    let tones = [tone(b'A', 0), tone(b'B', 1), tone(b'C', 2)];
    let other = tone(b'Z', 1);
    let before = chunk(b"BEFR", &[0x11, 0x22, 0x33]);
    let middle1 = chunk(b"MID1", &[0x44, 0x55, 0x66]);
    let middle2 = chunk(b"MID2", &[0x77, 0x88, 0x99]);
    let after = chunk(b"AFTR", &[0xaa, 0xbb, 0xcc]);
    let children = |order: [usize; 3]| {
        vec![
            before.clone(),
            tones[order[0]].clone(),
            middle1.clone(),
            tones[order[1]].clone(),
            middle2.clone(),
            tones[order[2]].clone(),
            after.clone(),
        ]
    };
    let original = bundle(b"L6BA", b"BANK", &children([0, 1, 2]), &other);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6b");
    fs::write(&source, &original).unwrap();
    for (from, to, order) in [(1, 3, [1, 2, 0]), (3, 1, [2, 0, 1]), (2, 2, [0, 1, 2])] {
        let editor = dir.path().join(format!("editor-{from}-{to}.l6b"));
        let library = dir.path().join(format!("library-{from}-{to}.l6b"));
        let from = format!("1:{from}");
        let final_pos = to.to_string();
        let target = format!("1:{to}");
        let input = source.to_str().unwrap();
        success(cli([
            "move",
            input,
            editor.to_str().unwrap(),
            &from,
            &final_pos,
        ]));
        let command = [
            "library",
            "move",
            input,
            library.to_str().unwrap(),
            &from,
            &target,
        ];
        success(cli(command));
        let expected = bundle(b"L6BA", b"BANK", &children(order), &other);
        assert_eq!(fs::read(&editor).unwrap(), expected);
        assert_eq!(fs::read(&library).unwrap(), expected);
        let reopened = PodBundleLibrary::parse(fs::read(&library).unwrap()).unwrap();
        assert_eq!(reopened.as_bytes(), expected);
        assert_eq!(reopened.tone(1, 0).unwrap().as_bytes(), other);
        refusal(cli(command), "exists");
        assert_eq!(fs::read(&library).unwrap(), expected);
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    let output = dir.path().join("rejected.l6b");
    for (from, to) in [("1:1", "1:9"), ("1:9", "1:1"), ("1:1", "2:1")] {
        let result = cli([
            "library",
            "move",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            from,
            to,
        ]);
        assert!(!result.status.success(), "{from} {to}: {result:?}");
        assert!(!output.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    let mut wrong_target = tones[0].clone();
    let pinf = wrong_target
        .windows(4)
        .position(|part| part == b"PINF")
        .unwrap();
    wrong_target[pinf + 12..pinf + 16].copy_from_slice(&0x0003_0005u32.to_be_bytes());
    let mut mixed = children([0, 1, 2]);
    mixed[1] = wrong_target;
    let mixed = bundle(b"L6BA", b"BANK", &mixed, &other);
    fs::write(&source, &mixed).unwrap();
    let result = cli([
        "library",
        "move",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "1:1",
        "1:2",
    ]);
    assert!(!result.status.success());
    assert!(!output.exists());
    assert_eq!(fs::read(&source).unwrap(), mixed);
    for (root, kind, unsupported_tone) in [
        (b"L6BA", b"FLDR", false),
        (b"L6CO", b"BANK", false),
        (b"L6BA", b"BANK", true),
    ] {
        let mut altered = tones[0].clone();
        if unsupported_tone {
            altered[8..12].copy_from_slice(b"L6AS");
        }
        let mut parts = children([0, 1, 2]);
        parts[1] = altered;
        let invalid = bundle(root, kind, &parts, &other);
        fs::write(&source, &invalid).unwrap();
        let result = cli([
            "library",
            "move",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            "1:1",
            "1:2",
        ]);
        assert!(!result.status.success(), "{root:?} {kind:?}: {result:?}");
        assert!(!output.exists());
        assert_eq!(fs::read(&source).unwrap(), invalid);
    }
}

#[test]
fn collection_folder_names_preserve_bytes_and_original_reload_rules() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6c");
    success(cli(["library", "new", source.to_str().unwrap()]));
    for (index, (name, expected)) in [
        (" ", " "),
        ("   ", " "),
        ("Tone  ", "Tone"),
        ("Tone\u{a0}", "Tone\u{a0}"),
    ]
    .into_iter()
    .enumerate()
    {
        let output = dir.path().join(format!("{index}.l6c"));
        success(cli([
            "library",
            "add-folder",
            source.to_str().unwrap(),
            output.to_str().unwrap(),
            name,
        ]));
        let bytes = fs::read(&output).unwrap();
        let info = bytes.windows(4).rposition(|part| part == b"BINF").unwrap();
        let mut encoded = vec![0; 64];
        for (unit, pair) in name.encode_utf16().zip(encoded.as_chunks_mut::<2>().0) {
            pair.copy_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(&bytes[info + 12..info + 76], &encoded);
        let reopened = PodBundleLibrary::parse(bytes).unwrap();
        assert_eq!(reopened.bank_name(1), Some(expected));
        let browse = success(cli(["library", "browse", output.to_str().unwrap()]));
        assert!(
            browse.contains(&format!("bank 2\t{expected:?}")),
            "{browse:?}"
        );
    }
    let invalid = dir.path().join("invalid.l6c");
    refusal(
        cli([
            "library",
            "add-folder",
            source.to_str().unwrap(),
            invalid.to_str().unwrap(),
            "",
        ]),
        "folder name",
    );
    assert!(!invalid.exists());
}

#[test]
fn librarian_collection_moves_remain_available() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6c");
    let duplicate = dir.path().join("two.l6c");
    let named = dir.path().join("named.l6c");
    let same = dir.path().join("same.l6c");
    let folders = dir.path().join("folders.l6c");
    let moved = dir.path().join("moved.l6c");
    success(cli(["new-collection", source.to_str().unwrap()]));
    success(cli([
        "duplicate",
        source.to_str().unwrap(),
        duplicate.to_str().unwrap(),
        "1:1",
    ]));
    success(cli([
        "edit",
        duplicate.to_str().unwrap(),
        named.to_str().unwrap(),
        "--entry",
        "1:2",
        "--name",
        "Second",
    ]));
    success(cli([
        "library",
        "move",
        named.to_str().unwrap(),
        same.to_str().unwrap(),
        "1:2",
        "1:1",
    ]));
    let same_bank = PodBundleLibrary::parse(fs::read(&same).unwrap()).unwrap();
    assert_eq!(same_bank.tone(0, 0).unwrap().name(), "Second");
    success(cli([
        "library",
        "add-folder",
        same.to_str().unwrap(),
        folders.to_str().unwrap(),
        "Target",
    ]));
    success(cli([
        "library",
        "move",
        folders.to_str().unwrap(),
        moved.to_str().unwrap(),
        "1:1",
        "2:1",
    ]));
    let result = PodBundleLibrary::parse(fs::read(moved).unwrap()).unwrap();
    assert_eq!(result.preset_count(0), Some(1));
    assert_eq!(result.tone(1, 0).unwrap().name(), "Second");
}

#[test]
fn librarian_delete_locked_only_refuses_without_publishing() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("fixed.l6b");
    let output = dir.path().join("output.l6b");
    success(cli(["new-bank", source.to_str().unwrap()]));
    let original = fs::read(&source).unwrap();
    for selection in [&["1"][..], &["1:1"], &["1:1", "1:1"], &["1", "1:1"]] {
        for occupied in [false, true] {
            if occupied {
                fs::write(&output, b"occupied").unwrap();
            }
            let args = [
                "library",
                "delete",
                source.to_str().unwrap(),
                output.to_str().unwrap(),
            ];
            let result = cli(args
                .into_iter()
                .chain(selection.iter().copied())
                .chain(["--confirm"]));
            refusal(result, "locked");
            if occupied {
                assert_eq!(fs::read(&output).unwrap(), b"occupied");
                fs::remove_file(&output).unwrap();
            } else {
                assert!(!output.exists());
            }
            assert_eq!(fs::read(&source).unwrap(), original);
        }
    }
    let result = cli([
        "library",
        "delete",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "1:1",
        "99:1",
        "--confirm",
    ]);
    assert!(!result.status.success());
    assert!(!output.exists());
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
fn librarian_delete_preserves_mixed_unlocked_and_replacement_behavior() {
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(0xa5);
        }
        out
    }
    fn bank(kind: &[u8; 4], tone: &[u8]) -> Vec<u8> {
        let mut data = kind.to_vec();
        data.extend(chunk(b"BINF", &[0; 68]));
        data.extend_from_slice(tone);
        chunk(b"LIST", &data)
    }
    let mut tone = include_bytes!("../fixtures/podxt-whammy-synthetic.l6t").to_vec();
    tone[8..12].copy_from_slice(b"L6PA");
    let mut root = b"L6CO".to_vec();
    root.extend(bank(b"BANK", &tone));
    root.extend(bank(b"FLDR", &tone));
    let mixed = chunk(b"FORM", &root);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mixed.l6c");
    let output = dir.path().join("partial.l6c");
    fs::write(&source, &mixed).unwrap();
    success(cli([
        "library",
        "delete",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "1:1",
        "2:1",
        "--confirm",
    ]));
    let after = PodBundleLibrary::parse(fs::read(&output).unwrap()).unwrap();
    assert_eq!(after.tone(0, 0).unwrap().as_bytes(), tone);
    assert_eq!(after.preset_count(1), Some(0));
    assert_eq!(fs::read(&source).unwrap(), mixed);
    let folder_deleted = dir.path().join("folder-deleted.l6c");
    success(cli([
        "library",
        "delete",
        source.to_str().unwrap(),
        folder_deleted.to_str().unwrap(),
        "2",
        "--confirm",
    ]));
    let remaining = PodBundleLibrary::parse(fs::read(folder_deleted).unwrap()).unwrap();
    assert_eq!(remaining.bank_count(), 1);
    assert_eq!(remaining.tone(0, 0).unwrap().as_bytes(), tone);

    let fixed = dir.path().join("fixed.l6b");
    let unlocked = dir.path().join("unlocked.l6c");
    let deleted = dir.path().join("deleted.l6c");
    let replacement = dir.path().join("replacement.l6t");
    let pasted = dir.path().join("pasted.l6b");
    success(cli(["new-bank", fixed.to_str().unwrap()]));
    success(cli([
        "extract",
        fixed.to_str().unwrap(),
        replacement.to_str().unwrap(),
        "1:1",
    ]));
    success(cli([
        "library",
        "paste",
        fixed.to_str().unwrap(),
        pasted.to_str().unwrap(),
        "1:2",
        replacement.to_str().unwrap(),
        "--confirm",
    ]));
    let fixed_bundle = PodBundleLibrary::parse(fs::read(&fixed).unwrap()).unwrap();
    let pasted_bundle = PodBundleLibrary::parse(fs::read(&pasted).unwrap()).unwrap();
    assert_eq!(fixed_bundle.entry_count(), pasted_bundle.entry_count());
    assert_eq!(
        pasted_bundle.tone(0, 1).unwrap().as_bytes(),
        fs::read(&replacement).unwrap()
    );
    success(cli([
        "library",
        "unlock",
        fixed.to_str().unwrap(),
        unlocked.to_str().unwrap(),
        "--confirm",
    ]));
    success(cli([
        "library",
        "delete",
        unlocked.to_str().unwrap(),
        deleted.to_str().unwrap(),
        "1:1",
        "--confirm",
    ]));
    let unlocked_bundle = PodBundleLibrary::parse(fs::read(unlocked).unwrap()).unwrap();
    let deleted_bundle = PodBundleLibrary::parse(fs::read(deleted).unwrap()).unwrap();
    assert_eq!(
        deleted_bundle.entry_count() + 1,
        unlocked_bundle.entry_count()
    );
}

#[test]
fn mixed_podxt_collection_is_browsable_but_cannot_be_mutated() {
    let original = include_bytes!("../fixtures/podxt-mixed-readonly-synthetic.l6c");
    assert!(PodBundleLibrary::parse(original.to_vec()).is_err());
    assert!(PodTone::parse(original.to_vec()).is_err());
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mixed.l6c");
    let output = dir.path().join("out.l6c");
    fs::write(&source, original).unwrap();
    for args in [
        vec!["inspect", source.to_str().unwrap()],
        vec!["library", "browse", source.to_str().unwrap()],
    ] {
        let text = success(cli(args));
        for token in [
            "read-only",
            "PODxt Live",
            "PODxt Pro",
            "PODxt",
            "FORM/L6PA",
            "FORM/L6FS",
            "FORM/L6AS",
            "0003000a",
            "00030005",
            "00030002",
        ] {
            assert!(text.contains(token), "missing {token}: {text}");
        }
    }
    let input = source.to_str().unwrap();
    let out = output.to_str().unwrap();
    for args in [
        vec!["copy", input, out],
        vec!["edit", input, out, "--name", "x"],
        vec!["duplicate", input, out, "1:1"],
        vec!["remove", input, out, "1:1", "--confirm"],
        vec!["move", input, out, "1:1", "2"],
        vec!["convert-to-live", input, out],
        vec!["library", "delete", input, out, "1:1", "--confirm"],
        vec!["library", "unlock", input, out, "--confirm"],
        vec!["library", "move", input, out, "1:1", "1:2"],
        vec!["library", "export", input, out],
        vec!["library", "add-folder", input, out, "new"],
        vec!["library", "insert", input, out, "1:1", input],
        vec!["library", "paste", input, out, "1:1", input, "--confirm"],
        vec!["library", "swap", input, out, "1:1", "1:2"],
        vec!["extract", input, out, "1:1"],
        vec!["controls", input, "1:1"],
        vec!["library", "preview", input, "1:1"],
    ] {
        let result = cli(args);
        assert!(!result.status.success(), "{result:?}");
        assert!(!output.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    for target in [0x0008_0001u32, 0x0007_0001, 0x1234_5678] {
        let mut invalid = original.to_vec();
        let marker = 0x0003_0005u32.to_be_bytes();
        let offset = invalid.windows(4).position(|part| part == marker).unwrap();
        invalid[offset..offset + 4].copy_from_slice(&target.to_be_bytes());
        fs::write(&source, &invalid).unwrap();
        assert!(!cli(["inspect", input]).status.success());
        assert!(!cli(["library", "browse", input]).status.success());
        assert_eq!(fs::read(&source).unwrap(), invalid);
    }
    let mut invalid = original.to_vec();
    invalid[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
    fs::write(&source, &invalid).unwrap();
    assert!(!cli(["inspect", input]).status.success());
    assert!(!cli(["library", "browse", input]).status.success());
    let mut malformed = original.to_vec();
    let form = malformed
        .windows(4)
        .position(|part| part == b"L6FS")
        .unwrap();
    malformed[form - 8..form - 4].copy_from_slice(b"LIST");
    fs::write(&source, &malformed).unwrap();
    assert!(!cli(["inspect", input]).status.success());
    let oversized = vec![0; 16_777_217];
    fs::write(&source, oversized).unwrap();
    assert!(!cli(["inspect", input]).status.success());
    assert!(!output.exists());
}

#[test]
fn mixed_podxt_view_keeps_existing_homogeneous_admission() {
    let original = include_bytes!("../fixtures/podxt-mixed-readonly-synthetic.l6c");
    let mut homogeneous = original.to_vec();
    let targets: Vec<_> = homogeneous
        .windows(4)
        .enumerate()
        .filter_map(|(i, part)| (part == b"PINF").then_some(i + 12))
        .collect();
    assert_eq!(targets.len(), 3);
    for offset in targets {
        homogeneous[offset..offset + 4].copy_from_slice(&0x0003_000au32.to_be_bytes());
    }
    let editable = PodBundleLibrary::parse(homogeneous.clone()).unwrap();
    assert_eq!(editable.entry_count(), 3);
    assert!(variax_workbench::pod_preset::MixedPodCollection::parse(&homogeneous).is_err());
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("homogeneous.l6c");
    fs::write(&source, &homogeneous).unwrap();
    let text = success(cli(["inspect", source.to_str().unwrap()]));
    assert!(text.contains("PODxt Live"));
    assert!(!text.contains("read-only"));
    assert_eq!(fs::read(source).unwrap(), homogeneous);
}

#[test]
fn cli_model_choices_use_the_remembered_mask_or_explicit_override() {
    use variax_workbench::variax_preferences::remember_podxt_packs;
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.l6t");
    let remembered = dir.path().join("remembered.l6t");
    let overridden = dir.path().join("overridden.l6t");
    let invoke = |args: &[&OsStr]| {
        success(
            workbench_command!("variax-workbench", dir.path())
                .arg("podxt")
                .args(args)
                .output()
                .unwrap(),
        );
    };
    invoke(&[OsStr::new("new-tone"), input.as_os_str()]);
    remember_podxt_packs(&dir.path().join("editor-preferences.txt"), 1).unwrap();
    invoke(&[
        OsStr::new("edit"),
        input.as_os_str(),
        remembered.as_os_str(),
        OsStr::new("--choice"),
        OsStr::new("AMP_MODEL"),
        OsStr::new("0x2002f"),
    ]);
    invoke(&[
        OsStr::new("edit"),
        input.as_os_str(),
        overridden.as_os_str(),
        OsStr::new("--packs"),
        OsStr::new("0"),
        OsStr::new("--choice"),
        OsStr::new("AMP_MODEL"),
        OsStr::new("0x2002f"),
    ]);
    let read = |path| {
        PodTone::parse(fs::read(path).unwrap())
            .unwrap()
            .editor_control("AMP_MODEL", 0)
            .unwrap()
            .bits
    };
    assert_eq!(read(remembered), Some(0x0002_002f));
    assert_eq!(read(overridden), Some(0x0002_0000));
}

#[test]
fn volume_pedal_minimum_cli_clips_finite_percentages_and_preserves_input() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("source.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for (index, (value, expected)) in [("-25", 0.0_f32), ("42", 0.42_f32), ("125", 1.0_f32)]
        .into_iter()
        .enumerate()
    {
        let output = temp.path().join(format!("result-{index}.l6t"));
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            "VOL_PEDAL_MIN",
            value,
        ]));
        let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
        assert_eq!(
            tone.editor_control("VOL_PEDAL_MIN", 0).unwrap().bits,
            Some(expected.to_bits())
        );
        assert_eq!(fs::read(&input).unwrap(), before);
    }
    for (index, (value, expected)) in [
        ("NaN", f32::NAN.to_bits()),
        ("Infinity", 1.0_f32.to_bits()),
        ("-Infinity", 0.0_f32.to_bits()),
        ("50d", 0.5_f32.to_bits()),
        ("50f", 0.5_f32.to_bits()),
        ("50D", 0.5_f32.to_bits()),
        ("50F", 0.5_f32.to_bits()),
    ]
    .into_iter()
    .enumerate()
    {
        // Index keeps the file name unique on case-insensitive file systems
        // (macOS), where "50d"/"50D" and "50f"/"50F" would otherwise collide.
        let output = temp.path().join(format!("nonfinite-{index}-{value}.l6t"));
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            "VOL_PEDAL_MIN",
            value,
        ]));
        assert_eq!(
            PodTone::parse(fs::read(output).unwrap())
                .unwrap()
                .editor_control("VOL_PEDAL_MIN", 0)
                .unwrap()
                .bits,
            Some(expected)
        );
    }
}

#[test]
fn amp_percent_cli_clips_finite_inputs_and_keeps_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for key in ["DRIVE", "BASS", "MID", "TREBLE", "PRESENCE", "CHANVOL"] {
        for (value, expected) in [("-25", 0.0_f32), ("42", 0.42_f32), ("125", 1.0_f32)] {
            let output = temp.path().join(format!("{key}-{value}.l6t"));
            success(cli([
                "edit",
                input.to_str().unwrap(),
                output.to_str().unwrap(),
                "--set",
                key,
                value,
            ]));
            let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
            assert_eq!(
                tone.editor_control(key, 0).unwrap().bits,
                Some(expected.to_bits()),
                "{key} {value}"
            );
            assert_eq!(fs::read(&input).unwrap(), before);
        }
    }
}

#[test]
fn room_level_cli_clips_finite_percentages_and_keeps_source() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for (index, (value, expected)) in [("-25", 0.0_f32), ("42", 0.42_f32), ("125", 1.0_f32)]
        .into_iter()
        .enumerate()
    {
        let output = temp.path().join(format!("room-{index}.l6t"));
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            "ROOM_LEVEL",
            value,
        ]));
        let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
        assert_eq!(
            tone.editor_control("ROOM_LEVEL", 0).unwrap().bits,
            Some(expected.to_bits())
        );
        assert_eq!(fs::read(&input).unwrap(), before);
    }
    let invalid = temp.path().join("invalid.l6t");
    refusal(
        cli([
            "edit",
            input.to_str().unwrap(),
            invalid.to_str().unwrap(),
            "--set",
            "ROOM_LEVEL",
            "garbage",
        ]),
        "Invalid number",
    );
    assert!(!invalid.exists());
    for (value, expected) in [
        ("NaN", f32::NAN.to_bits()),
        ("Infinity", 1.0_f32.to_bits()),
        ("-Infinity", 0.0_f32.to_bits()),
    ] {
        let output = temp.path().join(format!("room-{value}.l6t"));
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            "ROOM_LEVEL",
            value,
        ]));
        assert_eq!(
            PodTone::parse(fs::read(output).unwrap())
                .unwrap()
                .editor_control("ROOM_LEVEL", 0)
                .unwrap()
                .bits,
            Some(expected)
        );
    }
    for invalid in ["", "garbage", "inf"] {
        let output = temp.path().join(format!("invalid-{invalid}.l6t"));
        let result = cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            "ROOM_LEVEL",
            invalid,
        ]);
        assert!(!result.status.success(), "{invalid:?}: {result:?}");
        refusal(result, "Invalid number");
        assert!(!output.exists());
    }
}

#[test]
fn effect_percent_cli_clips_finite_inputs_and_keeps_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for key in ["STOMP_PARAM2", "MOD_PARAM2", "DELAY_PARAM2", "REVERB_MIX"] {
        for (value, expected) in [("-25", 0.0_f32), ("42", 0.42_f32), ("125", 1.0_f32)] {
            let output = temp.path().join(format!("{key}-{value}.l6t"));
            success(cli([
                "edit",
                input.to_str().unwrap(),
                output.to_str().unwrap(),
                "--set",
                key,
                value,
            ]));
            let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
            assert_eq!(
                tone.editor_control(key, 0).unwrap().bits,
                Some(expected.to_bits()),
                "{key} {value}"
            );
            assert_eq!(fs::read(&input).unwrap(), before);
        }
    }
}

#[test]
fn compressor_db_cli_clips_to_original_ranges() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for (key, value, expected) in [
        ("COMP_GAIN", "-5", 0.0_f32),
        ("COMP_GAIN", "8", 0.5),
        ("COMP_GAIN", "20", 1.0),
        ("COMP_THRESH", "-80", 0.0),
        ("COMP_THRESH", "-31.5", 0.5),
        ("COMP_THRESH", "5", 1.0),
    ] {
        let output = temp.path().join(format!("{key}-{value}.l6t"));
        success(cli([
            "edit",
            input.to_str().unwrap(),
            output.to_str().unwrap(),
            "--set",
            key,
            value,
        ]));
        let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
        assert_eq!(
            tone.editor_control(key, 0).unwrap().bits,
            Some(expected.to_bits())
        );
        assert_eq!(fs::read(&input).unwrap(), before);
    }
}

#[test]
fn remaining_numeric_domains_cli_clip_and_preserve_source() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("input.l6t");
    success(cli(["new-tone", input.to_str().unwrap()]));
    let before = fs::read(&input).unwrap();
    for key in [
        "MOD_SPEED",
        "DELAY_TIME",
        "EQ_FREQ1",
        "EQ_FREQ2",
        "EQ_FREQ3",
        "EQ_FREQ4",
        "EQ_GAIN1",
        "EQ_GAIN2",
        "EQ_GAIN3",
        "EQ_GAIN4",
        "WAH_POSITION",
        "VOL_PEDAL_LEVEL",
    ] {
        for (value, expected) in [("-1000", 0.0_f32), ("100000", 1.0_f32)] {
            let output = temp.path().join(format!("{key}-{value}.l6t"));
            success(cli([
                "edit",
                input.to_str().unwrap(),
                output.to_str().unwrap(),
                "--set",
                key,
                value,
            ]));
            let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
            assert_eq!(
                tone.editor_control(key, 15).unwrap().bits,
                Some(expected.to_bits()),
                "{key} {value}"
            );
            assert_eq!(fs::read(&input).unwrap(), before);
        }
    }
}

#[test]
fn cli_edit_creates_missing_model_and_parameter_with_source_sentinel() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("empty-patch.l6t");
    let output = temp.path().join("edited.l6t");
    let mut bytes = PodTone::new_podxt_tone("Empty patch").unwrap().into_bytes();
    let patch = bytes.windows(4).position(|part| part == b"PATC").unwrap();
    let length = u32::from_be_bytes(bytes[patch - 4..patch].try_into().unwrap()) as usize;
    let removed = length - 4;
    bytes.drain(patch + 4..patch + length);
    bytes[patch - 4..patch].copy_from_slice(&4_u32.to_be_bytes());
    let root = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    bytes[4..8].copy_from_slice(&(root - removed as u32).to_be_bytes());
    let tone = PodTone::parse(bytes.clone()).unwrap();
    assert_eq!(tone.editor_control("DRIVE", 15).unwrap().bits, None);
    fs::write(&source, &bytes).unwrap();
    success(cli([
        "edit",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--set",
        "DRIVE",
        "50",
    ]));
    let edited = PodTone::parse(fs::read(output).unwrap()).unwrap();
    assert_eq!(
        edited.editor_control("DRIVE", 15).unwrap().bits,
        Some(0.5_f32.to_bits())
    );
    assert_eq!(
        edited.editor_control("AMP_MODEL", 15).unwrap().bits,
        Some(u32::MAX)
    );
    assert_eq!(fs::read(source).unwrap(), bytes);
}

#[test]
fn cli_controls_reports_source_zero_for_missing_parameter_without_changing_file() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("missing-drive.l6t");
    let mut bytes = PodTone::new_podxt_tone("Empty patch").unwrap().into_bytes();
    let patch = bytes.windows(4).position(|part| part == b"PATC").unwrap();
    let length = u32::from_be_bytes(bytes[patch - 4..patch].try_into().unwrap()) as usize;
    let removed = length - 4;
    bytes.drain(patch + 4..patch + length);
    bytes[patch - 4..patch].copy_from_slice(&4_u32.to_be_bytes());
    let root = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    bytes[4..8].copy_from_slice(&(root - removed as u32).to_be_bytes());
    let mut tone = PodTone::parse(bytes).unwrap();
    tone.set_table_parameter("BASS", 0.5_f32.to_bits()).unwrap();
    let before = tone.as_bytes().to_vec();
    fs::write(&source, &before).unwrap();
    let output = success(cli([
        "controls",
        source.to_str().unwrap(),
        "--block",
        "drive",
    ]));
    let drive = output
        .lines()
        .find(|line| line.starts_with("DRIVE\t"))
        .unwrap_or_else(|| panic!("missing DRIVE in {output}"));
    assert!(drive.contains("(initialized; not stored)"), "{drive}");
    assert_eq!(fs::read(source).unwrap(), before);
}

#[test]
fn cli_edit_serializes_the_source_initialized_drive_without_touching_input() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("empty-patch.l6t");
    let output = temp.path().join("edited.l6t");
    let mut bytes = PodTone::new_podxt_tone("Empty patch").unwrap().into_bytes();
    let patch = bytes.windows(4).position(|part| part == b"PATC").unwrap();
    let length = u32::from_be_bytes(bytes[patch - 4..patch].try_into().unwrap()) as usize;
    let removed = length - 4;
    bytes.drain(patch + 4..patch + length);
    bytes[patch - 4..patch].copy_from_slice(&4_u32.to_be_bytes());
    let root = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
    bytes[4..8].copy_from_slice(&(root - removed as u32).to_be_bytes());
    fs::write(&source, &bytes).unwrap();
    success(cli([
        "edit",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--name",
        "Renamed",
    ]));
    let tone = PodTone::parse(fs::read(output).unwrap()).unwrap();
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
            tone.models().iter().any(|model| model.slot == slot),
            "missing initialized model {slot:x}"
        );
    }
    for key in ["DRIVE", "BASS", "MID", "TREBLE", "PRESENCE", "CHANVOL"] {
        let control = tone.editor_control(key, 0).unwrap();
        assert_eq!(control.bits, Some(0), "{key}");
        assert!(!control.source_initialized, "{key} was not persisted");
    }
    for key in ["MIC_MODEL", "REVERB_MIX"] {
        assert_eq!(tone.editor_control(key, 0).unwrap().bits, Some(0), "{key}");
    }
    let mic = tone
        .models()
        .iter()
        .find(|model| model.slot == 0x0003_0001)
        .unwrap();
    assert!(mic.parameters.iter().any(|parameter| matches!(
        parameter,
        variax_workbench::pod_preset::ModelParameter::Recorded {
            id: 0,
            value: variax_workbench::pod_preset::ParameterValue::Int { bits: 0 },
            ..
        }
    )));
    let reverb = tone
        .models()
        .iter()
        .find(|model| model.slot == 0x0002_0006)
        .unwrap();
    assert!(reverb.parameters.iter().any(|parameter| matches!(
        parameter,
        variax_workbench::pod_preset::ModelParameter::Recorded {
            id: 0x0001_0002,
            value: variax_workbench::pod_preset::ParameterValue::Int { bits: 0 },
            ..
        }
    )));
    assert_eq!(fs::read(source).unwrap(), bytes);
}
