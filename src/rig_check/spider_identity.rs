//! Standalone Rig Check step for the Spider V30. The PODxt/Variax run does
//! not discover or send to the amp.

use super::catalogue::{SPIDER_V30_IDENTITY, SPIDER_V30_IDENTITY_STEP};
use super::diagnostics::{self, Phase, Status};
use super::record::{Outcome, StepRecord};
use super::runner::Operator;
use crate::session_log::{Endpoint, Operation};
use line6_devices::family::spider_v::{IdentityReport, IdentityResult};

pub fn run(operator: &mut dyn Operator) -> StepRecord {
    let operation = Operation::begin(Endpoint::RigCheck);
    let _scope = diagnostics::enter(
        operation.clone(),
        Phase::Catalogue,
        Some(SPIDER_V30_IDENTITY),
    );
    let mut record = StepRecord::new(SPIDER_V30_IDENTITY);
    record.title = SPIDER_V30_IDENTITY_STEP.title.into();
    let result = operation.observe_device(|| execute(operator));
    record.outcome = match result {
        Ok(report) => describe_report(&mut record, report),
        Err(outcome) => outcome,
    };
    diagnostics::complete(Status::from(&record.outcome));
    record
}

#[cfg(target_os = "linux")]
fn execute(operator: &mut dyn Operator) -> Result<IdentityReport, Outcome> {
    use super::record::Mode;
    use super::runner::Decision;
    use crate::hardware_gates::{
        Gate, SPIDER_V30_IDENTITY_APPROVED, run_if_unlocked, run_spider_v30_identity,
    };
    use line6_devices::session::Quiet;
    use line6_devices::transport::rawmidi::open_spider_v30;
    use std::cell::{Cell, RefCell};

    let operator = RefCell::new(operator);
    let choice = Cell::new(None);
    let result = run_spider_v30_identity(
        || {
            if let Some(notice) = crate::offline_device_notice() {
                return Err(notice.into());
            }
            let decision =
                operator
                    .borrow_mut()
                    .confirm(&SPIDER_V30_IDENTITY_STEP, Mode::Real, None);
            choice.set(Some(decision));
            diagnostics::decision(diagnostics::Prompt::Stage, decision);
            if decision != Decision::Run {
                return Err("Spider V30 identity was not started.".into());
            }
            diagnostics::admit();
            run_if_unlocked(Gate::OsDiscovery, || {
                open_spider_v30(|| operator.borrow().stop_requested())
            })
        },
        &mut Quiet,
        || operator.borrow().stop_requested(),
    );
    result.map_err(|reason| match choice.get() {
        Some(Decision::Stop) => {
            Outcome::Stopped("Spider V30 identity stopped before opening MIDI.".into())
        }
        Some(Decision::Skip) => Outcome::SkippedByPerson,
        _ if !SPIDER_V30_IDENTITY_APPROVED || choice.get().is_none() => {
            Outcome::NotAuthorized(reason)
        }
        _ => Outcome::Failed(reason),
    })
}

#[cfg(not(target_os = "linux"))]
fn execute(_: &mut dyn Operator) -> Result<IdentityReport, Outcome> {
    Err(Outcome::NotAuthorized(
        "Spider V30 identity is only available on Linux.".into(),
    ))
}

fn describe_report(record: &mut StepRecord, report: IdentityReport) -> Outcome {
    let identified = report.is_identified();
    let stopped = report.result == IdentityResult::Stopped;
    use diagnostics::SpiderIdentityResult as Fact;

    let (fact, summary) = match report.result {
        IdentityResult::Normal { .. } => (
            Fact::Normal,
            "Spider V30 normal mode (USB 0e41:5068, product 0x220000).",
        ),
        IdentityResult::UpdaterMode => (Fact::Updater, "The amp is in updater mode."),
        IdentityResult::UnknownMode => (Fact::UnknownMode, "The amp reported an unknown mode."),
        IdentityResult::IncompleteMode => (Fact::IncompleteMode, "The mode reply was incomplete."),
        IdentityResult::WrongUsbId { .. } => {
            (Fact::WrongUsbId, "The USB attachment is not a Spider V30.")
        }
        IdentityResult::WrongManufacturer => {
            (Fact::WrongManufacturer, "The reply was not from Line 6.")
        }
        IdentityResult::WrongFamily { .. } => (
            Fact::WrongFamily,
            "The reply did not match the Spider V family.",
        ),
        IdentityResult::WrongSubtype { .. } => (
            Fact::WrongSubtype,
            "The reply was for a Spider model other than the V30.",
        ),
        IdentityResult::Timeout => (Fact::Timeout, "The identity reply timed out."),
        IdentityResult::Stopped => (Fact::Stopped, "Spider V30 identity stopped."),
        IdentityResult::Disconnected => (Fact::Disconnected, "The Spider V30 disconnected."),
        IdentityResult::LateReply => (
            Fact::LateReply,
            "The identity reply belonged to an earlier exchange.",
        ),
        IdentityResult::Transport(_) => (Fact::TransportFailed, "The MIDI exchange failed."),
    };
    diagnostics::spider_identity(fact, report.release.is_ok());
    record.show(summary);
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
        Outcome::Stopped(summary.into())
    } else {
        Outcome::Failed(summary.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_log::{SessionLog, Severity};

    #[test]
    fn spider_v30_identity_result_log_uses_typed_facts_and_omits_error_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = SessionLog::open(Some(dir.path().into()), Severity::Warn);
        let operation = Operation::with_log(&log, Endpoint::RigCheck);
        let scope = diagnostics::enter(operation, Phase::Catalogue, Some(SPIDER_V30_IDENTITY));
        let mut record = StepRecord::new(SPIDER_V30_IDENTITY);
        let outcome = describe_report(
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
