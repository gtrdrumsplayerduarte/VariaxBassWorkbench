use crate::common;

use common::workbench_command;
use std::{fs, path::PathBuf};

use variax_workbench::{
    bundle::BundleFile,
    document::{EditorDocument, FILE_BYTES_CEILING},
    edit::{BODY, PICKUP1, PICKUP2, TUNING, WIRING},
    preset::{PresetFile, PresetText},
    variax_tuning::{DETUNE, MIX, PITCH},
};

#[path = "../../src/families/variax/file/bundle/synthetic_backup.rs"]
mod synthetic_backup;

const MODEL: &[u8] = include_bytes!("../fixtures/synthetic-host-preset.vwm");
const BANK: &[u8] = include_bytes!("../fixtures/synthetic-bank.vwb");
const COLLECTION: &[u8] = include_bytes!("../fixtures/synthetic-collection.l6c");

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        fs::write(self.path(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap()
    }

    fn success(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], expected: &str) {
        let output = self.run(args);
        assert!(!output.status.success(), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(expected), "{error:?} missing {expected:?}");
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        workbench_command!("variax-workbench", self.0.path().join("app-data"))
            .args(args)
            .current_dir(self.0.path())
            .output()
            .unwrap()
    }
}

#[test]
fn help_and_inventory_advertise_variax_files_and_atomic_copy() {
    let f = Fixture::new();
    let root = f.success(&["--help"]);
    assert!(root.contains("file --help"));
    assert!(root.contains("variax --help"));
    let help = f.success(&["variax", "--help"]);
    for command in [
        "inspect",
        "extract",
        "replace",
        "edit",
        "new",
        "models",
        "tunings",
        "save-tuning",
        "delete-tuning",
        "inspect-backup",
        "import-backup",
        "convert-backup",
        "export-html",
    ] {
        assert!(help.contains(&format!("variax {command}")));
        assert!(
            f.success(&["variax", command, "--help"])
                .contains(&format!("Usage: variax-workbench variax {command}"))
        );
    }
    assert!(help.contains("zero-based"));
    assert!(f.success(&["file", "copy", "--help"]).contains("--cancel"));
    let coverage = f.success(&["coverage"]);
    for (row, command) in [
        ("`Atomic file copy`", "file copy"),
        ("`VariaxCommand::SaveSlot`", "variax extract"),
        ("`VariaxCommand::ReplaceSlot`", "variax replace"),
        ("`VariaxCommand::Save`", "variax edit"),
        ("`VariaxCommand::NewCollection`", "variax new"),
        ("`VariaxCommand::ManageTuningPresets`", "variax tunings"),
        ("`VariaxDecision::Delete`", "variax delete-tuning"),
        ("`SharedWidget::TuningMixLock`", "variax edit"),
        ("`SharedWidget::PickupSelect`", "variax edit"),
        ("`VariaxCommand::PickupPositions`", "variax edit"),
        (
            "`VariaxCommand::OpenLibraryBackup`",
            "variax inspect-backup",
        ),
        (
            "`VariaxCommand::ConvertLibraryBackup`",
            "variax convert-backup",
        ),
        ("`VariaxCommand::ExportHtml`", "variax export-html"),
    ] {
        assert!(
            coverage.contains(&format!("| {row} | Implemented · `{command}` |")),
            "missing {row} for {command}"
        );
    }
    assert!(coverage.contains("| `VariaxCommand::Undo` | Implemented · `session` |"));
    assert!(
        coverage.contains("| `VariaxTransferBuffer::ModelClipboard` | Implemented · `session` |")
    );
}

#[test]
fn bank_and_collection_inspection_extraction_and_replacement_preserve_source() {
    let f = Fixture::new();
    let original_model = PresetFile::parse(MODEL.to_vec()).unwrap();
    let mut replacement = original_model.clone();
    replacement.rename("Replacement").unwrap();
    replacement
        .set_metadata(PresetText::Notes, "resized")
        .unwrap();
    f.put("replacement.vwm", replacement.as_bytes());
    for (input, bytes, edited, kind) in [
        ("in.vwb", BANK, "out.vwb", "fixed"),
        ("in.l6c", COLLECTION, "out.l6c", "collection"),
    ] {
        f.put(input, bytes);
        let original = BundleFile::parse(bytes.to_vec()).unwrap();
        let summary = f.success(&["variax", "inspect", input]);
        assert!(summary.starts_with(&format!("bundle\t{kind}\t")));
        assert_eq!(summary, original.summary());
        let expected_model = &original.banks()[1].presets()[0];
        let summary = f.success(&["variax", "inspect", input, "--slot", "1", "0"]);
        assert!(summary.starts_with(&expected_model.summary()));
        let extracted = format!("{kind}.vwm");
        f.success(&["variax", "extract", input, "1", "0", &extracted]);
        assert_eq!(f.read(&extracted), expected_model.as_bytes());
        f.success(&[
            "variax",
            "replace",
            input,
            "1",
            "0",
            "replacement.vwm",
            edited,
            "--confirm",
        ]);
        let mut expected = original.clone();
        expected.replace(1, 0, &replacement).unwrap();
        assert_eq!(f.read(edited), expected.as_bytes());
        assert_eq!(f.read(input), bytes);
    }
}

#[test]
fn slot_operations_require_selection_validation_confirmation_and_a_new_destination() {
    let f = Fixture::new();
    f.put("bank.vwb", BANK);
    f.put("model.vwm", MODEL);
    let mut podxt = include_bytes!("../fixtures/editor-preset.vwm").to_vec();
    podxt[24..28].copy_from_slice(&0x0003_000au32.to_be_bytes());
    f.put("podxt.vwm", &podxt);
    f.put("exists.vwb", b"existing");
    f.refused(
        &[
            "variax",
            "replace",
            "bank.vwb",
            "1",
            "0",
            "model.vwm",
            "result.vwb",
        ],
        "requires --confirm",
    );
    f.refused(
        &[
            "replace-preset",
            "bank.vwb",
            "model.vwm",
            "result.vwb",
            "1",
            "0",
        ],
        "requires --confirm",
    );
    f.refused(
        &["variax", "extract", "bank.vwb", "0", "9999", "result.vwm"],
        "out of range",
    );
    f.refused(
        &[
            "variax",
            "replace",
            "bank.vwb",
            "1",
            "0",
            "bank.vwb",
            "result.vwb",
            "--confirm",
        ],
        "FORM",
    );
    f.refused(
        &[
            "variax",
            "replace",
            "bank.vwb",
            "1",
            "0",
            "podxt.vwm",
            "result.vwb",
            "--confirm",
        ],
        "PODxt Live tone cannot be placed",
    );
    f.refused(
        &[
            "variax",
            "replace",
            "bank.vwb",
            "1",
            "0",
            "model.vwm",
            "exists.vwb",
            "--confirm",
        ],
        "exists.vwb",
    );
    f.refused(
        &["variax", "extract", "bank.vwb", "1", "0", "model.vwm"],
        "model.vwm",
    );
    assert_eq!(f.read("exists.vwb"), b"existing");
    assert_eq!(f.read("bank.vwb"), BANK);
    assert_eq!(f.read("model.vwm"), MODEL);
    assert_eq!(f.read("podxt.vwm"), podxt);
    assert_eq!(fs::read_dir(f.0.path()).unwrap().count(), 4);
}

#[test]
fn edit_applies_shared_pickup_defaults_metadata_and_parameters_in_one_copy() {
    let f = Fixture::new();
    f.success(&["variax", "new", "model", "model.vwm"]);
    let original = f.read("model.vwm");
    f.success(&[
        "variax",
        "edit",
        "model.vwm",
        "--name",
        "Edited",
        "--author",
        "Author",
        "--notes",
        "Note",
        "--model",
        "02010001",
        "03118000",
        "--enable",
        "02010005",
        "on",
        "--set",
        "02010005",
        "200000",
        "int",
        "-2",
        "--output",
        "edited.vwm",
    ]);
    let edited = PresetFile::parse(f.read("edited.vwm")).unwrap();
    assert_eq!(edited.name(), "Edited");
    assert_eq!(edited.metadata(PresetText::Author).unwrap(), "Author");
    assert_eq!(edited.metadata(PresetText::Notes).unwrap(), "Note");
    assert_eq!(edited.model(PICKUP1).unwrap().id, 0x0311_8000);
    assert_eq!(
        f32::from_bits(edited.parameter(WIRING, 0x200000).unwrap().bits),
        500.0
    );
    assert!(edited.model(0x0201_0005).unwrap().enabled);
    assert_eq!(
        edited.parameter(0x0201_0005, 0x200000).unwrap().bits as i32,
        -2
    );
    assert_eq!(f.read("model.vwm"), original);

    f.success(&[
        "variax",
        "edit",
        "model.vwm",
        "--keep-controls",
        "--model",
        "02010001",
        "03118000",
        "--output",
        "manual.vwm",
    ]);
    let manual = PresetFile::parse(f.read("manual.vwm")).unwrap();
    assert_eq!(manual.model(PICKUP1).unwrap().id, 0x0311_8000);
    assert_eq!(
        f32::from_bits(manual.parameter(WIRING, 0x200000).unwrap().bits),
        250.0
    );
    f.success(&[
        "variax",
        "edit",
        "manual.vwm",
        "--set",
        "02010004",
        "200003",
        "float",
        "-0.047",
        "--apply-pickup-control-defaults",
        "--output",
        "with-defaults.vwm",
    ]);
    let automatic = PresetFile::parse(f.read("with-defaults.vwm")).unwrap();
    for (parameter, value) in [(0x200000, 500.0_f32), (0x200002, 500.0), (0x200003, 0.047)] {
        assert_eq!(
            automatic.parameter(WIRING, parameter).unwrap().bits,
            value.to_bits()
        );
    }
}

#[test]
fn failed_edit_and_refused_in_place_save_leave_all_files_unchanged() {
    let f = Fixture::new();
    f.success(&["variax", "new", "model", "model.vwm"]);
    let original = f.read("model.vwm");
    f.refused(
        &[
            "variax",
            "edit",
            "model.vwm",
            "--name",
            "Before failure",
            "--set",
            "02010000",
            "200000",
            "float",
            "99",
            "--output",
            "new.vwm",
        ],
        "outside the supported edit domain",
    );
    f.refused(
        &[
            "variax",
            "edit",
            "model.vwm",
            "--name",
            "Missing confirm",
            "--save",
        ],
        "requires --confirm",
    );
    f.refused(
        &[
            "variax",
            "edit",
            "model.vwm",
            "--name",
            "Copy",
            "--output",
            "model.vwm",
        ],
        "model.vwm",
    );
    fs::create_dir(f.path("backups")).unwrap();
    f.put("backups/model.vwm", &original);
    f.refused(
        &[
            "variax",
            "edit",
            "backups/model.vwm",
            "--name",
            "Protected",
            "--save",
            "--confirm",
        ],
        "Save can only replace",
    );
    assert_eq!(f.read("backups/model.vwm"), original);
    assert_eq!(f.read("model.vwm"), original);
    assert!(!f.path("new.vwm").exists());
    f.success(&[
        "variax",
        "edit",
        "model.vwm",
        "--name",
        "Saved",
        "--save",
        "--confirm",
    ]);
    assert_eq!(
        EditorDocument::open(&f.path("model.vwm"))
            .unwrap()
            .preset()
            .name(),
        "Saved"
    );
}

#[test]
fn edit_targets_explicit_bank_slots_and_supports_empty_collection_folders() {
    let f = Fixture::new();
    f.success(&["variax", "new", "bank", "bank.vwb", "--author", "Builder"]);
    let bank = f.read("bank.vwb");
    f.refused(
        &[
            "variax",
            "edit",
            "bank.vwb",
            "--name",
            "Ambiguous",
            "--output",
            "out.vwb",
        ],
        "Select a model",
    );
    f.success(&[
        "variax", "edit", "bank.vwb", "--slot", "1", "3", "--model", "02010003", "03100004",
        "--output", "out.vwb",
    ]);
    let changed = BundleFile::parse(f.read("out.vwb")).unwrap();
    let before = BundleFile::parse(bank.clone()).unwrap();
    assert_eq!(
        changed.banks()[1].presets()[3].model(BODY).unwrap().id,
        0x0310_0004
    );
    assert_eq!(
        changed.banks()[1].presets()[2].as_bytes(),
        before.banks()[1].presets()[2].as_bytes()
    );
    assert_eq!(f.read("bank.vwb"), bank);

    f.success(&["variax", "new", "collection", "empty.l6c"]);
    assert!(
        f.success(&["variax", "inspect", "empty.l6c"])
            .contains("0 presets")
    );
    f.success(&[
        "variax",
        "edit",
        "empty.l6c",
        "--bank-name",
        "0",
        "Studio",
        "--append-default",
        "0",
        "Builder",
        "--output",
        "studio.l6c",
    ]);
    let collection = BundleFile::parse(f.read("studio.l6c")).unwrap();
    assert_eq!(collection.banks()[0].name, "Studio");
    assert_eq!(
        collection.banks()[0].presets()[0]
            .metadata(PresetText::Author)
            .unwrap(),
        "Builder"
    );
    assert!(
        BundleFile::parse(f.read("empty.l6c"))
            .unwrap()
            .is_empty_collection()
    );
}

#[test]
fn atomic_copy_preserves_bytes_and_refuses_collisions_and_nonfiles() {
    let f = Fixture::new();
    f.put("source", b"\xff\x00opaque");
    f.success(&["file", "copy", "source", "copy"]);
    assert_eq!(f.read("copy"), f.read("source"));
    f.put("second", b"different");
    f.refused(&["file", "copy", "second", "copy"], "copy");
    f.refused(&["file", "copy", "source", "source"], "source");
    f.refused(&["file", "copy", ".", "other"], "regular file");
    assert_eq!(f.read("copy"), b"\xff\x00opaque");
    assert_eq!(f.read("source"), b"\xff\x00opaque");
    assert_eq!(fs::read_dir(f.0.path()).unwrap().count(), 3);
}

#[test]
fn cancelling_skips_missing_inputs_and_creates_no_outputs() {
    let f = Fixture::new();
    for args in [
        &["file", "copy", "absent", "--cancel"][..],
        &["variax", "extract", "absent", "0", "0", "--cancel"],
        &[
            "variax",
            "replace",
            "absent",
            "0",
            "0",
            "missing-model",
            "--cancel",
        ],
        &[
            "variax",
            "edit",
            "absent",
            "--name",
            "Cancelled",
            "--cancel",
        ],
        &["variax", "new", "model", "--cancel"],
        &[
            "variax",
            "edit",
            "absent",
            "--load-tuning",
            "absent-library",
            "Missing",
            "--cancel",
        ],
        &[
            "variax",
            "edit",
            "absent",
            "--body-definitions",
            "absent-definitions",
            "--pickup-position",
            "2",
            "middle",
            "--cancel",
        ],
        &[
            "variax",
            "save-tuning",
            "absent",
            "--slot",
            "0",
            "0",
            "--cancel",
        ],
        &[
            "variax",
            "delete-tuning",
            "absent-library",
            "Missing",
            "--cancel",
        ],
        &["variax", "inspect-backup", "--cancel"],
        &["variax", "import-backup", "absent", "--cancel"],
        &["variax", "convert-backup", "absent", "--cancel"],
        &["variax", "export-html", "absent", "--cancel"],
    ] {
        let output = f.run(args);
        assert_eq!(output.status.code(), Some(130), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "Cancelled.\n");
    }
    f.refused(
        &["variax", "edit", "absent", "--output", "--cancel"],
        "expected a path",
    );
    f.refused(
        &["variax", "edit", "absent", "--output", "out", "--cancel"],
        "Choose exactly one",
    );
    assert_eq!(fs::read_dir(f.0.path()).unwrap().count(), 0);
}

#[test]
fn variax_open_enforces_the_gui_regular_file_and_size_limits() {
    let f = Fixture::new();
    let input = f.path("too-large.vwb");
    fs::File::create(&input)
        .unwrap()
        .set_len(FILE_BYTES_CEILING + 1)
        .unwrap();
    f.refused(
        &["variax", "inspect", "too-large.vwb"],
        "offline open size limit",
    );
    f.refused(&["variax", "inspect", "."], "regular preset");
    assert_eq!(fs::metadata(&input).unwrap().len(), FILE_BYTES_CEILING + 1);
}

#[test]
fn alternate_tuning_edits_use_low_to_high_order_and_preserve_twelve_string_rules() {
    let f = Fixture::new();
    f.success(&["variax", "new", "model", "original.vwm"]);
    let original = f.read("original.vwm");
    f.success(&[
        "variax",
        "edit",
        "original.vwm",
        "--model",
        "02010003",
        "0310000d",
        "--tuning-preset",
        "DADGAD",
        "--flatten",
        "--shift",
        "5",
        "-12",
        "--flatten",
        "--mix-all",
        "0.25",
        "--mix",
        "1",
        "0.75",
        "--detune",
        "3",
        "-32.5",
        "--output",
        "alternate.vwm",
    ]);
    let tuned = PresetFile::parse(f.read("alternate.vwm")).unwrap();
    assert!(!tuned.model(TUNING).unwrap().enabled);
    assert_eq!(
        tuning_bits(&tuned, PITCH).map(|bits| bits as i32),
        [-4, -2, -2, -3, -4, -12]
    );
    assert_eq!(
        tuning_bits(&tuned, MIX).map(f32::from_bits),
        [0.25, 0.75, 0.25, 0.25, 0.25, 0.25]
    );
    assert_eq!(
        tuning_bits(&tuned, DETUNE).map(f32::from_bits),
        [0., 0., 0., -32.5, 0., 0.]
    );

    f.success(&[
        "variax",
        "edit",
        "alternate.vwm",
        "--sharpen",
        "--tuning",
        "off",
        "--reset-shifts",
        "--shifts",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "--reset-detune",
        "--output",
        "off.vwm",
    ]);
    let off = PresetFile::parse(f.read("off.vwm")).unwrap();
    assert!(!off.model(TUNING).unwrap().enabled);
    assert_eq!(tuning_bits(&off, PITCH), [1, 2, 3, 4, 5, 6]);
    assert_eq!(tuning_bits(&off, DETUNE), [0; 6]);
    f.refused(
        &[
            "variax",
            "edit",
            "original.vwm",
            "--mix-all",
            "0.5",
            "--output",
            "no.vwm",
        ],
        "require a twelve-string body",
    );
    f.refused(
        &[
            "variax",
            "edit",
            "original.vwm",
            "--shift",
            "0",
            "-13",
            "--output",
            "no.vwm",
        ],
        "outside the supported edit domain",
    );
    f.refused(
        &[
            "variax",
            "edit",
            "alternate.vwm",
            "--detune",
            "0",
            "NaN",
            "--output",
            "no.vwm",
        ],
        "outside the supported edit domain",
    );
    assert_eq!(f.read("original.vwm"), original);
    assert!(!f.path("no.vwm").exists());
}

fn tuning_bits(model: &PresetFile, first: u32) -> [u32; 6] {
    std::array::from_fn(|string| model.parameter(TUNING, first + string as u32).unwrap().bits)
}

#[test]
fn tuning_library_round_trips_gui_snapshots_and_requires_confirmation_for_replace_or_delete() {
    let f = Fixture::new();
    f.success(&["variax", "new", "bank", "source.vwb"]);
    f.success(&["variax", "new", "model", "model.vwm"]);
    f.success(&[
        "variax",
        "edit",
        "source.vwb",
        "--slot",
        "2",
        "1",
        "--model",
        "02010003",
        "0310000d",
        "--tuning-preset",
        "Drop D",
        "--mix-all",
        "0.5",
        "--detune",
        "0",
        "17",
        "--output",
        "tuned.vwb",
    ]);
    f.refused(
        &["variax", "save-tuning", "tuned.vwb", "saved", "Studio"],
        "Select a model",
    );
    f.refused(
        &["variax", "save-tuning", "model.vwm", "saved", " Drop D "],
        "built-in tuning",
    );
    assert!(!f.path("saved").exists());
    f.success(&[
        "variax",
        "save-tuning",
        "tuned.vwb",
        "--slot",
        "2",
        "1",
        "saved",
        " Studio ",
    ]);
    let first = f.read("saved/1.json");
    let list = f.success(&["variax", "tunings", "saved"]);
    assert!(list.contains("built-in\t\"DADGAD\""));
    assert!(list.contains("saved (12 string)\t\"Studio\"\t[-2, 0, 0, 0, 0, 0]"));
    for (body, output) in [("0310000d", "loaded12.vwm"), ("03100003", "loaded6.vwm")] {
        f.success(&[
            "variax",
            "edit",
            "model.vwm",
            "--model",
            "02010003",
            body,
            "--load-tuning",
            "saved",
            "Studio",
            "--output",
            output,
        ]);
        let model = PresetFile::parse(f.read(output)).unwrap();
        assert!(!model.model(TUNING).unwrap().enabled);
        assert_eq!(
            tuning_bits(&model, PITCH).map(|bits| bits as i32),
            [-2, 0, 0, 0, 0, 0]
        );
        if output == "loaded12.vwm" {
            assert_eq!(tuning_bits(&model, MIX), [0.5_f32.to_bits(); 6]);
            assert_eq!(
                tuning_bits(&model, DETUNE).map(f32::from_bits),
                [17., 0., 0., 0., 0., 0.]
            );
        }
    }
    f.refused(
        &["variax", "save-tuning", "model.vwm", "saved", "Studio"],
        "requires --confirm",
    );
    f.refused(
        &["variax", "delete-tuning", "saved", "Studio"],
        "requires --confirm",
    );
    assert!(!f.path("saved/2.json").exists());
    f.success(&[
        "variax",
        "save-tuning",
        "model.vwm",
        "saved",
        "Studio",
        "--confirm",
    ]);
    assert!(
        f.success(&["variax", "tunings", "saved"])
            .contains("saved\t\"Studio\"\t[0, 0, 0, 0, 0, 0]")
    );
    f.success(&["variax", "delete-tuning", "saved", "Studio", "--confirm"]);
    assert!(
        !f.success(&["variax", "tunings", "saved"])
            .contains("Studio")
    );
    assert_eq!(f.read("saved/1.json"), first);
    assert_eq!(f.read("saved/3.json"), b"{}");
    f.refused(
        &[
            "variax",
            "edit",
            "model.vwm",
            "--load-tuning",
            "saved",
            "Studio",
            "--output",
            "no.vwm",
        ],
        "No saved tuning",
    );
}

#[test]
fn pickup_positions_follow_the_selected_body_and_support_definition_overrides() {
    let f = Fixture::new();
    let catalogue = f.success(&["variax", "models"]);
    assert_eq!(catalogue.lines().count(), 60);
    assert!(catalogue.contains("body\t03100003\tSpank"));
    f.success(&["variax", "new", "model", "original.vwm"]);
    let original = f.read("original.vwm");
    f.success(&[
        "variax",
        "edit",
        "original.vwm",
        "--pickup-position",
        "2",
        "middle",
        "--output",
        "middle.vwm",
    ]);
    let middle = PresetFile::parse(f.read("middle.vwm")).unwrap();
    let defaults = &variax_workbench::host::ModelLibrary::built_in()
        .unwrap()
        .bodies[&0x0310_0003]
        .pickup_defaults[1];
    assert_eq!(
        middle.parameter(PICKUP2, 0x200000).unwrap().bits,
        defaults.position.to_bits()
    );
    assert_eq!(
        middle.parameter(PICKUP2, 0x200001).unwrap().bits,
        (defaults.angle * 45.0).to_bits()
    );

    fs::create_dir(f.path("definitions")).unwrap();
    let mut definition = vec![0; variax_workbench::body::BODY_DEFINITION_BYTES];
    definition[1..5].copy_from_slice(&2.25_f32.to_be_bytes());
    definition[5..9].copy_from_slice(&(-0.5_f32).to_be_bytes());
    f.put("definitions/strat.bin", &definition);
    f.success(&[
        "variax",
        "edit",
        "original.vwm",
        "--body-definitions",
        "definitions",
        "--pickup-position",
        "1",
        "bridge",
        "--output",
        "override.vwm",
    ]);
    let changed = PresetFile::parse(f.read("override.vwm")).unwrap();
    assert_eq!(
        changed.parameter(PICKUP1, 0x200000).unwrap().bits,
        2.25_f32.to_bits()
    );
    assert_eq!(
        changed.parameter(PICKUP1, 0x200001).unwrap().bits,
        (-22.5_f32).to_bits()
    );
    f.refused(
        &[
            "variax",
            "edit",
            "original.vwm",
            "--body-definitions",
            "definitions",
            "--pickup-position",
            "2",
            "middle",
            "--output",
            "no.vwm",
        ],
        "no middle pickup position",
    );
    definition[1..5].copy_from_slice(&11.0_f32.to_be_bytes());
    definition[5..9].copy_from_slice(&(-2.0_f32).to_be_bytes());
    f.put("definitions/strat.bin", &definition);
    f.success(&[
        "variax",
        "edit",
        "original.vwm",
        "--body-definitions",
        "definitions",
        "--pickup-position",
        "1",
        "bridge",
        "--output",
        "bounded.vwm",
    ]);
    let bounded = PresetFile::parse(f.read("bounded.vwm")).unwrap();
    assert_eq!(
        bounded.parameter(PICKUP1, 0x200000).unwrap().bits,
        9.5_f32.to_bits()
    );
    assert_eq!(
        bounded.parameter(PICKUP1, 0x200001).unwrap().bits,
        (-45.0_f32).to_bits()
    );
    f.refused(
        &[
            "variax",
            "edit",
            "original.vwm",
            "--model",
            "02010003",
            "03100012",
            "--pickup-position",
            "1",
            "bridge",
            "--output",
            "no.vwm",
        ],
        "unavailable for acoustic",
    );
    f.refused(
        &[
            "variax",
            "edit",
            "original.vwm",
            "--pickup-position",
            "1",
            "neck",
            "--output",
            "middle.vwm",
        ],
        "middle.vwm",
    );
    assert_eq!(f.read("middle.vwm"), middle.as_bytes());
    assert_eq!(f.read("original.vwm"), original);
    assert!(!f.path("no.vwm").exists());
}

#[test]
fn html_export_uses_the_shared_list_and_escapes_document_text() {
    let f = Fixture::new();
    f.success(&["variax", "new", "collection", "empty.l6c"]);
    f.success(&[
        "variax",
        "edit",
        "empty.l6c",
        "--bank-name",
        "0",
        "A & B",
        "--append-default",
        "0",
        "",
        "--output",
        "bank.l6c",
    ]);
    f.success(&[
        "variax",
        "edit",
        "bank.l6c",
        "--slot",
        "0",
        "0",
        "--name",
        "R < S",
        "--notes",
        "<script> & \"quoted\"",
        "--tuning-preset",
        "Drop D",
        "--output",
        "ready.l6c",
    ]);
    let original = f.read("ready.l6c");
    f.success(&["variax", "export-html", "ready.l6c", "models.html"]);
    let html = String::from_utf8(f.read("models.html")).unwrap();
    for fragment in [
        "A &amp; B",
        "R &lt; S",
        "&lt;script&gt; &amp; &quot;quoted&quot;",
        "<th>Location</th><th>Name</th><th>Notes</th>",
        "<td>1</td>",
    ] {
        assert!(html.contains(fragment), "missing {fragment}");
    }
    assert!(!html.contains("<script>"));
    f.refused(
        &["variax", "export-html", "empty.l6c", "models.html"],
        "models.html",
    );
    f.put("invalid.vwb", b"bad");
    f.refused(&["variax", "export-html", "invalid.vwb", "no.html"], "FORM");
    assert!(!f.path("no.html").exists());
    assert_eq!(f.read("models.html"), html.as_bytes());
    assert_eq!(f.read("ready.l6c"), original);
}

#[test]
fn backup_commands_admit_verified_captures_and_preserve_the_backup() {
    let f = Fixture::new();
    let names = line6_devices::family::variax::BANKS;
    let all_names: Vec<_> = names.into_iter().enumerate().collect();
    let complete =
        synthetic_backup::make_backup_with_names(f.0.path(), "complete", 60, 4, &all_names);
    let legacy = synthetic_backup::make_backup(f.0.path(), "legacy", 60, 4);
    let partial = synthetic_backup::make_backup(f.0.path(), "partial", 59, 4);
    let before = synthetic_backup::snapshot(&complete);
    let source = complete.file_name().unwrap().to_str().unwrap();
    let summary = f.success(&["variax", "inspect-backup", source]);
    assert!(summary.contains("Twin"));
    assert!(summary.contains("12/12 captured bank names"));
    f.success(&["variax", "import-backup", source, "imported.vwb"]);
    let output = f.read("imported.vwb");
    let bundle = BundleFile::parse(output.clone()).unwrap();
    assert_eq!(
        bundle
            .banks()
            .iter()
            .map(|bank| bank.presets().len())
            .sum::<usize>(),
        60
    );
    assert_eq!(bundle.banks()[0].name, names[0]);
    assert_eq!(bundle.banks()[0].presets()[0].name(), "Twin");
    assert!(!summary.contains("Active buffer"));

    let legacy = legacy.file_name().unwrap().to_str().unwrap();
    f.refused(
        &["variax", "import-backup", legacy, "no.vwb"],
        "missing bank-names",
    );
    let result = f.success(&["variax", "convert-backup", legacy, "converted.vwb"]);
    assert!(result.contains("2/12 captured bank names"));
    assert!(result.contains("live knob"));
    let converted = BundleFile::parse(f.read("converted.vwb")).unwrap();
    assert_eq!(converted.banks()[0].name, "Renamed Custom");
    assert_eq!(converted.banks()[1].name, names[1]);
    let partial = partial.file_name().unwrap().to_str().unwrap();
    f.refused(&["variax", "convert-backup", partial, "no.vwb"], "59 of 60");
    f.refused(
        &["variax", "import-backup", source, "imported.vwb"],
        "imported.vwb",
    );
    f.refused(
        &[
            "variax",
            "import-backup",
            source,
            &format!("{source}/inside.vwb"),
        ],
        "outside the Variax backup",
    );

    assert_eq!(f.read("imported.vwb"), output);
    assert_eq!(synthetic_backup::snapshot(&complete), before);
    let unlisted = synthetic_backup::make_backup(f.0.path(), "unlisted", 60, 4);
    let manifest_path = unlisted.join("MANIFEST.sha256");
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    let revised = manifest
        .lines()
        .filter(|line| !line.ends_with("  bank-names/00.syx"))
        .collect::<Vec<_>>()
        .join("\n");
    // Replace the manifest only in this synthetic fixture. The bank name file
    // still exists, but its bytes no longer have a verified manifest entry.
    fs::write(&manifest_path, revised).unwrap();
    f.refused(
        &["variax", "convert-backup", "unlisted", "no.vwb"],
        "manifest is missing bank-names/00.syx",
    );
    fs::create_dir(f.path("corrupt")).unwrap();
    f.put("corrupt/identity.syx", b"invalid");
    f.put("corrupt/MANIFEST.sha256", b"bad  identity.syx\n");
    f.refused(
        &["variax", "import-backup", "corrupt", "no.vwb"],
        "does not match MANIFEST.sha256",
    );
    assert!(!f.path("no.vwb").exists());
}

#[test]
fn session_import_keep_and_replace_resolve_only_after_verified_publication() {
    let fixture = Fixture::new();
    let names: Vec<_> = line6_devices::family::variax::BANKS
        .into_iter()
        .enumerate()
        .collect();
    let source =
        synthetic_backup::make_backup_with_names(fixture.0.path(), "captured", 60, 4, &names);
    let before = synthetic_backup::snapshot(&source);
    fixture.put("source.vwm", MODEL);
    fixture.put(
        "script.txt",
        b"open variax source.vwm\n\
          variax edit --name Local\n\
          variax open-backup captured kept.vwb --keep\n\
          variax inspect\n\
          variax open-backup captured kept.vwb --replace --confirm\n\
          variax inspect\n\
          variax open-backup captured replaced.vwb --replace --confirm\n\
          variax inspect --slot 0 0\n\
          quit\n",
    );
    let output = fixture.run(&["session", "script.txt"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("kept.vwb"));
    let log = String::from_utf8(output.stdout).unwrap();
    assert_eq!(log.matches("Local").count(), 2, "{log}");
    assert!(log.contains("Twin"), "{log}");
    assert_eq!(fixture.read("kept.vwb"), fixture.read("replaced.vwb"));
    assert_eq!(fixture.read("source.vwm"), MODEL);
    assert_eq!(synthetic_backup::snapshot(&source), before);
}

#[test]
fn parked_backup_keeps_library_selection_but_reopened_file_uses_history_selection() {
    let fixture = Fixture::new();
    let bank_names: Vec<_> = line6_devices::family::variax::BANKS
        .into_iter()
        .enumerate()
        .collect();
    synthetic_backup::make_backup_with_names(fixture.0.path(), "captured", 60, 4, &bank_names);
    fixture.put("source.vwm", MODEL);
    fixture.put(
        "script.txt",
        b"open variax source.vwm\n\
          variax open-backup captured imported.vwb --replace --confirm\n\
          variax edit --name Edited\n\
          variax select 0 1\n\
          save-as parked.vwb\n\
          variax open source.vwm\n\
          variax return-library\n\
          undo\n\
          variax edit --name Selected\n\
          save-as parked-result.vwb\n\
          variax open imported.vwb\n\
          variax edit --name Edited\n\
          variax select 0 1\n\
          undo\n\
          variax edit --name Selected\n\
          save-as file-result.vwb\n\
          quit\n",
    );
    fixture.success(&["session", "script.txt"]);

    // #516: the import has a library origin, even after parking. Opening
    // the exported file as a regular document uses ordinary file history.
    let parked = BundleFile::parse(fixture.read("parked-result.vwb")).unwrap();
    let file = BundleFile::parse(fixture.read("file-result.vwb")).unwrap();
    assert_eq!(parked.banks()[0].presets()[1].name(), "Selected");
    assert_eq!(file.banks()[0].presets()[0].name(), "Selected");
}

#[test]
fn variax_selector_views_use_editor_choices_and_file_positions() {
    let fixture = Fixture::new();
    fixture.success(&["variax", "new", "bank", "bank.vwb"]);
    fixture.success(&["variax", "new", "model", "guitar.vwm"]);
    let before = fixture.read("bank.vwb");
    let electrical = fixture.success(&["variax", "choices", "electrical"]);
    assert!(electrical.contains("Taper\t0\tLinear\nTaper\t1\tAudio"));
    assert!(electrical.contains("Tone capacitance\t-0.047\tBypass tone (47 nF)"));
    let models = fixture.success(&["variax", "models"]);
    assert!(models.contains("body\t03100000\t"));
    assert!(models.contains("pickup\t03110000\t"));
    assert!(
        fixture
            .success(&["variax", "choices", "banks", "bank.vwb"])
            .contains("\tavailable")
    );
    let placements = fixture.success(&["variax", "choices", "placement", "bank.vwb"]);
    assert_eq!(placements.lines().count(), 60);
    assert!(placements.starts_with("0\t0\t"));
    let positions = fixture.success(&["variax", "choices", "pickup-positions", "guitar.vwm"]);
    assert!(positions.starts_with("bridge\tBridge\n"));
    assert!(positions.ends_with("neck\tNeck\n"));
    let bad_slot = fixture.run(&[
        "variax",
        "choices",
        "pickup-positions",
        "bank.vwb",
        "--slot",
        "bad",
        "0",
    ]);
    assert_eq!(bad_slot.status.code(), Some(2), "{bad_slot:?}");
    let missing_file = fixture.run(&["variax", "choices", "banks", "missing.vwb"]);
    assert_eq!(missing_file.status.code(), Some(1), "{missing_file:?}");
    assert_eq!(fixture.read("bank.vwb"), before);
}

#[test]
fn editor_output_replacement_requires_cli_flag_and_refuses_backups() {
    let fixture = Fixture::new();
    fixture.put("existing.vwm", MODEL);
    let new = ["variax", "new", "model", "existing.vwm"];
    fixture.refused(&new, "existing.vwm");
    assert_eq!(fixture.read("existing.vwm"), MODEL);
    fixture.success(&[new.as_slice(), &["--replace"]].concat());
    assert!(EditorDocument::open(&fixture.path("existing.vwm")).is_ok());

    fixture.put("bank.vwb", BANK);
    let extract = ["variax", "extract", "bank.vwb", "1", "0", "existing.vwm"];
    let before = fixture.read("existing.vwm");
    fixture.refused(&extract, "existing.vwm");
    assert_eq!(fixture.read("existing.vwm"), before);
    fixture.success(&[extract.as_slice(), &["--replace"]].concat());

    fs::create_dir(fixture.path("backup")).unwrap();
    fixture.put("backup/keep.vwm", b"protected");
    fixture.refused(
        &[
            "variax",
            "edit",
            "existing.vwm",
            "--output",
            "backup/keep.vwm",
            "--replace",
        ],
        "Cannot replace",
    );
    assert_eq!(fixture.read("backup/keep.vwm"), b"protected");
    assert!(
        fixture
            .success(&["variax", "new", "--help"])
            .contains("--replace")
    );
}

#[test]
fn variax_new_cannot_replace_firmware_or_other_artifacts_in_a_regular_folder() {
    let fixture = Fixture::new();
    let backup = BundleFile::new_default_bundle().unwrap();
    let firmware = b"FORM\0\0\0\x04VXFL";
    for (name, original) in [
        ("amp.vxf", firmware.as_slice()),
        ("renamed-firmware.vwm", firmware.as_slice()),
        ("session-log.vwm", &b"{\"category\":\"ui\"}\n"[..]),
        ("saved-capture.vwm", &b"\xf0\x00\x01\x0c\xf7"[..]),
        ("archive.vwm", &b"PK\x03\x04"[..]),
        ("my-guitar.vwb", backup.as_bytes()),
        ("library-with-model-extension.vwm", backup.as_bytes()),
    ] {
        fixture.put(name, original);
        fixture.refused(
            &["variax", "new", "model", name, "--replace"],
            "Cannot replace",
        );
        assert_eq!(fixture.read(name), original);
    }
    fixture.refused(
        &[
            "variax",
            "new",
            "bank",
            "my-guitar.vwb",
            "--author",
            "Different",
            "--replace",
        ],
        "Cannot replace",
    );
    assert_eq!(fixture.read("my-guitar.vwb"), backup.as_bytes());
}
