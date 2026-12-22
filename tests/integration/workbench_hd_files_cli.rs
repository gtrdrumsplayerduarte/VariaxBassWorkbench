use crate::common;

use common::workbench_command;
use std::{ffi::OsStr, fs, path::Path, process::Output};
use variax_workbench::workbench_hd_bank_bundle::{Wb2Bank, Wb2Bundle, Wb2PresetRecord};

const PRESET: &[u8] =
    b"FORM\0\0\0\x24WB2PPINF\0\0\0\x0c\0\0\0\x03\0\0\0\0\0\0\0\0LIST\0\0\0\x04PRST";

fn run(data: &Path, args: &[&OsStr]) -> Output {
    workbench_command!("variax-workbench", data)
        .args(args)
        .output()
        .unwrap()
}

fn check(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn workbench_hd_file_commands_open_validate_cancel_and_require_replace() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let head = [1; 13];
    let bank = Wb2Bank::new(
        &head,
        std::array::from_fn(|_| Wb2PresetRecord::parse(PRESET).unwrap()),
    )
    .unwrap();
    let bank_bytes = bank.to_bytes().unwrap();
    let bundle = Wb2Bundle::new(&head, std::array::from_fn(|_| bank.clone()))
        .unwrap()
        .to_bytes()
        .unwrap();
    let group = OsStr::new("workbench-hd");
    let help = check(run(data, &[group, "--help".as_ref()]));
    for (label, kind, extension, count, bytes) in [
        ("preset", "WB2P", "whd", 1, PRESET),
        ("bank", "WB2K", "bnk", 5, &bank_bytes),
        ("bundle", "WB2B", "bun", 60, &bundle),
    ] {
        let source = data.join(format!("input.{extension}"));
        let destination = data.join(format!("copy.{extension}"));
        fs::write(&source, bytes).unwrap();
        let open = format!("open-{label}");
        let save = format!("save-{label}-as");
        for command in [&open, &save] {
            assert!(help.contains(command), "{help}");
            let command_help = check(run(data, &[group, command.as_ref(), "--help".as_ref()]));
            assert!(command_help.contains(command) && command_help.contains("--cancel"));
        }

        let opened = check(run(data, &[group, open.as_ref(), source.as_os_str()]));
        assert!(opened.contains(&format!("format\tFORM/{kind}\npresets\t{count}")));
        assert_eq!(
            opened
                .lines()
                .filter(|line| line.starts_with("preset\t"))
                .count(),
            count
        );
        check(run(data, &[group, open.as_ref(), "--cancel".as_ref()]));
        check(run(
            data,
            &[
                group,
                save.as_ref(),
                source.as_os_str(),
                "--cancel".as_ref(),
            ],
        ));
        assert!(!destination.exists());
        let save_args = [
            group,
            save.as_ref(),
            source.as_os_str(),
            destination.as_os_str(),
        ];
        check(run(data, &save_args));
        assert_eq!(fs::read(&destination).unwrap(), bytes);
        fs::write(&destination, b"existing").unwrap();
        assert!(!run(data, &save_args).status.success());
        assert_eq!(fs::read(&destination).unwrap(), b"existing");
        fs::write(&destination, bytes).unwrap();
        let replace_args = [save_args.as_slice(), &[OsStr::new("--replace")]].concat();
        if label == "preset" {
            check(run(data, &replace_args));
        } else {
            assert!(!run(data, &replace_args).status.success());
        }
        assert_eq!(fs::read(&destination).unwrap(), bytes);
        assert!(
            !run(
                data,
                &[group, save.as_ref(), source.as_os_str(), source.as_os_str()]
            )
            .status
            .success()
        );
        assert_eq!(fs::read(source).unwrap(), bytes);
    }

    let preset = data.join("input.whd");
    let wrong = run(data, &[group, "open-bank".as_ref(), preset.as_os_str()]);
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("FORM/WB2K"));
    let malformed = data.join("malformed.whd");
    let copy = data.join("must-stay-absent.whd");
    fs::write(&malformed, &PRESET[..12]).unwrap();
    let failed = run(
        data,
        &[
            group,
            "save-preset-as".as_ref(),
            malformed.as_os_str(),
            copy.as_os_str(),
        ],
    );
    assert!(!failed.status.success());
    assert!(!copy.exists());
}

#[test]
fn workbench_hd_typed_file_actions_have_cli_inventory_entries() {
    let data = tempfile::tempdir().unwrap();
    let inventory = check(run(data.path(), &["coverage".as_ref()]));
    for (id, command) in [
        ("OpenWb2Preset", "open-preset"),
        ("OpenWb2Bank", "open-bank"),
        ("OpenWb2Bundle", "open-bundle"),
        ("SaveWb2PresetAs", "save-preset-as"),
        ("SaveWb2BankAs", "save-bank-as"),
        ("SaveWb2BundleAs", "save-bundle-as"),
    ] {
        assert!(inventory.contains(&format!(
            "| `ShellAction::{id}` | Implemented · `workbench-hd {command}` |"
        )));
    }
}
