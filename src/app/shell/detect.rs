//! Presence updates and the consent prompt for a manual scan.
use super::super::detection::AttachmentKey;
#[cfg(target_os = "macos")]
use super::super::detection::MAC_DISCOVERY_INTERVAL;
use super::super::tabs::{Connection, DeviceEvent};
use super::*;
use variax_workbench::attachment_key::PhysicalUsbEvent;
use variax_workbench::session_log::{
    ConnectionOutcome, ConnectionReason, ConnectionRoute, ConnectionStage,
};
use variax_workbench::ui::{chrome, theme};

#[cfg(target_os = "macos")]
const PRESENCE_INTERVAL: Duration = MAC_DISCOVERY_INTERVAL;
#[cfg(not(target_os = "macos"))]
const PRESENCE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub(in crate::editor) enum DetectConfirmation {
    Start,
    Waiting,
    Reattach {
        attachment: AttachmentKey,
        starting: bool,
    },
}

impl Workbench {
    /// Consume native USB events in delivery order, before polling inventory.
    pub(in crate::editor) fn physical_usb_event(
        &mut self,
        ctx: &egui::Context,
        event: PhysicalUsbEvent,
    ) {
        let Some(service) = self.detection.as_mut() else {
            return;
        };
        match event {
            PhysicalUsbEvent::Removed(identity) => {
                self.inventory_refresh.invalidate();
                if let Some(devices) =
                    service.physical_usb_removed(&identity, registry::DEVICE_PROFILES)
                {
                    self.reconcile_detected_devices(devices);
                    ctx.request_repaint();
                }
            }
            PhysicalUsbEvent::Added(identity) => {
                service.physical_usb_added(&identity);
                self.next_detection = Instant::now();
                if self.has_prompt() || self.permit_close {
                    self.inventory_refresh.invalidate();
                } else {
                    self.request_detection(ctx, Scan::Automatic);
                }
            }
        }
    }

    fn poll_physical_usb(&mut self, ctx: &egui::Context) {
        while let Some(monitor) = &mut self.physical_usb {
            match monitor.next_event() {
                Ok(Some(event)) => self.physical_usb_event(ctx, event.into()),
                Ok(None) => break,
                Err(_) => {
                    self.physical_usb = None;
                    self.inventory_refresh
                        .startup(self.session_log_panel.log())
                        .connection_reason(
                            ConnectionRoute::Unspecified,
                            ConnectionStage::Presence,
                            ConnectionOutcome::Interrupted,
                            ConnectionReason::ListenerStopped,
                        );
                    if let Some(service) = &mut self.detection {
                        service.physical_usb_stream_lost();
                    }
                    self.inventory_refresh.invalidate();
                    self.next_detection = Instant::now();
                    break;
                }
            }
        }
    }

    pub(super) fn poll_detection(&mut self, ctx: &egui::Context) {
        if self.permit_close {
            return;
        }
        self.poll_physical_usb(ctx);
        if self.has_prompt() {
            return;
        }
        if self.detection.is_none() {
            // A file or editor chosen at launch can be used immediately in
            // an offline build. Show the unavailable state when Home opens.
            if (self.startup_connection || self.tabs.active.is_none())
                && self.connections.begin_detection()
            {
                let reason = variax_workbench::offline_device_notice()
                    .unwrap_or(chrome::DETECTION_UNAVAILABLE);
                self.inventory_refresh
                    .startup(self.session_log_panel.log())
                    .connection(
                        ConnectionRoute::Unspecified,
                        ConnectionStage::Startup,
                        ConnectionOutcome::Unavailable,
                    );
                self.connections
                    .detection(connections::Detection::Unavailable(reason.into()));
            }
            return;
        }
        if !self.inventory_refresh.busy() && Instant::now() >= self.next_detection {
            self.request_detection(ctx, Scan::Automatic);
        } else {
            self.poll_inventory(ctx);
        }
    }

    pub(super) fn retry_detection(&mut self, ctx: &egui::Context) {
        if self.detection.is_none()
            || self.inventory_refresh.busy()
            || self.has_prompt()
            || self.permit_close
        {
            self.shell_button(ShellAction::DetectDevices, "", Disposition::Blocked);
            return;
        }
        self.shell_button(ShellAction::DetectDevices, "", Disposition::Queued);
        self.connections.detection(connections::Detection::Checking);
        self.request_detection(ctx, Scan::Automatic);
    }

    fn request_detection(&mut self, ctx: &egui::Context, scan: Scan) {
        self.inventory_refresh.startup(self.session_log_panel.log());
        self.inventory_refresh.request(scan);
        self.connections.begin_detection();
        self.poll_inventory(ctx);
    }

    fn poll_inventory(&mut self, ctx: &egui::Context) {
        if let Some(service) = &mut self.detection
            && let Some((scan, result)) = self
                .inventory_refresh
                .poll(service, registry::DEVICE_PROFILES)
        {
            self.finish_detection(scan, result);
        }
        if let Some(devices) = self
            .detection
            .as_mut()
            .and_then(|service| service.poll_startup_report(registry::DEVICE_PROFILES))
        {
            self.reconcile_detected_devices(devices);
        }
        self.schedule_detection_repaint(ctx);
    }

    fn reconcile_detected_devices(
        &mut self,
        devices: Vec<super::super::detection::DetectedDevice>,
    ) {
        self.reconcile_connection_inventory(&devices);
        self.detection_status = self
            .tabs
            .reconcile_devices(devices, registry::FAMILIES, &self.defaults)
            .err();
    }

    fn schedule_detection_repaint(&self, ctx: &egui::Context) {
        let delay = if self.inventory_refresh.busy()
            || self
                .detection
                .as_ref()
                .is_some_and(DetectionService::waiting_for_startup_report)
        {
            Duration::from_millis(25)
        } else {
            self.next_detection
                .saturating_duration_since(Instant::now())
        };
        ctx.request_repaint_after(delay);
    }

    fn finish_detection(
        &mut self,
        scan: Scan,
        result: Result<Vec<super::super::detection::DetectedDevice>, device_probe::MetadataError>,
    ) {
        self.next_detection = Instant::now() + PRESENCE_INTERVAL;
        match result {
            Ok(devices) => {
                self.connections.detection(connections::Detection::Complete);
                if matches!(scan, Scan::Confirmed) {
                    self.shell_status = if devices.is_empty() {
                        "No supported devices found.".into()
                    } else {
                        format!("Detected {} supported device(s).", devices.len())
                    };
                }
                self.reconcile_detected_devices(devices);
            }
            Err(error) => {
                self.connections
                    .detection(connections::Detection::Failed(error.to_string()));
                self.mark_connection_inventory_uncertain();
                self.tabs.mark_presence_uncertain();
                self.detection_status = Some(format!("Device detection: {error}."));
            }
        }
    }

    pub(super) fn apply_device_event(&mut self, tab: TabId, event: DeviceEvent) {
        let (key, identity_miss) = match event {
            DeviceEvent::GuitarDisconnected(key) => (key, None),
            DeviceEvent::FollowIdentityMiss(key, reason, trace) => (key, Some((reason, trace))),
            #[cfg(feature = "usb")]
            DeviceEvent::GuitarPlaybackWarning(message) => {
                self.connections.report_diagnostic(message.into());
                return;
            }
            DeviceEvent::GuitarCleanupWarning {
                attachment,
                message,
            } => {
                // This outcome belongs to the finished worker, even if this
                // tab has since reattached or has no verified device.
                self.connections.report_diagnostic(format!(
                    "Earlier Variax download on USB {}: {message}",
                    attachment.attachment.path,
                ));
                return;
            }
        };
        let Some(device) = self
            .tabs
            .index(tab)
            .and_then(|index| self.tabs.entries[index].device.as_ref())
        else {
            return;
        };
        if device.connection != Connection::Present || device.device.key != key {
            return;
        }
        if let Some(devices) = self.detection.as_mut().and_then(|service| {
            if let Some((reason, trace)) = identity_miss {
                service.report_guitar_identity_miss(
                    &key,
                    registry::DEVICE_PROFILES,
                    Instant::now(),
                    reason,
                    &trace,
                    ConnectionStage::Follow,
                )
            } else {
                service.report_guitar_disconnect(&key, registry::DEVICE_PROFILES)
            }
        }) {
            self.inventory_refresh.invalidate();
            self.reconcile_connection_inventory(&devices);
            self.detection_status = self
                .tabs
                .reconcile_devices(devices, registry::FAMILIES, &self.defaults)
                .err();
        }
    }

    pub(super) fn refresh_guitar(&mut self, ctx: &egui::Context, attachment: &AttachmentKey) {
        let Some(service) = &mut self.detection else {
            self.shell_button(ShellAction::RetryGuitar, "variax", Disposition::Blocked);
            return;
        };
        let disposition = if service.needs_guitar_driver_consent(attachment) {
            self.detect_confirmation = Some(DetectConfirmation::Reattach {
                attachment: attachment.clone(),
                starting: true,
            });
            Disposition::Accepted
        } else if service.queue_guitar_refresh(attachment, false) {
            self.request_detection(ctx, Scan::Automatic);
            Disposition::Queued
        } else {
            Disposition::Blocked
        };
        self.shell_button(ShellAction::RetryGuitar, "variax", disposition);
    }

    pub(super) fn detect_button(&mut self, ui: &mut egui::Ui, start_panel: bool) {
        let enabled = self.detection.is_some();
        let reason =
            variax_workbench::offline_device_notice().unwrap_or(chrome::DETECTION_UNAVAILABLE);
        let response = if start_panel {
            chrome::toolbar_button(ui, "Detect devices", enabled, reason)
        } else {
            super::toolbar_command(ui, "Detect devices", enabled).on_disabled_hover_text(reason)
        };
        #[cfg(test)]
        {
            self.detection_buttons.insert(
                if start_panel {
                    "start-detect"
                } else {
                    "detect"
                },
                response.rect,
            );
            if !start_panel && self.tabs.entries.is_empty() {
                self.detection_buttons.insert("start-detect", response.rect);
            }
        }
        if response.clicked() {
            self.shell_button(ShellAction::DetectDevices, "", Disposition::Accepted);
            self.detect_confirmation = Some(DetectConfirmation::Start);
        }
    }

    pub(super) fn detect_dialog(&mut self, ctx: &egui::Context) {
        let Some(confirmation) = self.detect_confirmation.clone() else {
            return;
        };
        let (starting, repair) = match &confirmation {
            DetectConfirmation::Start => (true, None),
            DetectConfirmation::Waiting => (false, None),
            DetectConfirmation::Reattach {
                attachment,
                starting,
            } => (*starting, Some(attachment)),
        };
        let (title, question, accept) = if repair.is_some() {
            (
                "Reattach guitar interface driver",
                "Open and release the PODxt Live’s guitar interface so Linux can reattach its driver? The app sends no guitar commands during recovery. Once the driver is verified, the usual guitar identity check runs.",
                "Yes, reattach",
            )
        } else {
            (
                "Detect devices",
                "Scan cached USB information for supported devices? This scan sends no device requests.",
                "Yes, scan",
            )
        };
        let frame = egui::Frame::new()
            .fill(theme::RAISED)
            .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
            .corner_radius(theme::RADIUS_PANEL)
            .inner_margin(egui::Margin::same(16));
        let dialog = egui::Modal::new(egui::Id::new("confirm-device-detection"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                if repair.is_some() {
                    ui.set_max_width(440.0);
                }
                ui.label(
                    egui::RichText::new(title)
                        .size(theme::TITLE)
                        .strong()
                        .color(theme::TEXT),
                );
                if repair.is_none() {
                    ui.label(
                        egui::RichText::new(
                            "Tested on Linux: PODxt Live 3.01 and Variax 600 3.10.",
                        )
                        .size(theme::BODY)
                        .color(theme::TEXT),
                    );
                }
                ui.label(
                    egui::RichText::new(question)
                        .size(theme::BODY)
                        .color(theme::TEXT),
                );
                ui.horizontal(|ui| {
                    let yes = detect_choice(ui, accept);
                    let no = detect_choice(ui, "No");
                    if starting {
                        no.request_focus();
                    }
                    #[cfg(test)]
                    {
                        self.detection_buttons.insert("yes", yes.rect);
                        self.detection_buttons.insert("no", no.rect);
                    }
                    (yes.clicked(), no.clicked())
                })
                .inner
            });
        let (yes, no) = dialog.inner;
        let (command, family) = if repair.is_some() {
            (ShellAction::ConfirmGuitarRecovery, "variax")
        } else {
            (ShellAction::ConfirmDetection, "")
        };
        if no || dialog.should_close() {
            let input = if no {
                ShellInput::Button
            } else {
                ShellInput::Dialog
            };
            self.shell_invocation(command, input, family)
                .record(Disposition::Cancelled);
            self.detect_confirmation = None;
        } else if yes && !starting {
            self.detect_confirmation = None;
            let disposition = if let Some(attachment) = repair {
                if self
                    .detection
                    .as_mut()
                    .is_some_and(|service| service.queue_guitar_refresh(attachment, true))
                {
                    self.request_detection(ctx, Scan::Automatic);
                    Disposition::Queued
                } else {
                    Disposition::Blocked
                }
            } else {
                self.request_detection(ctx, Scan::Confirmed);
                Disposition::Queued
            };
            self.shell_button(command, family, disposition);
        } else {
            if yes {
                self.shell_button(command, family, Disposition::Blocked);
            }
            self.detect_confirmation = Some(match confirmation {
                DetectConfirmation::Reattach { attachment, .. } => DetectConfirmation::Reattach {
                    attachment,
                    starting: false,
                },
                _ => DetectConfirmation::Waiting,
            });
        }
    }
}

fn detect_choice(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(theme::BODY))
            .min_size(egui::vec2(theme::TARGET, theme::TARGET)),
    )
}
