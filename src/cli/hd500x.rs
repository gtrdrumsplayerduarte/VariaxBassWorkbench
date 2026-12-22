use variax_workbench::cli_output::CommandError;
use variax_workbench::{output, outputln};
pub(super) mod controls;
mod record_transform;

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::Path;

use variax_workbench::{
    cli_actions::WorkbenchCommand as W,
    hd_editor::PendingChoice,
    pod_preset::{self as hd, HD_EDITOR_OFFLINE_NOTICE, HdEditFile, HdFxSlot, OpaqueH5epPreset},
    rig::{HdEditorFileSummary, HdEditorLibrary, Rejection, Session},
};

const SESSION: Session = Session::initial_rig();

pub(super) fn print_help() -> Result<(), CommandError> {
    outputln!(
        "
{HD_EDITOR_OFFLINE_NOTICE}
INPUT must be a regular H5EP, H5ES or H5EB file. Edits and choices require H5EP.
SLOT is zero-based (0–7). Extract takes zero-based SETLIST and PRESET indices
(0–7 and 0–63). For a standalone setlist, use SETLIST 0.
All output paths must be new. Use --cancel alone after any hd500x subcommand
to cancel before opening files.

Edit forms after INPUT OUTPUT SLOT:
  enabled on|off
  type1 CONTROL_INDEX PERCENT
  mapped CONTROL_INDEX PERCENT
  numeric CONTROL_INDEX VALUE
  defaults fixed|distortion|dynamics|reverb MODEL --confirm-reset
Use 'hd500x controls FILE SLOT' to list selectors and their current values.
Model IDs and choice keys use 0x-prefixed hexadecimal.

Choice TYPE is 8, 9, 10, 11, 12, 13 or 19 (decimal).
Omit the decision to validate a choice and preview it without saving.
Pass --apply OUTPUT to apply it and save a copy.
Pass --discard --confirm-discard to discard the choice."
    )?;
    Ok(())
}

pub(super) fn run(command: W, args: &[OsString]) -> Result<(), CommandError> {
    let usage = || {
        CommandError::usage(format!(
            "Usage: variax-workbench {}\nRun 'variax-workbench hd500x --help' for details.",
            command.spec().usage()
        ))
    };
    if matches!(args, [cancel] if cancel == "--cancel") {
        return Err(CommandError::cancelled("Cancelled HD Edit command."));
    }

    match (command, args) {
        (W::HdTransformRecord, [input, output @ ..]) if output.len() <= 1 => Ok(
            record_transform::run(Path::new(input), output.first().map(Path::new))?,
        ),
        (W::HdInspect, [input]) => Ok(inspect(Path::new(input))?),
        (W::HdControls, [input, slot]) => {
            let slot = slot_arg(slot)?;
            let (library, summary) = open(Path::new(input))?;
            output!(
                "{}",
                controls::describe(preset(&library, summary.index)?, slot)
            )?;
            Ok(())
        }
        (W::HdExtract, [input, output, setlist, preset]) => {
            let setlist = number(setlist, "setlist index")?;
            let preset = number(preset, "preset index")?;
            let (mut library, summary) = open(Path::new(input))?;
            if matches!(library.file(summary.index), Some(HdEditFile::H5ep(_))) {
                return Err("Extract requires an H5ES setlist or H5EB bundle.".into());
            }
            let child = SESSION
                .extract_hd_editor_preset(&mut library, summary.index, setlist, preset)
                .map_err(rejection)?;
            Ok(save(&library, child.index, output_path(output)?)?)
        }
        (W::HdSaveCopy, [input, output, flags @ ..])
            if flags.is_empty() || matches!(flags, [flag] if flag == "--replace") =>
        {
            let (library, summary) = open(Path::new(input))?;
            Ok(save_with_replace(
                &library,
                summary.index,
                output_path(output)?,
                !flags.is_empty(),
            )?)
        }
        (W::HdEdit, [input, output, slot, edit @ ..]) => {
            let slot = slot_arg(slot)?;
            let (mut library, summary) = open(Path::new(input))?;
            controls::edit(&mut library, summary.index, slot, edit)?;
            Ok(save(&library, summary.index, output_path(output)?)?)
        }
        (W::HdChoice, [input, slot, kind, model, key, index, decision @ ..]) => {
            let decision = match decision {
                [] => ChoiceDecision::Preview,
                [flag, path] if flag == "--apply" => ChoiceDecision::Apply(output_path(path)?),
                [flag, confirm] if flag == "--discard" && confirm == "--confirm-discard" => {
                    ChoiceDecision::Discard
                }
                [flag] if flag == "--discard" => {
                    return Err(CommandError::refused("Discard requires --confirm-discard."));
                }
                _ => return Err(usage()),
            };
            let slot = slot_arg(slot)?;
            let kind = number(kind, "choice type")?;
            let model = hex_word(model, "model ID")?;
            let key = hex_word(key, "control key")?;
            let choice = number(index, "choice index")?;
            let (mut library, summary) = open(Path::new(input))?;
            PendingChoice::parse(&library, summary.index, slot, model, key, kind, choice)?
                .write(&mut library)?;
            match decision {
                ChoiceDecision::Preview => {
                    outputln!("Choice validated. Pass --apply OUTPUT to save a copy.")?;
                }
                ChoiceDecision::Discard => outputln!("Discarded staged choice.")?,
                ChoiceDecision::Apply(path) => save(&library, summary.index, path)?,
            }
            Ok(())
        }
        _ => Err(usage()),
    }
}

enum ChoiceDecision<'a> {
    Preview,
    Discard,
    Apply(&'a Path),
}

fn open(path: &Path) -> Result<(HdEditorLibrary, HdEditorFileSummary), String> {
    let with_path = |detail| format!("{}: {detail}", path.display());
    let bytes =
        hd::read_regular_hd_editor_file(hd::path_facts(path), || hd::open_regular_file(path))
            .map_err(|error| with_path(error.detail()))?;
    let mut library = SESSION.new_hd_editor_library();
    let summary = SESSION
        .import_hd_editor_file(&mut library, bytes)
        .map_err(|error| with_path(rejection(error)))?;
    Ok((library, summary))
}

fn inspect(path: &Path) -> Result<(), CommandError> {
    let (library, summary) = open(path)?;
    let file = library.file(summary.index).expect("imported file");
    output!("{}", describe(file))?;
    Ok(())
}

pub(super) fn describe(file: &HdEditFile) -> String {
    let mut output = format!(
        "family\tPOD HD Edit\nformat\t{}\nbytes\t{}\nphysical-target\tunknown\n",
        file.kind(),
        file.as_bytes().len()
    );
    match file {
        HdEditFile::H5ep(preset) => {
            let (first, second) = preset.header_words_10_14();
            writeln!(output, "header-words-10-14\t0x{first:08x}\t0x{second:08x}").unwrap();
        }
        HdEditFile::H5es(_) => writeln!(output, "presets\t{}", hd::H5ES_PRESET_COUNT).unwrap(),
        HdEditFile::H5eb(_) => writeln!(
            output,
            "setlists\t{}\npresets-per-setlist\t{}",
            hd::H5EB_SETLIST_COUNT,
            hd::H5ES_PRESET_COUNT
        )
        .unwrap(),
    }
    output
}

pub(super) fn preset(library: &HdEditorLibrary, entry: usize) -> Result<&OpaqueH5epPreset, String> {
    match library.file(entry) {
        Some(HdEditFile::H5ep(preset)) => Ok(preset),
        _ => Err("This action requires a standalone H5EP preset. Extract a child from a setlist or bundle first.".into()),
    }
}

fn output_path(arg: &OsStr) -> Result<&Path, String> {
    if arg.as_encoded_bytes().starts_with(b"--") {
        return Err(
            "Expected an output path. Prefix a filename starting with -- with './'.".into(),
        );
    }
    Ok(Path::new(arg))
}

fn save(library: &HdEditorLibrary, entry: usize, output: &Path) -> Result<(), CommandError> {
    save_with_replace(library, entry, output, false)
}

fn save_with_replace(
    library: &HdEditorLibrary,
    entry: usize,
    output: &Path,
    replace: bool,
) -> Result<(), CommandError> {
    SESSION
        .save_hd_editor_copy_with_replace(library, output, entry, replace)
        .map_err(rejection)?;
    outputln!("Saved HD Edit copy to {}", output.display())?;
    Ok(())
}

pub(super) fn rejection(error: Rejection) -> String {
    match error {
        Rejection::Format { detail } => detail,
        other => format!("{other:?}"),
    }
}

pub(super) fn number<T: std::str::FromStr>(arg: &OsStr, name: &str) -> Result<T, String> {
    arg.to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| format!("Invalid {name}: {arg:?}"))
}

pub(super) fn hex_word(arg: &OsStr, name: &str) -> Result<u32, String> {
    arg.to_str()
        .and_then(|value| value.strip_prefix("0x"))
        .and_then(|value| u32::from_str_radix(value, 16).ok())
        .ok_or_else(|| format!("Invalid {name}: {arg:?}. Use 0x-prefixed hexadecimal."))
}

pub(super) fn slot_arg(arg: &OsStr) -> Result<HdFxSlot, String> {
    HdFxSlot::new(number(arg, "FX slot")?).map_err(|error| error.detail())
}
