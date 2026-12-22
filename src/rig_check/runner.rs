//! The step runner: one explained, confirmed step at a time.
//!
//! * Every step shows its card and waits. The default answer is not to run.
//! * Nothing moves into a new step by itself.
//! * A step runs only when every step it needs has passed.
//! * Real mode refuses each device step whose owner approval is off.
//! * Stop ends the run; the usual rig guard (6.2) still asks. Evidence mode
//!   only releases the USB interface.
//! * The report sink is called after every step so a crash leaves evidence.

use super::approvals;
use super::catalogue::WINDOWS_START_NOTICE;
use super::catalogue::{
    self, Kind, MAC_START_NOTICE, PODXT_COMPATIBILITY, RIG_GUARD, RUN_ORDER, Risk, START_NOTICE,
    SaveNotice, Step, StepId, VARIAX_EVIDENCE,
};
use super::diagnostics::{self as diagnostic, Choice, Phase, Prompt, Status};
use super::port::RigPort;
use super::record::{Mode, Outcome, RIG_STATE_PENDING, RunRecord, SavePhase, StepRecord, utc_now};
use super::skip_recovery::{self, RecoveryOffer};
use super::steps::{self, RunData};
use crate::session_log::{Endpoint, Operation};
use std::time::Instant;

use super::resume::ResumeCleanup;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Run,
    Skip,
    Stop,
}

/// The default when the person has not chosen.
pub const DEFAULT_DECISION: Decision = Decision::Skip;

/// A step returns an error starting with this when the person declined
/// inside the step (for example the typed save confirmation). Nothing ran.
pub const SKIPPED: &str = "SKIPPED: ";
pub const STOPPED: &str = "STOPPED: ";
pub const NOT_APPLICABLE: &str = "NOT APPLICABLE: ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    TryAgain,
    Skip,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    NotSure,
}

impl Answer {
    pub fn label(self) -> &'static str {
        match self {
            Answer::Yes => "Yes",
            Answer::No => "No",
            Answer::NotSure => "Not sure",
        }
    }
}

/// A listening question: always an A/B against a sound just heard.
#[derive(Clone, Debug)]
pub struct Question {
    pub step: StepId,
    pub text: String,
    /// What the byte checks proved, shown next to the answer.
    pub verified_by_bytes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResultDecision {
    Continue,
    Stop,
    Different(String),
    Repeat,
}

/// An explicit recovery request suspends the current prompt.
pub enum PromptChoice<T> {
    Answer(T),
    RecoverSkipped(StepId),
}

pub const CONTROLS_NOTICE: &str = "Leave the guitar selector, the volume and tone knobs, and the PODxt footswitches and knobs alone until this finishes. Playing is fine.";

#[derive(Clone, Debug)]
pub struct Progress {
    pub action: String,
    pub count: Option<(usize, usize, &'static str)>,
    pub wait: Option<std::time::Duration>,
    pub guided: bool,
}

impl Progress {
    pub fn action(action: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            count: None,
            wait: None,
            guided: false,
        }
    }

    pub fn counted(
        action: impl Into<String>,
        done: usize,
        total: usize,
        units: &'static str,
    ) -> Self {
        Self {
            count: Some((done, total, units)),
            ..Self::action(action)
        }
    }

    pub fn watching(action: impl Into<String>) -> Self {
        Self {
            guided: true,
            ..Self::action(action)
        }
    }

    pub fn waiting(action: impl Into<String>, limit: std::time::Duration, guided: bool) -> Self {
        Self {
            wait: Some(limit),
            guided,
            ..Self::action(action)
        }
    }
}

/// The person at the rig, through the GUI, the terminal or a test script.
pub trait Operator {
    /// Begin the run's diagnostics unless the front end already closed.
    fn begin_run_log(&mut self) -> bool {
        true
    }

    /// Clear and report whether an interrupted prompt supplied the last
    /// answer's safe fallback. The front end records the interruption.
    fn take_prompt_interruption(&mut self) -> bool {
        false
    }

    /// The start notice. `false` (the default) quits before any step.
    fn accept_start(&mut self, notice: &str) -> bool;
    /// Show the step card and wait for Run, Skip or Stop.
    fn confirm(&mut self, step: &Step, mode: Mode, note: Option<String>) -> Decision;
    fn card_choice(
        &mut self,
        step: &Step,
        mode: Mode,
        note: Option<String>,
    ) -> PromptChoice<Decision> {
        PromptChoice::Answer(self.confirm(step, mode, note))
    }
    fn recovery_offers(&mut self, _offers: Vec<RecoveryOffer>) {}
    fn recovery_refused(&mut self, _id: StepId, _reason: &str) {}
    /// The second notice before a save. Returns the typed confirmation, or
    /// `None` to skip.
    fn confirm_save(&mut self, notice: &SaveNotice) -> Option<String>;
    /// Show large HEAR / SEE instructions for a guided action. Returns at once.
    fn instruct(&mut self, step: StepId, see: &str, hear: &str);
    /// A guided action was not seen in time.
    fn not_seen(&mut self, step: StepId, what: &str) -> Retry;
    fn variax_connected(&mut self) -> bool;
    /// Confirm the specific movement before opening the listener.
    fn prepare_action(&mut self, step: StepId, see: &str, hear: &str) -> Decision;
    /// Start watching. The returned check lets the person end this action.
    fn watch_action(
        &mut self,
        step: StepId,
        description: &str,
        clock: std::sync::Arc<super::guided::ActionClock>,
    ) -> Box<dyn Fn() -> bool>;
    /// A listening question with Yes / No / Not sure and an optional note.
    fn ask(&mut self, question: &Question) -> (Answer, String);
    /// The latest action, with optional completed work or time limit.
    fn progress(&mut self, progress: Progress);
    /// Publish any outcome. If the step ran, wait for the person to read it.
    fn finished(&mut self, record: &StepRecord) -> ResultDecision;
    fn result_choice(&mut self, record: &StepRecord) -> PromptChoice<ResultDecision> {
        PromptChoice::Answer(self.finished(record))
    }
    /// The person asked to stop the running step.
    fn stop_requested(&self) -> bool;
    /// Display a reused result without pausing or offering Repeat.
    fn reused(&mut self, _record: &StepRecord) {}
    /// Present a continuation that stopped before any reused result took effect.
    fn blocked_resume(
        &mut self,
        _blocked: &super::resume::BlockedResume,
        _cleanup_error: Option<&str>,
    ) {
    }
}

/// Called after every step with the whole run so far.
pub trait ReportSink {
    fn update(&mut self, run: &RunRecord) -> Result<(), String>;

    fn report_digest(&self) -> Option<String> {
        None
    }
}

/// Discards updates (tests that do not check the file).
pub struct NoReport;

impl ReportSink for NoReport {
    fn update(&mut self, _: &RunRecord) -> Result<(), String> {
        Ok(())
    }
}

type SaveCheckpoint<'a> = dyn FnMut(&StepRecord) -> Result<(), String> + 'a;

pub struct Ctx<'a> {
    pub mode: Mode,
    pub port: &'a mut dyn RigPort,
    pub op: &'a mut dyn Operator,
    pub data: &'a mut RunData,
    pub rec: &'a mut StepRecord,
    pub(super) save_checkpoint: Option<&'a mut SaveCheckpoint<'a>>,
}

impl Ctx<'_> {
    pub fn step(&self) -> StepId {
        self.rec.id
    }

    pub(super) fn record_possible_save_send(&mut self) -> Result<(), String> {
        let checkpoint = self
            .save_checkpoint
            .as_mut()
            .ok_or("The save checkpoint is unavailable.")?;
        self.rec.save_phase = Some(SavePhase::SendPossible);
        let result = checkpoint(self.rec);
        if result.is_err() {
            // This invocation cannot send an upload when persistence fails.
            // Any in-flight checkpoint still left on disk remains conservative.
            self.rec.save_phase = Some(SavePhase::PreSend);
        }
        result
    }

    pub fn stopping(&self) -> bool {
        self.op.stop_requested()
    }
}

pub struct Runner<'a> {
    pub port: &'a mut dyn RigPort,
    pub op: &'a mut dyn Operator,
    pub sink: &'a mut dyn ReportSink,
    pub data: RunData,
    pub run: RunRecord,
    /// Where to keep the crash-restore state (#261), if anywhere.
    pub state_file: Option<std::path::PathBuf>,
    pub(super) legacy_report_dir: Option<std::path::PathBuf>,
    persistence_failed: bool,
    diagnostic: Option<Operation>,
}

fn checkpoint_state<'p>(
    path: Option<&'p std::path::Path>,
    run: &RunRecord,
    data: &RunData,
) -> Option<(&'p std::path::Path, super::recover::RigState)> {
    path.map(|path| {
        let report = path.with_extension("txt");
        let report = report
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        (path, super::recover::RigState::from_run(run, data, &report))
    })
}

fn persist_checkpoint(
    sink: &mut dyn ReportSink,
    run: &RunRecord,
    state: Option<(&std::path::Path, super::recover::RigState)>,
) -> Result<(), String> {
    sink.update(run)?;
    if let Some((path, mut state)) = state {
        state.report_sha256 = sink.report_digest();
        super::recover::write_state(path, &state)?;
    }
    Ok(())
}

fn persist_save_checkpoint(
    sink: &mut dyn ReportSink,
    run: &RunRecord,
    state: Option<(&std::path::Path, super::recover::RigState)>,
) -> Result<(), String> {
    if run.mode == Mode::Real && state.is_none() {
        return Err("The real run has no companion checkpoint.".into());
    }
    let path = state.as_ref().map(|(path, _)| *path);
    persist_checkpoint(sink, run, state)?;
    if path.is_some() && sink.report_digest().is_none() {
        return Err("The checkpoint is missing the report digest.".into());
    }
    // Make both atomic replacements durable before allowing transport I/O.
    #[cfg(unix)]
    if let Some(path) = path {
        std::fs::File::open(path.parent().unwrap_or(std::path::Path::new(".")))
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

impl<'a> Runner<'a> {
    pub fn new(
        port: &'a mut dyn RigPort,
        op: &'a mut dyn Operator,
        sink: &'a mut dyn ReportSink,
        data: RunData,
    ) -> Self {
        let mode = port.mode();
        Self {
            port,
            op,
            sink,
            data,
            run: RunRecord::new(mode, utc_now()),
            state_file: None,
            legacy_report_dir: None,
            persistence_failed: false,
            diagnostic: crate::session_log::current()
                .map(|log| Operation::with_log(log, Endpoint::RigCheck)),
        }
    }

    #[cfg(test)]
    pub(super) fn with_log(mut self, log: &crate::session_log::SessionLog) -> Self {
        self.diagnostic = Some(Operation::with_log(log, Endpoint::RigCheck));
        self
    }

    fn write_report(&mut self) -> bool {
        let state = checkpoint_state(self.state_file.as_deref(), &self.run, &self.data);
        let result = persist_checkpoint(self.sink, &self.run, state);
        if let Err(error) = result {
            self.persistence_failed |= self.state_file.is_some();
            self.op.progress(Progress::action(format!(
                "Could not save the Rig Check checkpoint: {error}"
            )));
            return false;
        }
        true
    }

    /// Run the catalogue. Returns the record of the whole run.
    pub fn run(self) -> (RunRecord, RunData) {
        self.run_from(None)
    }

    pub(super) fn run_from(
        mut self,
        mut plan: Option<super::resume::Plan>,
    ) -> (RunRecord, RunData) {
        let _run = if self.op.begin_run_log() {
            self.diagnostic
                .clone()
                .map(|op| diagnostic::enter(op, Phase::Run, None))
        } else {
            None
        };
        diagnostic::run_started(self.run.mode);
        let _checkpoint_lock = match self
            .state_file
            .as_deref()
            .map(super::recover::lock_checkpoint)
            .transpose()
        {
            Ok(lock) => lock,
            Err(error) => {
                diagnostic::complete(Status::Failed);
                self.run.rig_state = error;
                self.run.finished = true;
                return (self.run, self.data);
            }
        };
        if let Some(plan) = &mut plan {
            plan.seed(&mut self.run);
        }
        self.write_report();
        let start_notice = if cfg!(target_os = "windows") && self.run.mode == Mode::Real {
            WINDOWS_START_NOTICE
        } else if cfg!(target_os = "macos")
            && self.run.mode == Mode::Real
            && !self.port.direct_usb()
        {
            MAC_START_NOTICE
        } else {
            START_NOTICE
        };
        let accepted = self.op.accept_start(start_notice);
        diagnostic::yes_no(self.op, Prompt::Start, accepted);
        if !accepted {
            diagnostic::complete(Status::Skipped);
            self.run.rig_state =
                "The start notice was not accepted. Nothing ran and no device was touched.".into();
            self.run.finished = true;
            self.write_report();
            return (self.run, self.data);
        }
        self.run.start_notice_accepted = true;
        self.write_report();
        if let Some(plan) = &mut plan {
            let resume_scope = diagnostic::stage(Phase::Resume, None);
            let result = if self.persistence_failed || self.state_file.is_none() {
                Err("The continuation checkpoint could not be saved.".into())
            } else {
                plan.lock_source().and_then(|lock| {
                    if let Some(output_dir) =
                        self.state_file.as_deref().and_then(std::path::Path::parent)
                    {
                        super::recover::before_continuation(
                            self.op,
                            self.run.mode,
                            plan,
                            output_dir,
                            self.legacy_report_dir.as_deref(),
                        )?;
                    }
                    self.run.resume_cleanup = Some(ResumeCleanup::Pending);
                    self.write_report();
                    if self.persistence_failed {
                        return Err("Could not save the checkpoint before revalidation.".into());
                    }
                    plan.revalidate(self.port, self.op, &mut self.run, &mut self.data)?;
                    Ok(lock)
                })
            };
            let result = result.and_then(|_source_lock| {
                self.write_report();
                if self.persistence_failed {
                    return Err("The verified continuation checkpoint could not be saved.".into());
                }
                plan.reserve_successor(self.state_file.as_deref().expect("checkpoint path"))?;
                plan.commit_reuse(&mut self.run);
                self.run.resume_cleanup = None;
                self.write_report();
                if self.persistence_failed {
                    return Err("Could not record the validated continuation. Verify the rig by hand before choosing Start new.".into());
                }
                Ok(())
            });
            diagnostic::complete(if result.is_ok() {
                Status::Passed
            } else {
                Status::Failed
            });
            if let Err(error) = result {
                self.run.continuation.push(error.clone());
                self.run.rig_state = error;
                self.run.resume_cleanup = Some(ResumeCleanup::Pending);
                self.release_without_midi("Continuation ended during read-only revalidation.");
                drop(resume_scope);
                diagnostic::complete(Status::Failed);
                self.run.finished = true;
                self.write_report();
                return (self.run, self.data);
            }
        }
        if plan.is_none()
            && !self.persistence_failed
            && self.run.mode == Mode::Real
            && crate::offline_device_notice().is_none()
            && let Some(dir) = self.state_file.as_deref().and_then(std::path::Path::parent)
            && let Err(error) = super::recover::before_new_run(
                self.port,
                self.op,
                dir,
                self.legacy_report_dir.as_deref(),
            )
        {
            diagnostic::complete(Status::Failed);
            self.run.rig_state = error;
            self.run.finished = true;
            self.write_report();
            return (self.run, self.data);
        }
        let mut stopped = false;
        for &id in RUN_ORDER.iter().filter(|id| **id != RIG_GUARD) {
            if stopped || self.persistence_failed || self.port.direct_usb_release_failed() {
                break;
            }
            if let Some(plan) = &plan
                && plan.skips(id)
            {
                let _reused = diagnostic::stage(Phase::Catalogue, Some(id));
                diagnostic::complete(Status::Reused);
                self.op.reused(self.run.step(id));
                continue;
            }
            if id == VARIAX_EVIDENCE && self.variax_evidence_applicable() {
                stopped = self.run_variax_evidence();
                continue;
            }
            stopped = self.step(id);
            if stopped {
                self.write_report();
            }
        }
        if self.unverified_podxt_relay()
            || self.data.store_state_unknown
            || self.port.direct_usb_release_failed()
            || self.persistence_failed
        {
            let reason = if self.data.store_state_unknown {
                "The store outcome is unknown. USB release only."
            } else if self.persistence_failed {
                "The checkpoint could not be saved. USB release only."
            } else if self.port.direct_usb_release_failed() {
                "USB cleanup failed. No further device messages were sent."
            } else {
                "Evidence mode ends with USB release only."
            };
            self.release_without_midi(reason);
        } else {
            // The usual guard is offered last, also after Stop.
            self.step(RIG_GUARD);
            if self.port.direct_usb() && self.run.step(RIG_GUARD).started.is_none() {
                let _cleanup = diagnostic::stage(Phase::Cleanup, Some(RIG_GUARD));
                let result = super::port::checked_direct_release(self.port);
                diagnostic::complete(if result.is_ok() {
                    Status::Passed
                } else {
                    Status::Failed
                });
                self.note_direct_usb_release(result);
            }
        }
        let final_status = if self.run.stopped_at.is_some() {
            Status::Stopped
        } else if self.persistence_failed
            || self.data.store_state_unknown
            || self.run.count("failed") > 0
            || self.port.direct_usb_release_failed()
        {
            Status::Failed
        } else {
            Status::Finished
        };
        diagnostic::complete(final_status);
        self.summarize_rig_state();
        self.run.finished = true;
        self.write_report();
        (self.run, self.data)
    }

    fn summarize_rig_state(&mut self) {
        let guard = self.run.step(RIG_GUARD);
        let previous = self
            .run
            .rig_state
            .trim_start_matches(RIG_STATE_PENDING)
            .trim();
        if guard.started.is_some() {
            if previous.is_empty() {
                self.run.rig_state = "The final rig check did not confirm the starting state. Confirm the rig by hand.".into();
            }
            return;
        }

        let steps = RUN_ORDER
            .iter()
            .filter(|&&id| {
                id != RIG_GUARD
                    && catalogue::step(id).is_some_and(|step| {
                        matches!(step.kind, Kind::Device | Kind::Guided | Kind::Audio)
                    })
                    && (self.run.step(id).started.is_some()
                        || self
                            .run
                            .prior_attempts
                            .iter()
                            .any(|attempt| attempt.id == id && attempt.started.is_some()))
            })
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let mut summary =
            if steps.is_empty() && !self.data.touched_podxt && !self.data.touched_variax {
                "no device step ran; the devices were not touched.".into()
            } else {
                let mut summary = "The final rig check (6.2) was skipped.".to_string();
                if !steps.is_empty() {
                    summary.push_str(&format!(" Device steps that ran: {}.", steps.join(", ")));
                }
                summary.push_str(" Confirm the rig by hand.");
                summary
            };
        if !previous.is_empty() {
            summary.push(' ');
            summary.push_str(previous);
        }
        self.run.rig_state = summary;
    }

    fn note_direct_usb_release(&mut self, result: Result<Vec<String>, String>) {
        let text = match result {
            Ok(lines) => lines.join(" "),
            Err(error) => {
                let text = format!("USB cleanup failed: {error}");
                self.op.progress(Progress::action(text.clone()));
                text
            }
        };
        if !text.is_empty() {
            if !self.run.rig_state.is_empty() {
                self.run.rig_state.push(' ');
            }
            self.run.rig_state.push_str(&text);
        }
    }

    fn unverified_podxt_relay(&self) -> bool {
        use line6_devices::family::podxt::{IDENTITY_FAMILY, PODXT_LIVE_MEMBER};
        self.run.step(StepId(2, 1)).outcome.passed()
            && self.data.podxt_identity.as_ref().is_some_and(|identity| {
                identity.is_line6()
                    && identity.family == IDENTITY_FAMILY
                    && identity.member == PODXT_LIVE_MEMBER
                    && self.data.podxt_verified == Some(false)
            })
    }

    fn variax_evidence_applicable(&self) -> bool {
        self.unverified_podxt_relay()
            || (self.data.podxt_verified == Some(true)
                && self.run.step(StepId(3, 1)).outcome.passed()
                && super::variax_evidence::applicable(self.data.variax_identity.as_ref()))
    }

    fn run_variax_evidence(&mut self) -> bool {
        let notice = if self.unverified_podxt_relay() {
            super::variax_evidence::RELAY_NOTICE
        } else {
            super::variax_evidence::NOTICE
        };
        self.step_with_notice(VARIAX_EVIDENCE, Some(notice))
    }

    fn release_without_midi(&mut self, reason: &str) {
        let _cleanup = diagnostic::stage(Phase::Cleanup, Some(RIG_GUARD));
        let result = if self.port.direct_usb() {
            super::port::checked_direct_release(self.port)
        } else if self.port.variax_claimed() {
            super::port::checked_variax_release(self.port)
        } else {
            Ok(vec!["The guitar interface was already released.".into()])
        };
        if matches!(self.run.resume_cleanup, Some(ResumeCleanup::Pending)) {
            self.run.resume_cleanup = Some(match &result {
                Ok(_) => ResumeCleanup::Released,
                Err(error) => ResumeCleanup::Failed(error.clone()),
            });
        }
        self.note_direct_usb_release(result);
        self.finish(RIG_GUARD, Outcome::NotAvailable(reason.into()), None, None);
    }

    /// Run or skip one step. Returns `true` when the person stopped the run.
    fn step(&mut self, id: StepId) -> bool {
        self.step_with_notice(id, None)
    }

    fn step_with_notice(&mut self, id: StepId, notice: Option<&str>) -> bool {
        self.data.read_only |= RUN_ORDER
            .iter()
            .copied()
            .take_while(|earlier| *earlier != id)
            .any(|earlier| matches!(self.run.step(earlier).outcome, Outcome::Failed(_)));
        let mut scope = diagnostic::stage(Phase::Catalogue, Some(id));
        if let Some(notice) = notice {
            let accepted = self.op.accept_start(notice);
            diagnostic::yes_no(self.op, Prompt::Evidence, accepted);
            if !accepted {
                self.finish(id, Outcome::SkippedByPerson, None, None);
                return false;
            }
        }
        let step = catalogue::step(id).expect("run order uses catalogue IDs");
        if let Some(outcome) = self.precheck(step) {
            if id == RIG_GUARD
                && self.run.mode == Mode::Real
                && let Some(notice) = crate::offline_device_notice()
            {
                self.run.rig_state = notice.into();
            }
            self.finish(id, outcome, None, None);
            return false;
        }
        let mut attempt_number = super::resume::next_attempt(&self.run, id);
        let mut blocked_after_recovery: Option<Outcome> = None;
        loop {
            let note = if let Some(outcome) = &blocked_after_recovery {
                Some(outcome.reason().unwrap_or(outcome.label()).into())
            } else if matches!(id, StepId(4, 4) | StepId(5, 3)) {
                self.data
                    .exercise_program()
                    .and_then(|program| super::variax_live::trim_note(&program).ok())
            } else {
                None
            };
            self.publish_recovery_offers(id);
            let choice = self.op.card_choice(step, self.run.mode, note);
            self.op.recovery_offers(Vec::new());
            let choice = match choice {
                PromptChoice::Answer(choice) => choice,
                PromptChoice::RecoverSkipped(target) => {
                    if self.recover_skip(target, id) {
                        if id == RIG_GUARD && self.persistence_failed {
                            self.release_without_midi(
                                "The checkpoint could not be saved. USB release only.",
                            );
                        }
                        return true;
                    }
                    // Still return to this card even if its prerequisite changed
                    // while it was suspended. Only Run can advance to admission.
                    blocked_after_recovery = self.precheck(step);
                    continue;
                }
            };
            let interrupted = self.op.take_prompt_interruption();
            if !interrupted {
                diagnostic::decision(Prompt::Stage, choice);
            }
            match choice {
                Decision::Skip => {
                    self.run.step_mut(id).skipped_on_card = !interrupted;
                    self.finish(id, Outcome::SkippedByPerson, None, None);
                    return false;
                }
                Decision::Stop => {
                    diagnostic::cancel();
                    self.run.stopped_at = Some(id);
                    self.finish(
                        id,
                        Outcome::Stopped("You chose Stop before this step.".into()),
                        None,
                        None,
                    );
                    return id != RIG_GUARD;
                }
                Decision::Run => {
                    if let Some(outcome) = self.precheck(step) {
                        self.finish(id, outcome, None, None);
                        return false;
                    }
                    let started = utc_now();
                    let tracks_save = id == super::variax_save::OWN_BYTES_STEP;
                    self.run.current = Some(id);
                    if tracks_save {
                        let rec = self.run.step_mut(id);
                        rec.started = Some(started.clone());
                        rec.attempt = Some(attempt_number);
                        rec.save_phase = Some(SavePhase::PreSend);
                    }
                    self.write_report();
                    if self.persistence_failed {
                        self.run.current = None;
                        self.finish(id, Outcome::NotAvailable("No device action was attempted because the checkpoint could not be saved.".into()), None, None);
                        if id == RIG_GUARD {
                            self.release_without_midi(
                                "The checkpoint could not be saved. USB release only.",
                            );
                        }
                        return true;
                    }
                    let mut rec = std::mem::replace(self.run.step_mut(id), StepRecord::new(id));
                    rec.attempt = Some(attempt_number);
                    let (stopped_now, decision) = self.execute_attempt(step, rec, started);
                    self.data.read_only |= matches!(self.run.step(id).outcome, Outcome::Failed(_));
                    if !stopped_now
                        && !self.persistence_failed
                        && !self.port.direct_usb_release_failed()
                        && decision == ResultDecision::Repeat
                        && self.run.step(id).can_repeat()
                    {
                        let attempt = std::mem::replace(self.run.step_mut(id), StepRecord::new(id));
                        self.run.prior_attempts.push(attempt);
                        attempt_number += 1;
                        self.write_report();
                        drop(scope.take());
                        scope = diagnostic::stage(Phase::Catalogue, Some(id));
                        continue;
                    }
                    if !stopped_now && decision == ResultDecision::Stop {
                        diagnostic::cancel();
                    }
                    if (stopped_now || decision == ResultDecision::Stop) && id != RIG_GUARD {
                        self.run.stopped_at.get_or_insert(id);
                        return true;
                    }
                    return false;
                }
            }
        }
    }

    // The caller checkpoints before entering the step's procedure.
    fn execute_attempt(
        &mut self,
        step: &Step,
        mut rec: StepRecord,
        started: String,
    ) -> (bool, ResultDecision) {
        let id = step.id;
        let tracks_save = id == super::variax_save::OWN_BYTES_STEP;
        diagnostic::admit();
        let clock = Instant::now();
        let result = {
            // Step 5.1 never changes the starting snapshots. Capture their
            // state before lending RunData to the step.
            let state = tracks_save
                .then(|| checkpoint_state(self.state_file.as_deref(), &self.run, &self.data))
                .flatten();
            let mode = self.run.mode;
            let mut save_checkpoint = |rec: &StepRecord| {
                *self.run.step_mut(id) = rec.clone();
                let result = persist_save_checkpoint(self.sink, &self.run, state.clone());
                self.persistence_failed |= result.is_err();
                result.map_err(|error| {
                    format!("Could not persist the Variax save send boundary: {error}")
                })
            };
            let mut ctx = Ctx {
                mode,
                port: &mut *self.port,
                op: &mut *self.op,
                data: &mut self.data,
                rec: &mut rec,
                save_checkpoint: if tracks_save {
                    Some(&mut save_checkpoint)
                } else {
                    None
                },
            };
            ctx.op.progress(Progress::action(step.title));
            let result = steps::execute(&mut ctx);
            if id == RIG_GUARD && ctx.port.direct_usb() {
                super::port::finish_direct_usb(ctx.port, ctx.rec, result)
            } else {
                result
            }
        };
        let stopped_now = self.op.stop_requested()
            || result
                .as_ref()
                .is_err_and(|reason| reason.starts_with(STOPPED));
        if stopped_now {
            diagnostic::cancel();
        }
        let outcome = match result {
            Ok(()) => Outcome::Passed,
            Err(reason) if reason.starts_with(NOT_APPLICABLE) => {
                Outcome::SkippedNotApplicable(reason.trim_start_matches(NOT_APPLICABLE).into())
            }
            Err(reason) if reason.starts_with(SKIPPED) => {
                rec.show(reason.trim_start_matches(SKIPPED));
                Outcome::SkippedByPerson
            }
            Err(error) if stopped_now => Outcome::Stopped(error.trim_start_matches(STOPPED).into()),
            Err(error) => Outcome::Failed(error),
        };
        if id == RIG_GUARD {
            self.run.rig_state = rec
                .evidence
                .iter()
                .filter_map(|line| line.strip_prefix("Rig: "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
                .join(" ");
        } else if tracks_save && self.port.direct_usb_release_failed() {
            // Persist the known cleanup failure with the step result,
            // including if the app closes before the final guard.
            self.run.rig_state = "USB cleanup failed during the Variax save preflight.".into();
        }
        self.run.current = None;
        super::hints::attach(&mut rec, &outcome);
        *self.run.step_mut(id) = rec;
        self.run.computer = self.data.computer.clone();
        self.run.devices = self.data.devices.clone();
        self.run.rig_description = self.data.rig_description();
        let decision = self.finish(
            id,
            outcome,
            Some(started),
            Some(clock.elapsed().as_millis()),
        );
        (stopped_now, decision)
    }

    fn model_data_available(&self) -> bool {
        if let Some(rig) = self.port.simulation() {
            return !rig.borrow().faults.missing_model_data;
        }
        self.data.engine_folder.as_ref().map_or_else(
            || crate::host::ModelLibrary::built_in().is_ok(),
            |dir| dir.join("models.tsv").is_file(),
        )
    }

    /// Why a step cannot be offered, without asking.
    fn precheck(&self, step: &Step) -> Option<Outcome> {
        if self.run.mode == Mode::Real
            && step.needs_device_approval()
            && let Some(notice) = crate::offline_device_notice()
        {
            return Some(Outcome::NotAvailable(notice.into()));
        }
        if let Some(reason) = step.not_in_this_version {
            return Some(Outcome::NotAvailable(reason.into()));
        }
        if self.run.pre_write_recovery
            && (step.automated_live()
                || step.risk == Risk::Save
                || matches!(step.id, StepId(3, 4 | 5)))
        {
            return Some(Outcome::NotAuthorized(
                "Live edit checks and stores are unavailable in the stopped-guard recovery.".into(),
            ));
        }
        if step.risk == Risk::Save {
            let own_bytes = self.run.step(super::variax_save::OWN_BYTES_STEP);
            if own_bytes.reused && own_bytes.save_phase == Some(SavePhase::PreSend) {
                return Some(Outcome::SkippedNeeds(
                    "read-only continuation after step 5.1 ended before uploading a program".into(),
                ));
            }
        }
        if step.id == PODXT_COMPATIBILITY {
            if self.data.no_podxt {
                return Some(Outcome::SkippedNotApplicable("No PODxt Live found".into()));
            }
            if self.data.podxt_verified == Some(true) {
                return Some(Outcome::verified_firmware_skip("PODxt Live", "3.01"));
            }
        }
        if step.needs_device_approval() {
            if self.data.no_podxt {
                return Some(Outcome::SkippedNotApplicable("No PODxt Live found".into()));
            }
            if self.unverified_podxt_relay() && step.id != VARIAX_EVIDENCE {
                return Some(Outcome::SkippedNotApplicable(
                    "Not applicable: PODxt Live firmware is not the tested version".into(),
                ));
            }
            if catalogue::is_variax_step(step.id) {
                if self.data.no_variax {
                    return Some(Outcome::SkippedNotApplicable(
                        "Not applicable: no Variax connected".into(),
                    ));
                }
                if step.id != VARIAX_EVIDENCE
                    && self.data.variax_verified == Some(false)
                    && let Some(identity) = &self.data.variax_identity
                {
                    return Some(Outcome::SkippedNotApplicable(format!(
                        "Not applicable: Variax firmware {} isn't the tested version",
                        identity.version_text()
                    )));
                }
            }
        }
        if matches!(step.id, StepId(0, 3) | StepId(4, 3..=5) | StepId(5, 3))
            && !self.model_data_available()
        {
            return Some(Outcome::SkippedNotApplicable(
                super::variax_live::MODEL_DATA_NEEDED.into(),
            ));
        }
        if matches!(step.id, StepId(5, 1 | 3 | 4))
            && let Some(preset) = self.data.start_preset
            && let Err(reason) = super::variax_save::slot(preset)
        {
            return Some(Outcome::SkippedNotApplicable(
                reason.trim_start_matches(NOT_APPLICABLE).into(),
            ));
        }
        if step.id == StepId(5, 3)
            && matches!(
                self.run.step(StepId(4, 4)).outcome,
                Outcome::SkippedNotApplicable(_)
            )
        {
            return Some(Outcome::SkippedNotApplicable(
                "The temporary output trim change was unavailable in 4.4.".into(),
            ));
        }
        let earlier = || {
            RUN_ORDER
                .iter()
                .copied()
                .take_while(|&id| id != step.id)
                .filter(|&id| {
                    let record = self.run.step(id);
                    record.recovered_skip
                        || !matches!(
                            record.outcome,
                            Outcome::SkippedVerifiedFirmware(_) | Outcome::SkippedNotApplicable(_)
                        )
                })
        };
        if !step.allowed_after_failure()
            && let Some(id) =
                earlier().find(|&id| matches!(self.run.step(id).outcome, Outcome::Failed(_)))
        {
            return Some(Outcome::SkippedNeeds(format!(
                "read-only from here: step {id} failed"
            )));
        }
        if !step.allowed_after_failure() && self.data.read_only {
            return Some(Outcome::SkippedNeeds(
                "The run is read-only after an earlier safety failure.".into(),
            ));
        }
        if step.risk == Risk::Save
            && let Some(id) = earlier().find(|&id| !self.run.step(id).outcome.passed())
        {
            return Some(Outcome::SkippedNeeds(format!(
                "read-only from here: step {id} did not pass"
            )));
        }
        let missing: Vec<String> = step
            .needs
            .iter()
            .filter(|need| !self.run.step(**need).outcome.passed())
            .map(|need| format!("{need} ({})", self.run.step(*need).outcome.label()))
            .collect();
        if !missing.is_empty() {
            return Some(Outcome::SkippedNeeds(format!(
                "Needs {}, which did not pass.",
                missing.join(", ")
            )));
        }
        if step.id == VARIAX_EVIDENCE {
            if self.data.podxt_verified == Some(true) && self.data.variax_verified == Some(true) {
                return Some(Outcome::verified_firmware_skip("Variax", "3.10"));
            }
            if !self.variax_evidence_applicable() {
                return Some(Outcome::NotAvailable(
                    "Available for unverified Variax 300/600 firmware or an unverified PODxt Live relay.".into(),
                ));
            }
        } else if catalogue::is_variax_step(step.id) && self.data.podxt_verified != Some(true) {
            return Some(Outcome::UnverifiedDevice(
                super::variax_evidence::RELAY_REASON.into(),
            ));
        }
        if self.run.mode == Mode::Real
            && let Err(reason) = approvals::real_device_check(step.id)
        {
            return Some(Outcome::NotAuthorized(reason));
        }
        if step.verified_devices_only
            && step.kind != Kind::Computer
            && let Some(reason) = self.data.unverified_reason(step.id)
        {
            return Some(Outcome::UnverifiedDevice(reason));
        }
        None
    }

    fn finish(
        &mut self,
        id: StepId,
        outcome: Outcome,
        started: Option<String>,
        duration: Option<u128>,
    ) -> ResultDecision {
        diagnostic::complete(Status::from(&outcome));
        let rec = self.run.step_mut(id);
        rec.outcome = outcome;
        if started.is_some() {
            rec.started = started;
            rec.duration_ms = duration;
        }
        let rec = rec.clone();
        let written = self.write_report();
        self.persistence_failed |= !written && rec.recovered_skip;
        let result = self.result_decision(&rec);
        match result {
            ResultDecision::Different(value) => {
                let rec = self.run.step_mut(id);
                if rec.outcome.passed()
                    && let Some(look) = &mut rec.look
                {
                    look.different = Some(value);
                    rec.outcome = Outcome::Failed(
                        "The device display differed from the expected result.".into(),
                    );
                    let rec = rec.clone();
                    let written = self.write_report();
                    self.persistence_failed |= !written && rec.recovered_skip;
                    diagnostic::result_changed(Status::Failed);
                    return self.result_decision(&rec);
                }
                ResultDecision::Continue
            }
            decision => decision,
        }
    }

    fn result_decision(&mut self, rec: &StepRecord) -> ResultDecision {
        loop {
            if rec.started.is_some() && !rec.recovered_skip {
                self.publish_recovery_offers(rec.id);
            }
            let decision = self.op.result_choice(rec);
            self.op.recovery_offers(Vec::new());
            match decision {
                PromptChoice::Answer(decision) => {
                    if rec.started.is_some() {
                        diagnostic::operator_decision(
                            self.op,
                            Prompt::Result,
                            Choice::from(&decision),
                        );
                    }
                    return decision;
                }
                PromptChoice::RecoverSkipped(target) => {
                    if rec.recovered_skip {
                        return ResultDecision::Continue;
                    }
                    if self.recover_skip(target, rec.id) {
                        return ResultDecision::Stop;
                    }
                }
            }
        }
    }

    fn publish_recovery_offers(&mut self, current: StepId) {
        let offers = self
            .run
            .steps
            .iter()
            .filter(|rec| rec.outcome == Outcome::SkippedByPerson)
            .filter(|rec| skip_recovery::earlier_than(rec.id, current))
            .map(|rec| RecoveryOffer {
                id: rec.id,
                refusal: self.skip_recovery_refusal(rec.id, current).err(),
            })
            .collect();
        self.op.recovery_offers(offers);
    }

    fn skip_recovery_refusal(&self, id: StepId, current: StepId) -> Result<(), String> {
        if self.op.stop_requested() {
            return Err("The run is stopping.".into());
        }
        if self.persistence_failed || self.port.direct_usb_release_failed() {
            return Err("The run could not save its checkpoint or release the rig safely.".into());
        }
        let step = skip_recovery::eligible(&self.run, &self.data, id, current)?;
        if let Some(outcome) = self.precheck(step) {
            return Err(outcome.reason().unwrap_or(outcome.label()).into());
        }
        Ok(())
    }

    fn recover_skip(&mut self, id: StepId, current: StepId) -> bool {
        use crate::session_log::Disposition;
        let _scope = diagnostic::stage(Phase::SkipRecovery, Some(id));
        diagnostic::control(diagnostic::Control::RunSkippedCheck, Disposition::Accepted);
        let mut rec = StepRecord::new(id);
        rec.recovered_skip = true;
        rec.note("Recovery requested for an earlier card Skip.");
        if let Err(reason) = self.skip_recovery_refusal(id, current) {
            self.refuse_skip_recovery(rec, &reason);
            return self.persistence_failed;
        }

        // The ordinary report and companion checkpoint identify the in-flight
        // step before even the read-only preflight can touch the rig.
        self.run.current = Some(id);
        let state = checkpoint_state(self.state_file.as_deref(), &self.run, &self.data);
        if let Err(error) = persist_checkpoint(self.sink, &self.run, state) {
            self.persistence_failed = true;
            self.refuse_skip_recovery(rec, &format!("The checkpoint could not be saved: {error}"));
            return true;
        }
        self.op.progress(Progress::action(
            "Checking the current rig and prerequisites",
        ));
        if let Err(reason) = skip_recovery::verify(&mut Ctx {
            mode: self.run.mode,
            port: &mut *self.port,
            op: &mut *self.op,
            data: &mut self.data,
            rec: &mut rec,
            save_checkpoint: None,
        }) {
            // An interrupted or mismatched link must not authorize later writes.
            self.data.read_only = true;
            self.refuse_skip_recovery(rec, &reason);
            if self.op.stop_requested() {
                self.run.stopped_at = Some(id);
                return true;
            }
            return self.persistence_failed || self.port.direct_usb_release_failed();
        }
        let step = catalogue::step(id).expect("eligible catalogue step");
        rec.attempt = Some(super::resume::next_attempt(&self.run, id));
        rec.show("You skipped this check earlier. This attempt ran from history.");
        let original = std::mem::replace(self.run.step_mut(id), StepRecord::new(id));
        let first_refusal = self
            .run
            .prior_attempts
            .iter()
            .position(|rec| rec.id == id && rec.recovered_skip)
            .unwrap_or(self.run.prior_attempts.len());
        self.run.prior_attempts.insert(first_refusal, original);
        let (stopped, decision) = self.execute_attempt(step, rec, utc_now());
        let outcome = &self.run.step(id).outcome;
        self.data.read_only |= matches!(outcome, Outcome::Failed(_));
        diagnostic::control(
            diagnostic::Control::RunSkippedCheck,
            match outcome {
                Outcome::Passed => Disposition::Applied,
                Outcome::Stopped(_) => Disposition::Cancelled,
                _ => Disposition::Failed,
            },
        );
        if stopped || decision == ResultDecision::Stop {
            if !stopped {
                diagnostic::cancel();
            }
            self.run.stopped_at = Some(id);
            return true;
        }
        self.persistence_failed || self.port.direct_usb_release_failed()
    }

    fn refuse_skip_recovery(&mut self, mut rec: StepRecord, reason: &str) {
        use crate::session_log::Disposition;
        self.run.current = None;
        rec.outcome = Outcome::NotAvailable(reason.into());
        let id = rec.id;
        self.run.prior_attempts.push(rec);
        let written = self.write_report();
        self.persistence_failed |= !written;
        diagnostic::complete(Status::PolicyRefused);
        diagnostic::control(diagnostic::Control::RunSkippedCheck, Disposition::Blocked);
        self.op.recovery_refused(id, reason);
    }
}

#[cfg(test)]
mod skip_recovery_tests {
    use super::*;
    use crate::rig_check::{
        computer::linux,
        port::PracticePort,
        practice::{Faults, SimRig},
        testing::Script,
    };

    #[test]
    fn only_read_only_steps_can_repeat_after_failure() {
        for step in catalogue::STEPS
            .iter()
            .filter(|step| step.not_in_this_version.is_none())
        {
            let mut record = StepRecord::new(step.id);
            record.started = Some("synthetic".into());
            record.attempt = Some(1);
            record.duration_ms = Some(1);
            record.outcome = Outcome::Failed("synthetic failure".into());
            assert_eq!(
                record.can_repeat(),
                step.allowed_after_failure(),
                "{}",
                step.id
            );
        }
    }

    #[test]
    fn failure_never_offers_a_card_that_can_change_the_rig() {
        let rig = SimRig::shared(Faults::default());
        let mut port = PracticePort::new(rig.clone());
        let mut person = Script::run_all();
        let mut sink = NoReport;
        let mut runner = Runner::new(&mut port, &mut person, &mut sink, RunData::default());
        runner.run.step_mut(StepId(0, 1)).outcome = Outcome::Failed("synthetic failure".into());
        runner.data.read_only = true;
        for step in catalogue::STEPS
            .iter()
            .filter(|step| !step.allowed_after_failure())
        {
            assert!(!runner.step(step.id));
            assert!(
                matches!(
                    runner.run.step(step.id).outcome,
                    Outcome::SkippedNeeds(_) | Outcome::NotAvailable(_)
                ),
                "{}",
                step.id
            );
        }
        assert!(catalogue::step(RIG_GUARD).unwrap().allowed_after_failure());
        drop(runner);
        assert!(person.cards.is_empty());
        assert!(rig.borrow().wire_writes.is_empty());
    }

    #[test]
    fn recovery_recomputes_needs_but_preserves_earlier_blocked_visits() {
        let rig = SimRig::shared(Faults::default());
        let mut port = PracticePort::new(rig);
        let mut person = Script::run_all();
        let mut sink = NoReport;
        let mut runner = Runner::new(&mut port, &mut person, &mut sink, RunData::default());
        runner.data.usb = Some(linux::usb(&*runner.port.system(), ""));
        let identity = StepId(2, 1);
        let tone = StepId(2, 2);
        let library = StepId(2, 5);
        let store = StepId(5, 2);
        let current = StepId(8, 1);
        for &id in RUN_ORDER.iter().take_while(|&&id| id != current) {
            runner.run.step_mut(id).outcome = Outcome::Passed;
        }
        runner.run.step_mut(identity).outcome = Outcome::SkippedByPerson;
        runner.run.step_mut(identity).skipped_on_card = true;
        runner.run.step_mut(tone).outcome = Outcome::SkippedNeeds("Needs 2.1.".into());
        runner.run.step_mut(library).outcome = Outcome::SkippedNeeds("Needs 2.2.".into());

        let check = |runner: &Runner<'_>, id| runner.precheck(catalogue::step(id).unwrap());
        assert!(matches!(
            check(&runner, tone),
            Some(Outcome::SkippedNeeds(_))
        ));
        assert!(runner.skip_recovery_refusal(identity, current).is_ok());
        assert!(!runner.recover_skip(identity, current));

        assert!(runner.run.step(identity).outcome.passed());
        assert!(check(&runner, tone).is_none());
        assert!(matches!(
            check(&runner, library),
            Some(Outcome::SkippedNeeds(_))
        ));
        assert!(matches!(
            check(&runner, store),
            Some(Outcome::SkippedNeeds(_))
        ));
        assert_eq!(
            runner.run.step(tone).outcome,
            Outcome::SkippedNeeds("Needs 2.1.".into())
        );
        assert_eq!(
            runner.run.step(library).outcome,
            Outcome::SkippedNeeds("Needs 2.2.".into())
        );
        assert!(runner.run.step(current).started.is_none());
        assert_eq!(
            runner.run.prior_attempts[0].outcome,
            Outcome::SkippedByPerson
        );
    }

    #[test]
    fn never_started_tuner_can_run_once_only_with_intact_safety_history() {
        let rig = SimRig::shared(Faults::default());
        let mut port = PracticePort::new(rig.clone());
        let mut person = Script::run_all();
        let mut sink = NoReport;
        let mut runner = Runner::new(&mut port, &mut person, &mut sink, RunData::default());
        runner.data.usb = Some(linux::usb(&*runner.port.system(), ""));
        let tuner = StepId(4, 8);
        runner.run.step_mut(StepId(1, 1)).outcome = Outcome::Passed;
        assert!(!runner.step(StepId(2, 1)));
        assert!(!runner.step(StepId(2, 2)));
        runner.run.step_mut(StepId(2, 6)).outcome = Outcome::Passed;
        let selected = runner.run.step_mut(tuner);
        selected.outcome = Outcome::SkippedByPerson;
        selected.skipped_on_card = true;
        let later = StepId(8, 2);
        runner.run.step_mut(later).outcome = Outcome::Failed("Injected failure".into());
        assert!(
            runner
                .skip_recovery_refusal(tuner, RIG_GUARD)
                .unwrap_err()
                .contains("read-only")
        );
        runner.run.step_mut(later).outcome = Outcome::NotReached;
        assert!(!runner.recover_skip(tuner, RIG_GUARD));
        assert!(runner.run.step(tuner).outcome.passed());
        let rig = rig.borrow();
        let writes: Vec<_> = rig
            .wire_writes
            .iter()
            .map(|(_, _, msg)| msg.as_slice())
            .filter(|msg| msg.starts_with(&[0xb0, 69]))
            .collect();
        assert_eq!(writes, [&[0xb0, 69, 127][..], &[0xb0, 69, 0][..]]);
        assert!(runner.skip_recovery_refusal(tuner, RIG_GUARD).is_err());
    }

    #[test]
    fn recovery_refuses_started_attempts_automatic_skips_and_uncertain_store_history() {
        let rig = SimRig::shared(Faults::default());
        let mut port = PracticePort::new(rig.clone());
        let mut person = Script::run_all();
        let mut sink = NoReport;
        let mut runner = Runner::new(&mut port, &mut person, &mut sink, RunData::default());
        let current = RIG_GUARD;
        let target = StepId(0, 3);
        let live = StepId(4, 8);
        let guided = StepId(7, 2);
        let guard = |runner: &Runner<'_>, id| runner.skip_recovery_refusal(id, current);
        for id in [target, live, guided, StepId(5, 1)] {
            let selected = runner.run.step_mut(id);
            selected.outcome = Outcome::SkippedByPerson;
            selected.skipped_on_card = true;
        }
        runner.run.step_mut(guided).started = Some(utc_now());
        let mut prior = StepRecord::new(live);
        prior.started = Some(utc_now());
        prior.outcome = Outcome::Passed;
        runner.run.prior_attempts.push(prior);
        assert!(
            guard(&runner, guided)
                .unwrap_err()
                .contains("already started")
        );
        assert!(
            guard(&runner, live)
                .unwrap_err()
                .contains("already started")
        );
        assert!(
            guard(&runner, StepId(5, 1))
                .unwrap_err()
                .contains("writes a stored preset")
        );
        for outcome in [
            Outcome::verified_firmware_skip("PODxt Live", "3.01"),
            Outcome::SkippedNeeds("Needs 2.1".into()),
            Outcome::Stopped("Stopped".into()),
            Outcome::Failed("Read failed".into()),
        ] {
            runner.run.step_mut(target).outcome = outcome;
            assert!(guard(&runner, target).is_err());
        }
        runner.run.step_mut(target).outcome = Outcome::SkippedByPerson;
        assert!(guard(&runner, target).is_ok());
        let mut save = StepRecord::new(StepId(5, 1));
        save.save_phase = Some(SavePhase::SendPossible);
        save.outcome = Outcome::Stopped("Confirmation lost".into());
        runner.run.prior_attempts.push(save);
        assert!(
            guard(&runner, target)
                .unwrap_err()
                .contains("store outcome is unknown")
        );
        assert!(rig.borrow().wire_writes.is_empty());
    }
}
