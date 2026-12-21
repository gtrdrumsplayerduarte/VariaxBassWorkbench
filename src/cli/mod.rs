use variax_workbench::{output, outputln};
mod diagnostics;
mod files;
mod hd500x;
mod legacy;
mod podxt;
mod preset;
mod recording;
mod rig_check;
mod session;
mod shell;
mod variax;
mod workbench_hd;
mod workbench_hd_files;

use std::{ffi::OsString, path::Path};
use variax_workbench::{
    cli_actions::{self, Command, Section, WorkbenchCommand},
    cli_output::CommandError,
};

fn section_commands(section: Section) -> impl Iterator<Item = cli_actions::CommandSpec> {
    Command::all()
        .map(Command::spec)
        .filter(move |spec| spec.section == section)
}

fn print_commands(
    commands: impl Iterator<Item = cli_actions::CommandSpec>,
) -> Result<(), CommandError> {
    for spec in commands {
        let usage = spec.usage();
        if spec.description.is_empty() {
            outputln!("  {usage}")?;
        } else {
            outputln!("  {usage:<32} {}", spec.description)?;
        }
    }
    Ok(())
}

fn command_groups() -> impl Iterator<Item = Section> {
    let mut sections = Vec::new();
    for spec in WorkbenchCommand::ALL.iter().map(|command| command.spec()) {
        if spec.path.len() > 1 && !sections.contains(&spec.section) {
            sections.push(spec.section);
        }
    }
    sections.into_iter()
}

fn print_help() -> Result<(), CommandError> {
    outputln!("Usage: variax-workbench <COMMAND>\n\nWorkbench commands:")?;
    print_commands(WorkbenchCommand::ALL.iter().map(|command| command.spec()))?;
    for section in command_groups() {
        let group = section_commands(section)
            .next()
            .expect("nonempty command group")
            .path[0];
        outputln!("  {group} --help")?;
    }
    for (section, heading) in [
        (Section::LegacyFiles, "Legacy file commands"),
        (Section::LegacyAnalysis, "Legacy offline analysis commands"),
        (Section::LegacyRetired, "Retired commands"),
    ] {
        let mut commands = section_commands(section).peekable();
        if commands.peek().is_some() {
            outputln!("\n{heading}:")?;
            print_commands(commands)?;
        }
    }
    Ok(())
}

fn print_group_help(section: Section) -> Result<(), CommandError> {
    outputln!("Usage:")?;
    for spec in section_commands(section) {
        outputln!("  variax-workbench {}", spec.usage())?;
    }
    Ok(())
}

fn invalid_usage(section: Section) -> CommandError {
    let usages = section_commands(section)
        .map(|spec| spec.usage())
        .collect::<Vec<_>>();
    CommandError::usage(format!(
        "Usage: variax-workbench {}\nRun 'variax-workbench {} --help' for details.",
        usages.join(" | "),
        section_commands(section)
            .next()
            .expect("nonempty command group")
            .path[0]
    ))
}

pub(super) fn run(command: Option<Command>, args: Vec<OsString>) -> Result<(), CommandError> {
    use WorkbenchCommand as W;
    if let Some(Command::Workbench(command)) = command {
        let spec = command.spec();
        let values = &args[spec.path.len()..];
        if (spec.path.len() > 1 || command == W::Version)
            && matches!(values, [help] if help == "--help" || help == "-h")
        {
            outputln!(
                "Usage: variax-workbench {}\n{}",
                spec.usage(),
                spec.description
            )?;
            match command {
                W::RigCheckPractice => rig_check::print_practice_help()?,
                W::VariaxEdit => variax::print_help()?,
                W::PodxtEdit => podxt::print_help()?,
                W::WorkbenchHdEdit => workbench_hd::print_help()?,
                W::RecordingSession => recording::print_help()?,
                _ if spec.section == Section::Hd500x => hd500x::print_help()?,
                W::DeviceVariaxWrite
                | W::DeviceVariaxReadUnmodified
                | W::DeviceVariaxRevert
                | W::DeviceVariaxSync => {
                    variax_workbench::cli_device::print_variax_sync_help()?;
                }
                W::DeviceRecall => variax_workbench::cli_device::print_recall_help()?,
                W::DeviceStore => variax_workbench::cli_device::print_store_help()?,
                W::DeviceSelectPodxt => variax_workbench::cli_device::print_podxt_select_help()?,
                W::DeviceSelectVariax => {
                    variax_workbench::cli_device::print_variax_select_help()?;
                }
                W::DeviceRecallVariax | W::DeviceRecallLinked => {
                    variax_workbench::cli_device::print_variax_recall_help(command)?;
                }
                W::DeviceCheck => variax_workbench::cli_device::print_check_help()?,
                W::DeviceDownload => variax_workbench::cli_device::print_download_help()?,
                W::DeviceBackup => variax_workbench::cli_device::print_backup_help()?,
                W::DeviceStringVolume => variax_workbench::cli_device::print_string_volume_help()?,
                W::DeviceStatus | W::DeviceReadCurrent => {
                    variax_workbench::cli_device::print_startup_backup_help()?;
                }
                W::DevicePodxtDiagnostic => variax_workbench::cli_device::print_help_notes()?,
                W::DevicePodxtStage | W::DevicePodxtEdit => {
                    variax_workbench::cli_device::print_podxt_edit_help()?;
                }
                W::DevicePodxtSession => {
                    outputln!("{}", variax_workbench::cli_device::PODXT_SESSION_HELP)?
                }
                W::DeviceFollow | W::DeviceTuner => {
                    variax_workbench::cli_device::print_stream_help(command)?;
                }
                W::RigCheckRun | W::RigCheckContinue => rig_check::print_real_help()?,
                _ => (),
            }
            return Ok(());
        }
        if spec.section == Section::RigCheck
            && values
                .iter()
                .any(|value| value.as_encoded_bytes().starts_with(b"--"))
        {
            return Err(invalid_usage(spec.section));
        }
        return match (command, values) {
            (W::Gui, _) => unreachable!("GUI requests run on the main thread"),
            (W::Help, []) => {
                print_help()?;
                Ok(())
            }
            (W::Help, _) => legacy::run(None, args),
            (W::Session, _) => session::run(values),
            (W::Coverage, []) => {
                output!("{}", cli_actions::inventory_markdown())?;
                Ok(())
            }
            (W::PresetInspect, [input]) => preset::inspect(Path::new(input)),
            (W::PresetRename, [input, output, name]) => Ok(preset::rename(
                Path::new(input),
                Path::new(output),
                name.to_str()
                    .ok_or_else(|| CommandError::usage("preset name must be valid Unicode"))?,
            )?),
            (W::FileCopy, [_, output]) if output == "--cancel" => files::cancelled(),
            (W::FileCopy, [input, output]) => Ok(files::copy(Path::new(input), Path::new(output))?),
            (W::FileCopy, _) => Err(invalid_usage(spec.section)),
            (
                W::Wb2OpenPreset
                | W::Wb2OpenBank
                | W::Wb2OpenBundle
                | W::Wb2SavePresetAs
                | W::Wb2SaveBankAs
                | W::Wb2SaveBundleAs,
                _,
            ) => workbench_hd_files::run(command, values),
            (
                W::VariaxInspect
                | W::VariaxExtract
                | W::VariaxReplace
                | W::VariaxEdit
                | W::VariaxNew
                | W::VariaxChoices
                | W::VariaxModels
                | W::VariaxTunings
                | W::VariaxSaveTuning
                | W::VariaxDeleteTuning
                | W::VariaxInspectBackup
                | W::VariaxImportBackup
                | W::VariaxConvertBackup
                | W::VariaxExportHtml,
                _,
            ) => variax::run(command, values),
            (
                W::PodxtInspect
                | W::PodxtControls
                | W::PodxtChannelActions
                | W::PodxtLiveDiagnostics
                | W::PodxtGlobalSettings
                | W::PodxtRecallComparison
                | W::PodxtStoreDestinations
                | W::PodxtStorePreview
                | W::PodxtNewTone
                | W::PodxtNewBank
                | W::PodxtNewCollection
                | W::PodxtEdit
                | W::PodxtConvertToLive
                | W::PodxtCopy
                | W::PodxtExtract
                | W::PodxtDuplicate
                | W::PodxtRemove
                | W::PodxtMove
                | W::PodxtExport
                | W::PodxtLibrary
                | W::PodxtSaveSelected
                | W::PodxtFiles
                | W::PodxtBackupList
                | W::PodxtBackupExtract,
                _,
            ) => podxt::run(command, values),
            (
                W::DeviceList
                | W::DeviceStatus
                | W::DeviceReadCurrent
                | W::DevicePodxtDiagnostic
                | W::DeviceStringVolume
                | W::DeviceCheck
                | W::DeviceTryCurrentTone
                | W::DeviceDownload
                | W::DeviceBackup
                | W::DeviceFollow
                | W::DeviceTuner
                | W::DeviceRecall
                | W::DeviceStore
                | W::DeviceReviewLockerChannel
                | W::DeviceReviewCurrentStore
                | W::DeviceVerifyCurrentStoreBackup
                | W::DeviceVerifyWholeToneBackup
                | W::DeviceStoreCurrent
                | W::DevicePodxtStage
                | W::DevicePodxtEdit
                | W::DeviceRecallVariax
                | W::DeviceSelectPodxt
                | W::DeviceSelectVariax
                | W::DeviceRecallLinked
                | W::DeviceVariaxWrite
                | W::DeviceVariaxReadUnmodified
                | W::DeviceVariaxRevert
                | W::DeviceVariaxSync,
                _,
            ) => variax_workbench::cli_device::run(command, values),
            (W::DevicePodxtSession, _) => variax_workbench::cli_device::run_podxt_session(values),
            (W::DeviceCapabilities, []) => print_device_capabilities(None),
            (W::DeviceCapabilities, [family]) => print_device_capabilities(Some(
                family.to_str().ok_or("family must be valid Unicode")?,
            )),
            (W::RigCheckRun, []) => rig_check::real(None),
            (
                W::RigCheckSpiderV30Identity
                | W::RigCheckSpiderV60Identity
                | W::RigCheckSpiderV120Identity
                | W::RigCheckSpiderV240Identity
                | W::RigCheckSpiderV240HCIdentity
                | W::RigCheckSpiderV20Identity,
                [],
            ) => rig_check::spider_identity(command),
            (W::RigCheckContinue, [report]) => rig_check::real(Some(Path::new(report))),
            (W::RigCheckPractice, [out]) => rig_check::practice(Path::new(out)),
            (W::RigCheckReportShow, [report]) => rig_check::show(Path::new(report)),
            (W::RigCheckReportLast, [dir]) => rig_check::show_latest(Path::new(dir)),
            (W::RigCheckReportCopy, [report]) => rig_check::copy(Path::new(report), None),
            (W::RigCheckReportCopy, [report, out]) => {
                rig_check::copy(Path::new(report), Some(Path::new(out)))
            }
            (
                W::Version
                | W::LogDefaultLevel
                | W::DiagnosticsStatus
                | W::LogFolder
                | W::LogList
                | W::ExportSessionLog,
                _,
            ) => diagnostics::run(command, values),
            (
                W::HdTransformRecord
                | W::HdInspect
                | W::HdControls
                | W::HdExtract
                | W::HdSaveCopy
                | W::HdEdit
                | W::HdChoice,
                _,
            ) => hd500x::run(command, values),
            (
                W::HelpLinks
                | W::EditorHelp
                | W::PodxtPreferences
                | W::RepositoryStatus
                | W::CheckReportCopy
                | W::DeviceFirmware
                | W::HdDescriptor
                | W::VariaxPreferences
                | W::VariaxFolder
                | W::VariaxFactory
                | W::VariaxFactoryArchive
                | W::VariaxPanel
                | W::PodxtPacks,
                _,
            ) => shell::run(command, values),
            (W::RecordingSession, _) => recording::run(values),
            (W::Wb2Quit, _) => workbench_hd::quit(values),
            (W::Wb2Factory, _) => workbench_hd::factory(values),
            (W::Wb2Backup, []) => workbench_hd::backup(),
            (W::Wb2SendEdit | W::Wb2Store | W::Wb2UploadAll, _) => {
                workbench_hd::upload(command, values)
            }
            (W::Wb2DownloadAll, []) => workbench_hd::download_all(),
            (W::Wb2DeviceInfo, _) => workbench_hd::device_info(values),
            (W::Wb2DialogView, _) => workbench_hd::dialog_view(values),
            (W::Wb2LevelSimulation, _) => workbench_hd::simulate_levels(values),
            (W::Wb2PitchSimulation, _) => workbench_hd::simulate_pitch_fx(values),
            (W::Wb2TuningSimulation, _) => workbench_hd::simulate_tunings(values),
            (W::WorkbenchHdEdit, [file, edits @ ..]) => workbench_hd::edit(Path::new(file), edits),
            (W::Coverage, _) => Err(CommandError::usage(format!(
                "Usage: variax-workbench {}",
                spec.usage()
            ))),
            (
                W::PresetInspect
                | W::WorkbenchHdEdit
                | W::Wb2Backup
                | W::Wb2DownloadAll
                | W::PresetRename
                | W::DeviceCapabilities
                | W::RigCheckRun
                | W::RigCheckSpiderV30Identity
                | W::RigCheckSpiderV60Identity
                | W::RigCheckSpiderV120Identity
                | W::RigCheckSpiderV240Identity
                | W::RigCheckSpiderV240HCIdentity
                | W::RigCheckSpiderV20Identity
                | W::RigCheckContinue
                | W::RigCheckPractice
                | W::RigCheckReportShow
                | W::RigCheckReportLast
                | W::RigCheckReportCopy,
                _,
            ) => Err(invalid_usage(spec.section)),
        };
    }
    if let Some(Command::Legacy(command)) = command {
        return legacy::run(Some(command), args);
    }

    if let Some(section) = command_groups().find(|section| {
        args.first().is_some_and(|arg| {
            section_commands(*section)
                .next()
                .is_some_and(|spec| arg == spec.path[0])
        })
    }) {
        if matches!(args.as_slice(), [_, help] if help == "--help" || help == "-h") {
            print_group_help(section)?;
            match section {
                Section::Preset => preset::print_formats()?,
                Section::Variax => variax::print_help()?,
                Section::Hd500x => hd500x::print_help()?,
                Section::WorkbenchHd => workbench_hd::print_help()?,
                Section::Podxt => podxt::print_help()?,
                Section::Recording => recording::print_help()?,
                Section::Device => {
                    outputln!("\nRun 'variax-workbench device capabilities' to list family IDs.")?
                }
                Section::RigCheck => {
                    rig_check::print_practice_help()?;
                    rig_check::print_real_help()?;
                }
                _ => (),
            }
            return Ok(());
        }
        return Err(invalid_usage(section));
    }
    legacy::run(None, args)
}

fn print_device_capabilities(family: Option<&str>) -> Result<(), CommandError> {
    match cli_actions::device_help(family) {
        Some(help) => {
            output!("{help}")?;
            Ok(())
        }
        None => Err(CommandError::usage(
            "Unknown family. Run 'variax-workbench device capabilities' to list family IDs.",
        )),
    }
}
