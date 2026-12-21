//! Bounded Rig Check records. Report strings never enter this module.

use super::catalogue::{RIG_GUARD, StepId, is_variax_step};
use super::record::{Mode, Outcome};
use super::runner::{Answer, Decision, Operator, ResultDecision, Retry};
use crate::session_log::{Disposition, Endpoint, Operation, Severity};
use line6_devices::session::{
    Observation, Outcome as ExchangeOutcome, ReplyKind, RequestKind, Stage,
};
use serde::Serialize;
use std::cell::RefCell;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Run,
    Catalogue,
    Resume,
    Revalidation,
    SkipRecovery,
    Recovery,
    Cleanup,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Finished,
    Passed,
    Failed,
    Stopped,
    Skipped,
    Needs,
    NotApplicable,
    VerifiedFirmware,
    Reused,
    UnverifiedDevice,
    PolicyRefused,
    Unavailable,
    TimedOut,
    NotObserved,
    SlotStateUnknown,
}

impl From<&Outcome> for Status {
    fn from(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Passed => Self::Passed,
            Outcome::Failed(_) => Self::Failed,
            Outcome::Stopped(_) => Self::Stopped,
            Outcome::SkippedByPerson => Self::Skipped,
            Outcome::SkippedVerifiedFirmware(_) => Self::VerifiedFirmware,
            Outcome::SkippedNotApplicable(_) => Self::NotApplicable,
            Outcome::SkippedNeeds(_) => Self::Needs,
            Outcome::UnverifiedDevice(_) => Self::UnverifiedDevice,
            Outcome::NotAuthorized(_) => Self::PolicyRefused,
            Outcome::NotAvailable(_) | Outcome::NotReached => Self::Unavailable,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Choice {
    Accept,
    Decline,
    Run,
    Skip,
    Stop,
    Continue,
    Repeat,
    Different,
    Yes,
    No,
    NotSure,
    Back,
    Mismatch,
    Extend,
}

impl From<Decision> for Choice {
    fn from(decision: Decision) -> Self {
        match decision {
            Decision::Run => Self::Run,
            Decision::Skip => Self::Skip,
            Decision::Stop => Self::Stop,
        }
    }
}

impl From<Retry> for Choice {
    fn from(retry: Retry) -> Self {
        match retry {
            Retry::TryAgain => Self::Repeat,
            Retry::Skip => Self::Skip,
            Retry::Stop => Self::Stop,
        }
    }
}

impl From<Answer> for Choice {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Yes => Self::Yes,
            Answer::No => Self::No,
            Answer::NotSure => Self::NotSure,
        }
    }
}

impl From<&ResultDecision> for Choice {
    fn from(decision: &ResultDecision) -> Self {
        match decision {
            ResultDecision::Continue => Self::Continue,
            ResultDecision::Stop => Self::Stop,
            ResultDecision::Repeat => Self::Repeat,
            ResultDecision::Different(_) => Self::Different,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub(crate) enum Prompt {
    Start,
    Stage,
    Result,
    Evidence,
    Save,
    GuidedReady,
    GuidedAdvance,
    GuidedRetry,
    CableConnected,
    Listen,
    History,
    RecoverSkipped,
    Resume,
    Stop,
    ListeningNote,
    ReportCopy,
    BeforeRun,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PromptInterruption {
    #[cfg(feature = "gui")]
    WindowClosed,
    TerminalEof,
    TerminalInputError,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Route {
    DirectUsb,
    RawMidi,
    Simulated,
    RelayedUsb,
    Unavailable,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Procedure {
    Inventory,
    Claim,
    ReuseClaim,
    Variax,
    Podxt,
    Release,
    Follow,
    VdiDisconnect,
    VdiReconnect,
    SavePreflight,
    SaveReopen,
    SaveCommit,
    Restore,
    Sync,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PodxtCheck {
    LiveIdentity,
    SameIdentity,
    LibraryPlayingTone,
    ChannelAgainstLibrary,
    Backup,
    Store,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub(crate) enum Control {
    StartNew,
    Mode,
    OpenLastReport,
    ChooseReport,
    BrowseLegacyReports,
    PreviewReport,
    TechnicalDetails,
    ResumeReport,
    OpenSourceReport,
    StartFresh,
    ReviewResult,
    ReturnToCurrentStep,
    RunSkippedCheck,
    OpenSkippedCheck,
    ReportDifference,
    SaveReport,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SpiderIdentityResult {
    Normal,
    Updater,
    UnknownMode,
    IncompleteMode,
    WrongUsbId,
    WrongManufacturer,
    WrongFamily,
    WrongSubtype,
    Timeout,
    Stopped,
    Disconnected,
    LateReply,
    TransportFailed,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(crate) enum Event {
    Opened,
    SpiderIdentity {
        result: SpiderIdentityResult,
        released: bool,
    },
    RunStarted {
        mode: Mode,
    },
    Admitted,
    Completed {
        status: Status,
    },
    ResultChanged {
        status: Status,
    },
    Decision {
        prompt: Prompt,
        choice: Choice,
    },
    PromptInterrupted {
        prompt: Prompt,
        reason: PromptInterruption,
    },
    Control {
        control: Control,
        disposition: Disposition,
        #[serde(skip_serializing_if = "Option::is_none")]
        mode: Option<Mode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        visible: Option<bool>,
    },
    Boundary {
        procedure: Procedure,
        route: Route,
    },
    VariaxOutcome {
        procedure: Procedure,
        status: Status,
    },
    PodxtVerification {
        check: PodxtCheck,
        status: Status,
    },
    Cancelled,
}

#[derive(Clone)]
pub(super) struct Active {
    operation: Operation,
    phase: Phase,
    step: Option<StepId>,
}

impl Active {
    pub(super) fn local_operation() -> Option<Self> {
        crate::session_log::current().map(Self::local)
    }

    pub(super) fn local(log: &crate::session_log::SessionLog) -> Self {
        Self {
            operation: Operation::with_log(log, Endpoint::RigCheck),
            phase: Phase::Run,
            step: None,
        }
    }

    pub(super) fn child(&self) -> Self {
        Self {
            operation: self.operation.child(Endpoint::RigCheck),
            ..self.clone()
        }
    }

    pub(super) fn control(&self, control: Control, disposition: Disposition) {
        self.control_value(control, disposition, None, None, None);
    }

    pub(super) fn control_value(
        &self,
        control: Control,
        disposition: Disposition,
        mode: Option<Mode>,
        visible: Option<bool>,
        target: Option<StepId>,
    ) {
        let context = Self {
            step: target.or(self.step),
            ..self.clone()
        };
        let severity = match control {
            Control::RunSkippedCheck | Control::OpenSkippedCheck => Severity::Info,
            #[cfg(feature = "gui")]
            Control::Mode | Control::ResumeReport | Control::StartFresh => Severity::Info,
            #[cfg(feature = "gui")]
            Control::StartNew if mode.is_some() => Severity::Info,
            _ => Severity::Trace,
        };
        context.record(
            severity,
            Event::Control {
                control,
                disposition,
                mode,
                visible,
            },
        );
    }

    pub(super) fn notice_prompt(&self) -> Prompt {
        match self.phase {
            Phase::Resume | Phase::Recovery => Prompt::Resume,
            Phase::Catalogue => Prompt::Evidence,
            _ => Prompt::Start,
        }
    }

    pub(super) fn interrupted(&self, prompt: Prompt, reason: PromptInterruption) {
        self.record(Severity::Info, Event::PromptInterrupted { prompt, reason });
    }

    fn decision(&self, prompt: Prompt, choice: Choice) {
        let severity = if matches!(prompt, Prompt::History) {
            Severity::Trace
        } else {
            Severity::Info
        };
        self.record(severity, Event::Decision { prompt, choice });
    }

    fn record(&self, severity: Severity, event: Event) {
        self.operation.rig_check(
            severity,
            self.phase,
            self.step.map(|StepId(a, b)| [a, b]),
            event,
        );
    }
}

thread_local! {
    // The runner, its operator replies, and the synchronous device calls
    // run on one thread. Each nested scope restores its parent on exit.
    static ACTIVE: RefCell<Option<Active>> = const { RefCell::new(None) };
}

pub(super) struct Scope(Option<Active>);

impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with(|slot| slot.replace(self.0.take()));
    }
}

pub(super) fn enter(operation: Operation, phase: Phase, step: Option<StepId>) -> Scope {
    let active = Active {
        operation,
        phase,
        step,
    };
    active.record(Severity::Trace, Event::Opened);
    Scope(ACTIVE.with(|slot| slot.replace(Some(active))))
}

pub(super) fn stage(phase: Phase, step: Option<StepId>) -> Option<Scope> {
    active().map(|active| {
        let endpoint = if step.is_some_and(is_variax_step) {
            Endpoint::Variax
        } else {
            Endpoint::RigCheck
        };
        enter(active.operation.child(endpoint), phase, step)
    })
}

pub(super) fn active() -> Option<Active> {
    ACTIVE.with(|slot| slot.borrow().clone())
}

fn record(severity: Severity, event: Event) {
    if let Some(active) = active() {
        active.record(severity, event);
    }
}

pub(super) fn run_started(mode: Mode) {
    record(Severity::Info, Event::RunStarted { mode });
}

pub(super) fn admit() {
    record(Severity::Info, Event::Admitted);
}

pub(super) fn spider_identity(result: SpiderIdentityResult, released: bool) {
    let severity = if released && matches!(result, SpiderIdentityResult::Normal) {
        Severity::Info
    } else {
        Severity::Warn
    };
    record(severity, Event::SpiderIdentity { result, released });
}

pub(super) fn complete(status: Status) {
    record(
        status.severity().max(Severity::Info),
        Event::Completed { status },
    );
}

impl Status {
    fn severity(self) -> Severity {
        match self {
            Self::Finished | Self::Passed => Severity::Info,
            Self::Failed
            | Self::Stopped
            | Self::PolicyRefused
            | Self::UnverifiedDevice
            | Self::TimedOut
            | Self::SlotStateUnknown => Severity::Warn,
            _ => Severity::Debug,
        }
    }
}

pub(super) fn result_changed(status: Status) {
    record(status.severity(), Event::ResultChanged { status });
}

pub(super) fn control(control: Control, disposition: Disposition) {
    if let Some(active) = active() {
        active.control(control, disposition);
    }
}

pub(super) fn cancel() {
    record(Severity::Warn, Event::Cancelled);
}

pub(super) fn decision(prompt: Prompt, choice: impl Into<Choice>) {
    if let Some(active) = active() {
        active.decision(prompt, choice.into());
    }
}

pub(super) fn interrupted(prompt: Prompt, reason: PromptInterruption) {
    if let Some(active) = active() {
        active.interrupted(prompt, reason);
    }
}

pub(super) fn operator_decision(op: &mut dyn Operator, prompt: Prompt, choice: impl Into<Choice>) {
    if !op.take_prompt_interruption() {
        decision(prompt, choice);
    }
}

pub(super) fn yes_no(op: &mut dyn Operator, prompt: Prompt, accepted: bool) {
    operator_decision(
        op,
        prompt,
        if accepted {
            Choice::Accept
        } else {
            Choice::Decline
        },
    );
}

pub(super) fn result<T, E>(procedure: Procedure, result: &Result<T, E>) {
    let status = if result.is_ok() {
        Status::Passed
    } else {
        Status::Failed
    };
    fact(procedure, status);
}

pub(super) fn fact(procedure: Procedure, status: Status) {
    record(
        status.severity(),
        Event::VariaxOutcome { procedure, status },
    );
}

pub(super) fn podxt_verification(check: PodxtCheck, status: Status) {
    record(
        status.severity(),
        Event::PodxtVerification { check, status },
    );
}

pub(super) fn podxt<T>(procedure: Procedure, route: Route, run: impl FnOnce() -> T) -> T {
    observe_device(Endpoint::Podxt, procedure, route, run)
}

pub(super) fn device<T>(procedure: Procedure, route: Route, run: impl FnOnce() -> T) -> T {
    observe_device(Endpoint::Variax, procedure, route, run)
}

fn observe_device<T>(
    endpoint: Endpoint,
    procedure: Procedure,
    route: Route,
    run: impl FnOnce() -> T,
) -> T {
    let Some(active) = active() else {
        return run();
    };
    let endpoint = if matches!(procedure, Procedure::Inventory)
        || (endpoint == Endpoint::Variax
            && matches!(procedure, Procedure::Release)
            && active.step == Some(RIG_GUARD))
    {
        Endpoint::RigCheck
    } else {
        endpoint
    };
    let device = Active {
        operation: active.operation.child(endpoint),
        ..active
    };
    let severity = match procedure {
        Procedure::Inventory | Procedure::Claim | Procedure::Podxt | Procedure::Release => {
            Severity::Info
        }
        _ => Severity::Trace,
    };
    device.record(severity, Event::Boundary { procedure, route });
    if endpoint == Endpoint::Podxt && device.step == Some(StepId(2, 5)) {
        device
            .operation
            .observe_device_filtered(keep_library_observation, run)
    } else {
        device.operation.observe_device(run)
    }
}

fn keep_library_observation(observation: &Observation) -> bool {
    // A full sweep reads 299 slots. Keep each logical transaction and
    // anomalous packet without filling the file with its routine fragments.
    !(observation.request_kind == Some(RequestKind::PodxtStoredTone)
        && observation.stage == Stage::Poll
        && observation.outcome == ExchangeOutcome::Packet
        && matches!(observation.reply_kind, None | Some(ReplyKind::PodxtTone)))
}

#[cfg(feature = "gui")]
pub(super) fn ui(active: Option<&Active>, prompt: Prompt, choice: Choice) {
    if let Some(active) = active {
        active.decision(prompt, choice);
    }
}
