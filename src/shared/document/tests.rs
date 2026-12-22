use super::*;
use crate::shared::document::failure::{STAGES, fail_at};

#[test]
fn every_document_save_failure_leaves_only_the_original() {
    let directory = tempfile::tempdir().unwrap();
    let original = directory.path().join("Original.vwm");
    let copy = directory.path().join("Copy.vwm");
    let baseline = include_bytes!("../../../tests/fixtures/synthetic-host-preset.vwm");
    fs::write(&original, baseline).unwrap();

    for stage in STAGES {
        let new = fail_at(stage, || save_new(&copy, b"new"));
        let named = fail_at(stage, || {
            save_named_copies(directory.path(), "vwm", [("Named", &b"new"[..])])
        });
        let opened = fail_at(stage, || save_open(&original, baseline, b"new"));
        let replaced = fail_at(stage, || {
            crate::shared::file::replace_editor_file(&original, baseline, b"new")
        });
        let editor_copy = fail_at(stage, || save_editor_copy(&original, baseline, true));
        for result in [new, named.map(|_| ()), opened, replaced, editor_copy] {
            assert!(result.unwrap_err().contains(&format!("{stage:?}")));
        }
        assert_eq!(fs::read(&original).unwrap(), baseline, "{stage:?}");
        assert_eq!(
            fs::read_dir(directory.path()).unwrap().count(),
            1,
            "{stage:?}"
        );
    }
}

#[test]
fn a_cancelled_reader_after_a_partial_write_never_publishes() {
    struct Cancel;
    impl Read for Cancel {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("save cancelled"))
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Copy.vwm");
    let source = b"partial".as_slice().chain(Cancel);
    assert_eq!(save_new_from(&path, source).unwrap_err(), "save cancelled");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn destination_collisions_and_changed_originals_leave_no_staging_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Original.vwm");
    fs::write(&path, b"old").unwrap();
    assert!(save_new(&path, b"new").is_err());
    assert!(save_open(&path, b"external change", b"new").is_err());
    assert_eq!(fs::read(&path).unwrap(), b"old");

    let reserved = directory.path().join(format!("{TEMP_PREFIX}AbC123DeF456"));
    fs::write(&reserved, b"keep").unwrap();
    assert!(save_new(&reserved, b"new").is_err());
    assert_eq!(fs::read(reserved).unwrap(), b"keep");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[test]
fn failed_replacement_of_a_directory_leaves_no_staging_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Destination.state");
    fs::create_dir(&path).unwrap();
    assert!(replace_owned(&path, b"new state").is_err());
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn stale_cleanup_recognizes_our_names_and_leaves_new_or_locked_files() {
    use std::time::{Duration, UNIX_EPOCH};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let old = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let started = old + Duration::from_secs(30);
    let dated = |name: &str, modified| {
        let path = root.join(name);
        let file = File::create(&path).unwrap();
        file.set_modified(modified).unwrap();
        (path, file)
    };

    let active = stage_save(root, None, |file| file.write_all(b"active")).unwrap();
    active.as_file().set_modified(old).unwrap();
    let active_path = active.path().to_owned();

    let (stale, file) = dated(&format!("{TEMP_PREFIX}AbC123DeF456"), old);
    drop(file);
    let (new, _) = dated(&format!("{TEMP_PREFIX}AbC123DeF457"), started);
    let (legacy, _) = dated(".tmpD3FG12", old);
    let (lookalike, _) = dated(&format!("{TEMP_PREFIX}AbC123De.tmp"), old);
    let folder = root.join(format!("{TEMP_PREFIX}AbC123DeF458"));
    fs::create_dir(&folder).unwrap();
    #[cfg(unix)]
    let symlink = {
        let path = root.join(format!("{TEMP_PREFIX}AbC123DeF459"));
        std::os::unix::fs::symlink(&legacy, &path).unwrap();
        path
    };

    cleanup_stale_saves(root, started, None);
    assert!(!stale.exists());
    for path in [new, legacy, lookalike, folder, active_path.clone()] {
        assert!(path.exists(), "removed {}", path.display());
    }
    #[cfg(unix)]
    assert!(symlink.symlink_metadata().unwrap().is_symlink());
    drop(active);
    assert!(!active_path.exists());
}

#[test]
fn report_start_sweeps_only_owned_staging_files() {
    let directory = tempfile::tempdir().unwrap();
    let name = format!("{TEMP_PREFIX}aaabbb111222");
    let stale = directory.path().join(name);
    let file = File::create(&stale).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
        .unwrap();
    drop(file);
    let legacy = directory.path().join(".tmpAbC123");
    fs::write(&legacy, b"legacy").unwrap();
    let report = crate::rig_check::report::ReportFile::create(
        directory.path(),
        crate::rig_check::redact::Redactor::default(),
    )
    .unwrap();
    assert!(report.path.is_file());
    assert!(!stale.exists());
    assert_eq!(fs::read(legacy).unwrap(), b"legacy");
}

#[test]
fn confirmed_replacement_refuses_protected_paths() {
    let directory = tempfile::tempdir().unwrap();
    for name in [
        "backup", "logs", "log", "captures", "vendor", "firmware", "custom",
    ] {
        let protected = directory.path().join(name);
        fs::create_dir(&protected).unwrap();
        if name == "custom" {
            fs::write(protected.join("MANIFEST.sha256"), b"backup").unwrap();
        }
        let path = protected.join("existing.vwm");
        fs::write(&path, b"keep").unwrap();
        assert!(
            save_editor_copy(
                &path,
                include_bytes!("../../../tests/fixtures/synthetic-host-preset.vwm"),
                true
            )
            .unwrap_err()
            .contains("Cannot replace")
        );
        assert_eq!(fs::read(&path).unwrap(), b"keep");
    }
}

#[test]
fn confirmed_replacement_refuses_artifacts_outside_protected_folders() {
    let directory = tempfile::tempdir().unwrap();
    let model = include_bytes!("../../../tests/fixtures/synthetic-host-preset.vwm");
    let bank = include_bytes!("../../../tests/fixtures/synthetic-bank.vwb");
    let mut malformed_model = model.to_vec();
    malformed_model.truncate(12);
    for (name, original) in [
        ("firmware.VXF", &b"FORM\0\0\0\x04VXFL"[..]),
        ("misnamed-firmware.vwm", &b"FORM\0\0\0\x04VXFL"[..]),
        ("session.vwm", &b"{\"category\":\"ui\"}\n"[..]),
        ("capture.vwm", &b"\xf0\x00\x01\x0c\xf7"[..]),
        ("malformed.vwm", malformed_model.as_slice()),
        ("preset-with-protected-extension.jsonl", model.as_slice()),
        ("my-guitar.vwb", bank.as_slice()),
        ("renamed-library.vwm", bank.as_slice()),
    ] {
        let path = directory.path().join(name);
        fs::write(&path, original).unwrap();
        assert!(
            save_editor_copy(&path, model, true)
                .unwrap_err()
                .contains("Cannot replace"),
            "{name}"
        );
        assert_eq!(fs::read(path).unwrap(), original, "{name}");
    }
}
