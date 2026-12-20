//! Bounded facts from automatic connections and checked device operations.

use std::num::NonZeroU32;
use std::time::Duration;

use serde::Serialize;

use super::{Event, Operation, OperationId, SessionLog, Severity, millis};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionRoute {
    Unspecified,
    LinuxUsbInterrupt,
    LinuxVariaxViaPodxtUsb,
    LinuxPodxtRawMidi,
    LinuxSpiderV30RawMidi,
    LinuxSpiderVRawMidi,
    LinuxVariaxViaPodxtRawMidi,
    MacUsbInterrupt,
    MacVariaxViaPodxtUsb,
    MacPodxtInterrupt,
    MacVariaxViaPodxtInterrupt,
    WindowsWinMm,
    LinuxVariaxUsbInterface,
    MacVariaxUsbInterface,
    WindowsVariaxUsbInterface,
    PodHdVdi,
    HelixVdi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStage {
    Scan,
    Startup,
    Verification,
    Preflight,
    Sweep,
    PresetReturn,
    Follow,
    VariaxEditorSession,
    Presence,
    OpenEditor,
    Release,
    Publication,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionOutcome {
    Started,
    Observed,
    Verified,
    Busy,
    RetryScheduled,
    WaitingForVerification,
    Resumed,
    Recovered,
    Interrupted,
    Yielded,
    Unverified,
    Incomplete,
    Detached,
    CleanupFailed,
    Failed,
    Cancelled,
    Stale,
    FreshLibrary,
    SessionLibraryReused,
    Dismissed,
    Background,
    Unavailable,
    NoDevice,
}

impl ConnectionOutcome {
    const fn severity(self, stage: ConnectionStage) -> Severity {
        match self {
            Self::Verified
            | Self::Resumed
            | Self::Recovered
            | Self::FreshLibrary
            | Self::SessionLibraryReused
            | Self::RetryScheduled
            | Self::WaitingForVerification => Severity::Info,
            Self::Busy
            | Self::Unverified
            | Self::Incomplete
            | Self::Detached
            | Self::Interrupted => Severity::Warn,
            Self::CleanupFailed | Self::Failed => Severity::Error,
            Self::Started if !matches!(stage, ConnectionStage::Scan) => Severity::Info,
            Self::Yielded => Severity::Info,
            Self::Started
            | Self::Observed
            | Self::Cancelled
            | Self::Stale
            | Self::Dismissed
            | Self::Background
            | Self::Unavailable
            | Self::NoDevice => Severity::Debug,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionReason {
    Line6Admitted,
    Line6SupportedPendingRoute,
    Line6KnownUnsupported,
    Line6Ambiguous,
    Line6Unknown,
    IdentitySilent,
    IdentityIncomplete,
    IdentityIncompleteSecondReply,
    UnsupportedIdentity,
    RouteBusy,
    ObservedDetach,
    VerificationLost,
    CleanupFailed,
    NoStartingPresetMatch,
    MultipleStartingPresetMatches,
    ReturnUnverified,
    Program55Fallback,
    PresetSelectionFailed,
    WorkingBufferRestoreFailed,
    PostRefreshPlaybackFailed,
    StaleAttempt,
    UserCancelled,
    UserRetry,
    ApplicationQuit,
    TabClosed,
    GuitarDriverUnbound,
    GuitarDriverRetry,
    ConfirmedScan,
    PassiveNotice,
    TimedCheck,
    Rearmed,
    RawInputFallback,
    ForegroundYield,
    LeaseLost,
    NoOffer,
    SpawnRefused,
    QuitDeadline,
    ReleaseHung,
    SupersededByDownload,
    SupersededByVerification,
    TransferFailed,
    TransportFailed,
    PublishRefused,
    PublicationFailed,
    ListenerFailed,
    ListenerStopped,
}

/// A bounded cleanup result; it never contains adapter error text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupCause {
    ReleaseUnconfirmed,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Retry {
    attempt: NonZeroU32,
    delay_ms: u64,
}

/// An earlier checked library acquisition in the same log session.
#[derive(Clone)]
pub struct CompletedVariaxFetch {
    operation: OperationId,
    sink: Option<SessionLog>,
}

impl Operation {
    pub fn connection(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        outcome: ConnectionOutcome,
    ) {
        self.record_connection(route, stage, outcome, None, None, None);
    }

    pub fn connection_reason(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        outcome: ConnectionOutcome,
        reason: ConnectionReason,
    ) {
        self.record_connection(route, stage, outcome, Some(reason), None, None);
    }

    /// Record the release trigger and its separate, bounded cleanup cause.
    pub fn connection_cleanup_failed(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        trigger: ConnectionReason,
        cause: CleanupCause,
    ) {
        self.record(
            Severity::Error,
            Event::Connection {
                route,
                stage,
                outcome: ConnectionOutcome::CleanupFailed,
                reason: Some(trigger),
                cleanup_cause: Some(cause),
                recovers: None,
                retry: None,
                caused_by: None,
            },
        );
    }

    /// Identify an observed cause independently from the structural parent.
    pub fn connection_caused_by(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        outcome: ConnectionOutcome,
        reason: ConnectionReason,
        cause: &Operation,
    ) {
        let cause = self.related_operation(cause);
        self.record_connection(route, stage, outcome, Some(reason), None, cause);
    }

    /// A later operation recovered a specific interrupted attempt.
    /// Ignore references outside the current session.
    pub fn connection_recovered(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        interrupted: &Operation,
    ) {
        if let Some(cause) = self.related_operation(interrupted) {
            let public_error = interrupted
                .public_error
                .load(std::sync::atomic::Ordering::Acquire);
            let event = Event::Connection {
                route,
                stage,
                outcome: ConnectionOutcome::Recovered,
                reason: None,
                cleanup_cause: None,
                recovers: public_error.then_some(cause),
                retry: None,
                caused_by: (!public_error).then_some(cause),
            };
            if public_error {
                if let Some(sink) = &self.sink {
                    sink.record_linked_recovery(self.endpoint, Some(self.id), self.parent, event);
                }
            } else {
                self.record(Severity::Info, event);
            }
        }
    }

    pub fn connection_retry(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        reason: ConnectionReason,
        attempt: NonZeroU32,
        delay: Duration,
    ) {
        self.record_connection(
            route,
            stage,
            ConnectionOutcome::RetryScheduled,
            Some(reason),
            Some(Retry {
                attempt,
                delay_ms: millis(delay),
            }),
            None,
        );
    }

    /// Call only after accepting a full live read, checked return and release.
    pub fn complete_variax_fetch(&self, route: ConnectionRoute) -> CompletedVariaxFetch {
        self.connection(
            route,
            ConnectionStage::Sweep,
            ConnectionOutcome::FreshLibrary,
        );
        CompletedVariaxFetch {
            operation: self.id(),
            sink: self.sink.clone(),
        }
    }

    /// Call after verified reconnect accepts the complete in-memory library.
    pub fn variax_library_reused(&self, route: ConnectionRoute, source: &CompletedVariaxFetch) {
        if let Some((sink, earlier_sink)) = self.sink.as_ref().zip(source.sink.as_ref())
            && self.id() != source.operation
            && sink.same_session(earlier_sink)
        {
            self.record_connection(
                route,
                ConnectionStage::Sweep,
                ConnectionOutcome::SessionLibraryReused,
                None,
                None,
                Some(source.operation),
            );
        }
    }

    fn record_connection(
        &self,
        route: ConnectionRoute,
        stage: ConnectionStage,
        outcome: ConnectionOutcome,
        reason: Option<ConnectionReason>,
        retry: Option<Retry>,
        caused_by: Option<OperationId>,
    ) {
        self.record(
            outcome.severity(stage),
            Event::Connection {
                route,
                stage,
                outcome,
                reason,
                cleanup_cause: None,
                recovers: None,
                retry,
                caused_by,
            },
        );
    }
}
