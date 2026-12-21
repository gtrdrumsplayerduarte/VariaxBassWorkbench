//! Standalone Rig Check steps for Spider V members. The PODxt/Variax run does
//! not discover or send to the amp.

use super::catalogue::{Step, spider_identity_step};
use super::diagnostics::{self, Phase, Status};
use super::record::{Outcome, StepRecord};
use super::runner::Operator;
use crate::session_log::{Endpoint, Operation};
use line6_devices::family::spider_v::{IdentityReport, IdentityResult, Member};

pub fn run(member: Member, operator: &mut dyn Operator) -> StepRecord {
    let step = spider_identity_step(member);
    let operation = Operation::begin(Endpoint::RigCheck);
    let _scope = diagnostics::enter(operation.clone(), Phase::Catalogue, Some(step.id));
    let mut record = StepRecord::new(step.id);
    record.title = step.title.into();
    let result = operation.observe_device(|| execute(member, step, operator));
    record.outcome = match result {
        Ok(report) => describe_report(member, &mut record, report),
        Err(outcome) => outcome,
    };
    diagnostics::complete(Status::from(&record.outcome));
    record
}

#[cfg(target_os = "linux")]
fn execute(
    member: Member,
    step: &Step,
    operator: &mut dyn Operator,
) -> Result<IdentityReport, Outcome> {
    use super::record::Mode;
    use super::runner::Decision;
    use crate::hardware_gates::{
        Gate, run_if_unlocked, run_spider_identity, spider_identity_approved,
    };
    use line6_devices::session::Quiet;
    use line6_devices::transport::rawmidi::open_spider;
    use std::cell::{Cell, RefCell};

    let operator = RefCell::new(operator);
    let choice = Cell::new(None);
    let result = run_spider_identity(
        member,
        || {
            if let Some(notice) = crate::offline_device_notice() {
                return Err(notice.into());
            }
            let decision = operator.borrow_mut().confirm(
                step,
                Mode::Real,
                (member != Member::V30).then(|| "Untested on hardware.".into()),
            );
            choice.set(Some(decision));
            diagnostics::decision(diagnostics::Prompt::Stage, decision);
            if decision != Decision::Run {
                return Err(format!("{} identity was not started.", member.name()));
            }
            diagnostics::admit();
            run_if_unlocked(Gate::OsDiscovery, || {
                open_spider(member, || operator.borrow().stop_requested())
            })
        },
        &mut Quiet,
        || operator.borrow().stop_requested(),
    );
    result.map_err(|reason| match choice.get() {
        Some(Decision::Stop) => Outcome::Stopped(format!(
            "{} identity stopped before opening MIDI.",
            member.name()
        )),
        Some(Decision::Skip) => Outcome::SkippedByPerson,
        _ if !spider_identity_approved(member) || choice.get().is_none() => {
            Outcome::NotAuthorized(reason)
        }
        _ => Outcome::Failed(reason),
    })
}

#[cfg(not(target_os = "linux"))]
fn execute(member: Member, _: &Step, _: &mut dyn Operator) -> Result<IdentityReport, Outcome> {
    Err(Outcome::NotAuthorized(format!(
        "{} identity is only available on Linux.",
        member.name()
    )))
}

fn describe_report(member: Member, record: &mut StepRecord, report: IdentityReport) -> Outcome {
    let identified = report.is_identified();
    let stopped = report.result == IdentityResult::Stopped;
    use diagnostics::SpiderIdentityResult as Fact;

    let model = member.name();
    let summary;
    let (fact, text) = match report.result {
        IdentityResult::Normal { .. } => {
            let (vendor, pid) = member.usb_id();
            summary = format!(
                "{model} normal mode (USB {vendor:04x}:{pid:04x}, product {:#08x}).",
                member.product()
            );
            (Fact::Normal, summary.as_str())
        }
        IdentityResult::UpdaterMode => (Fact::Updater, "The amp is in updater mode."),
        IdentityResult::UnknownMode => (Fact::UnknownMode, "The amp reported an unknown mode."),
        IdentityResult::IncompleteMode => (Fact::IncompleteMode, "The mode reply was incomplete."),
        IdentityResult::WrongUsbId { .. } => {
            summary = format!("The USB attachment is not a {model}.");
            (Fact::WrongUsbId, summary.as_str())
        }
        IdentityResult::WrongManufacturer => {
            (Fact::WrongManufacturer, "The reply was not from Line 6.")
        }
        IdentityResult::WrongFamily { .. } => (
            Fact::WrongFamily,
            "The reply did not match the Spider V family.",
        ),
        IdentityResult::WrongSubtype { .. } if member == Member::V30 => (
            Fact::WrongSubtype,
            "The reply was for a Spider model other than the V30.",
        ),
        IdentityResult::WrongSubtype { subtype } => {
            summary = format!(
                "Reply subtype {subtype} does not match {model} (expected {}).",
                member.subtype()
            );
            (Fact::WrongSubtype, summary.as_str())
        }
        IdentityResult::Timeout => (Fact::Timeout, "The identity reply timed out."),
        IdentityResult::Stopped => {
            summary = format!("{model} identity stopped.");
            (Fact::Stopped, summary.as_str())
        }
        IdentityResult::Disconnected => {
            summary = format!("The {model} disconnected.");
            (Fact::Disconnected, summary.as_str())
        }
        IdentityResult::LateReply => (
            Fact::LateReply,
            "The identity reply belonged to an earlier exchange.",
        ),
        IdentityResult::Transport(_) => (Fact::TransportFailed, "The MIDI exchange failed."),
    };
    diagnostics::spider_identity(fact, report.release.is_ok());
    record.show(text);
    match report.release {
        Ok(()) => record.show("MIDI input and output released."),
        Err(_) => {
            record.show("Checked MIDI release failed.");
            return Outcome::Failed("Checked MIDI release failed.".into());
        }
    }
    if identified {
        Outcome::Passed
    } else if stopped {
        Outcome::Stopped(text.into())
    } else {
        Outcome::Failed(text.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig_check::catalogue::SPIDER_V30_IDENTITY;
    use crate::session_log::{SessionLog, Severity};

    #[cfg(target_os = "linux")]
    #[test]
    fn every_verified_spider_has_an_admitted_card_with_an_explicit_run_choice() {
        use crate::rig_check::cli::Terminal;
        use std::io::Cursor;

        for member in Member::ALL {
            let step = spider_identity_step(member);
            let mut terminal = Terminal::new(Cursor::new(b"skip\n"), Vec::new());
            let record = run(member, &mut terminal);
            assert_eq!(record.id, step.id);
            assert_eq!(record.id.0, 9);
            assert_eq!(record.id.1, member.subtype() + 1);
            assert!(record.title.contains(member.name()));
            assert_eq!(record.outcome, Outcome::SkippedByPerson);
            assert!(record.result.is_empty());
        }
    }

    #[test]
    fn spider_v30_identity_result_log_uses_typed_facts_and_omits_error_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = SessionLog::open(Some(dir.path().into()), Severity::Warn);
        let operation = Operation::with_log(&log, Endpoint::RigCheck);
        let scope = diagnostics::enter(operation, Phase::Catalogue, Some(SPIDER_V30_IDENTITY));
        let mut record = StepRecord::new(SPIDER_V30_IDENTITY);
        let outcome = describe_report(
            Member::V30,
            &mut record,
            IdentityReport {
                result: IdentityResult::Transport("fake-reply-and-serial".into()),
                release: Err("fake-private-release-detail".into()),
            },
        );
        assert!(matches!(outcome, Outcome::Failed(_)));
        assert_eq!(
            record.result,
            ["The MIDI exchange failed.", "Checked MIDI release failed."]
        );
        drop(scope);
        drop(guard);
        let log = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert!(log.contains("\"event\":\"spider_identity\""), "{log}");
        assert!(log.contains("\"result\":\"transport_failed\""), "{log}");
        assert!(log.contains("\"released\":false"), "{log}");
        assert!(!log.contains("fake-reply-and-serial"));
        assert!(!log.contains("fake-private-release-detail"));
    }
}
