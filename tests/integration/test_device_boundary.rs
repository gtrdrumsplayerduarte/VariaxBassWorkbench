//! #471. Exercise the ordinary Cargo-built CLI plus the library this harness links.
#[cfg(not(feature = "test-support"))]
compile_error!("Cargo integration targets must enable the native device test boundary.");

use crate::common;

use std::fs::{self, File};
use variax_workbench::cli_actions::WorkbenchCommand as W;

const REFUSAL: &str = line6_devices::transport::TEST_DEVICE_REFUSAL;

#[test]
fn native_inventory_and_open_refuse_in_the_integration_library() {
    use variax_workbench::device_probe::{LinuxSysfs, OsMetadataSource};
    assert!(
        LinuxSysfs::new()
            .usb_devices()
            .unwrap_err()
            .to_string()
            .contains(REFUSAL)
    );
    assert!(
        LinuxSysfs::new()
            .sound_cards()
            .unwrap_err()
            .to_string()
            .contains(REFUSAL)
    );
    assert_eq!(LinuxSysfs::new().usb_device_address("1-1"), None);

    #[cfg(feature = "usb")]
    {
        use line6_devices::transport::usb;
        let err = usb::enumerate_devices(|_| panic!("test build called libusb"))
            .err()
            .expect("native USB enumeration must refuse");
        assert_eq!(err, REFUSAL);
        assert_eq!(usb::variax_interface::attachments().unwrap_err(), REFUSAL);
    }

    #[cfg(target_os = "linux")]
    {
        use line6_devices::{session::Path, transport::rawmidi};
        assert_eq!(
            rawmidi::find_card(rawmidi::PODXT_LIVE_CARD).unwrap_err(),
            REFUSAL
        );
        let fixture = tempfile::NamedTempFile::new().unwrap();
        let open = rawmidi::RawMidiLink::open_device(fixture.path().into(), Path::PodxtMidi);
        assert!(open.err().unwrap().contains(REFUSAL));
        let input = rawmidi::RawMidiInput::open(fixture.path().into());
        assert_eq!(input.err().unwrap(), REFUSAL);
    }
}

#[test]
fn every_registered_device_command_refuses_native_access_with_full_consent() {
    use variax_workbench::cli_actions::Section;

    let root = tempfile::tempdir().unwrap();
    let affirmative = root.path().join("yes.txt");
    fs::write(&affirmative, "yes\nyes\nyes\nyes\n").unwrap();
    fs::write(
        root.path().join("podxt.txt"),
        "enter-live --yes\ncontrol drive 50 --yes --confirm\nquit\n",
    )
    .unwrap();
    for &command in W::ALL {
        if command.spec().section != Section::Device {
            continue;
        }
        let args: &[&str] = match command {
            W::DeviceCapabilities | W::DeviceFirmware => continue,
            W::DeviceList | W::DeviceCheck => &[],
            W::DeviceStatus | W::DeviceReadCurrent | W::DeviceFollow | W::DeviceTuner => {
                &["podxt", "--yes"]
            }
            W::DeviceBassReadCurrent | W::DeviceBassReadAll => &["bass.json", "--yes"],
            W::DeviceBassReadSlot => &["40", "bass.json", "--yes"],
            W::DeviceBassStore => &["40", "bass.json", "--yes", "--confirm"],
            W::DeviceBassLiveEdit => &["filters", "bass.json", "--yes", "--confirm"],
            W::DevicePodxtDiagnostic => &["tone", "--yes"],
            W::DeviceRecall | W::DeviceReviewLockerChannel => {
                &["podxt", "1A", "--yes", "--confirm"]
            }
            W::DeviceSelectPodxt | W::DeviceRecallLinked => &["1A", "--yes", "--confirm"],
            W::DeviceRecallVariax | W::DeviceSelectVariax => &["Spank", "1", "--yes", "--confirm"],
            W::DeviceReviewCurrentStore => &["podxt", "--yes", "--confirm"],
            W::DeviceStore | W::DeviceStoreCurrent => {
                &["podxt", "1A", "backup", "--yes", "--confirm"]
            }
            W::DeviceVerifyCurrentStoreBackup | W::DeviceVerifyWholeToneBackup => {
                &["podxt", "backup", "--yes", "--confirm"]
            }
            W::DeviceTryCurrentTone => &["--yes", "--confirm"],
            W::DeviceStringVolume => &["preview", "--current", "--yes", "--confirm"],
            W::DeviceVariaxConnectTest => &["--yes", "--save-report", "connect-test.jsonl"],
            W::DeviceSpiderDiagnostic => &["--yes", "--save-report", "spider-diagnostic.txt"],
            W::DeviceDownload => &["podxt", "--output", "new.l6t", "--yes"],
            W::DeviceBackup => &["variax", "--output", "backup", "--yes"],
            W::DevicePodxtStage | W::DevicePodxtEdit => {
                &["podxt", "drive", "50", "--yes", "--confirm"]
            }
            W::DevicePodxtSession => &["podxt", "podxt.txt"],
            W::DeviceVariaxWrite
            | W::DeviceVariaxReadUnmodified
            | W::DeviceVariaxRevert
            | W::DeviceVariaxSync => &[
                "draft.vwb",
                "destination",
                "--slot",
                "0",
                "0",
                "--yes",
                "--confirm",
            ],
            _ => panic!("Add a full-consent invocation for {command:?}"),
        };
        let output = common::workbench_command!("variax-workbench", root.path())
            .current_dir(root.path())
            .args(command.spec().path)
            .args(args)
            .stdin(File::open(&affirmative).unwrap())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && stderr.contains(REFUSAL),
            "{command:?}: {output:?}"
        );
        if command != W::DevicePodxtSession {
            assert_eq!(output.status.code(), Some(3), "{command:?}: {output:?}");
        }
    }
}

#[test]
fn bass_writes_need_both_consents_and_explain_themselves() {
    let root = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        common::workbench_command!("variax-workbench", root.path())
            .current_dir(root.path())
            .arg("device")
            .args(args)
            .output()
            .unwrap()
    };
    for command in [["bass-store", "40"], ["bass-live-edit", "levels"]] {
        for consent in [&[][..], &["--yes"], &["--confirm"]] {
            let output = run(&[&command[..], &["missing.json"], consent].concat());
            assert_eq!(output.status.code(), Some(3), "{output:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("declined by default"), "{stderr}");
        }
        let help = run(&[command[0], "--help"]);
        let text = String::from_utf8_lossy(&help.stdout);
        assert!(help.status.success() && text.contains("--from HEX_SLOT"));
    }
    let factory = run(&["bass-store", "58", "missing.json", "--yes", "--confirm"]);
    assert_eq!(factory.status.code(), Some(2), "{factory:?}");
}

#[test]
fn windows_driver_status_cli_reports_unavailable_without_native_access() {
    let root = tempfile::tempdir().unwrap();
    let output = common::workbench_command!("variax-workbench", root.path())
        .args(["diagnostics", "windows-driver-status"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let expected = if cfg!(windows) {
        "Windows USB driver status is unavailable in this build."
    } else {
        "USB driver status is available on Windows only."
    };
    assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
}
