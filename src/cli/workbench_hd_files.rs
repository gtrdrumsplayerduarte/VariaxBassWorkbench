use std::{ffi::OsStr, path::PathBuf};

use variax_workbench::{
    cli_actions::WorkbenchCommand,
    cli_output::CommandError,
    session_log::{self, Control, Disposition, Endpoint, Operation, ShellInput, UiAction},
    workbench_hd_file::Document,
    workbench_hd_preview::FileKind::{self, Bank, Bundle, Preset},
};

pub(super) fn run(
    command: WorkbenchCommand,
    args: &[std::ffi::OsString],
) -> Result<(), CommandError> {
    use WorkbenchCommand as W;
    let (kind, save) = match command {
        W::Wb2OpenPreset => (Preset, false),
        W::Wb2OpenBank => (Bank, false),
        W::Wb2OpenBundle => (Bundle, false),
        W::Wb2SavePresetAs => (Preset, true),
        W::Wb2SaveBankAs => (Bank, true),
        W::Wb2SaveBundleAs => (Bundle, true),
        _ => unreachable!("Workbench HD file dispatch"),
    };
    let (source, destination, replace) = match (save, args) {
        (false, [cancel]) if cancel == "--cancel" => (None, None, false),
        (false, [source]) if path_arg(source) => (Some(source), None, false),
        (true, [source, cancel]) if path_arg(source) && cancel == "--cancel" => (None, None, false),
        (true, [source, destination]) if path_arg(source) && path_arg(destination) => {
            (Some(source), Some(destination), false)
        }
        (true, [source, destination, flag])
            if kind == Preset
                && path_arg(source)
                && path_arg(destination)
                && flag == "--replace" =>
        {
            (Some(source), Some(destination), true)
        }
        _ => {
            return Err(CommandError::usage(format!(
                "Usage: variax-workbench {}",
                command.spec().usage()
            )));
        }
    };

    let _log = session_log::start(variax_workbench::output_paths::log());
    let operation = Operation::begin(Endpoint::Workbench);
    let action = UiAction::ShellCommand {
        id: if save {
            kind.save_action()
        } else {
            kind.open_action()
        },
        input: ShellInput::Cli,
    };
    let Some(source) = source else {
        operation.ui(Control::ShellCommand, action, Disposition::Cancelled);
        return Ok(());
    };
    operation.ui(Control::ShellCommand, action, Disposition::Accepted);
    let result = run_file(
        kind,
        PathBuf::from(source),
        destination.map(PathBuf::from),
        replace,
    );
    operation.ui(
        Control::ShellCommand,
        action,
        if result.is_ok() {
            Disposition::Applied
        } else {
            Disposition::Failed
        },
    );
    operation.finished(result.is_ok());
    result
}

fn path_arg(arg: &OsStr) -> bool {
    !arg.as_encoded_bytes().starts_with(b"--")
}

fn run_file(
    kind: FileKind,
    source: PathBuf,
    destination: Option<PathBuf>,
    replace: bool,
) -> Result<(), CommandError> {
    let mut document = Document::open(source, kind)?;
    if let Some(destination) = destination {
        document.save_as_with_replace(destination, replace)?;
        return Ok(());
    }
    super::preset::print_wb2_names(kind, document.names())
}
