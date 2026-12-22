use variax_workbench::{output, outputln};
mod choices;
mod workflows;

use std::{ffi::OsString, fmt::Write as _, path::Path, slice};
use variax_workbench::{
    bundle::BundleFile,
    cli_actions::WorkbenchCommand as W,
    cli_output::CommandError,
    document::{EditorDocument, save_editor_copy},
    edit::TUNING,
    preset::{PresetFile, PresetText},
};

use super::{files::cancelled, legacy::parse_id};
use workflows::WorkflowEdit;

pub(super) fn print_help() -> Result<(), CommandError> {
    outputln!(
        "\nBANK and SLOT are zero-based decimal indices from 'variax inspect'.\n\
         SLOT_HEX, MODEL_HEX and PARAM_HEX use the IDs from a model's inspection.\n\
         edit options (applied in order):\n\
         \x20 --name NAME | --author AUTHOR | --notes NOTES\n\
         \x20 --model SLOT_HEX MODEL_HEX | --enable SLOT_HEX on|off\n\
         \x20 --set SLOT_HEX PARAM_HEX int|float VALUE\n\
         \x20 --bank-name BANK NAME | --append-default BANK AUTHOR\n\
         \x20 --keep-controls preserves electrical values during pickup model changes.\n\
         \x20 --apply-pickup-control-defaults sets electrical values from both pickup types.\n\
         \x20 --tuning on|off | --shift STRING STEPS | --shifts S0 S1 S2 S3 S4 S5\n\
         \x20 --flatten | --sharpen | --reset-shifts (preserve the tuning on/off state)\n\
         \x20 --tuning-preset NAME | --load-tuning LIBRARY_DIR NAME (keep the alternate-tuning enable setting)\n\
         \x20 --detune STRING CENTS | --reset-detune | --mix STRING FRACTION | --mix-all FRACTION\n\
         \x20 --pickup-position 1|2 bridge|middle|neck [--body-definitions DIRECTORY]\n\
         STRING is 0 (low E) through 5 (high E). Mix uses fractions from 0 to 1.\n\
         Use 'variax tunings' for built-in names and 'variax models' for supported model IDs.\n\
         Use --slot before the edits to select the model in a bank or collection.\n\
         --output creates a new file. --replace permits replacing an eligible model only. --save --confirm replaces the opened file if eligible.\n\
         --cancel exits before opening or writing any files."
    )?;
    Ok(())
}

pub(super) fn run(command: W, args: &[OsString]) -> Result<(), CommandError> {
    let usage = || {
        CommandError::usage(format!(
            "Usage: variax-workbench {}",
            command.spec().usage()
        ))
    };
    match (command, args) {
        (W::VariaxChoices, _) => choices::run(args),
        (W::VariaxInspect, [input]) => Ok(inspect(Path::new(input), None)?),
        (W::VariaxInspect, [input, flag, bank, slot]) if flag == "--slot" => Ok(inspect(
            Path::new(input),
            Some(position(bank, slot).map_err(CommandError::usage)?),
        )?),
        (W::VariaxExtract, [input, bank, slot, output, flags @ ..])
            if flags.is_empty() || matches!(flags, [flag] if flag == "--replace") =>
        {
            let (bank, slot) = position(bank, slot).map_err(CommandError::usage)?;
            if output == "--cancel" {
                return cancelled();
            }
            let mut document = EditorDocument::open(Path::new(input))?;
            document.select(bank, slot)?;
            Ok(save_editor_copy(
                Path::new(output),
                document.selected_slot_model()?.as_bytes(),
                !flags.is_empty(),
            )?)
        }
        (W::VariaxReplace, [_, bank, slot, _, cancel]) if cancel == "--cancel" => {
            position(bank, slot)?;
            cancelled()
        }
        (W::VariaxReplace, [input, bank, slot, model, output, flag])
            if flag == "--confirm" && output != "--cancel" =>
        {
            let (bank, slot) = position(bank, slot).map_err(CommandError::usage)?;
            let mut document = EditorDocument::open(Path::new(input))?;
            document.select(bank, slot)?;
            let replacement = document.read_slot_replacement(Path::new(model))?;
            document.replace_slot_model(replacement)?;
            Ok(document.save_copy(Path::new(output))?)
        }
        (W::VariaxReplace, [_, _, _, _, _]) => Err(CommandError::refused(
            "Replacing a slot requires --confirm.",
        )),
        (W::VariaxEdit, [input, options @ ..]) => edit(Path::new(input), options),
        (W::VariaxNew, [kind, output, options @ ..]) => {
            let (options, replace) = match options.split_last() {
                Some((flag, rest)) if flag == "--replace" => (rest, true),
                _ => (options, false),
            };
            let author = match options {
                [] => "",
                [flag, author] if flag == "--author" => unicode(author, "author")?,
                _ => return Err(usage()),
            };
            create(kind, output, author, replace)
        }
        (
            W::VariaxModels
            | W::VariaxTunings
            | W::VariaxSaveTuning
            | W::VariaxDeleteTuning
            | W::VariaxInspectBackup
            | W::VariaxImportBackup
            | W::VariaxConvertBackup
            | W::VariaxExportHtml,
            _,
        ) => workflows::run(command, args),
        _ => Err(usage()),
    }
}

fn inspect(path: &Path, selection: Option<(usize, usize)>) -> Result<(), CommandError> {
    let mut document = EditorDocument::open(path)?;
    if let Some((bank, slot)) = selection {
        document.select(bank, slot)?;
    }
    output!("{}", describe(&document, selection.is_some()))?;
    Ok(())
}

pub(super) fn describe(document: &EditorDocument, show_slot: bool) -> String {
    if !show_slot && let Some(bundle) = document.bundle() {
        return bundle.summary();
    }
    let Some(preset) = document.selected_preset() else {
        return "No model is selected.\n".into();
    };
    let mut output = preset.summary();
    for (label, field) in [("author", PresetText::Author), ("notes", PresetText::Notes)] {
        if let Ok(value) = preset.metadata(field) {
            writeln!(output, "{label}\t{value:?}").unwrap();
        }
    }
    output
}

fn create(
    kind: &OsString,
    output: &OsString,
    author: &str,
    replace: bool,
) -> Result<(), CommandError> {
    let kind = unicode(kind, "document kind")?;
    validate_new(kind, author).map_err(CommandError::usage)?;
    if output == "--cancel" {
        return cancelled();
    }
    Ok(create_new(kind, Path::new(output), author, replace)?)
}

fn validate_new(kind: &str, author: &str) -> Result<(), String> {
    if !matches!(kind, "model" | "bank" | "collection") {
        return Err("Choose model, bank or collection.".into());
    }
    if kind == "collection" && !author.is_empty() {
        return Err("An empty collection has no model author.".into());
    }
    Ok(())
}

pub(super) fn create_new(
    kind: &str,
    output: &Path,
    author: &str,
    replace: bool,
) -> Result<(), String> {
    validate_new(kind, author)?;
    let save = |bytes| save_editor_copy(output, bytes, replace);
    match kind {
        "model" => save(PresetFile::default_legacy_model_with_author(author)?.as_bytes()),
        "bank" => save(BundleFile::new_default_bundle_with_author(author)?.as_bytes()),
        "collection" => save(BundleFile::new_collection()?.as_bytes()),
        _ => unreachable!("validated kind"),
    }
}

enum Destination<'a> {
    Copy(&'a Path),
    Save,
    Cancel,
}

pub(super) enum ModelEdit<'a> {
    Name(&'a str),
    Text(PresetText, &'a str),
    Model(u32, u32),
    Enable(u32, bool),
    Parameter(u32, u32, u32, u32),
    Workflow(WorkflowEdit<'a>),
}

impl ModelEdit<'_> {
    fn apply(
        self,
        preset: &mut PresetFile,
        auto_controls: bool,
        definitions: Option<&Path>,
    ) -> Result<(), String> {
        match self {
            Self::Name(name) => preset.rename(name),
            Self::Text(field, value) => preset.set_metadata(field, value),
            Self::Model(slot, id) => preset.select_editor_model(slot, id, auto_controls),
            Self::Enable(slot, enabled) => preset.set_enabled(slot, enabled),
            Self::Parameter(slot, id, kind, bits) => preset.set_parameter(slot, id, kind, bits),
            Self::Workflow(edit) => edit.apply(preset, definitions),
        }
    }
}

pub(super) enum Edit<'a> {
    Model(ModelEdit<'a>),
    BankName(usize, &'a str),
    AppendDefault(usize, &'a str),
}

fn edit(input: &Path, options: &[OsString]) -> Result<(), CommandError> {
    let mut options = options.iter();
    let selection = take_selection(&mut options).map_err(CommandError::usage)?;
    let mut edits = Vec::new();
    let mut auto_controls = true;
    let mut definitions = None;
    let mut confirm = false;
    let mut replace = false;
    let mut destination = None;
    while let Some(option) = options.next() {
        let target = match unicode(option, "edit option")? {
            "--output" => {
                let output = next(&mut options, "output file")?;
                if output.as_encoded_bytes().starts_with(b"--") {
                    return Err(
                        "expected a path after --output (use ./ for a name starting with --)"
                            .into(),
                    );
                }
                Destination::Copy(Path::new(output))
            }

            "--save" => Destination::Save,
            "--cancel" => Destination::Cancel,
            "--replace" if !replace => {
                replace = true;
                continue;
            }
            "--confirm" if !confirm => {
                confirm = true;
                continue;
            }
            "--body-definitions" if definitions.is_none() => {
                definitions = Some(Path::new(next(&mut options, "body definitions directory")?));
                continue;
            }
            "--keep-controls" => {
                auto_controls = false;
                continue;
            }
            option => {
                edits.push(parse_edit(option, &mut options).map_err(CommandError::usage)?);
                continue;
            }
        };
        if destination.replace(target).is_some() {
            return Err("Choose exactly one of --output, --save or --cancel.".into());
        }
    }
    let destination = destination.ok_or("Choose --output, --save or --cancel.")?;
    if replace && !matches!(destination, Destination::Copy(_)) {
        return Err("--replace requires --output FILE.".into());
    }
    match destination {
        Destination::Save if !confirm => {
            return Err(CommandError::refused("In-place Save requires --confirm."));
        }
        Destination::Save => (),
        _ if confirm => return Err("--confirm is only used with in-place --save.".into()),
        Destination::Cancel => return cancelled(),
        Destination::Copy(_) => (),
    }
    if selection.is_some() && edits.iter().any(|edit| !matches!(edit, Edit::Model(_))) {
        return Err("Run bank and folder edits separately from --slot model edits.".into());
    }
    let mut document = EditorDocument::open(input)?;
    if let Some((bank, slot)) = selection {
        document.select(bank, slot)?;
    } else if document.bundle().is_some() && edits.iter().any(|edit| matches!(edit, Edit::Model(_)))
    {
        return Err("Select a model in the bank or collection with --slot BANK SLOT.".into());
    }
    for edit in edits {
        edit.apply(&mut document, auto_controls, definitions)?;
    }
    Ok(match destination {
        Destination::Copy(output) => document.save_copy_with_replace(output, replace),
        Destination::Save => document.save_open_file(input),
        Destination::Cancel => unreachable!("cancellation handled before opening the document"),
    }?)
}

impl Edit<'_> {
    pub(super) fn apply(
        self,
        document: &mut EditorDocument,
        auto_controls: bool,
        definitions: Option<&Path>,
    ) -> Result<(), String> {
        match self {
            Self::Model(edit) => {
                document.apply(|preset| edit.apply(preset, auto_controls, definitions))
            }
            Self::BankName(bank, name) => {
                document.select_bank(bank)?;
                document.rename_selected_bank(name)
            }
            Self::AppendDefault(bank, author) => {
                document.select_bank(bank)?;
                document
                    .append_collection_model(PresetFile::default_legacy_model_with_author(author)?)
            }
        }
    }
}

pub(super) fn parse_edit<'a>(
    option: &str,
    args: &mut slice::Iter<'a, OsString>,
) -> Result<Edit<'a>, String> {
    let mut text = |label| next(args, label).and_then(|arg| unicode(arg, label));
    let edit = match option {
        "--name" => ModelEdit::Name(text("model name")?),
        "--author" => ModelEdit::Text(PresetText::Author, text("author")?),
        "--notes" => ModelEdit::Text(PresetText::Notes, text("notes")?),
        "--bank-name" => {
            return Ok(Edit::BankName(
                index(text("bank index")?)?,
                text("bank name")?,
            ));
        }
        "--append-default" => {
            return Ok(Edit::AppendDefault(
                index(text("bank index")?)?,
                text("author")?,
            ));
        }
        "--model" => ModelEdit::Model(parse_id(text("slot ID")?)?, parse_id(text("model ID")?)?),
        "--enable" | "--tuning" => {
            let slot = if option == "--tuning" {
                TUNING
            } else {
                parse_id(text("slot ID")?)?
            };
            let enabled = match text("on|off")? {
                "on" => true,
                "off" => false,
                _ => return Err("expected on or off".into()),
            };
            ModelEdit::Enable(slot, enabled)
        }
        "--set" => {
            let slot = parse_id(text("slot ID")?)?;
            let parameter = parse_id(text("parameter ID")?)?;
            let kind = text("int|float")?;
            let value = text("parameter value")?;
            let (kind, bits) = match kind {
                "int" => (
                    0,
                    value.parse::<i32>().map_err(|_| "expected an integer")? as u32,
                ),
                "float" => (
                    1,
                    value
                        .parse::<f32>()
                        .map_err(|_| "expected a floating-point number")?
                        .to_bits(),
                ),
                _ => return Err("expected int or float".into()),
            };
            ModelEdit::Parameter(slot, parameter, kind, bits)
        }
        _ => ModelEdit::Workflow(WorkflowEdit::parse(option, args)?),
    };
    Ok(Edit::Model(edit))
}

fn next<'a>(args: &mut slice::Iter<'a, OsString>, label: &str) -> Result<&'a OsString, String> {
    args.next().ok_or_else(|| format!("expected {label}"))
}

fn unicode<'a>(arg: &'a OsString, label: &str) -> Result<&'a str, String> {
    arg.to_str()
        .ok_or_else(|| format!("{label} must be valid Unicode"))
}

fn position(bank: &OsString, slot: &OsString) -> Result<(usize, usize), String> {
    Ok((
        index(unicode(bank, "bank index")?)?,
        index(unicode(slot, "slot index")?)?,
    ))
}

pub(super) fn index(value: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("invalid zero-based index: {value:?}"))
}

pub(super) fn take_selection(
    options: &mut slice::Iter<'_, OsString>,
) -> Result<Option<(usize, usize)>, String> {
    if options
        .as_slice()
        .first()
        .is_some_and(|arg| arg == "--slot")
    {
        options.next();
        Ok(Some(position(
            next(options, "bank index")?,
            next(options, "slot index")?,
        )?))
    } else {
        Ok(None)
    }
}
