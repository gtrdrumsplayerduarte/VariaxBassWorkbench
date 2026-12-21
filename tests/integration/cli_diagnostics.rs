use crate::common;

use common::workbench_command;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use variax_workbench::session_log::{self, SelectedLogStatus, SessionGuard, SessionLog, Severity};

fn cli(root: &Path) -> Command {
    workbench_command!("variax-workbench", root)
}

fn diagnostics(root: &Path, command: &str) -> Command {
    let mut cli = cli(root);
    cli.args(["diagnostics", command]);
    cli
}

fn success(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn failure(command: &mut Command, message: &str) {
    let Output {
        status,
        stdout,
        stderr,
    } = command.output().unwrap();
    assert!(!status.success());
    assert!(stdout.is_empty());
    let stderr = String::from_utf8(stderr).unwrap();
    assert!(stderr.contains(message), "{stderr}");
}

fn writer(folder: &Path, level: Severity) -> (SessionLog, SessionGuard) {
    let (log, guard) = SessionLog::open(Some(folder.into()), level);
    // The worker processes the export after opening the log and writing its
    // initial milestone. The collision gives us a barrier without a copy.
    let result = log.export_current(folder.into()).unwrap();
    assert!(result.recv().unwrap().is_err());
    (log, guard)
}

#[test]
fn reports_version_build_and_registry_help_in_core_and_gui_profiles() {
    let data = tempfile::tempdir().unwrap();
    let title = success(cli(data.path()).arg("version"));
    assert_eq!(title, success(cli(data.path()).arg("--version")));
    assert_eq!(title.trim_end(), variax_workbench::app_title());
    #[cfg(feature = "gui")]
    assert_eq!(title, success(cli(data.path()).args(["gui", "--version"])));

    assert!(
        success(cli(data.path()).args(["version", "--help"]))
            .contains("Print the Workbench version")
    );
    let group = success(cli(data.path()).args(["diagnostics", "--help"]));
    for name in [
        "status",
        "log-folder",
        "logs",
        "export-log",
        "log-default-level",
    ] {
        assert!(group.contains(&format!("diagnostics {name}")), "{group}");
        let help = success(cli(data.path()).args(["diagnostics", name, "--help"]));
        assert!(help.starts_with(&format!("Usage: variax-workbench diagnostics {name}")));
    }

    let inventory = success(cli(data.path()).arg("coverage"));
    assert!(inventory.contains("| `Desktop launcher version and build` | Implemented · `version`"));
    for (action, command) in [
        ("Diagnostics", "status"),
        ("OpenLogFolder", "log-folder"),
        ("ExportSessionLog", "export-log"),
    ] {
        assert!(inventory.contains(&format!(
            "`ShellAction::{action}` | Implemented · `diagnostics {command}`",
        )));
    }
    for action in [
        "Quit",
        "CloseTab",
        "CancelClose",
        "CloseAffectedTab",
        "DiscardClose",
        "SaveClose",
    ] {
        assert!(inventory.contains(&format!(
            "`ShellAction::{action}` | Implemented · `session`"
        )));
    }
}

#[test]
fn resolves_the_log_folder_and_lists_only_generated_session_files() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("test-home/Documents/Rig Check/log");
    let output = success(&mut diagnostics(data.path(), "status"));
    assert!(output.contains("Session logging is inactive."));
    assert!(output.contains(&format!(
        "Build default level: {}",
        session_log::DEFAULT_LEVEL.label()
    )));
    assert!(output.contains(&format!("Log folder: {}", folder.display())));
    assert_eq!(
        success(&mut diagnostics(data.path(), "log-folder")).trim_end(),
        folder.to_str().unwrap()
    );
    assert!(success(&mut diagnostics(data.path(), "logs")).is_empty());
    assert!(!folder.exists());

    failure(
        diagnostics(data.path(), "log-folder").arg("--open"),
        "Could not open log folder",
    );
    assert!(!folder.exists());

    // Default listing still finds a closed log in the pre-move app-data folder.
    let old = data.path().join("logs");
    let (old_log, guard) = writer(&old, Severity::Trace);
    drop(guard);
    let old_path = old_log.status().path.unwrap();
    assert_eq!(
        success(&mut diagnostics(data.path(), "logs")).trim_end(),
        old_path.to_str().unwrap()
    );
    assert!(!folder.exists());

    let explicit = data.path().join("explicit");
    let folder = explicit.join("logs");
    let (log, guard) = writer(&folder, Severity::Trace);
    drop(guard);
    let first = log.status().path.unwrap();
    let (log, guard) = writer(&folder, Severity::Error);
    drop(guard);
    let second = log.status().path.unwrap();
    fs::write(folder.join("unrelated.jsonl"), b"stay local").unwrap();
    fs::create_dir(folder.join("workbench-session-00000000000000000000-ZYXWVU.jsonl")).unwrap();

    let mut expected = [first, second];
    expected.sort();
    let output = success(
        diagnostics(data.path(), "logs")
            .arg("--data-dir")
            .arg(&explicit),
    );
    assert_eq!(
        output.lines().map(Path::new).collect::<Vec<_>>(),
        expected
            .iter()
            .map(|path| path.as_path())
            .collect::<Vec<_>>(),
    );
}

#[test]
fn exports_only_the_selected_log_and_preserves_original_and_existing_destinations() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("logs");
    let (log, guard) = writer(&folder, Severity::Trace);
    drop(guard);
    let source = log.status().path.unwrap();
    let original = fs::read(&source).unwrap();
    assert!(!original.is_empty());

    let (log, guard) = writer(&folder, Severity::Error);
    drop(guard);
    let quiet = log.status().path.unwrap();
    assert_eq!(fs::metadata(&quiet).unwrap().len(), 0);
    let status = |path: &Path| success(diagnostics(data.path(), "status").arg("--log").arg(path));
    assert!(status(&source).contains("The session log is closed."));
    assert!(status(&quiet).contains("no recorded shutdown"));

    let export = |input: &Path, dest: &Path| {
        let mut command = diagnostics(data.path(), "export-log");
        command.arg("--log").arg(input).arg("--output").arg(dest);
        command
    };
    let output = data.path().join("share with support.jsonl");
    assert!(success(&mut export(&source, &output)).contains("Session log exported"));
    assert_eq!(fs::read(&output).unwrap(), original);
    assert!(status(&output).contains("The session log is closed."));
    failure(&mut export(&quiet, &output), "already exists");
    failure(&mut export(&source, &source), "already exists");
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&output).unwrap(), original);

    let empty_copy = data.path().join("quiet copy.jsonl");
    success(&mut export(&quiet, &empty_copy));
    assert_eq!(fs::read(empty_copy).unwrap(), b"");

    let arbitrary = data.path().join("other-data.jsonl");
    fs::write(&arbitrary, b"{\"private\":true}\n").unwrap();
    let invalid_output = data.path().join("invalid-output.jsonl");
    failure(
        &mut export(&arbitrary, &invalid_output),
        "invalid Workbench session log",
    );
    failure(
        &mut export(data.path(), &invalid_output),
        "must be a regular file",
    );
    assert!(!invalid_output.exists());

    #[cfg(unix)]
    {
        let target = data.path().join("absent-target");
        let dangling = data.path().join("dangling-link");
        std::os::unix::fs::symlink(&target, &dangling).unwrap();
        failure(&mut export(&source, &dangling), "already exists");
        assert_eq!(fs::read_link(&dangling).unwrap(), target);
        assert!(!target.exists());
    }
}

#[test]
fn selecting_a_continuation_exports_one_complete_session() {
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("logs");
    fs::create_dir(&folder).unwrap();
    let stem = "workbench-session-00000000000000000000-abc123";
    let first = folder.join(format!("{stem}.jsonl"));
    let continuation = folder.join(format!("{stem}-part-000002.jsonl"));
    let head = concat!(
        "{\"schema\":1,\"session_id\":\"abc123\",\"category\":\"session_started\"}\n",
        "{\"schema\":1,\"session_id\":\"abc123\",\"category\":\"size_limit\"}\n",
    );
    let tail = "{\"schema\":1,\"session_id\":\"abc123\",\"category\":\"session_finished\"}\n";
    fs::write(&first, head).unwrap();
    fs::write(&continuation, tail).unwrap();
    assert_eq!(
        success(&mut diagnostics(data.path(), "logs")).trim_end(),
        first.to_str().unwrap(),
    );
    let status = success(
        diagnostics(data.path(), "status")
            .arg("--log")
            .arg(&continuation),
    );
    assert!(status.contains("The session log is closed."));
    assert!(status.contains("The session log recorded a size limit."));

    let output = data.path().join("complete-copy.jsonl");
    success(
        diagnostics(data.path(), "export-log")
            .arg("--log")
            .arg(&continuation)
            .arg("--output")
            .arg(&output),
    );
    assert_eq!(fs::read_to_string(output).unwrap(), format!("{head}{tail}"));
    assert_eq!(fs::read_to_string(first).unwrap(), head);
    assert_eq!(fs::read_to_string(continuation).unwrap(), tail);
}

#[test]
fn active_writer_refuses_external_copy_until_shutdown() {
    let data = tempfile::tempdir().unwrap();
    let (log, guard) = writer(&data.path().join("logs"), Severity::Trace);
    let source = log.status().path.unwrap();
    let output = data.path().join("out.jsonl");
    let mut status = diagnostics(data.path(), "status");
    status.arg("--log").arg(&source);
    let mut export = diagnostics(data.path(), "export-log");
    export
        .arg("--log")
        .arg(&source)
        .arg("--output")
        .arg(&output);

    assert!(success(&mut status).contains("The session log is in use."));
    failure(&mut export, "The session log is in use.");
    assert!(!output.exists());

    drop(guard);
    assert_eq!(
        session_log::inspect_selected(&source).unwrap(),
        SelectedLogStatus::Snapshot {
            finished: true,
            size_limit: false,
        }
    );
    let status_output = success(&mut status);
    assert!(
        status_output.contains("The session log is closed."),
        "{status_output}"
    );
    success(&mut export);
    assert_eq!(fs::read(output).unwrap(), fs::read(source).unwrap());
}

#[test]
fn cancel_has_no_filesystem_effect_and_missing_decisions_are_refused() {
    let data = tempfile::tempdir().unwrap();
    let missing = data.path().join("never-opened.jsonl");
    for command in [
        diagnostics(data.path(), "export-log")
            .arg("--cancel")
            .output()
            .unwrap(),
        diagnostics(data.path(), "export-log")
            .arg("--log")
            .arg(&missing)
            .arg("--cancel")
            .output()
            .unwrap(),
    ] {
        assert_eq!(command.status.code(), Some(130));
        assert!(command.stdout.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&command.stderr),
            "Session log export canceled.\n"
        );
    }

    for args in [
        &[][..],
        &["--log", "missing-source"][..],
        &["--output", "implicit-source"][..],
        &["--log", "missing-source", "--output", "--cancel"][..],
        &["--cancel", "--output", "cancelled-output"][..],
    ] {
        failure(
            diagnostics(data.path(), "export-log")
                .current_dir(data.path())
                .args(args),
            "Usage: variax-workbench diagnostics export-log",
        );
    }
    assert!(data.path().read_dir().unwrap().next().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn spider_v30_identity_is_in_help_and_refuses_when_closed() {
    let data = tempfile::tempdir().unwrap();
    assert!(
        success(cli(data.path()).args(["rig-check", "--help"]))
            .contains("rig-check spider-v30-identity")
    );
    if !variax_workbench::hardware_gates::SPIDER_V30_IDENTITY_APPROVED {
        failure(
            cli(data.path()).args(["rig-check", "spider-v30-identity"]),
            "Spider V30 identity is unavailable in this build.",
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn spider_v_family_identity_commands_are_listed_as_untested() {
    let data = tempfile::tempdir().unwrap();
    let group = success(cli(data.path()).args(["rig-check", "--help"]));
    for command in [
        "spider-v60-identity",
        "spider-v120-identity",
        "spider-v240-identity",
        "spider-v240hc-identity",
        "spider-v20-identity",
    ] {
        assert!(group.contains(command), "{group}");
        let help = success(cli(data.path()).args(["rig-check", command, "--help"]));
        assert!(help.contains("untested on hardware"), "{help}");
    }
}
