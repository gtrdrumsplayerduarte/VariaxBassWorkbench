//! Presentation state for the device connection window. Discovery, transport
//! ownership, read authorization and library publication stay with the caller.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use crate::session_log::{ConnectionCardState, Endpoint, Operation};

mod bass_reads;
mod view;
pub use bass_reads::{BassAction, BassProgress, BassReads, bass_read_controls, bass_read_progress};
pub use view::{
    Action, HomeFamily, HomeRecovery, show, show_home, show_home_connections, show_observing_close,
    show_startup, show_supported,
};

#[cfg(test)]
mod tests;

const RECONNECT_PRESENTATION: Duration = Duration::from_millis(250);
const RECONNECT_GRACE: Duration = Duration::from_secs(15);

pub const COMPLETE_PAUSE: Duration = Duration::from_millis(1400);

/// Stable logical row ID and a strictly increasing generation for that row.
/// A linked device names the exact upstream attachment it depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub device: u64,
    pub generation: u64,
}

/// Identifies a single read, including retries on the same attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    attachment: Attachment,
    sequence: u64,
}

impl Read {
    pub fn attachment(self) -> Attachment {
        self.attachment
    }
}

pub struct Device {
    pub name: String,
    pub artwork: Option<&'static str>,
    pub offline_editor: Option<&'static str>,
    pub upstream: Option<Attachment>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Detection {
    #[default]
    Idle,
    Checking,
    Complete,
    Unavailable(String),
    Failed(String),
}

pub enum Verification {
    Checking,
    Verified,
    Unverified(String),
    UnverifiedWithRetry(String),
    StartingWithRetry,
    IdentityBusy,
    ReadOnly(String),
    UnverifiedFirmware(String),
    Unsupported,
}

#[derive(Debug, PartialEq, Eq)]
enum Status {
    Checking,
    Starting,
    Connected,
    Unverified(String),
    IdentityBusy,
    ReadOnly(String),
    UnverifiedFirmware(String),
    Unsupported,
    Waiting,
    Consent(&'static str),
    Skipped(&'static str),
    Reading {
        read: Read,
        done: usize,
        total: NonZeroUsize,
    },
    Complete(LibraryStatus),
    Failed(String),
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryStatus {
    Checked,
    Reused,
    Reconnected,
    EarlierAttachment,
}

/// Shared reconnect presentation for the window, Home cards, and editor footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconnectStatus {
    Disconnected,
    Reconnecting,
    Connected,
    NeedsAttention,
}

impl ReconnectStatus {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::Reconnecting => "Reconnecting…",
            Self::Connected => "Connected",
            Self::NeedsAttention => "Connection needs attention",
        }
    }
}

#[derive(Clone, Copy)]
struct Recovery {
    deadline: Instant,
    alerted: bool,
    connected_at: Option<Instant>,
    show_connected: bool,
}

impl Recovery {
    fn new() -> Self {
        Self {
            deadline: Instant::now() + RECONNECT_GRACE,
            alerted: false,
            connected_at: None,
            show_connected: false,
        }
    }
}

struct Row {
    attachment: Attachment,
    device: Device,
    status: Status,
    presence_uncertain: bool,
    wait_reason: Option<&'static str>,
    recovery: Option<Recovery>,
    offer_guitar_editor: bool,
    offer_identity_retry: bool,
    bass_reads: Option<BassReads>,
    shown: bool,
    status_trace: Operation,
    last_drawn_status: Cell<Option<ConnectionCardState>>,
}

impl Row {
    fn reconnect_status(&self) -> Option<ReconnectStatus> {
        let recovery = self.recovery?;
        Some(
            if self.recovery_error() || (recovery.alerted && self.waiting_for_recovery_identity()) {
                ReconnectStatus::NeedsAttention
            } else if self.status == Status::Disconnected {
                ReconnectStatus::Disconnected
            } else if self.recovery_succeeded() {
                ReconnectStatus::Connected
            } else {
                ReconnectStatus::Reconnecting
            },
        )
    }

    fn recovery_succeeded(&self) -> bool {
        !self.presence_uncertain
            && matches!(self.status, Status::Complete(library) if library != LibraryStatus::EarlierAttachment)
    }

    fn waiting_for_recovery_identity(&self) -> bool {
        self.presence_uncertain
            || matches!(
                self.status,
                Status::Disconnected | Status::Checking | Status::Starting
            )
    }

    fn recovery_error(&self) -> bool {
        matches!(
            self.status,
            Status::Complete(LibraryStatus::EarlierAttachment)
                | Status::Failed(_)
                | Status::Unverified(_)
                | Status::UnverifiedFirmware(_)
                | Status::IdentityBusy
        )
    }
}

/// The post-setup check and the Zadig steps for connections still lacking WinUSB.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriverSetup {
    pub summary: String,
    pub steps: Vec<String>,
    /// Whether Open Zadig can help: a listed connection lacks WinUSB.
    pub zadig: bool,
    /// What the restore guide can tell from the current bindings.
    pub restore: Vec<String>,
    pub message: Option<String>,
}

#[derive(Default)]
pub struct Connections {
    detection: Detection,
    rows: Vec<Row>,
    diagnostics: Vec<String>,
    windows_driver_status: Vec<String>,
    windows_driver_setup: Option<DriverSetup>,
    visible: bool,
    hidden: bool,
    background: bool,
    manual_close: bool,
    completed_read: bool,
    close_at: Option<Instant>,
    read_sequence: u64,
}

impl Connections {
    /// Open the startup presentation once, before the first detection result.
    pub fn begin_detection(&mut self) -> bool {
        if self.detection != Detection::Idle {
            return false;
        }
        self.detection(Detection::Checking);
        true
    }

    /// Report the startup check or a meaningful change in detection health.
    pub fn detection(&mut self, status: Detection) {
        if self.detection == status {
            return;
        }
        if self.detection == Detection::Idle
            || matches!(status, Detection::Unavailable(_) | Detection::Failed(_))
        {
            self.open();
        }
        self.detection = status;
        self.close_at = None;
    }

    /// Register an arrival before reporting identity or starting a read.
    pub fn arrived(&mut self, attachment: Attachment, device: Device) {
        let existing = self
            .rows
            .iter()
            .position(|row| row.attachment.device == attachment.device);
        if existing
            .is_some_and(|index| self.rows[index].attachment.generation >= attachment.generation)
            || device.upstream.is_some_and(|upstream| {
                !self
                    .rows
                    .iter()
                    .any(|row| row.attachment == upstream && row.status != Status::Disconnected)
            })
        {
            return;
        }
        if let Some(index) = existing
            && self.rows[index].status != Status::Disconnected
        {
            // Retire the old generation without reopening a dismissed
            // window for a disconnect the caller did not report.
            self.mark_disconnected(index);
        }
        let recovery = existing
            .and_then(|index| self.rows[index].recovery)
            .map(|_| Recovery::new());
        self.open();
        let row = Row {
            attachment,
            device,
            status: Status::Checking,
            presence_uncertain: false,
            wait_reason: None,
            recovery,
            offer_guitar_editor: false,
            offer_identity_retry: false,
            bass_reads: None,
            shown: true,
            status_trace: Operation::begin(Endpoint::Workbench),
            last_drawn_status: Cell::new(None),
        };
        if let Some(index) = existing {
            self.rows[index] = row;
        } else {
            self.rows.push(row);
        }
        self.close_at = None;
    }

    /// Remove a provisional row once verification identifies a returning session.
    pub fn retire(&mut self, attachment: Attachment) {
        self.rows.retain(|row| row.attachment != attachment);
    }

    /// Suspend presentation of verified actions while a current attachment's
    /// availability is uncertain. Keep its library result and generation.
    pub fn presence_uncertain(&mut self, attachment: Attachment) {
        if let Some(row) = self.row_mut(attachment) {
            row.presence_uncertain = true;
            self.close_at = None;
        }
    }

    pub fn reconnect_status(&self, attachment: Attachment) -> Option<ReconnectStatus> {
        self.rows
            .iter()
            .find(|row| row.attachment == attachment)?
            .reconnect_status()
    }

    pub fn guitar_reconnect_failed(&mut self, attachment: Attachment, reason: String) {
        if let Some(row) = self.row_mut(attachment) {
            row.status = Status::Failed(reason);
            row.wait_reason = None;
            self.open();
        }
    }

    pub fn same_guitar_reconnected(&mut self, attachment: Attachment) {
        if let Some(row) = self.row_mut(attachment) {
            row.presence_uncertain = false;
            row.status = Status::Complete(LibraryStatus::Reconnected);
            row.wait_reason = None;
            self.completed_read |= self.visible;
        }
    }

    pub fn verified(&mut self, attachment: Attachment, verification: Verification) {
        let Some(row) = self.row_mut(attachment) else {
            return;
        };
        if row.status == Status::Disconnected {
            return;
        }
        let was_uncertain = std::mem::take(&mut row.presence_uncertain);
        // Repeated verification preserves current progress. A linked
        // guitar's old failure does not describe a reverified connection.
        let stale_linked_failure = was_uncertain
            && row.device.upstream.is_some()
            && matches!(row.status, Status::Failed(_));
        if matches!(verification, Verification::Verified)
            && !stale_linked_failure
            && matches!(
                row.status,
                Status::Waiting
                    | Status::Consent(_)
                    | Status::Skipped(_)
                    | Status::Reading { .. }
                    | Status::Complete(_)
                    | Status::Failed(_)
            )
        {
            return;
        }
        row.wait_reason = None;
        row.offer_identity_retry = matches!(
            verification,
            Verification::UnverifiedWithRetry(_)
                | Verification::IdentityBusy
                | Verification::StartingWithRetry
        );
        row.status = match verification {
            Verification::Checking => Status::Checking,
            Verification::StartingWithRetry => Status::Starting,
            Verification::Verified => Status::Connected,
            Verification::Unverified(reason) | Verification::UnverifiedWithRetry(reason) => {
                Status::Unverified(reason)
            }
            Verification::IdentityBusy => Status::IdentityBusy,
            Verification::ReadOnly(label) => Status::ReadOnly(label),
            Verification::UnverifiedFirmware(reason) => Status::UnverifiedFirmware(reason),
            Verification::Unsupported => Status::Unsupported,
        };
    }

    pub fn waiting(&mut self, attachment: Attachment) {
        if let Some(row) = self.row_mut(attachment)
            && row.status == Status::Connected
        {
            row.status = Status::Waiting;
        }
    }

    pub fn waiting_for_editor(&mut self, attachment: Attachment) {
        self.waiting_for_resource(attachment, "the editor’s current operation");
    }

    pub fn waiting_for_resource(&mut self, attachment: Attachment, resource: &'static str) {
        if let Some(row) = self.row_mut(attachment)
            && matches!(
                row.status,
                Status::Connected | Status::Consent(_) | Status::Waiting
            )
        {
            row.status = Status::Waiting;
            row.wait_reason = Some(resource);
        }
    }

    pub fn consent(&mut self, attachment: Attachment, prompt: &'static str) {
        if let Some(row) = self.row_mut(attachment)
            && matches!(
                row.status,
                Status::Connected | Status::Waiting | Status::Consent(_)
            )
        {
            row.status = Status::Consent(prompt);
        }
    }

    pub fn skip(&mut self, attachment: Attachment, reason: &'static str) {
        if let Some(row) = self.row_mut(attachment)
            && matches!(
                row.status,
                Status::Connected | Status::Waiting | Status::Consent(_) | Status::Reading { .. }
            )
        {
            row.wait_reason = None;
            row.status = Status::Skipped(reason);
        }
    }

    pub fn fail_to_start(&mut self, attachment: Attachment, reason: String) {
        if let Some(row) = self.row_mut(attachment)
            && matches!(
                row.status,
                Status::Connected | Status::Waiting | Status::Consent(_)
            )
        {
            row.wait_reason = None;
            row.status = Status::Failed(reason);
            self.open();
        }
    }

    /// An editor can restore an exact, checked library without a new read.
    pub fn library_restored(&mut self, attachment: Attachment) {
        self.checked_library(attachment, LibraryStatus::Reused);
    }

    /// Preserve the session library after a verified return on a new attachment.
    pub fn library_retained(&mut self, attachment: Attachment) {
        self.checked_library(attachment, LibraryStatus::EarlierAttachment);
        if self
            .row_mut(attachment)
            .is_some_and(|row| row.status == Status::Complete(LibraryStatus::EarlierAttachment))
        {
            self.open();
        }
    }

    /// Show a checked fetch on the current attachment that finished in the editor.
    pub fn library_already_checked(&mut self, attachment: Attachment) {
        self.checked_library(attachment, LibraryStatus::Checked);
    }

    /// Update the card after an editor Refresh verifies the new attachment's library.
    pub fn retained_library_refreshed(&mut self, attachment: Attachment) {
        if let Some(row) = self.row_mut(attachment)
            && !row.presence_uncertain
            && row.status == Status::Complete(LibraryStatus::EarlierAttachment)
        {
            row.status = Status::Complete(LibraryStatus::Checked);
        }
    }

    fn checked_library(&mut self, attachment: Attachment, library: LibraryStatus) {
        let Some(row) = self.row_mut(attachment) else {
            return;
        };
        if !row.presence_uncertain
            && matches!(
                row.status,
                Status::Connected | Status::Waiting | Status::Consent(_)
            )
        {
            row.status = Status::Complete(library);
            row.wait_reason = None;
            self.completed_read |= self.visible;
        }
    }

    /// Keep a released attempt in the automatic queue without surfacing a failure.
    pub fn retrying(&mut self, read: Read, reason: &'static str) {
        if let Some(row) = self.reading_mut(read) {
            row.status = Status::Waiting;
            row.wait_reason = Some(reason);
        }
    }

    pub fn waiting_for_rig(&mut self, read: Read, resource: &'static str) {
        if let Some(row) = self.reading_mut(read) {
            row.wait_reason = Some(resource);
        }
    }

    /// Call only when an existing authorized reader starts. The total is the
    /// selected reader scope, including setup entries if those are being read.
    pub fn started(&mut self, attachment: Attachment, total: NonZeroUsize) -> Option<Read> {
        let row = self.row_mut(attachment)?;
        if row.presence_uncertain
            || !matches!(
                row.status,
                Status::Waiting | Status::Connected | Status::Consent(_)
            )
        {
            return None;
        }
        self.read_sequence += 1;
        let read = Read {
            attachment,
            sequence: self.read_sequence,
        };
        let row = self.row_mut(attachment)?;
        row.wait_reason = None;
        row.status = Status::Reading {
            read,
            done: 0,
            total,
        };
        Some(read)
    }

    /// Correlate subsequently painted status with the operation for this
    /// admitted read. A stale read cannot bind a newer card.
    pub fn observe_sync_status(&mut self, read: Read, trace: &Operation) {
        if let Some(row) = self.reading_mut(read) {
            row.status_trace = trace.clone();
        }
    }

    pub fn progress(&mut self, read: Read, completed: usize) {
        if let Some(row) = self.reading_mut(read)
            && let Status::Reading { done, total, .. } = &mut row.status
            && (*done..=total.get()).contains(&completed)
        {
            *done = completed;
            row.wait_reason = None;
        }
    }

    /// Snapshot the current read for the shared device-tab presentation.
    pub fn read_progress(&self, read: Read) -> Option<(usize, usize, bool)> {
        let row = self
            .rows
            .iter()
            .find(|row| row.attachment == read.attachment)?;
        match row.status {
            Status::Reading {
                read: active,
                done,
                total,
            } if active == read => Some((done, total.get(), row.wait_reason.is_some())),
            _ => None,
        }
    }

    pub fn read_failure(&self, attachment: Attachment) -> Option<&str> {
        match &self
            .rows
            .iter()
            .find(|row| row.attachment == attachment)?
            .status
        {
            Status::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// Success means the caller has accepted the full library result.
    /// A stall or cancellation can be reported as a failed read.
    pub fn finished(&mut self, read: Read, result: Result<(), String>) {
        let succeeded = result.is_ok();
        let Some(row) = self.reading_mut(read) else {
            return;
        };
        row.wait_reason = None;
        row.status = match result {
            Ok(()) => Status::Complete(LibraryStatus::Checked),
            Err(reason) => Status::Failed(reason),
        };
        self.completed_read |= self.visible && succeeded;
        if !succeeded {
            self.open();
        }
    }

    /// Queue a download on the same verified attachment when its editor
    /// needs to recover its library. The caller still checks admission.
    pub fn request_download(&mut self, attachment: Attachment) -> bool {
        let Some(row) = self.row_mut(attachment) else {
            return false;
        };
        if row.presence_uncertain
            || !matches!(
                row.status,
                Status::Connected
                    | Status::Waiting
                    | Status::Consent(_)
                    | Status::Skipped(_)
                    | Status::Complete(_)
                    | Status::Failed(_)
            )
        {
            return false;
        }
        row.status = Status::Waiting;
        row.wait_reason = None;
        self.open();
        self.close_at = None;
        true
    }

    /// A UI request has no read authority. The caller accepts it after
    /// validating the current attachment and existing consent, then queues it.
    pub fn accept_retry(&mut self, attachment: Attachment) -> bool {
        let Some(row) = self.row_mut(attachment) else {
            return false;
        };
        if !row.presence_uncertain && matches!(row.status, Status::Failed(_)) {
            row.wait_reason = None;
            row.status = Status::Waiting;
            true
        } else {
            false
        }
    }

    /// Show a checked session's loss and begin its shared reconnect presentation.
    pub fn disconnected(&mut self, attachment: Attachment) {
        let Some(index) = self
            .rows
            .iter()
            .position(|row| row.attachment == attachment && row.status != Status::Disconnected)
        else {
            return;
        };
        let row = &self.rows[index];
        let reconnecting = row.recovery.is_some() || row.recovery_succeeded();
        self.open();
        self.mark_disconnected(index);
        if reconnecting {
            let recovery = Recovery::new();
            for row in &mut self.rows {
                if row.attachment == attachment || row.device.upstream == Some(attachment) {
                    row.recovery = Some(recovery);
                    row.shown = true;
                }
            }
        }
    }

    fn mark_disconnected(&mut self, index: usize) {
        let row = &mut self.rows[index];
        let attachment = row.attachment;
        row.status = Status::Disconnected;
        for row in &mut self.rows {
            if row.device.upstream == Some(attachment) {
                row.status = Status::Disconnected;
            }
        }
        self.manual_close |= self.visible;
        self.close_at = None;
    }

    fn advance_recovery(&mut self, now: Instant) -> Option<Duration> {
        let mut wake_in = None;
        let mut alert = false;
        for row in &mut self.rows {
            let succeeded = row.recovery_succeeded();
            let actionable = row.recovery_error();
            let waiting_for_identity = row.waiting_for_recovery_identity();
            let Some(recovery) = &mut row.recovery else {
                continue;
            };
            if succeeded {
                let at = *recovery
                    .connected_at
                    .get_or_insert(now + RECONNECT_PRESENTATION);
                recovery.show_connected = now >= at;
                if !recovery.show_connected {
                    let remaining = at - now;
                    wake_in = Some(wake_in.map_or(remaining, |next: Duration| next.min(remaining)));
                }
                continue;
            }
            recovery.connected_at = None;
            recovery.show_connected = false;
            if recovery.alerted {
                continue;
            }
            if actionable || (waiting_for_identity && now >= recovery.deadline) {
                recovery.alerted = true;
                alert = true;
            } else if waiting_for_identity {
                let remaining = recovery.deadline - now;
                wake_in = Some(wake_in.map_or(remaining, |next: Duration| next.min(remaining)));
            }
        }
        if alert {
            self.open();
            for row in &mut self.rows {
                row.shown |= row.recovery.is_some_and(|recovery| recovery.alerted);
            }
        }

        let complete = self.detection == Detection::Complete
            && self.diagnostics.is_empty()
            && self
                .rows
                .iter()
                .filter(|row| row.shown || row.recovery.is_some())
                .all(|row| {
                    !row.offer_guitar_editor
                        && (row.recovery.map_or_else(
                            || row.recovery_succeeded() || row.status == Status::Unsupported,
                            |recovery| recovery.show_connected,
                        ))
                });
        if !complete {
            self.close_at = None;
            return wake_in;
        }

        let deadline = *self.close_at.get_or_insert(now + COMPLETE_PAUSE);
        if self.visible && now < deadline {
            return Some(deadline - now);
        }
        for row in &mut self.rows {
            row.recovery = None;
        }
        self.dismiss();
        None
    }

    /// Run after applying all queued events for the current frame. Reevaluate
    /// every time, including the frame in which the deadline expires.
    fn advance(&mut self, now: Instant) -> Option<Duration> {
        if self.rows.iter().any(|row| row.recovery.is_some()) {
            return self.advance_recovery(now);
        }
        if !self.visible
            || self.manual_close
            || self.detection != Detection::Complete
            || !self.completed_read
            || !self.shown_rows().all(|row| {
                !row.presence_uncertain
                    && !row.offer_guitar_editor
                    && matches!(row.status, Status::Complete(_) | Status::Unsupported)
            })
        {
            self.close_at = None;
            return None;
        }
        let deadline = *self.close_at.get_or_insert(now + COMPLETE_PAUSE);
        if now >= deadline {
            self.dismiss();
            None
        } else {
            Some(deadline - now)
        }
    }

    fn open(&mut self) {
        self.hidden = false;
        if !self.visible {
            self.visible = true;
            self.manual_close = false;
            self.completed_read = false;
            for row in &mut self.rows {
                row.shown = row.status != Status::Disconnected;
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn progress_visible(&self) -> bool {
        self.visible && !self.hidden
    }

    #[cfg(target_os = "windows")]
    pub fn set_windows_driver_status(&mut self, rows: Vec<String>) {
        self.windows_driver_status = rows;
    }

    /// The guided WinUSB setup shown under the driver status (#646).
    pub fn set_windows_driver_setup(&mut self, setup: Option<DriverSetup>) {
        self.windows_driver_setup = setup;
    }

    pub fn set_windows_driver_setup_message(&mut self, message: String) {
        if let Some(setup) = &mut self.windows_driver_setup {
            setup.message = Some(message);
        }
    }

    pub fn report_diagnostic(&mut self, message: String) {
        self.open();
        self.diagnostics.push(message);
        self.manual_close = true;
        self.close_at = None;
    }

    pub fn set_guitar_editor_offers(&mut self, offers: &[Attachment]) {
        for row in &mut self.rows {
            row.offer_guitar_editor = offers.contains(&row.attachment);
        }
    }

    /// Read controls for each connected Variax Bass; other rows show none.
    pub fn set_bass_reads(&mut self, mut reads: Vec<(Attachment, BassReads)>) {
        for row in &mut self.rows {
            row.bass_reads = reads
                .iter()
                .position(|(attachment, _)| *attachment == row.attachment)
                .map(|index| reads.swap_remove(index).1);
        }
    }

    /// The startup workspace can open once every current connection card
    /// has finished checking or downloading.
    pub fn startup_sync_pending(&self) -> bool {
        self.shown_rows().any(|row| match row.status {
            Status::Disconnected => false,
            Status::Checking
            | Status::Connected
            | Status::Consent(_)
            | Status::Waiting
            | Status::Reading { .. } => true,
            Status::Complete(_) => row.presence_uncertain,
            _ => row.presence_uncertain,
        })
    }

    pub fn is_complete(&self, attachment: Attachment) -> bool {
        self.rows.iter().any(|row| {
            row.attachment == attachment
                && !row.presence_uncertain
                && matches!(row.status, Status::Complete(_))
        })
    }

    /// Leave the startup screen when an editor opens. Keep pending work and
    /// diagnostics available through Show sync progress.
    pub fn continue_in_background(&mut self) {
        let needs_progress = self.detection != Detection::Complete
            || !self.diagnostics.is_empty()
            || self.shown_rows().any(|row| {
                row.presence_uncertain
                    || !matches!(
                        row.status,
                        Status::Complete(_) | Status::Skipped(_) | Status::Unsupported
                    )
            });
        if needs_progress {
            self.hidden = true;
        } else {
            self.dismiss();
        }
        self.background = true;
    }

    /// Startup connection handling continues after entering the workspace.
    pub fn startup_in_background(&self) -> bool {
        self.background
    }

    pub fn progress_hidden(&self) -> bool {
        self.visible && self.hidden
    }

    pub fn show_progress(&mut self) {
        self.hidden = false;
    }

    pub fn dismiss(&mut self) {
        self.visible = false;
        self.hidden = false;
        self.background = false;
        self.close_at = None;
        self.diagnostics.clear();
    }

    fn shown_rows(&self) -> impl Iterator<Item = &Row> + Clone {
        self.rows.iter().filter(|row| row.shown)
    }

    fn row_mut(&mut self, attachment: Attachment) -> Option<&mut Row> {
        self.rows
            .iter_mut()
            .find(|row| row.attachment == attachment)
    }

    fn reading_mut(&mut self, read: Read) -> Option<&mut Row> {
        self.row_mut(read.attachment).filter(
            |row| matches!(row.status, Status::Reading { read: active, .. } if active == read),
        )
    }
}
