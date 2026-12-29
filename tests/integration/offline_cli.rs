use crate::common;

use common::workbench_command;
use std::{ffi::OsStr, fs, path::Path, process::Output};

// Exercise the in-memory session handoff in the CLI's integration harness.
use crate::cli;
const _: fn(
    Option<variax_workbench::cli_actions::Command>,
    Vec<std::ffi::OsString>,
) -> Result<(), variax_workbench::cli_output::CommandError> = cli::run;

const VARIAX: &[u8] = include_bytes!("../fixtures/editor-preset.vwm");

fn cli<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let data = tempfile::tempdir().unwrap();
    workbench_command!("variax-workbench", data.path())
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failure(output: Output, message: &str) {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains(message), "{stderr}");
}

fn inspect(path: &Path) -> Output {
    cli(["preset".as_ref(), "inspect".as_ref(), path.as_os_str()])
}

fn rename(input: &Path, output: &Path, name: &str) -> Output {
    cli([
        "preset".as_ref(),
        "rename".as_ref(),
        input.as_os_str(),
        output.as_os_str(),
        name.as_ref(),
    ])
}

fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = tag.to_vec();
    bytes.extend((data.len() as u32).to_be_bytes());
    bytes.extend(data);
    if !data.len().is_multiple_of(2) {
        bytes.push(0xa5);
    }
    bytes
}

fn podxt() -> Vec<u8> {
    // Synthetic tone, including opaque PINF tail, PARM and odd chunk padding.
    let mut pinf = [0; 80];
    pinf[..4].copy_from_slice(&1u32.to_be_bytes());
    pinf[4..8].copy_from_slice(&0x0003_000au32.to_be_bytes());
    pinf[8..14].copy_from_slice(&[0, b'P', 0, b'O', 0, b'D']);
    pinf[16..18].copy_from_slice(&[0xa7, 0xcc]);
    pinf[72..].copy_from_slice(&[3, 1, 0, 0, 4, 5, 6, 7]);
    let mut model = b"MODL".to_vec();
    model.extend(chunk(b"MINF", &[0, 3, 0, 7, 0, 3, 0, 0, 1, 9, 8, 1]));
    model.extend(chunk(b"PARM", &[1, 2, 3, 4, 5]));
    let mut patch = b"PATC".to_vec();
    patch.extend(chunk(b"LIST", &model));
    let mut form = b"L6AS".to_vec();
    form.extend(chunk(b"JUNK", &[0xf1, 0xf2, 0xf3]));
    form.extend(chunk(b"PINF", &pinf));
    form.extend(chunk(b"LIST", &patch));
    chunk(b"FORM", &form)
}

fn append_form_chunk(bytes: &mut Vec<u8>, raw_chunk: &[u8]) {
    bytes.extend(raw_chunk);
    let len = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&len.to_be_bytes());
}

#[cfg(feature = "gui")]
#[test]
fn gui_log_default_reports_the_compiled_level_without_creating_session_data() {
    let data = tempfile::tempdir().unwrap();
    let output = workbench_command!("variax-workbench-gui", data.path())
        .arg("--log-default-level")
        .output()
        .unwrap();
    assert_eq!(
        success(output),
        format!("{}\n", variax_workbench::session_log::DEFAULT_LEVEL.label()),
    );
    assert!(data.path().read_dir().unwrap().next().is_none());
}

#[test]
fn structured_help_describes_offline_commands_and_build_capabilities() {
    let device = success(cli(["device", "--help"]));
    for command in [
        "device check",
        "device podxt-diagnostic",
        "device string-volume",
    ] {
        assert!(device.contains(command));
    }
    let check = success(cli(["device", "check", "--help"]));
    assert!(check.contains("Enter defaults to No"));
    assert!(check.contains("--save-report FILE"));
    let backup = success(cli(["device", "backup", "--help"]));
    assert!(backup.contains("--full with variax on Linux"));
    let help = success(cli(["--help"]));
    assert_eq!(help, success(cli(["-h"])));
    assert_eq!(help, success(cli(["help"])));
    for command in [
        "gui [OPTIONS]",
        "preset inspect",
        "preset rename",
        "preview",
    ] {
        assert!(help.contains(command), "{help}");
    }
    assert!(help.contains("read-current --help"));
    assert!(!help.contains("read-current OUTPUT.vwm"));
    let presets = success(cli(["preset", "--help"]));
    assert!(presets.contains("FORM/L6PA, FORM/L6FS or FORM/L6AS"));
    assert!(presets.contains("Variax 600                inspect, rename"));
    assert!(presets.contains("PODxt Live                inspect, rename"));
    assert!(presets.contains("POD HD500X                unavailable"));
    assert!(presets.contains("Workbench HD              inspect"));
    let inspect_help = success(cli(["preset", "inspect", "--help"]));
    assert!(inspect_help.contains("WB2P/WB2K/WB2B"));
    failure(cli(["preset", "inspect"]), "preset inspect FILE");
}

#[test]
fn gui_dispatch_preserves_launcher_help_version_and_argument_errors() {
    #[cfg(feature = "gui")]
    {
        let data = tempfile::tempdir().unwrap();
        let direct_gui = |arg| {
            workbench_command!("variax-workbench-gui", data.path())
                .arg(arg)
                .output()
                .unwrap()
        };
        for arg in ["--help", "--version", "--preset"] {
            let direct = direct_gui(arg);
            let nested = cli(["gui", arg]);
            assert_eq!(direct.status, nested.status);
            assert_eq!(direct.stdout, nested.stdout);
            assert_eq!(direct.stderr, nested.stderr);
            if arg == "--preset" {
                failure(nested, "--preset requires a value");
            } else {
                assert!(!success(nested).is_empty());
            }
        }
    }
    #[cfg(not(feature = "gui"))]
    failure(cli(["gui", "--help"]), "GUI unavailable in this build");
}

#[test]
fn inspect_and_rename_by_content_preserve_every_byte_outside_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut variax = VARIAX.to_vec();
    append_form_chunk(&mut variax, &chunk(b"JUNK", &[0xf1, 0xf2, 0xf3]));
    let guitar_xt = |target: u32| {
        let mut bytes = podxt();
        bytes[36..40].copy_from_slice(&target.to_be_bytes());
        bytes
    };
    for (input_file, bytes, name_at, family, kind, device, version, old, model_count, new) in [
        (
            "guitar.l6t",
            variax,
            28,
            "Variax Workbench",
            "L6PA",
            "00070004",
            "00000000",
            "Synthetic",
            0,
            "New Guitar",
        ),
        (
            "pod.vwm",
            podxt(),
            40,
            "PODxt Live",
            "L6AS",
            "0003000a",
            "03010000",
            "POD",
            1,
            "POD 🎸",
        ),
        (
            "desktop.l6t",
            guitar_xt(0x0003_0002),
            40,
            "PODxt",
            "L6AS",
            "00030002",
            "03010000",
            "POD",
            1,
            "Renamed",
        ),
        (
            "pro.l6t",
            guitar_xt(0x0003_0005),
            40,
            "PODxt Pro",
            "L6AS",
            "00030005",
            "03010000",
            "POD",
            1,
            "Renamed",
        ),
    ] {
        let input = dir.path().join(input_file);
        let output = dir.path().join(format!("{input_file}.renamed"));
        fs::write(&input, &bytes).unwrap();
        let summary = |name: &str| {
            format!(
                "family\t{family}\nname\t{name:?}\nformat\tFORM/{kind}\ndevice\t{device}\nversion\t{version}\nmodels\t{model_count}\n"
            )
        };
        assert_eq!(success(inspect(&input)), summary(old));
        assert!(success(rename(&input, &output, new)).is_empty());
        assert_eq!(fs::read(&input).unwrap(), bytes);
        let mut expected = bytes.clone();
        expected[name_at..name_at + 64].fill(0);
        for (word, dest) in new
            .encode_utf16()
            .zip(expected[name_at..name_at + 64].as_chunks_mut::<2>().0)
        {
            dest.copy_from_slice(&word.to_be_bytes());
        }
        assert_eq!(fs::read(&output).unwrap(), expected);
        assert_eq!(success(inspect(&output)), summary(new));

        let unchanged = dir.path().join(format!("{input_file}.unchanged"));
        success(rename(&input, &unchanged, old));
        assert_eq!(fs::read(&unchanged).unwrap(), bytes);
    }
}

#[test]
fn legacy_electric_targets_and_shared_form_kinds_are_supported() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("preset");
    let mut variax_500_700 = VARIAX.to_vec();
    variax_500_700[24..28].copy_from_slice(&0x0007_0000u32.to_be_bytes());
    for (mut bytes, device) in [
        (VARIAX.to_vec(), "00070004"),
        (variax_500_700, "00070000"),
        (podxt(), "0003000a"),
    ] {
        for kind in [b"L6PA", b"L6FS", b"L6AS"] {
            bytes[8..12].copy_from_slice(kind);
            fs::write(&input, &bytes).unwrap();
            let summary = success(inspect(&input));
            let kind = std::str::from_utf8(kind).unwrap();
            assert!(summary.contains(&format!("format\tFORM/{kind}\ndevice\t{device}\n")));
        }
    }
}

#[test]
fn conflicting_target_metadata_and_patch_containers_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("ambiguous.vwm");
    let output = dir.path().join("copy.vwm");
    let pod = podxt();
    let mut conflicting_pinf = VARIAX.to_vec();
    append_form_chunk(&mut conflicting_pinf, &pod[24..112]);
    let duplicate = chunk(b"LIST", b"PATC");
    let mut duplicate_pod_patch = pod;
    append_form_chunk(&mut duplicate_pod_patch, &duplicate);
    let mut duplicate_variax_patch = VARIAX.to_vec();
    append_form_chunk(&mut duplicate_variax_patch, &duplicate);
    for (bytes, message) in [
        (conflicting_pinf, "ambiguous duplicate PINF"),
        (duplicate_pod_patch, "expected exactly one PATC container"),
        (
            duplicate_variax_patch,
            "expected exactly one PATC container",
        ),
    ] {
        fs::write(&input, bytes).unwrap();
        failure(inspect(&input), message);
        failure(rename(&input, &output, "Renamed"), message);
        assert!(!output.exists());
    }
}

#[test]
fn preset_inspect_previews_workbench_hd_presets_banks_and_bundles() {
    use variax_workbench::workbench_hd_bank_bundle::{
        BANKS_PER_BUNDLE, PRESETS_PER_BANK, Wb2Bank, Wb2Bundle, Wb2PresetRecord,
    };

    let names: Vec<_> = (1..=BANKS_PER_BUNDLE * PRESETS_PER_BANK)
        .map(|number| format!("Model {number}"))
        .collect();
    let presets: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut form = b"WB2P".to_vec();
            form.extend(chunk(b"PINF", &[0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0]));
            form.extend(chunk(b"LIST", b"PRST"));
            let mut meta = b"META".to_vec();
            if index != 1 {
                meta.extend(chunk(b"INAM", format!("{name}\0").as_bytes()));
            }
            form.extend(chunk(b"LIST", &meta));
            if index == 0 {
                // The desktop accepts WB2 files beyond the legacy preset limit.
                form.extend(chunk(b"JUNK", &vec![0; 1024 * 1024]));
            }
            chunk(b"FORM", &form)
        })
        .collect();
    let bank_records = std::array::from_fn(|bank| {
        Wb2Bank::new(
            &[0; 12],
            std::array::from_fn(|slot| {
                Wb2PresetRecord::parse(&presets[bank * PRESETS_PER_BANK + slot]).unwrap()
            }),
        )
        .unwrap()
    });
    let bank = bank_records[0].to_bytes().unwrap();
    let bundle = Wb2Bundle::new(&[0; 12], bank_records)
        .unwrap()
        .to_bytes()
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    for (filename, tag, count, bytes) in [
        ("preset.whd", "WB2P", 1, &presets[0]),
        ("bank.bnk", "WB2K", 5, &bank),
        ("bundle.unrelated", "WB2B", 60, &bundle),
    ] {
        let path = dir.path().join(filename);
        fs::write(&path, bytes).unwrap();
        let preview = success(inspect(&path));
        let mut lines = preview.lines();
        assert_eq!(lines.next(), Some("family\tWorkbench HD"));
        assert_eq!(lines.next(), Some(format!("format\tFORM/{tag}").as_str()));
        assert_eq!(lines.next(), Some(format!("presets\t{count}").as_str()));
        let expected: Vec<_> = names[..count]
            .iter()
            .enumerate()
            .map(|(index, name)| {
                let bank = index / PRESETS_PER_BANK + 1;
                let slot = index % PRESETS_PER_BANK + 1;
                let name = if index == 1 { "Unnamed preset" } else { name };
                format!("preset\t{bank}\t{slot}\t{name:?}")
            })
            .collect();
        assert_eq!(lines.collect::<Vec<_>>(), expected);
    }
    let broken = dir.path().join("broken.whd");
    fs::write(&broken, b"FORM\0\0\0\x04WB2P").unwrap();
    failure(inspect(&broken), "missing WB2P PINF");
    fs::write(&broken, b"H5EP").unwrap();
    failure(inspect(&broken), "expected an individual FORM tone");
}

#[test]
fn malformed_unsupported_and_unbounded_inputs_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("test.vwm");
    let output = dir.path().join("copy");
    let mut wrong_target = VARIAX.to_vec();
    wrong_target[24..28].copy_from_slice(&0x0007_0001u32.to_be_bytes());
    let mut malformed_pod = podxt();
    malformed_pod.pop();
    let mut malformed_variax = VARIAX.to_vec();
    malformed_variax[12..16].copy_from_slice(b"JUNK");
    for (bytes, message) in [
        (
            wrong_target.as_slice(),
            "unsupported preset target 00070001",
        ),
        (&malformed_pod, "FORM length does not match"),
        (&malformed_variax, "missing PINF chunk"),
        (
            include_bytes!("../fixtures/synthetic-bank.vwb"),
            "expected FORM/L6PA",
        ),
        (
            include_bytes!("../fixtures/type12-source.h5ep"),
            "expected an individual FORM tone",
        ),
        (b"", "expected an individual FORM tone"),
    ] {
        fs::write(&input, bytes).unwrap();
        failure(inspect(&input), message);
        failure(rename(&input, &output, "Renamed"), message);
        assert!(!output.exists());
    }
    fs::File::create(&input)
        .unwrap()
        .set_len(1_048_577)
        .unwrap();
    failure(inspect(&input), "exceeds the 1 MiB");
    failure(inspect(dir.path()), "input must be a regular file");
}

#[test]
fn rename_checks_family_name_limits_and_output_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("original");
    let existing = dir.path().join("existing");
    let missing = dir.path().join("new");
    fs::write(&existing, b"keep me").unwrap();
    for (original, invalid, message) in [
        (VARIAX.to_vec(), "🎸".to_owned(), "at most 18"),
        (podxt(), "🎸".repeat(17), "at most 32 UTF-16 code units"),
    ] {
        fs::write(&input, &original).unwrap();
        failure(rename(&input, &missing, &invalid), message);
        assert!(!missing.exists());
        failure(rename(&input, &existing, "Renamed"), "existing");
        failure(rename(&input, &input, "Renamed"), "original");
        assert_eq!(fs::read(&existing).unwrap(), b"keep me");
        assert_eq!(fs::read(&input).unwrap(), original);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[test]
fn legacy_commands_keep_output_exit_status_and_saved_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("original.vwm");
    let output = dir.path().join("renamed.vwm");
    let new_output = dir.path().join("new.vwm");
    fs::write(&input, VARIAX).unwrap();
    assert_eq!(
        success(cli(["inspect".as_ref(), input.as_os_str()])),
        "name\tSynthetic\ndevice\t00070004\nversion\t00000000\n"
    );
    assert!(
        success(cli([
            "rename".as_ref(),
            input.as_os_str(),
            output.as_os_str(),
            "Copy".as_ref()
        ]))
        .is_empty()
    );
    success(rename(&input, &new_output, "Copy"));
    assert_eq!(fs::read(&output).unwrap(), fs::read(&new_output).unwrap());
    assert_eq!(
        success(cli(["preview"])),
        "Offline byte preview; no device opened. Live access is locked.\n\
         PODxt routing enable: f0 00 01 0c 03 23 01 f7\n\
         Variax MIDI enable:   f0 00 01 0c 07 00 2a 01 f7\n\
         Metadata block 1:    f0 00 01 0c 07 00 3c 00 02 00 00 00 00 03 05 03 00 00 00 f7\n\
         Metadata block 2:    f0 00 01 0c 07 00 3c 00 02 00 00 00 00 03 07 03 00 00 00 f7\n"
    );
    failure(cli(["inspect"]), "Usage: variax-workbench preview");
    failure(cli([] as [&str; 0]), "Usage: variax-workbench preview");
}

// Non-UTF-8 file names are a Linux capability; macOS (APFS/HFS+) and Windows
// reject them, so this path is only exercised on Linux.
#[cfg(target_os = "linux")]
#[test]
fn preset_subcommands_accept_non_unicode_paths() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join(OsStr::from_bytes(b"test-\xff"));
    let output = dir.path().join(OsStr::from_bytes(b"copy-\xff"));
    fs::write(&input, VARIAX).unwrap();
    assert!(success(inspect(&input)).contains("Synthetic"));
    success(rename(&input, &output, "Renamed"));
    assert!(success(inspect(&output)).contains("Renamed"));
}

#[test]
fn offline_capability_help_shows_shared_profiles_without_selecting_a_device() {
    let help = success(cli(["device", "--help"]));
    assert!(help.contains("device capabilities [FAMILY]"));
    assert!(help.contains("device list [--json]"));
    assert!(help.contains("device status [FAMILY] [--unit ID] [--json] [--yes]"));
    let read_help = success(cli(["device", "read-current", "--help"]));
    assert!(read_help.contains("device read-current variax|podxt [--unit ID]"));
    assert!(read_help.contains("declined by default"));
    let backup_help = success(cli(["device", "backup", "--help"]));
    assert!(backup_help.contains("device backup variax|podxt [--output DIRECTORY]"));
    assert!(backup_help.contains("Variax changes presets while reading"));
    assert!(backup_help.contains("declined by default"));

    let recall_help = success(cli(["device", "recall", "--help"]));
    assert!(recall_help.contains("device recall podxt CHANNEL"));
    let select_help = success(cli(["device", "select", "podxt", "--help"]));
    assert!(select_help.contains("device select podxt CHANNEL --yes --confirm"));
    assert!(select_help.contains("one Program Change"));
    assert!(recall_help.contains("--yes"));
    assert!(recall_help.contains("--confirm"));
    assert!(recall_help.contains("Unsaved playing-tone edits block the switch"));
    assert!(recall_help.contains("--discard-playing-edits"));
    assert!(recall_help.contains("--cancel"));

    for verb in ["stage", "edit"] {
        let edit_help = success(cli(["device", verb, "--help"]));
        assert!(edit_help.contains("--yes --confirm"));
        assert!(edit_help.contains("drive"));
        assert!(edit_help.contains("gate-threshold"));
        assert!(edit_help.contains("delay-time"));
    }
    let follow_help = success(cli(["device", "follow", "--help"]));
    assert!(follow_help.contains("device follow variax|podxt --yes"));
    assert!(follow_help.contains("Ctrl+C"));
    assert!(follow_help.contains("--draft FILE.l6t --draft-channel CHANNEL --confirm"));
    let tuner_help = success(cli(["device", "tuner", "--help"]));
    assert!(tuner_help.contains("device tuner podxt --yes"));
    assert!(tuner_help.contains("--analog"));
    assert!(tuner_help.contains("until you stop it or the PODxt leaves tuner mode"));

    let store_help = success(cli(["device", "store", "--help"]));
    assert!(store_help.contains("device store podxt SLOT [BACKUP_DIR] --yes --confirm"));
    assert!(store_help.contains("its own entry in an explicitly supplied backup"));

    for verb in [
        "review-locker-channel",
        "review-current-store",
        "verify-current-store-backup",
        "verify-whole-tone-backup",
        "store-current",
    ] {
        let usage = success(cli(["device", verb, "--help"]));
        assert!(usage.contains(&format!("device {verb} podxt ")));
        assert!(usage.contains("--yes --confirm"));
    }

    for verb in ["write-to-device", "read-unmodified", "revert", "sync"] {
        assert!(help.contains(&format!("device {verb} variax")));
        let command_help = success(cli(["device", verb, "variax", "--help"]));
        assert!(command_help.contains("--slot BANK SLOT"));
        assert!(command_help.contains("--yes --confirm"));
        assert!(command_help.contains("zero-based"));
        assert!(command_help.contains("Ctrl+C"));
    }

    let all = success(cli(["device", "capabilities"]));
    for profile in variax_workbench::rig::ProductProfile::ALL {
        assert!(all.contains(profile.label()), "{all}");
    }
    let pod = success(cli(["device", "capabilities", "podxt"]));
    assert!(pod.contains("podxt  PODxt Live"));
    assert!(pod.contains("Archived firmware 3.01 (0x03010000)"), "{pod}");
    assert!(pod.contains("OpenPodPreset  [offline]  implemented: preset inspect"));
    assert!(
        pod.contains("SendControl  [no live route in static matrix]  implemented: device edit")
    );
    assert!(!pod.contains("Variax 600"));
    let hd = success(cli(["device", "capabilities", "hd500x"]));
    assert!(hd.contains(
        "SendControl  [no live route in static matrix]  pending: #372 (catalogue-only-capabilities)"
    ));
    failure(cli(["device", "capabilities", "absent"]), "Unknown family");
}

#[test]
fn diagnostics_reports_the_compiled_default_without_starting_a_session() {
    let data = tempfile::tempdir().unwrap();
    let output = workbench_command!("variax-workbench", data.path())
        .args(["diagnostics", "log-default-level"])
        .output()
        .unwrap();
    assert_eq!(
        success(output),
        format!("{}\n", variax_workbench::session_log::DEFAULT_LEVEL.label())
    );
    assert!(data.path().read_dir().unwrap().next().is_none());
}

#[test]
fn coverage_lists_gui_controls_and_capabilities() {
    let coverage = success(cli(["coverage"]));
    for item in [
        "`ShellAction::Help` | Implemented",
        "`PodxtAction::SwapToneSettings` | Implemented · `session`",
        "`Control::PodxtChannel` | Implemented · `device select podxt`",
        "`DeviceCheckAuxAction::PlaySavedTone` | Implemented · `device recall`",
        "`PodxtAction::StoreOriginalSlot` | Implemented · `device store`",
        "`PodxtAction::VerifyOriginalStoreBackup` | Implemented · `device store`",
        "`PodxtSelection::StoreSlot` | Implemented · `device store`",
        "`PodxtAction::StoreCurrentTone` | Implemented · `device store-current`",
        "`PodxtAction::ReviewCurrentStore` | Implemented · `device review-current-store`",
        "`PodxtAction::CloseCurrentStore` | Implemented · `device review-current-store`",
        "`PodxtAction::VerifyCurrentStoreBackup` | Implemented · `device verify-current-store-backup`",
        "`PodxtAction::VerifyWholeToneBackup` | Implemented · `device verify-whole-tone-backup`",
        "`PodxtAction::StoreSyncSlot` | Implemented · `session`",
        "`PodxtAction::QueueSync` | Implemented · `session`",
        "`PodxtAction::QueueSelectedSlot` | Implemented · `session`",
        "`PodxtAction::PrepareSyncSlot` | Implemented · `session`",
        "`PodxtAction::CancelSync` | Implemented · `session`",
        "`PodxtSelection::StoreBank` | Implemented · `session`",
        "`PodxtSelection::DeviceSlot` | Implemented · `session`",
        "`PodxtDropDirection::FileToDevice` | Implemented · `session`",
        "`PodxtDropDirection::DeviceToDevice` | Implemented · `session`",
        "`EditorAction::Follow` | Implemented · `device follow`",
        "`PodxtAction::FollowPlayingTone` | Implemented · `device follow`",
        "`PodxtAction::OpenTuner` | Implemented · `device tuner`",
        "`PodxtAction::StopTuner` | Implemented · `device tuner`",
        "`PodxtAction::DismissTuner` | Implemented · `device tuner`",
        "`SharedWidget::TunerView` | Implemented · `device tuner`",
        "`PodxtAction::ConfirmChannelSwitch` | Implemented · `device recall`",
        "`PodxtAction::ReviewLockerChannel` | Implemented · `device review-locker-channel`",
        "`PodxtAction::DismissLockerChannelReview` | Implemented · `device review-locker-channel`",
        "`podxt/SwitchBank` · PODxt Live | Implemented · `device select podxt`",
        "`VariaxCommand::WriteToDevice` | Implemented · `device write-to-device variax`",
        "`VariaxCommand::ReadUnmodified` | Implemented · `device read-unmodified variax`",
        "`VariaxCommand::RevertSlot` | Implemented · `device revert variax`",
        "`VariaxCommand::Sync` | Implemented · `device sync variax`",
        "`VariaxDialog::Sync` | Implemented · `device sync variax`",
        "`Device Check · PODxt Live current tone` | Implemented · `device read-current`",
        "`DeviceCheckAuxAction::VariaxBackup` | Implemented · `device backup`",
        "`DeviceCheckAuxAction::PodxtBackup` | Implemented · `device backup`",
        "`PodxtAction::RefreshToneBank` | Implemented · `device download`",
        "`ShellAction::RetryDownload` | Implemented · `device download`",
        "`ShellAction::RetryPodxtIdentity` | Implemented · `device status`",
        "`VariaxCommand::GetEditBuffer` | Implemented · `device download`",
        "`VariaxCommand::OpenDownloadedLibrary` | Implemented · `session`",
        "`ShellAction::OpenDeviceCheck` | Implemented · `device check`",
        "`DeviceCheckIntent::Consent` | Implemented · `device check`",
        "`DeviceCheckStage::UsbRecognition` | Implemented · `device check`",
        "`DeviceCheckStage::Identification` | Implemented · `device check`",
        "`DeviceCheckStage::SettingsRead` | Implemented · `device check`",
        "`DeviceCheckStage::ChangeCheck` | Implemented · `device check`",
        "`VariaxCommand::StringVolume` | Implemented · `device string-volume`",
        "`VariaxDialog::StringVolume` | Implemented · `device string-volume`",
        "`EditorAction::StringPreview` | Implemented · `device string-volume`",
        "`EditorAction::StringLevel` | Implemented · `device string-volume`",
        "`PodxtAction::ReadDiagnosticTone` | Implemented · `device podxt-diagnostic`",
        "`PodxtAction::ReadDiagnosticPacks` | Implemented · `device podxt-diagnostic`",
        "`PodxtAction::ReadDiagnosticGlobals` | Implemented · `device podxt-diagnostic`",
        "`PodxtAction::CancelDiagnosticRead` | Implemented · `device podxt-diagnostic`",
        "`variax/BindDriver` · Variax 600 | Implemented · `device check`",
        "`podxt/OpenMidi` · PODxt Live | Implemented · `device status`",
        "`variax/ReadInstalledUsbComponent` · Variax 600 | Catalogue only",
        "`podxt/ReadInstalledUsbComponent` · PODxt Live | Catalogue only",
        "`variax/OpenMidi` · Variax 600 | Implemented · `device status`",
        "`podxt/BindDriver` · PODxt Live | Catalogue only",
        "`DeviceCheckAuxAction::VariaxFullBackup` | Implemented · `device backup`",
        "`hd500x/EditPodPreset` · POD HD500X | Implemented · `hd500x edit`",
        "`WorkbenchHdIntent::SelectPreset` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::SelectAll` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::CopyPresets` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::PastePresets` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::SetParameter` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::Undo` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::Redo` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::RevertToOriginal` | Implemented · `workbench-hd edit`",
        "`WorkbenchHdIntent::SendHdEdit` | Implemented · `workbench-hd send-to-guitar`",
        "`WorkbenchHdIntent::StoreHdSlot` | Implemented · `workbench-hd write-to-slot`",
        "`WorkbenchHdIntent::UploadHdAll` | Implemented · `workbench-hd upload-all`",
        "`WorkbenchHdIntent::DownloadHdLibrary` | Implemented · `workbench-hd download-all`",
        "`WorkbenchHdIntent::HdStringLevel` | Implemented · `workbench-hd simulate-levels`",
        "`WorkbenchHdIntent::HdPitchCents` | Implemented · `workbench-hd simulate-pitch-fx`",
        "`WorkbenchHdIntent::SelectHdGuitarTuning` | Implemented · `workbench-hd simulate-tunings`",
        "PODxt control/drive (staged or live) | Implemented · `device edit`",
        "PODxt control/tempo (staged or live) | Implemented · `device edit`",
        "`PodxtEditScope::Staged` | Implemented · `device stage`",
        "`PodxtAction::ApplyStagedEdits` | Implemented · `device edit-session`",
        "`PodxtAction::UndoLiveEdits` | Implemented · `device edit-session`",
        "`PodxtAction::DiscardStagedEdits` | Implemented · `device edit-session`",
        "`PodxtAction::DiscardDraftsOnClose` | Implemented · `device edit-session`",
        "`PodxtAction::DiscardLockerChangesOnClose` | Implemented · `device edit-session`",
        "`PodxtAction::RevertSelectedSlot` | Implemented · `device edit-session`",
        "`PodxtAction::RevertStagedSlots` | Implemented · `device edit-session`",
        "`PodxtAction::TapTempo` | Implemented · `device edit-session`",
        "`PodxtAction::EnterEdit` | Implemented · `device edit-session`",
        "`PodxtAction::EnterLive` | Implemented · `device edit-session`",
        "`PodxtAction::EndEditSession` | Implemented · `device edit-session`",
        "`PodxtAction::RecoverEditSession` | Implemented · `device edit-session`",
        "`PodxtAction::ReplaySessionDraft` | Implemented · `device edit-session`",
        "`PodxtAction::ReplaySessionDraft · physical channel selection` | Implemented · `device follow`",
        "`PodxtAction::ResendWholeTone` | Implemented · `device edit-session`",
        "`PodxtAction::ApplyPendingAmpOnClose` | Implemented · `session`",
        "`PodxtAction::DiscardPendingAmpOnClose` | Implemented · `session`",
        "`PodxtAction::ApplyPendingEqResetOnClose` | Implemented · `session`",
        "`PodxtAction::DiscardPendingEqResetOnClose` | Implemented · `session`",
        "`UiAction::PodxtEdit` | Implemented · `device edit`",
        "`podxt/SendControl` · PODxt Live | Implemented · `device edit`",
        "`VariaxCommand::SendEditBuffer` | Implemented · `session`",
        "`DeviceCheckAuxAction::TryCurrentTone` | Implemented · `device try-current-tone`",
    ] {
        assert!(coverage.contains(item), "missing {item}");
    }
    assert!(coverage.contains("issues/316"));
}

#[test]
fn coverage_reports_the_approved_exemptions_and_tracked_capabilities() {
    let coverage = success(cli(["coverage"]));
    let (_, table_body) = coverage.split_once("| --- | --- |\n").unwrap();
    let rows: Vec<_> = table_body
        .lines()
        .filter_map(|line| line.strip_prefix("| "))
        .filter_map(|line| line.split_once(" | "))
        .collect();
    let count = |status: &str| {
        rows.iter()
            .filter(|(_, entry)| entry.starts_with(status))
            .count()
    };
    assert_eq!(count("Exempt · [#366]"), 13);
    assert_eq!(count("Exempt · [#372]"), 33);
    assert_eq!(count("Exempt · "), 46);
    assert_eq!(count("Pending · [#372]"), 23);
    assert!(coverage.contains(&format!(
        "{} rows · {} implemented · {} pending · 46 exempt · {} catalogue only",
        rows.len(),
        count("Implemented · "),
        count("Pending · "),
        count("Catalogue only · "),
    )));

    for name in [
        "Control::ShellCommand",
        "UiAction::ShellCommand",
        "UiAction::Button",
        "ShellAction::Home",
        "ShellAction::EditOffline",
        "ShellAction::OfflineMenu",
        "ShellAction::ToolsMenu",
        "EditorAction::FrontPickup",
        "VariaxCommand::CopyFollowError",
        "VariaxCommand::OpenModelMenu",
        "VariaxCommand::OpenLibraryMenu",
        "VariaxCommand::OpenSlotMenu",
        "VariaxDecision::Acknowledge",
    ] {
        assert!(
            rows.iter().any(|(row, status)| {
                *row == format!("`{name}`") && status.starts_with("Exempt · [#366]")
            }),
            "missing exemption for {name}"
        );
    }

    for (families, operations, status) in [
        (
            &["variax", "podxt", "workbench-hd", "jtv", "hd500x"][..],
            &["FlashFirmware", "ResetDevice", "InstallModule"][..],
            "Exempt · [#372]",
        ),
        (
            &["variax", "workbench-hd", "jtv"],
            &["OpenPodPreset", "EditPodPreset"],
            "Exempt · [#372]",
        ),
        (
            &["podxt", "hd500x"],
            &[
                "OpenGuitarPreset",
                "OpenGuitarBank",
                "SaveGuitarCopy",
                "ApplyFamilyMath",
            ],
            "Exempt · [#372]",
        ),
        (
            &["variax", "podxt", "workbench-hd", "jtv"],
            &["InspectOfflineDeviceDescriptor"],
            "Exempt · [#372]",
        ),
        (&["hd500x"], &["SendControl"], "Pending · [#372]"),
        (&["jtv"], &["OpenGuitarPreset"], "Pending · [#372]"),
        (
            &["workbench-hd"],
            &["OpenGuitarPreset"],
            "Implemented · `workbench-hd edit`",
        ),
        (
            &["workbench-hd", "jtv"],
            &[
                "OpenGuitarBank",
                "SaveGuitarCopy",
                "ApplyFamilyMath",
                "InspectFirmware",
                "ReadInstalledUsbComponent",
                "SwitchBank",
                "EnumerateUsb",
                "OpenMidi",
                "SendControl",
                "BindDriver",
            ],
            "Pending · [#372]",
        ),
    ] {
        for family in families {
            for operation in operations {
                let prefix = format!("`{family}/{operation}` · ");
                assert!(
                    rows.iter().any(|(row, entry)| {
                        row.starts_with(&prefix) && entry.starts_with(status)
                    }),
                    "missing {status} for {family}/{operation}"
                );
            }
        }
    }

    assert!(rows.iter().any(|(row, entry)| {
        row.starts_with("Family `jtv` · ") && entry.starts_with("Pending · [#372]")
    }));
    for row in [
        "`ShellAction::OpenFile · Workbench HD preview`",
        "Family `workbench-hd` · Workbench HD",
    ] {
        assert!(rows.contains(&(row, "Implemented · `preset inspect` |")));
    }
}

#[test]
fn coverage_renders_a_markdown_table_with_an_unindented_header() {
    let coverage = success(cli(["coverage"]));
    let lines: Vec<_> = coverage.lines().collect();
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("See the [tracking splits]"))
    );
    for line in &lines {
        if line.trim_start().starts_with('|') {
            assert!(line.starts_with('|'), "indented table line: {line:?}");
        }
    }
    assert!(
        lines.windows(2).any(|pair| pair
            == [
                "| GUI action or capability | CLI coverage |",
                "| --- | --- |",
            ]),
        "table header must immediately precede the separator"
    );
}

#[test]
fn variax_recall_help_and_coverage_are_available_offline() {
    for (selector, syntax) in [("variax", "BANK SLOT"), ("variax-linked", "CHANNEL")] {
        let help = success(cli(["device", "recall", selector, "--help"]));
        assert!(help.contains(&format!("recall {selector} {syntax}")));
        assert!(help.contains("--yes") && help.contains("--confirm"));
    }
    let coverage = success(cli(["coverage"]));
    for (row, command) in [
        ("VariaxCommand::RecallDeviceModel", "device recall variax"),
        ("EditorAction::SavedRecallLocal", "device recall variax"),
        (
            "PODxt Live channel recall · linked Variax model",
            "device recall variax-linked",
        ),
    ] {
        assert!(
            coverage
                .lines()
                .any(|line| line.contains(row) && line.contains(command))
        );
    }
    failure(
        cli(["device", "recall", "variax", "Chime", "6"]),
        "BANK SLOT",
    );
    failure(cli(["device", "recall", "variax-linked", "1🎸"]), "channel");
}

#[test]
fn live_edit_help_and_local_decisions_dispatch_without_device_access() {
    use std::io::Write;
    use std::process::Stdio;

    let help = success(cli(["device", "edit-session", "--help"]));
    for action in [
        "enter-live",
        "recover",
        "tap-tempo",
        "end-edit-session",
        "replay-draft",
    ] {
        assert!(help.contains(action), "{help}");
    }
    let help = success(cli(["device", "try-current-tone", "--help"]));
    assert!(help.contains("--yes --confirm"));

    let data = tempfile::tempdir().unwrap();
    let command = || workbench_command!("variax-workbench", data.path());
    failure(
        command()
            .args(["device", "try-current-tone", "--yes"])
            .output()
            .unwrap(),
        "requires --yes and --confirm",
    );
    assert!({
        let output = command()
            .args(["device", "try-current-tone", "--cancel"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(130), "{output:?}");
        String::from_utf8_lossy(&output.stderr).contains("cancelled")
    });

    let mut session = command()
        .args(["device", "edit-session", "podxt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = b"enter-edit\ntap-tempo 500\npending\nend-edit-session --confirm\nquit\n";
    session.stdin.take().unwrap().write_all(input).unwrap();
    let output = success(session.wait_with_output().unwrap());
    assert!(output.contains("Staged tempo at 120.0 BPM."));
    assert!(output.contains("PODxt edit session ended."));
}

#[test]
fn connected_editor_download_requires_consent_and_has_offline_choices() {
    {
        let (option, state, code) = ("--skip", "skipped", 0);
        let output = cli(["device", "download", "variax", option, "--json"]);
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let event: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(event["state"], state);
    }
    let denied = cli(["device", "download", "podxt", "--json"]);
    assert_eq!(denied.status.code(), Some(3));
    assert!(denied.stderr.is_empty(), "{denied:?}");
    let event: serde_json::Value = serde_json::from_slice(&denied.stdout).unwrap();
    assert_eq!(event["state"], "refused");
    assert!(event["detail"].as_str().unwrap().contains("--yes"));
    failure(
        cli(["device", "download", "podxt", "--yes"]),
        "Use --output FILE",
    );
}

#[test]
fn presentation_audit_rows_map_to_cli_commands() {
    let coverage = success(cli(["coverage"]));
    for (action, command) in [
        ("ShellAction::ToggleUsbDetails", "device list"),
        ("VariaxCommand::OpenFollowError", "device follow"),
        ("VariaxCommand::OpenTaperChoices", "variax choices"),
        ("VariaxCommand::OpenModelChoices", "variax models"),
        ("VariaxCommand::OpenElectricalChoices", "variax choices"),
        ("VariaxCommand::OpenBankChoices", "variax choices"),
        ("VariaxCommand::OpenPlacementChoices", "variax choices"),
        ("VariaxCommand::OpenPickupPositionChoices", "variax choices"),
        ("PodxtAction::ToggleFileTones", "podxt inspect"),
        ("PodxtAction::ToggleAirSettings", "podxt controls"),
        ("PodxtAction::ToggleMoreToneSettings", "podxt controls"),
        ("PodxtAction::ToggleToneMetadata", "podxt inspect"),
        ("PodxtAction::OpenChannelMenu", "podxt channel-actions"),
        (
            "PodxtAction::ToggleLiveDiagnostics",
            "podxt live-diagnostics",
        ),
        ("PodxtAction::ToggleGlobalSettings", "podxt global-settings"),
        (
            "PodxtAction::ToggleToneControlValues",
            "podxt live-diagnostics",
        ),
        (
            "PodxtAction::ToggleRecallComparison",
            "podxt recall-comparison",
        ),
        (
            "PodxtAction::ToggleStoreConfirmation",
            "podxt store-preview",
        ),
        ("PodxtAction::ToggleLockerBank", "podxt backup-list"),
        ("PodxtAction::OpenStageChoices", "podxt controls"),
        (
            "PodxtAction::OpenStoreBankChoices",
            "podxt store-destinations",
        ),
        (
            "PodxtAction::OpenStoreSlotChoices",
            "podxt store-destinations",
        ),
        ("PodxtAction::StartLockerFileDrag", "session"),
        ("PodxtAction::StartLockerDeviceDrag", "session"),
    ] {
        assert!(
            coverage.contains(&format!("`{action}` | Implemented · `{command}`")),
            "{action}"
        );
    }
}
