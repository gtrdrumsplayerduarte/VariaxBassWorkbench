use std::{io, path::Path};
use variax_workbench::{output, outputln};

use variax_workbench::cli_output::{CommandError, Status};
use variax_workbench::rig_check::{
    self,
    cli::{self, Terminal},
    port::{RealPort, RigScope},
    practice::Faults,
    record::utc_now,
    redact::Redactor,
    report, resume,
    runner::NoReport,
    steps::RunData,
};

pub(super) fn print_practice_help() -> Result<(), CommandError> {
    outputln!(
        "\nPractice uses simulated devices. Type accept at the start notice.\n\
         Use Back from a step or result to review history. At an eligible\n\
         result, choose 'run skipped', then 'open check card' and 'run'.\n\
         Continue returns to the pending step. Stop keeps a partial report.\n\
         Declining the start notice leaves the output path untouched.\n\
         Reports can be read and copied offline."
    )?;
    Ok(())
}

pub(super) fn print_real_help() -> Result<(), CommandError> {
    outputln!(
        "\nReal Rig Check uses the connected rig. Type accept at the start notice.\n\
         Each step requires your Run choice. Saves require every applicable earlier step\n\
         to pass and the exact typed confirmation shown in the save notice.\n\
         Type stop at a step or result to keep a partial report. In an interactive\n\
         terminal, type stop and press Enter during cancellable device activity.\n\
         To continue, use the original Real report with its checkpoint and evidence."
    )?;
    Ok(())
}

pub(super) fn real(source: Option<&Path>) -> Result<(), CommandError> {
    let plan = source.map(cli::open_real_report).transpose()?;
    if line6_devices::transport::TEST_DEVICE_ACCESS_DISABLED {
        return Err(CommandError::refused(
            line6_devices::transport::TEST_DEVICE_REFUSAL,
        ));
    }
    let (out, legacy) = report::locations(None);
    let _session =
        variax_workbench::session_log::start(variax_workbench::output_paths::rig_check_log());
    let scope = RigScope::default();
    let mut terminal = Terminal::from_real_stdin(io::stdout());
    let run = terminal.run_checkpointed_record(&mut RealPort::new(&scope), &out, legacy, plan);
    if let Some(error) = terminal.take_output_error() {
        return Err(CommandError::stdout(error));
    }
    run_outcome(&run?)
}

pub(super) fn practice(out: &Path) -> Result<(), CommandError> {
    match out.symlink_metadata() {
        Ok(_) => return Err(format!("{} already exists.", out.display()).into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", out.display()).into()),
    }

    let mut terminal = Terminal::from_stdin(io::stdout());
    let (run, _, _) = rig_check::run_practice(
        Faults::default(),
        &mut terminal,
        &mut NoReport,
        RunData::default(),
    );
    if run.start_notice_accepted {
        let text = report::render(&run, &Redactor::from_environment(), &utc_now());
        report::save_copy(&text, out)?;
        outputln!("Saved Practice report to {}", out.display())?;
    }
    if let Some(error) = terminal.take_output_error() {
        return Err(CommandError::stdout(error));
    }
    run_outcome(&run)
}

fn run_outcome(run: &rig_check::record::RunRecord) -> Result<(), CommandError> {
    let status = if !run.start_notice_accepted {
        Status::Refused
    } else if let Some(step) = run.stopped_at {
        return Err(CommandError::cancelled(format!(
            "Rig Check stopped at step {step}."
        )));
    } else if run.continuation_pending || !run.finished || run.count("failed") > 0 {
        Status::Incomplete
    } else {
        return Ok(());
    };
    Err(CommandError::new(status, run.rig_state.clone()))
}

pub(super) fn show(path: &Path) -> Result<(), CommandError> {
    print_report(&resume::review_report(path)?)
}

pub(super) fn show_latest(dir: &Path) -> Result<(), CommandError> {
    print_report(&resume::review_latest(dir)?)
}

pub(super) fn copy(path: &Path, out: Option<&Path>) -> Result<(), CommandError> {
    let text = resume::review_report(path)?;
    if let Some(out) = out {
        return Ok(report::save_copy(&text, out)?);
    }

    let mut terminal = Terminal::new(io::stdin().lock(), io::stdout());
    let out = terminal.prompt_for_report_copy();
    if let Some(error) = terminal.take_output_error() {
        return Err(CommandError::stdout(error));
    }
    if out.is_empty() {
        return Err(CommandError::cancelled("Report copy cancelled."));
    }
    Ok(report::save_copy(&text, Path::new(&out))?)
}

fn print_report(text: &str) -> Result<(), CommandError> {
    output!("{text}")
}

pub(super) fn spider_identity(
    command: variax_workbench::cli_actions::WorkbenchCommand,
) -> Result<(), CommandError> {
    use line6_devices::family::spider_v::Member;
    use rig_check::record::Outcome;
    use variax_workbench::cli_actions::WorkbenchCommand as W;

    let _session =
        variax_workbench::session_log::start(variax_workbench::output_paths::rig_check_log());
    let mut terminal = Terminal::from_real_stdin(io::stdout());
    let member = match command {
        W::RigCheckSpiderV30Identity => Member::V30,
        W::RigCheckSpiderV60Identity => Member::V60,
        W::RigCheckSpiderV120Identity => Member::V120,
        W::RigCheckSpiderV240Identity => Member::V240,
        W::RigCheckSpiderV240HCIdentity => Member::V240HC,
        W::RigCheckSpiderV20Identity => Member::V20,
        _ => unreachable!("Spider identity dispatch"),
    };
    let record = rig_check::spider_identity::run(member, &mut terminal);
    if let Some(error) = terminal.take_output_error() {
        return Err(CommandError::stdout(error));
    }
    for line in record.result {
        outputln!("{line}")?;
    }
    match record.outcome {
        Outcome::Passed => Ok(()),
        Outcome::Stopped(reason) => Err(CommandError::cancelled(reason)),
        Outcome::SkippedByPerson => Err(CommandError::cancelled(format!(
            "{} identity skipped.",
            member.name()
        ))),
        Outcome::NotAuthorized(reason) => Err(CommandError::refused(reason)),
        outcome => Err(CommandError::new(
            Status::Incomplete,
            outcome.reason().unwrap_or(outcome.label()),
        )),
    }
}
