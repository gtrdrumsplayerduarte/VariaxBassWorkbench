//! Project current detector outcomes into the connection window.
use super::super::detection::{DetectedDevice, DeviceKey, DeviceSupport, diagnostics};
use super::events::{Disposition, ShellAction, ShellInput, endpoint};
use super::tabs::{
    Connection, PODXT_SYNC_RESOURCE, ReconnectProgress, SyncAdmission, SyncRetry, SyncUpdate,
};
use super::{Workbench, card_icon, egui, registry};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    time::Instant,
};
use variax_workbench::attachment_key::AttachmentKey;
use variax_workbench::firmware_notice::FirmwareNotice;
use variax_workbench::session_log::{
    ConnectionOutcome, ConnectionReason, ConnectionRoute, ConnectionStage, Operation,
    RouteResource, RouteUse,
};
use variax_workbench::ui::connections::{
    Action, Attachment, Connections, Device, Read, Verification,
};

use variax_workbench::editor_download::VARIAX_RETRY_DELAY;

type RowKey = (String, &'static str);

struct Row {
    attachment: Attachment,
    current: Option<DeviceKey>,
    model: Option<&'static str>,
    startup: bool,
    auto_variax: bool,
    sync: Sync,
    trace: Option<Operation>,
    attempts: u32,
    podxt_wait: Option<PodxtWait>,
    interrupted: Option<Operation>,
    cancel_requested: bool,
}

enum PodxtWait {
    Waiting(Instant),
    Admitted,
}

#[derive(Default)]
enum Sync {
    #[default]
    Pending,
    Consent,
    Approved,
    Running(Read),
    RetryAt(Instant),
    Settled,
    Skipped,
    CleanupFailed,
}

#[derive(Default)]
pub(in crate::editor) struct ConnectionInventory {
    rows: BTreeMap<RowKey, Row>,
    devices: BTreeMap<DeviceKey, DetectedDevice>,
    pending_auto_open: Vec<PendingAutoOpen>,
    next_device: u64,
}

struct PendingAutoOpen {
    attachment: Attachment,
    key: DeviceKey,
    due: Instant,
}

#[cfg(test)]
impl ConnectionInventory {
    pub(super) fn pending_auto_open_count_for_test(&self) -> usize {
        self.pending_auto_open.len()
    }

    pub(super) fn expire_auto_open_for_test(&mut self) {
        for pending in &mut self.pending_auto_open {
            pending.due = Instant::now();
        }
    }
}

impl Workbench {
    pub(super) fn editor_reconnect_status(
        &self,
        key: &DeviceKey,
    ) -> Option<variax_workbench::ui::connections::ReconnectStatus> {
        let row = self.connection_inventory.rows.get(&row_key(key))?;
        if row
            .current
            .as_ref()
            .is_some_and(|current| !current.same_session_route(key))
        {
            return None;
        }
        self.connections.reconnect_status(row.attachment)
    }

    pub(super) fn cancel_tab_connection_sync(&mut self, key: &DeviceKey, ctx: &egui::Context) {
        let Some(row) = self.connection_inventory.rows.get_mut(&row_key(key)) else {
            return;
        };
        if row.current.as_ref() != Some(key) {
            return;
        }
        match row.sync {
            Sync::Pending | Sync::Approved | Sync::RetryAt(_) => {
                self.connections.skip(row.attachment, "Download cancelled");
                row.finish_podxt_wait(ConnectionReason::UserCancelled);
                row.trace = None;
                row.sync = Sync::Skipped;
            }
            Sync::Running(_) if !row.cancel_requested => {
                if let Some(entry) = self.tabs.entries.iter_mut().find(|entry| {
                    entry
                        .device
                        .as_ref()
                        .is_some_and(|device| &device.device.key == key)
                }) {
                    row.cancel_requested = true;
                    entry.editor.cancel_connection_sync();
                }
            }
            _ => return,
        }
        self.shell_button(
            ShellAction::CancelEditorRead,
            key.family_id,
            Disposition::Cancelled,
        );
        ctx.request_repaint();
    }
    pub(super) fn reconcile_connection_inventory(&mut self, detected: &[DetectedDevice]) {
        let Some(service) = &self.detection else {
            return;
        };
        let mut devices: BTreeMap<_, _> = service
            .offline_inventory(registry::DEVICE_PROFILES)
            .map(|(key, name)| (key, (name.to_owned(), Some(Verification::Unsupported))))
            .collect();
        devices.extend(
            service
                .unsupported_inventory()
                .map(|(key, name)| (key, (name, Some(Verification::Unsupported)))),
        );
        devices.extend(detected.iter().map(|device| {
            (
                device.key.clone(),
                (device_name(device).to_owned(), verification(device)),
            )
        }));
        self.connection_inventory.devices = detected
            .iter()
            .map(|device| (device.key.clone(), device.clone()))
            .collect();
        self.connection_inventory.reconcile(
            &mut self.connections,
            devices,
            self.startup_connection,
        );
    }

    pub(super) fn mark_connection_inventory_uncertain(&mut self) {
        self.connection_inventory.devices.clear();
        for row in self.connection_inventory.rows.values() {
            if row.current.is_some() {
                self.connections.presence_uncertain(row.attachment);
            }
        }
    }

    pub(super) fn guitar_editor_offers(&self) -> impl Iterator<Item = (Attachment, &DeviceKey)> {
        self.connection_inventory.rows.values().filter_map(|row| {
            let key = row.current.as_ref()?;
            let device = self.connection_inventory.devices.get(key)?;
            (key.family_id == "variax"
                && self.tabs.is_dismissed(key)
                && editor_connection_verified(&device.support))
            .then_some((row.attachment, key))
        })
    }

    pub(super) fn open_connected_editor_action(&mut self, key: &DeviceKey, ctx: &egui::Context) {
        let disposition = if self.open_connected_editor(key).is_some() {
            Disposition::Applied
        } else {
            Disposition::Failed
        };
        self.shell_button(ShellAction::OpenConnectedEditor, key.family_id, disposition);
        ctx.request_repaint();
    }

    pub(super) fn open_connected_editor(&mut self, key: &DeviceKey) -> Option<super::TabId> {
        let device = self.connection_inventory.devices.get(key)?;
        if !editor_connection_verified(&device.support) {
            return None;
        }
        match self
            .tabs
            .open_device(device.clone(), registry::FAMILIES, &self.defaults)
        {
            Ok((id, needs_library)) => {
                if needs_library
                    && let Some(row) = self.connection_inventory.rows.get_mut(&row_key(key))
                    && row.current.as_ref() == Some(key)
                    && self.connections.request_download(row.attachment)
                {
                    row.startup = false;
                    row.sync = Sync::Pending;
                }
                Some(id)
            }
            Err(error) => {
                self.shell_error = Some(error);
                None
            }
        }
    }

    #[cfg(feature = "usb")]
    pub(super) fn defer_paired_variax_follow(&mut self) {
        let relay = self
            .detection
            .as_ref()
            .and_then(super::super::detection::DetectionService::paired_relay);
        let waiting = |key: &DeviceKey| {
            self.connection_inventory
                .rows
                .get(&row_key(key))
                .filter(|row| {
                    row.current.as_ref() == Some(key)
                        && matches!(
                            row.sync,
                            Sync::Pending | Sync::Approved | Sync::Running(_) | Sync::RetryAt(_)
                        )
                })
        };
        for entry in &mut self.tabs.entries {
            let reconnecting = entry.editor.reconnect_pending();
            if let Some(tab) = &mut entry.device {
                let key = &tab.device.key;
                tab.defer_variax_follow = key.podxt_upstream().is_some_and(|parent| {
                    (relay == Some(&parent.attachment) || linux_relay(&parent))
                        && (waiting(&parent).is_some_and(|row| row.startup)
                            || (!reconnecting && waiting(key).is_some_and(|row| row.auto_variax)))
                });
            }
        }
    }

    pub(super) fn poll_connection_sync(&mut self, ctx: &egui::Context) {
        let allow_start = !self.has_prompt() && !self.permit_close;
        // A linked guitar waits for its own PODxt, even if the guitar
        // verifies first. Independent routes can download concurrently.
        let pending_podxts: BTreeSet<_> =
            self.connection_inventory
                .rows
                .values()
                .filter_map(|row| {
                    let key = row
                        .current
                        .as_ref()
                        .filter(|key| key.family_id == "podxt")?;
                    let pending = match row.sync {
                        Sync::Running(_) | Sync::CleanupFailed => true,
                        Sync::Pending | Sync::Approved => {
                            self.verified_connection_tab(key).is_some()
                                || self.connection_inventory.devices.get(key).is_some_and(
                                    |device| {
                                        matches!(
                                            device.support,
                                            DeviceSupport::IdentityPending
                                                | DeviceSupport::PresenceUncertain
                                                | DeviceSupport::Refreshing(_)
                                        ) || device.podxt_identity_busy
                                    },
                                )
                        }
                        _ => false,
                    };
                    pending.then_some(key)
                })
                .chain(self.tabs.entries.iter().filter_map(|entry| {
                    let device = entry.device.as_ref()?;
                    (device.device.key.family_id == "podxt"
                        && device.connection == Connection::Present
                        && entry.editor.busy())
                    .then_some(&device.device.key)
                }))
                .cloned()
                .collect();
        let podxt_holders: BTreeMap<_, _> = self
            .connection_inventory
            .rows
            .values()
            .filter_map(|row| {
                let key = row.current.as_ref()?;
                if key.family_id == "podxt" && matches!(row.sync, Sync::Running(_)) {
                    Some((key.clone(), row.trace.clone()?))
                } else {
                    None
                }
            })
            .collect();
        let log = self.session_log_panel.log();
        let trace_root = self.inventory_refresh.startup(log).clone();
        let mut identity_misses = Vec::new();
        let mut completed = Vec::new();
        for row in self.connection_inventory.rows.values_mut() {
            let Some(key) = &row.current else {
                continue;
            };
            let Some(entry) = self.tabs.entries.iter_mut().find(|entry| {
                entry
                    .device
                    .as_ref()
                    .is_some_and(|device| &device.device.key == key)
            }) else {
                if let Sync::Running(read) = row.sync {
                    let is_podxt = key.family_id == "podxt";
                    self.connections
                        .finished(read, Err("The device tab was closed.".into()));
                    row.record_sync_reason(
                        ConnectionOutcome::Cancelled,
                        ConnectionReason::StaleAttempt,
                    );
                    row.finish_podxt_wait(ConnectionReason::StaleAttempt);
                    row.trace = None;
                    row.sync = if is_podxt {
                        Sync::CleanupFailed
                    } else {
                        Sync::Settled
                    };
                }
                continue;
            };
            let device = entry.device.as_ref().expect("matched device tab");
            let verified = device.connection == Connection::Present
                && editor_connection_verified(&device.device.support);
            if let Sync::Running(read) = row.sync {
                let update = if verified {
                    entry.editor.connection_sync_update()
                } else {
                    entry.editor.cancel_connection_sync();
                    // The retired worker must report checked cleanup before
                    // any dependent operation is considered.
                    entry.editor.connection_sync_update()
                };
                let Some(update) = update else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                    continue;
                };
                if verified && matches!(update, SyncUpdate::Finished(Ok(()))) {
                    entry.remember_connection_library();
                    completed.push((row.attachment, key.clone()));
                }
                if verified
                    && key.family_id == "variax"
                    && matches!(update, SyncUpdate::Retry(SyncRetry::IdentitySilent))
                    && let Some(trace) = row.trace.clone()
                {
                    identity_misses.push((key.clone(), trace));
                }
                row.apply_update(&mut self.connections, read, update, verified, ctx);
                continue;
            }
            if !verified {
                continue;
            }
            if key.family_id == "variax" && entry.editor.reconnect_pending() {
                let trace = row
                    .trace
                    .get_or_insert_with(|| trace_root.child(endpoint(key.family_id)))
                    .clone();
                if entry.reuses_library(&device.device) {
                    match entry.editor.poll_same_guitar_reconnect(ctx, &trace) {
                        ReconnectProgress::Waiting => continue,
                        ReconnectProgress::Complete => {
                            entry.remember_connection_library();
                            self.connections.same_guitar_reconnected(row.attachment);
                            completed.push((row.attachment, key.clone()));
                            row.trace = None;
                            row.sync = Sync::Settled;
                            continue;
                        }
                        ReconnectProgress::Failed(error) => {
                            entry.editor.fail_guitar_reconnect(&trace);
                            self.connections
                                .guitar_reconnect_failed(row.attachment, error);
                            row.trace = None;
                            row.sync = Sync::Settled;
                            continue;
                        }
                    }
                } else {
                    entry.editor.reject_guitar_reconnect(&trace);
                    self.connections.library_retained(row.attachment);
                    row.trace = None;
                    row.sync = Sync::Settled;
                    continue;
                }
            }
            if let Sync::RetryAt(due) = row.sync {
                let remaining = due.saturating_duration_since(Instant::now());
                if !remaining.is_zero() {
                    ctx.request_repaint_after(remaining);
                    continue;
                }
                row.sync = Sync::Pending;
            }
            let reuse = device.reuses_session_library() || entry.reuses_library(&device.device);
            if !matches!(row.sync, Sync::Pending | Sync::Approved) {
                if (key.family_id == "variax" || !reuse)
                    && entry.editor.has_session_library()
                    && matches!(
                        entry.editor.connection_sync_admission(true),
                        SyncAdmission::Complete
                    )
                {
                    entry.remember_connection_library();
                    if key.family_id == "variax" {
                        self.connections.retained_library_refreshed(row.attachment);
                    }
                }
                continue;
            }
            if reuse {
                if key.family_id != "variax" {
                    let endpoint = endpoint(key.family_id);
                    trace_root.child(endpoint).connection(
                        diagnostics::route(&key.attachment, endpoint),
                        ConnectionStage::Sweep,
                        ConnectionOutcome::SessionLibraryReused,
                    );
                }
                self.connections.library_restored(row.attachment);
                completed.push((row.attachment, key.clone()));
                row.finish_podxt_wait(ConnectionReason::NoOffer);
                row.trace = None;
                row.sync = Sync::Settled;
                continue;
            }
            if !allow_start {
                continue;
            }
            if let Some(parent) = key
                .podxt_upstream()
                .filter(|parent| pending_podxts.contains(parent))
            {
                if linux_relay(key) && row.podxt_wait.is_none() {
                    let trace = trace_root.child(endpoint(key.family_id));
                    let route = diagnostics::route(&key.attachment, endpoint(key.family_id));
                    let holder = podxt_holders.get(&parent);
                    trace.route_use(
                        route,
                        RouteResource::LibraryDownload,
                        RouteUse::Waiting {
                            reason: ConnectionReason::RouteBusy,
                        },
                        holder,
                    );
                    trace.connection_reason(
                        route,
                        ConnectionStage::Preflight,
                        ConnectionOutcome::Busy,
                        ConnectionReason::RouteBusy,
                    );
                    row.trace = Some(trace);
                    row.podxt_wait = Some(PodxtWait::Waiting(Instant::now()));
                }
                self.connections
                    .waiting_for_resource(row.attachment, PODXT_SYNC_RESOURCE);
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
                continue;
            }
            let admission = entry.editor.connection_sync_admission(
                row.startup || row.auto_variax || matches!(row.sync, Sync::Approved),
            );
            match admission {
                SyncAdmission::Complete => {
                    if key.family_id == "variax" {
                        self.connections.library_already_checked(row.attachment);
                    } else {
                        self.connections.library_restored(row.attachment);
                    }
                    entry.remember_connection_library();
                    completed.push((row.attachment, key.clone()));
                    row.finish_podxt_wait(ConnectionReason::NoOffer);
                    row.trace = None;
                    row.sync = Sync::Settled;
                }
                SyncAdmission::Busy => {
                    self.connections.waiting_for_editor(row.attachment);
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
                SyncAdmission::Consent(prompt) => {
                    self.connections.consent(row.attachment, prompt);
                    row.sync = Sync::Consent;
                }
                SyncAdmission::Blocked(reason) => {
                    self.connections
                        .fail_to_start(row.attachment, reason.into());
                    row.trace
                        .get_or_insert_with(|| trace_root.child(endpoint(key.family_id)));
                    row.record_sync_reason(
                        ConnectionOutcome::Failed,
                        ConnectionReason::PublishRefused,
                    );
                    row.finish_podxt_wait(ConnectionReason::PublishRefused);
                    row.trace = None;
                    row.sync = Sync::Settled;
                }
                SyncAdmission::Unavailable(reason) => {
                    self.connections.skip(row.attachment, reason);
                    row.finish_podxt_wait(ConnectionReason::NoOffer);
                    row.trace = None;
                    row.sync = Sync::Settled;
                }
                SyncAdmission::Ready(total) => {
                    if let Some(read) = self.connections.started(row.attachment, total) {
                        let trace = row
                            .trace
                            .take()
                            .unwrap_or_else(|| trace_root.child(endpoint(key.family_id)));
                        self.connections.observe_sync_status(read, &trace);
                        row.attempts = row.attempts.saturating_add(1);
                        row.trace = Some(trace.clone());
                        row.record_sync(ConnectionOutcome::Started);
                        match entry.editor.start_connection_sync(ctx, &trace) {
                            Ok(()) => {
                                row.cancel_requested = false;
                                row.admit_podxt_wait();
                                self.connections.waiting_for_rig(read, PODXT_SYNC_RESOURCE);
                                row.sync = Sync::Running(read);
                                ctx.request_repaint();
                            }
                            Err(error) => row.apply_update(
                                &mut self.connections,
                                read,
                                SyncUpdate::Finished(Err(error)),
                                verified,
                                ctx,
                            ),
                        }
                    }
                }
            }
        }
        for (attachment, key) in completed {
            if self.connections.is_complete(attachment) {
                self.connection_inventory
                    .pending_auto_open
                    .retain(|pending| pending.attachment != attachment);
                self.connection_inventory
                    .pending_auto_open
                    .push(PendingAutoOpen {
                        attachment,
                        key,
                        due: Instant::now() + variax_workbench::ui::connections::COMPLETE_PAUSE,
                    });
                ctx.request_repaint_after(variax_workbench::ui::connections::COMPLETE_PAUSE);
            }
        }
        for (key, trace) in identity_misses {
            if let Some(devices) = self.detection.as_mut().and_then(|service| {
                service.report_guitar_identity_miss(
                    &key,
                    registry::DEVICE_PROFILES,
                    Instant::now(),
                    line6_devices::family::variax::FollowIdentityMiss::Silent,
                    &trace,
                    ConnectionStage::Sweep,
                )
            }) {
                self.inventory_refresh.invalidate();
                self.reconcile_connection_inventory(&devices);
                self.detection_status = self
                    .tabs
                    .reconcile_devices(devices, registry::FAMILIES, &self.defaults)
                    .err();
            }
        }
        self.open_completed_connections(ctx);
    }

    fn open_completed_connections(&mut self, ctx: &egui::Context) {
        let mut pending = std::mem::take(&mut self.connection_inventory.pending_auto_open);
        pending.retain(|item| {
            let current = self
                .connection_inventory
                .rows
                .get(&row_key(&item.key))
                .is_some_and(|row| {
                    row.attachment == item.attachment && row.current.as_ref() == Some(&item.key)
                });
            let verified = self
                .connection_inventory
                .devices
                .get(&item.key)
                .is_some_and(|device| editor_connection_verified(&device.support));
            current
                && verified
                && self.verified_connection_tab(&item.key).is_some()
                && self.connections.is_complete(item.attachment)
                && !self.tabs.is_dismissed(&item.key)
        });
        let now = Instant::now();
        if self.startup_connection {
            // Keep the last completed card visible for the same pause as
            // the first, before automatically entering the workspace.
            let remaining = pending
                .iter()
                .map(|item| item.due.saturating_duration_since(now))
                .max()
                .unwrap_or_default();
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
            }
            if self.connections.startup_sync_pending() || !remaining.is_zero() {
                self.connection_inventory.pending_auto_open = pending;
                return;
            }
        }
        for item in pending {
            let remaining = item.due.saturating_duration_since(now);
            if !remaining.is_zero() || self.has_prompt() || self.permit_close {
                if !remaining.is_zero() {
                    ctx.request_repaint_after(remaining);
                }
                self.connection_inventory.pending_auto_open.push(item);
                continue;
            }
            let previous = self.tabs.active;
            let startup = self.startup_connection;
            if let Some(opened) = self.open_connected_editor(&item.key) {
                if !startup && previous.is_some() {
                    self.tabs.active = previous;
                } else {
                    self.tabs.active = Some(opened);
                }
                if startup {
                    self.startup_connection = false;
                    self.connections.continue_in_background();
                }
                self.shell_invocation(
                    ShellAction::OpenConnectedEditor,
                    ShellInput::Window,
                    item.key.family_id,
                )
                .record(Disposition::Applied);
                ctx.request_repaint();
            }
        }
    }

    fn verified_connection_tab(&self, key: &DeviceKey) -> Option<super::TabId> {
        self.tabs.entries.iter().find_map(|entry| {
            let device = entry.device.as_ref()?;
            (device.device.key == *key
                && device.connection == Connection::Present
                && editor_connection_verified(&device.device.support))
            .then_some(entry.id)
        })
    }

    pub(super) fn completed_connection_tab(&self, attachment: Attachment) -> Option<super::TabId> {
        if !self.connections.is_complete(attachment) {
            return None;
        }
        let row = self
            .connection_inventory
            .rows
            .values()
            .find(|row| row.attachment == attachment)?;
        self.verified_connection_tab(row.current.as_ref()?)
    }

    pub(super) fn connection_family(&self, attachment: Attachment) -> &'static str {
        self.connection_inventory
            .rows
            .iter()
            .find(|(_, row)| row.attachment == attachment)
            .map_or("", |(key, _)| key.1)
    }

    pub(super) fn connection_key(&self, attachment: Attachment) -> Option<DeviceKey> {
        self.connection_inventory
            .rows
            .values()
            .find(|row| row.attachment == attachment)
            .and_then(|row| row.current.clone())
    }

    pub(super) fn home_guitar_recovery(
        &self,
    ) -> Vec<variax_workbench::ui::connections::HomeRecovery> {
        self.connection_inventory
            .guitar_retry_routes()
            .filter_map(|relay| {
                let row = self.connection_inventory.rows.get(&row_key(&relay.key))?;
                (row.current.as_ref() == Some(&relay.key)).then(|| {
                    variax_workbench::ui::connections::HomeRecovery {
                        attachment: row.attachment,
                        status: relay.guitar_status.clone(),
                        enabled: relay.refresh_guitar,
                    }
                })
            })
            .collect()
    }

    pub(super) fn connection_route(&self, attachment: Attachment) -> ConnectionRoute {
        self.connection_inventory
            .rows
            .values()
            .find(|row| row.attachment == attachment)
            .and_then(|row| row.current.as_ref())
            .map_or(ConnectionRoute::Unspecified, |key| {
                diagnostics::route(&key.attachment, endpoint(key.family_id))
            })
    }

    pub(super) fn connection_sync_action(&mut self, action: Action, ctx: &egui::Context) {
        let (attachment, command) = match action {
            Action::AllowDownload(attachment) => (attachment, ShellAction::AllowDownload),
            Action::SkipDownload(attachment) => (attachment, ShellAction::SkipDownload),
            Action::Retry(attachment) => (attachment, ShellAction::RetryDownload),
            Action::RetryPodxtIdentity(attachment) => (attachment, ShellAction::RetryPodxtIdentity),
            _ => return,
        };
        let family = self.connection_family(attachment);
        let invocation = self.shell_invocation(command, ShellInput::Button, family);
        let Some(row) = self
            .connection_inventory
            .rows
            .values_mut()
            .find(|row| row.attachment == attachment && row.current.is_some())
        else {
            invocation.record(Disposition::Blocked);
            return;
        };
        let disposition = match action {
            Action::RetryPodxtIdentity(_) => {
                let trace = invocation.operation.clone();
                if row.current.as_ref().is_some_and(|key| {
                    self.detection
                        .as_mut()
                        .is_some_and(|service| service.queue_podxt_identity_retry(key, trace))
                }) {
                    self.next_detection = Instant::now();
                    Disposition::Queued
                } else {
                    Disposition::Blocked
                }
            }
            Action::AllowDownload(_) if matches!(row.sync, Sync::Consent) => {
                row.sync = Sync::Approved;
                Disposition::Queued
            }
            Action::SkipDownload(_) if matches!(row.sync, Sync::Consent) => {
                self.connections.skip(attachment, "Download skipped");
                row.finish_podxt_wait(ConnectionReason::UserCancelled);
                row.trace = None;
                row.interrupted = None;
                row.sync = Sync::Skipped;
                Disposition::Cancelled
            }
            Action::Retry(_)
                if !matches!(row.sync, Sync::CleanupFailed)
                    && self.connections.accept_retry(attachment) =>
            {
                if let Some(key) = row.current.as_ref().filter(|key| key.family_id == "variax")
                    && let Some(entry) = self.tabs.entries.iter_mut().find(|entry| {
                        entry
                            .device
                            .as_ref()
                            .is_some_and(|device| &device.device.key == key)
                    })
                {
                    entry.editor.permit_connection_retry();
                }
                if let (Some(failed), Some(key)) = (&row.interrupted, &row.current) {
                    invocation.operation.connection_caused_by(
                        diagnostics::route(&key.attachment, endpoint(key.family_id)),
                        ConnectionStage::Sweep,
                        ConnectionOutcome::RetryScheduled,
                        ConnectionReason::UserRetry,
                        failed,
                    );
                }
                row.sync = Sync::Pending;
                Disposition::Queued
            }
            _ => Disposition::Blocked,
        };
        invocation.record(disposition);
        ctx.request_repaint();
    }
}

impl Row {
    fn record_sync(&self, outcome: ConnectionOutcome) {
        if let Some(trace) = &self.trace
            && let Some(key) = &self.current
        {
            trace.connection(
                diagnostics::route(&key.attachment, endpoint(key.family_id)),
                ConnectionStage::Sweep,
                outcome,
            );
        }
    }

    fn record_sync_reason(&self, outcome: ConnectionOutcome, reason: ConnectionReason) {
        if let (Some(trace), Some(key)) = (&self.trace, &self.current) {
            trace.connection_reason(
                diagnostics::route(&key.attachment, endpoint(key.family_id)),
                ConnectionStage::Sweep,
                outcome,
                reason,
            );
        }
    }

    fn admit_podxt_wait(&mut self) {
        if let (Some(PodxtWait::Waiting(started)), Some(trace), Some(key)) =
            (&self.podxt_wait, &self.trace, &self.current)
        {
            trace.route_use(
                diagnostics::route(&key.attachment, endpoint(key.family_id)),
                RouteResource::LibraryDownload,
                RouteUse::acquired(started.elapsed()),
                None,
            );
            self.podxt_wait = Some(PodxtWait::Admitted);
        }
    }

    fn finish_podxt_wait(&mut self, reason: ConnectionReason) {
        if let (Some(wait), Some(trace), Some(key)) =
            (self.podxt_wait.take(), &self.trace, &self.current)
        {
            let transition = match wait {
                PodxtWait::Waiting(started) => RouteUse::not_acquired(reason, started.elapsed()),
                PodxtWait::Admitted => RouteUse::Released,
            };
            trace.route_use(
                diagnostics::route(&key.attachment, endpoint(key.family_id)),
                RouteResource::LibraryDownload,
                transition,
                None,
            );
        }
    }

    fn apply_update(
        &mut self,
        connections: &mut Connections,
        read: Read,
        update: SyncUpdate,
        verified: bool,
        ctx: &egui::Context,
    ) {
        if self.cancel_requested && matches!(update, SyncUpdate::Retry(_)) {
            self.record_sync_reason(
                ConnectionOutcome::Cancelled,
                ConnectionReason::UserCancelled,
            );
            self.finish_podxt_wait(ConnectionReason::UserCancelled);
            self.trace = None;
            connections.finished(read, Err("Read cancelled.".into()));
            self.sync = Sync::Settled;
            self.cancel_requested = false;
            return;
        }
        match update {
            SyncUpdate::WaitingForRig => connections.waiting_for_rig(read, PODXT_SYNC_RESOURCE),
            SyncUpdate::Reading(count) => connections.progress(read, count),
            SyncUpdate::Retry(reason) if self.startup || self.auto_variax => {
                let (outcome, reason_for_log) = match reason {
                    SyncRetry::IdentitySilent => (
                        ConnectionOutcome::Unverified,
                        ConnectionReason::IdentitySilent,
                    ),
                    SyncRetry::IdentityIncompleteReply => (
                        ConnectionOutcome::Incomplete,
                        ConnectionReason::IdentityIncomplete,
                    ),
                    SyncRetry::IdentityIncompleteSecondReply => (
                        ConnectionOutcome::Incomplete,
                        ConnectionReason::IdentityIncompleteSecondReply,
                    ),
                    SyncRetry::RouteBusy => (ConnectionOutcome::Busy, ConnectionReason::RouteBusy),
                    SyncRetry::VerificationInterrupted => (
                        ConnectionOutcome::Interrupted,
                        ConnectionReason::VerificationLost,
                    ),
                };
                if let (Some(trace), Some(key)) = (&self.trace, &self.current) {
                    let route = diagnostics::route(&key.attachment, endpoint(key.family_id));
                    trace.connection_reason(route, ConnectionStage::Sweep, outcome, reason_for_log);
                    trace.connection_retry(
                        route,
                        ConnectionStage::Sweep,
                        reason_for_log,
                        NonZeroU32::new(self.attempts.saturating_add(1)).expect("positive attempt"),
                        VARIAX_RETRY_DELAY,
                    );
                }
                // Retain the first failed attempt so a later successful retry
                // can attribute recovery to the operation that lost progress.
                if self.interrupted.is_none() {
                    self.interrupted = self.trace.clone();
                }
                self.finish_podxt_wait(reason_for_log);
                self.trace = None;
                connections.retrying(read, reason.reason());
                self.sync = Sync::RetryAt(Instant::now() + VARIAX_RETRY_DELAY);
                ctx.request_repaint_after(VARIAX_RETRY_DELAY);
            }
            SyncUpdate::Retry(reason) => {
                self.record_sync_reason(
                    ConnectionOutcome::Failed,
                    ConnectionReason::TransportFailed,
                );
                self.interrupted = self.trace.clone();
                self.finish_podxt_wait(ConnectionReason::TransportFailed);
                self.trace = None;
                connections.finished(read, Err(reason.reason().into()));
                self.sync = Sync::Settled;
            }
            SyncUpdate::CleanupFailed(error) => {
                self.record_sync_reason(
                    ConnectionOutcome::CleanupFailed,
                    ConnectionReason::TransportFailed,
                );
                self.finish_podxt_wait(ConnectionReason::TransportFailed);
                self.trace = None;
                connections.finished(read, Err(error));
                self.sync = Sync::CleanupFailed;
            }
            SyncUpdate::Finished(result) => {
                let reason = ConnectionReason::TransferFailed;
                if result.is_ok() {
                    if self
                        .current
                        .as_ref()
                        .is_some_and(|key| key.family_id != "variax")
                    {
                        self.record_sync(ConnectionOutcome::FreshLibrary);
                    }
                    if let (Some(interrupted), Some(trace), Some(key)) =
                        (self.interrupted.take(), &self.trace, &self.current)
                    {
                        trace.connection_recovered(
                            diagnostics::route(&key.attachment, endpoint(key.family_id)),
                            ConnectionStage::Sweep,
                            &interrupted,
                        );
                    }
                } else {
                    let (outcome, reason) = if verified {
                        (ConnectionOutcome::Failed, reason)
                    } else {
                        (
                            ConnectionOutcome::Interrupted,
                            ConnectionReason::VerificationLost,
                        )
                    };
                    self.record_sync_reason(outcome, reason);
                    if outcome == ConnectionOutcome::Failed {
                        self.interrupted = self.trace.clone();
                    }
                }
                self.finish_podxt_wait(reason);
                self.trace = None;
                connections.finished(read, result);
                self.sync = Sync::Settled;
            }
        }
    }
}

impl ConnectionInventory {
    pub(super) fn tab_read_failure<'a>(
        &self,
        connections: &'a Connections,
        key: &DeviceKey,
    ) -> Option<&'a str> {
        let row = self.rows.get(&row_key(key))?;
        (row.current.as_ref() == Some(key))
            .then(|| connections.read_failure(row.attachment))
            .flatten()
    }
    pub(super) fn tab_sync_phase(
        &self,
        connections: &Connections,
        key: &DeviceKey,
        labels: super::tabs::SyncLabels,
    ) -> Option<super::sync_presentation::Phase> {
        use super::sync_presentation::Phase;
        let row = self.rows.get(&row_key(key))?;
        if row.current.as_ref() != Some(key) {
            return None;
        }
        if row.cancel_requested && matches!(row.sync, Sync::Running(_)) {
            return Some(Phase::Cancelling);
        }
        let resource = if key.podxt_upstream().is_some() {
            "PODxt Live"
        } else {
            labels.resource
        };
        match row.sync {
            Sync::Pending | Sync::Approved | Sync::RetryAt(_) => Some(Phase::Waiting { resource }),
            Sync::Running(read) => match connections.read_progress(read) {
                Some((done, total, false)) => Some(Phase::Reading { done, total }),
                _ => Some(Phase::Waiting { resource }),
            },
            _ => None,
        }
    }
    pub(super) fn startup_sync_active(&self, key: &DeviceKey) -> bool {
        self.rows.values().any(|row| {
            row.startup
                && row.current.as_ref() == Some(key)
                && matches!(
                    row.sync,
                    Sync::Pending | Sync::Approved | Sync::Running(_) | Sync::RetryAt(_)
                )
        })
    }

    pub(super) fn tab_sync_running(&self, key: &DeviceKey) -> bool {
        self.rows.get(&row_key(key)).is_some_and(|row| {
            row.current.as_ref() == Some(key) && matches!(row.sync, Sync::Running(_))
        })
    }

    pub(super) fn tab_sync_pending(&self, key: &DeviceKey) -> bool {
        self.rows.get(&row_key(key)).is_some_and(|row| {
            row.current.as_ref() == Some(key)
                && matches!(row.sync, Sync::Pending | Sync::Approved | Sync::RetryAt(_))
        })
    }

    pub(super) fn tab_sync_cleanup_failed(&self, key: &DeviceKey) -> bool {
        self.rows.get(&row_key(key)).is_some_and(|row| {
            row.current.as_ref() == Some(key) && matches!(row.sync, Sync::CleanupFailed)
        })
    }

    /// Connection cards that currently show a Variax Bass.
    pub(super) fn bass_rows(
        &self,
    ) -> impl Iterator<Item = (Attachment, &AttachmentKey, FirmwareNotice)> {
        self.rows.values().filter_map(|row| {
            let key = row.current.as_ref()?;
            let notice = bass_notice(self.devices.get(key)?)?;
            Some((row.attachment, &key.attachment, notice))
        })
    }

    pub(super) fn devices(&self) -> impl Iterator<Item = &DetectedDevice> {
        self.devices.values()
    }

    pub(super) fn verified_devices(&self) -> impl Iterator<Item = &DetectedDevice> {
        self.devices
            .values()
            .filter(|device| matches!(device.support, DeviceSupport::Verified(_)))
    }

    pub(super) fn guitar_retry_routes(&self) -> impl Iterator<Item = &DetectedDevice> {
        self.devices
            .values()
            .filter(|device| device.key.family_id == "podxt" && device.show_guitar_retry)
    }

    #[cfg(test)]
    pub(super) fn attachment_for_test(&self, path: &str, family: &'static str) -> Attachment {
        self.rows[&(path.to_owned(), family)].attachment
    }

    fn reconcile(
        &mut self,
        connections: &mut Connections,
        devices: BTreeMap<DeviceKey, (String, Option<Verification>)>,
        startup: bool,
    ) {
        for row in self.rows.values_mut() {
            if row
                .current
                .as_ref()
                .is_some_and(|key| !devices.contains_key(key))
            {
                connections.disconnected(row.attachment);
                row.record_sync_reason(
                    ConnectionOutcome::Cancelled,
                    ConnectionReason::ObservedDetach,
                );
                row.finish_podxt_wait(ConnectionReason::ObservedDetach);
                row.trace = None;
                row.interrupted = None;
                row.current = None;
            }
        }

        // A linked guitar's row depends on the exact current relay token.
        let (roots, linked): (Vec<_>, Vec<_>) = devices
            .into_iter()
            .partition(|(key, _)| key.podxt_upstream().is_none());
        for (key, (name, verification)) in roots.into_iter().chain(linked) {
            let logical_row = row_key(&key);
            let incoming_model = self
                .devices
                .get(&key)
                .filter(|device| matches!(device.support, DeviceSupport::Verified(_)))
                .map(|device| device.model);
            if let Some(model) = incoming_model
                && self.rows.get(&logical_row).and_then(|row| row.model) != Some(model)
                && let Some(previous) = self.rows.iter().find_map(|(previous, row)| {
                    (previous != &logical_row
                        && previous.1 == key.family_id
                        && row.current.is_none()
                        && row.model == Some(model))
                    .then_some(previous.clone())
                })
                && let Some(returning) = self.rows.remove(&previous)
                && let Some(placeholder) = self.rows.insert(logical_row.clone(), returning)
            {
                connections.retire(placeholder.attachment);
            }
            if let Some(model) = incoming_model
                && let Some(previous) = self.rows.get(&logical_row)
                && let Some(previous_model) = previous.model
                && previous_model != model
                && let Some(previous) = self.rows.remove(&logical_row)
            {
                connections.retire(previous.attachment);
                connections.report_diagnostic(format!(
                    "Expected {previous_model}, but found {model}. Open the new device’s editor to use it."
                ));
            }
            let (upstream, startup, auto_variax) = if let Some(parent) = key.podxt_upstream() {
                let Some(relay) = self
                    .rows
                    .get(&row_key(&parent))
                    .filter(|row| row.current.as_ref() == Some(&parent))
                else {
                    continue;
                };
                // A verified paired relay can discover its first VDI guitar after startup.
                // Connection sync independently checks for a complete session library.
                let first_startup_guitar = connections.startup_in_background()
                    && relay.startup
                    && !self.rows.contains_key(&logical_row);
                let auto_variax = key.family_id == "variax"
                    && parent.attachment.usb_location().is_some()
                    && self.devices.get(&parent).is_some_and(|device| {
                        if device.support != DeviceSupport::Verified("3.01") {
                            return false;
                        }
                        #[cfg(all(
                            feature = "usb",
                            any(test, target_os = "linux", target_os = "macos")
                        ))]
                        if parent.attachment.usb_registry_id().is_some() {
                            return device.variax_companion.is_some();
                        }
                        cfg!(any(target_os = "linux", test))
                    });
                (
                    Some(relay.attachment),
                    startup || first_startup_guitar,
                    auto_variax,
                )
            } else {
                (None, startup, false)
            };

            let row = self.rows.entry(logical_row).or_insert_with(|| {
                let device = self.next_device;
                self.next_device += 1;
                Row {
                    attachment: Attachment {
                        device,
                        generation: 0,
                    },
                    current: None,
                    model: None,
                    startup,
                    auto_variax,
                    sync: Sync::Pending,
                    trace: None,
                    attempts: 0,
                    podxt_wait: None,
                    interrupted: None,
                    cancel_requested: false,
                }
            });
            if let Some(model) = incoming_model {
                row.model = Some(model);
            }
            if row.current.as_ref() != Some(&key) {
                row.cancel_requested = false;
                row.attachment.generation += 1;
                connections.arrived(
                    row.attachment,
                    Device {
                        name,
                        artwork: if key.attachment.standalone_variax {
                            None
                        } else {
                            card_icon(key.family_id)
                        },
                        offline_editor: (key.family_id != "line6-unsupported")
                            .then_some(key.family_id),
                        upstream,
                    },
                );
                row.current = Some(key);
                row.startup = startup;
                row.auto_variax = auto_variax;
                row.attempts = 0;
                row.podxt_wait = None;
                row.interrupted = None;
                row.sync = Sync::Pending;
            }
            let Some(verification) = verification else {
                connections.presence_uncertain(row.attachment);
                continue;
            };
            let verified = matches!(verification, Verification::Verified);
            if !verified
                && !matches!(
                    row.sync,
                    Sync::Skipped | Sync::Running(_) | Sync::CleanupFailed
                )
            {
                row.sync = Sync::Pending;
            }
            connections.verified(row.attachment, verification);
            if verified && matches!(row.sync, Sync::Skipped) {
                connections.skip(row.attachment, "Download skipped");
            }
        }
    }
}

/// The notice of a connected Variax Bass 700 or 705.
pub(super) fn bass_notice(device: &DetectedDevice) -> Option<FirmwareNotice> {
    match device.support {
        DeviceSupport::UnverifiedGuitarFirmware(notice) => {
            (device.key.family_id == "variax" && notice.bass_model().is_some()).then_some(notice)
        }
        _ => None,
    }
}

pub(super) fn device_name(device: &DetectedDevice) -> &'static str {
    if let Some(model) = bass_notice(device).and_then(FirmwareNotice::bass_model) {
        return model;
    }
    if matches!(device.support, DeviceSupport::UnverifiedGuitarFirmware(notice) if notice.read_only_profile())
    {
        return "Variax 500";
    }
    if device.key.attachment.standalone_variax {
        return "Variax USB Interface";
    }
    match device.key.family_id {
        "variax" => "Variax 300/600",
        _ => device.model,
    }
}

fn linux_relay(key: &DeviceKey) -> bool {
    !key.attachment.standalone_variax
        && key.attachment.usb_location().is_some()
        && key.attachment.usb_registry_id().is_none()
}

fn row_key(key: &DeviceKey) -> RowKey {
    (key.attachment.path.clone(), key.family_id)
}

fn editor_connection_verified(support: &DeviceSupport) -> bool {
    matches!(support, DeviceSupport::Verified(_))
        || matches!(support, DeviceSupport::UnverifiedGuitarFirmware(notice)
            if notice.variax_500_editor_library_allowed())
}

fn verification(device: &DetectedDevice) -> Option<Verification> {
    Some(match device.support {
        DeviceSupport::Verified(_) => Verification::Verified,
        DeviceSupport::Refreshing(_) | DeviceSupport::PresenceUncertain => return None,
        DeviceSupport::IdentityPending => Verification::Checking,
        DeviceSupport::FileEditingOnly => Verification::Unsupported,
        DeviceSupport::UnverifiedGuitarFirmware(notice)
            if notice.variax_500_editor_library_allowed() =>
        {
            Verification::Verified
        }
        DeviceSupport::UnverifiedGuitarFirmware(notice) if notice.recognized_read_only() => {
            Verification::ReadOnly(notice.message())
        }
        DeviceSupport::UnverifiedGuitarFirmware(notice) => {
            Verification::UnverifiedFirmware(notice.message())
        }
        DeviceSupport::GuitarControlBlocked => Verification::Unverified(
            device
                .guitar_status
                .clone()
                .unwrap_or_else(|| "Guitar control unavailable.".into()),
        ),
        DeviceSupport::UsbOnly => match device.pod_warning {
            Some(notice) => Verification::UnverifiedFirmware(notice.message()),
            None => {
                if device.podxt_still_starting {
                    return Some(Verification::StartingWithRetry);
                }
                if device.podxt_identity_busy {
                    return Some(Verification::IdentityBusy);
                }
                let reason = device.guitar_status.clone().unwrap_or_else(|| {
                    "No verified identity is available for this connection.".into()
                });
                if device.retry_podxt_identity {
                    Verification::UnverifiedWithRetry(reason)
                } else {
                    Verification::Unverified(reason)
                }
            }
        },
    })
}
