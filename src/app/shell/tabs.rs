use super::detection::{DetectedDevice, DeviceKey, DeviceSupport};
use super::{FileDialogs, PickRequest, Picker, PickerAction, egui};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::task::Poll;
use std::time::{Duration, Instant};
use variax_workbench::{HistoryAction, firmware_notice::FirmwareNotice, session_log::Operation};

pub(super) struct EditorDefaults {
    pub artwork: PathBuf,
    pub preferences: Option<PathBuf>,
    pub startup_panel: Option<&'static str>,
}

pub(super) struct FamilyInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub new_label: &'static str,
    pub ceiling: u64,
    pub extensions: &'static [&'static str],
}

pub(super) trait ProductFamily: Sync {
    fn info(&self) -> FamilyInfo;
    fn claims(&self, bytes: &[u8]) -> bool;
    fn open(
        &self,
        defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<Box<dyn FamilyTab>, String>;
    fn help(&self, _ui: &mut egui::Ui) {}
}

pub(super) enum TabSource {
    New,
    File(PathBuf, Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseResult {
    Pending,
    Cancelled,
    Ready,
}

pub(super) enum CloseRelease {
    Idle,
    #[cfg_attr(not(any(feature = "usb", test)), allow(dead_code))]
    Checked(Result<(), String>),
}

pub(super) type PendingChanges = Vec<String>;

pub(super) struct PendingTab {
    pub id: TabId,
    pub title: String,
    pub items: PendingChanges,
}

type ApplyDiscard = Box<dyn FnOnce(&mut dyn FamilyTab)>;

pub(super) struct DeferredDiscard {
    pub tab: TabId,
    pub item: egui::Id,
    pub apply: ApplyDiscard,
}

pub(super) struct EditorServices<'a> {
    pub log: Option<&'a variax_workbench::session_log::SessionLog>,
    pub dialogs: &'a mut dyn FileDialogs,
    pub replace_selected_file: bool,
    pub picker: &'a mut Picker<PickerAction>,
    #[allow(dead_code)] // Editor-lane migration, see docs/reference/non-blocking-pickers.md.
    pub tab: TabId,
    pub close: CloseResult,
    pub close_discards: Option<&'a mut Vec<DeferredDiscard>>,
    pub close_saving: Option<variax_workbench::session_log::Disposition>,
    pub operation: Option<variax_workbench::session_log::Operation>,
    pub family_actions_enabled: bool,
    pub requested_action: Option<variax_workbench::session_log::ShellAction>,
    #[cfg(test)]
    pub prompt_buttons: &'a mut std::collections::HashMap<&'static str, egui::Rect>,
}

impl EditorServices<'_> {
    pub fn show_family_actions<E: FamilyTab + ?Sized>(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut E,
    ) {
        let menu_enabled = !self.picker.is_open() && !editor.menu_busy();
        let action = ui
            .push_id((self.family_actions_enabled, menu_enabled), |ui| {
                ui.add_enabled_ui(self.family_actions_enabled, |ui| editor.actions(ui, self))
                    .inner
            })
            .inner;
        if action.is_some() {
            self.requested_action = action;
        }
    }

    /// Supply a completion for a discarded result whose editor is unavailable.
    pub fn request_picker_with_discard<E: FamilyTab>(
        &mut self,
        ctx: &egui::Context,
        request: PickRequest,
        complete: impl FnOnce(&mut E, Option<PathBuf>, &mut EditorServices<'_>) + 'static,
        discard: impl FnOnce() + 'static,
    ) -> bool {
        let (request, editor_save) = match request {
            PickRequest::EditorSave {
                request,
                match_extension,
            } => {
                let extension = match request.as_ref() {
                    PickRequest::SaveWorkbenchFile { extension, .. } => Some(extension.clone()),
                    _ => None,
                };
                (
                    *request,
                    Some(super::EditorSaveSelection {
                        match_extension,
                        extension,
                        prompt_open: false,
                        replace: false,
                    }),
                )
            }
            request => (request, None),
        };
        let action = PickerAction::Tab {
            id: self.tab,
            discard: Box::new(discard),
            editor_save,
            complete: Box::new(move |editor, path, services| {
                let editor = (editor as &mut dyn std::any::Any)
                    .downcast_mut::<E>()
                    .expect("the picker completion belongs to its editor");
                complete(editor, path, services);
            }),
        };
        let started = self
            .picker
            .start(action, || self.dialogs.start_picker(request));
        if started {
            ctx.request_repaint();
        }
        started
    }

    pub fn discard_approved(&self, item: egui::Id) -> bool {
        self.close_discards.as_ref().is_some_and(|discards| {
            discards
                .iter()
                .any(|decision| decision.tab == self.tab && decision.item == item)
        })
    }

    pub fn defer_discard<E: FamilyTab>(
        &mut self,
        item: egui::Id,
        apply: impl FnOnce(&mut E) + 'static,
    ) {
        let discards = self
            .close_discards
            .as_mut()
            .expect("discard belongs to a close prompt");
        discards.push(DeferredDiscard {
            tab: self.tab,
            item,
            apply: Box::new(move |editor| {
                let editor = (editor as &mut dyn std::any::Any)
                    .downcast_mut::<E>()
                    .expect("discard belongs to its editor");
                apply(editor);
            }),
        });
    }

    pub fn reconsider_discard(&mut self, item: egui::Id) {
        if let Some(discards) = &mut self.close_discards {
            discards.retain(|decision| decision.tab != self.tab || decision.item != item);
        }
    }

    pub fn close_save(&mut self, outcome: variax_workbench::session_log::Disposition) {
        self.close_saving = Some(outcome);
    }

    pub fn finish_close_if(&mut self, ready: bool) {
        if ready {
            self.close = CloseResult::Ready;
        }
    }
}

pub(super) enum DeviceEvent {
    #[cfg_attr(not(any(feature = "usb", test)), allow(dead_code))]
    GuitarDisconnected(DeviceKey),
    #[cfg_attr(not(feature = "usb"), allow(dead_code))]
    FollowIdentityMiss(
        DeviceKey,
        line6_devices::family::variax::FollowIdentityMiss,
        variax_workbench::session_log::Operation,
    ),
    #[cfg(feature = "usb")]
    GuitarPlaybackWarning(&'static str),
    #[cfg_attr(not(any(feature = "usb", test)), allow(dead_code))]
    GuitarCleanupWarning {
        attachment: DeviceKey,
        message: String,
    },
}

#[cfg_attr(not(feature = "usb"), allow(dead_code))]
pub(super) enum SyncAdmission {
    Busy,
    Blocked(&'static str),
    Consent(&'static str),
    Complete,
    Ready(std::num::NonZeroUsize),
    Unavailable(&'static str),
}

#[cfg_attr(not(feature = "usb"), allow(dead_code))]
pub(super) enum SyncUpdate {
    WaitingForRig,
    Reading(usize),
    Retry(SyncRetry),
    Finished(Result<(), String>),
    CleanupFailed(String),
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(feature = "usb"), allow(dead_code))]
pub(super) enum SyncRetry {
    IdentitySilent,
    IdentityIncompleteReply,
    IdentityIncompleteSecondReply,
    RouteBusy,
    VerificationInterrupted,
}

impl SyncRetry {
    pub(super) const fn reason(self) -> &'static str {
        match self {
            Self::IdentitySilent => "guitar identity did not answer; checking again automatically",
            Self::IdentityIncompleteReply | Self::IdentityIncompleteSecondReply => {
                "guitar identity was incomplete; checking again automatically"
            }
            Self::RouteBusy => "guitar control route is busy; trying again automatically",
            Self::VerificationInterrupted => {
                "guitar verification was interrupted; checking again automatically"
            }
        }
    }
}

pub(super) const PODXT_SYNC_RESOURCE: &str = "the PODxt Live connection";

#[derive(Clone, Copy)]
pub(super) struct SyncLabels {
    pub resource: &'static str,
    pub library: &'static str,
    pub cancel: &'static str,
}

#[cfg_attr(not(feature = "usb"), allow(dead_code))]
pub(super) enum ReconnectProgress {
    Waiting,
    Complete,
    Failed(String),
}

#[derive(Clone, Copy)]
pub(super) enum EditorWindow {
    Editor,
    ShowLibrarian,
    HideLibrarian,
}

pub(super) trait FamilyTab: std::any::Any {
    fn reconnect_pending(&self) -> bool {
        false
    }
    fn poll_same_guitar_reconnect(
        &mut self,
        _ctx: &egui::Context,
        _trace: &variax_workbench::session_log::Operation,
    ) -> ReconnectProgress {
        ReconnectProgress::Failed("Reconnect identification is unavailable.".into())
    }
    fn reject_guitar_reconnect(&mut self, _trace: &variax_workbench::session_log::Operation) {}
    fn fail_guitar_reconnect(&mut self, _trace: &variax_workbench::session_log::Operation) {}
    fn sync_labels(&self) -> Option<SyncLabels> {
        None
    }
    fn sync_library_empty(&self) -> bool {
        false
    }
    fn show_file_during_sync(&self) -> bool {
        false
    }
    fn local_sync_phase(&self) -> Option<crate::editor::shell::sync_presentation::Phase> {
        None
    }
    fn cancel_local_sync(&mut self) {
        self.cancel_operation();
    }
    /// Whether the last local library read failed its checked cleanup.
    fn local_sync_cleanup_failed(&self) -> bool {
        false
    }
    fn observe_sync_pending(&mut self, _pending: bool) {}
    fn general_preferences_changed(&mut self) {}

    fn editor_window(&mut self, _ctx: &egui::Context, _window: EditorWindow) -> bool {
        false
    }

    fn show(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>);
    /// Name an untitled offline document when the editor has one.
    fn document_name(&self) -> Option<String> {
        None
    }
    /// Describe edits that would be lost if this tab closed now.
    fn pending_changes(&self) -> PendingChanges;
    fn dirty(&self) -> bool {
        !self.pending_changes().is_empty()
    }
    fn close_prompt_title(&self, _services: &EditorServices<'_>) -> &'static str {
        "Unsaved changes"
    }
    /// Supply resolution controls inside the common unsaved-changes window.
    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>);
    /// Stop background work after the user has approved closing.
    fn begin_close(&mut self) {}

    fn begin_quit(&mut self) {
        self.begin_close();
    }
    /// Poll checked release before removing the editor or closing the viewport.
    fn poll_close(&mut self) -> Poll<CloseRelease> {
        Poll::Ready(CloseRelease::Idle)
    }
    fn status(&self) -> (&str, Option<&str>);
    fn source_path(&self) -> Option<&Path> {
        None
    }
    fn can_save(&self) -> bool {
        true
    }
    fn save_copy(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>);
    fn undo(&mut self) {}
    fn redo(&mut self) {}
    fn history_available(&self, action: HistoryAction) -> bool {
        action != HistoryAction::RevertToOriginal
    }
    /// Only editors with an explicitly queued history action may opt in.
    fn history_while_busy(&self, _action: HistoryAction) -> bool {
        false
    }
    fn run_history(&mut self, action: HistoryAction, _trace: &Operation) {
        match action {
            HistoryAction::Undo => self.undo(),
            HistoryAction::Redo => self.redo(),
            HistoryAction::RevertToOriginal => {}
        }
    }
    /// Called before polling the editor, with the tab's current device.
    /// Use `DeviceTab::verified_attachment` for attachment-scoped USB work
    /// and `DeviceTab::guitar_firmware_notice` for an unverified Variax reply.
    fn observe_device(&mut self, _device: Option<&DeviceTab>) {}
    fn observe_device_with_operation(
        &mut self,
        device: Option<&DeviceTab>,
        _trace: &variax_workbench::session_log::Operation,
    ) {
        self.observe_device(device);
    }
    fn poll(&mut self, _ctx: &egui::Context) {}
    /// One-shot device observation keyed to the attachment that produced it.
    fn take_device_event(&mut self) -> Option<DeviceEvent> {
        None
    }
    fn connection_sync_admission(&self, _consent: bool) -> SyncAdmission {
        SyncAdmission::Unavailable("Library download is unavailable for this connection.")
    }
    fn start_connection_sync(
        &mut self,
        _ctx: &egui::Context,
        _trace: &variax_workbench::session_log::Operation,
    ) -> Result<(), String> {
        Err("Library download is unavailable for this connection.".into())
    }
    fn connection_sync_update(&mut self) -> Option<SyncUpdate> {
        None
    }
    fn cancel_connection_sync(&mut self) {}
    fn permit_connection_retry(&mut self) {}

    /// A complete checked bank can be kept locally, even after its source
    /// attachment ceases to be current.
    fn has_session_library(&self) -> bool {
        false
    }
    fn local_prompt(&mut self, _ctx: &egui::Context, _services: &mut EditorServices<'_>) {}
    fn busy(&self) -> bool {
        false
    }
    /// Work that must stop before the shell can begin checked close.
    fn busy_for_close(&self) -> bool {
        self.busy()
    }
    /// Foreground work that blocks editor commands. Live sends still hold the device busy.
    fn menu_busy(&self) -> bool {
        self.busy()
    }
    /// Foreground work that blocks local file commands.
    fn file_menu_busy(&self) -> bool {
        self.menu_busy()
    }
    fn wait_for_live_send(&mut self) -> bool {
        false
    }
    fn shows_operation_progress(&self) -> bool {
        self.busy()
    }
    fn cancel_operation(&mut self) {}
    fn blocking_prompt(&self) -> bool {
        false
    }
    /// Draw the family commands and return any file save for shell dispatch.
    fn actions(
        &mut self,
        _ui: &mut egui::Ui,
        _services: &mut EditorServices<'_>,
    ) -> Option<variax_workbench::session_log::ShellAction> {
        None
    }
}

pub(super) type TabId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Connection {
    Present,
    Uncertain,
    Disconnected,
}

pub(super) struct DeviceTab {
    pub device: DetectedDevice,
    pub connection: Connection,
    disconnected_at: Option<u64>,
    reused_session_library: bool,
    pub(super) trace: Option<variax_workbench::session_log::Operation>,
    #[cfg(feature = "usb")]
    pub defer_variax_follow: bool,
}

impl DeviceTab {
    fn present(device: DetectedDevice, reused_session_library: bool) -> Self {
        Self {
            device,
            connection: Connection::Present,
            disconnected_at: None,
            reused_session_library,
            trace: None,
            #[cfg(feature = "usb")]
            defer_variax_follow: false,
        }
    }

    /// The editor may reuse its RAM library as a source of channel choices.
    /// Live operations still need fresh evidence for this attachment.
    pub fn reuses_session_library(&self) -> bool {
        self.reused_session_library && self.verified_attachment().is_some()
    }

    /// Linux bus/port path and current USB address for a verified live tab.
    /// Disconnected, uncertain and refreshing tabs have no openable attachment.
    #[allow(dead_code)] // Used by the Follow and Refresh editor integration.
    pub fn verified_attachment(&self) -> Option<(&str, u8)> {
        if self.connection == Connection::Present
            && matches!(self.device.support, DeviceSupport::Verified(_))
        {
            return self.device.key.attachment.usb_location();
        }
        None
    }

    /// The current Variax attachment's notice, for display in its offline editor.
    pub fn guitar_firmware_notice(&self) -> Option<FirmwareNotice> {
        match (&self.connection, &self.device.support) {
            (Connection::Present, DeviceSupport::UnverifiedGuitarFirmware(notice)) => Some(*notice),
            _ => None,
        }
    }

    pub fn status(&self) -> String {
        match self.connection {
            Connection::Disconnected => "Disconnected · offline editing".into(),
            Connection::Uncertain => "USB presence could not be verified".into(),
            Connection::Present => match &self.device.support {
                DeviceSupport::IdentityPending => "USB detected · identity pending".into(),
                DeviceSupport::UsbOnly => "USB detected · identity unverified".into(),
                DeviceSupport::PresenceUncertain => "USB connection temporarily unverified".into(),
                DeviceSupport::GuitarControlBlocked => "Guitar control unavailable".into(),
                DeviceSupport::Verified(firmware) => {
                    format!("Identity verified · firmware {firmware}")
                }
                DeviceSupport::Refreshing(firmware) => {
                    format!("Checking connection · last verified firmware {firmware}")
                }
                DeviceSupport::UnverifiedGuitarFirmware(_) => {
                    "Unverified firmware · offline editing".into()
                }
                DeviceSupport::FileEditingOnly => "Live connection not supported yet".into(),
            },
        }
    }
}

pub(super) struct TabEntry {
    pub id: TabId,
    pub family: &'static dyn ProductFamily,
    pub file: Option<PathBuf>,
    pub device: Option<DeviceTab>,
    pub editor: Box<dyn FamilyTab>,
    session_library: Option<(DeviceKey, &'static str)>,
    session_library_model: Option<&'static str>,
    guitar_loss: Option<GuitarLoss>,
    pub closing: bool,
    pub close_started: Option<std::time::Instant>,
}

enum GuitarLoss {
    Follow(Instant),
    Inventory,
}

impl TabEntry {
    pub fn has_session_library(&self) -> bool {
        self.session_library.is_some() || self.editor.has_session_library()
    }

    pub fn remember_connection_library(&mut self) {
        if let Some(device) = self.device.as_ref()
            && (device.device.key.family_id != "variax" || self.editor.has_session_library())
            && device.connection == Connection::Present
            && let DeviceSupport::Verified(firmware) = device.device.support
        {
            self.session_library = Some((device.device.key.clone(), firmware));
            self.session_library_model = Some(device.device.model);
        }
    }

    pub fn reuses_library(&self, device: &DetectedDevice) -> bool {
        (device.key.family_id != "variax" || self.editor.has_session_library())
            && self
                .session_library
                .as_ref()
                .is_some_and(|(key, firmware)| {
                    key.same_session_route(&device.key)
                        && device.support == DeviceSupport::Verified(firmware)
                })
    }

    /// The caption requires an earlier checked download and a different,
    /// currently verified attachment on the same route. Files are never proof.
    pub fn reuses_guitar_library(&self, device: &DetectedDevice) -> bool {
        self.session_library
            .as_ref()
            .is_some_and(|(key, _)| key != &device.key)
            && self.reuses_library(device)
    }

    /// The owner's reconnect rule requires the same still-attached host plus
    /// matching model and firmware; a matching bank name is not identity.
    pub fn same_guitar_identity(&self, device: &DetectedDevice) -> bool {
        let Some((previous, firmware)) = &self.session_library else {
            return false;
        };
        previous.family_id == "variax"
            && device.key.family_id == "variax"
            && previous.podxt_upstream().is_some()
            && previous.podxt_upstream() == device.key.podxt_upstream()
            && self.session_library_model == Some(device.model)
            && device.support == DeviceSupport::Verified(firmware)
    }

    pub fn guitar_library_reuse_is_confirmed(&self, device: &DetectedDevice) -> bool {
        self.guitar_loss.is_none()
            && device.key.podxt_upstream().is_some()
            && self.session_library_model == Some(device.model)
            && self
                .session_library
                .as_ref()
                .is_some_and(|(key, _)| key.attachment != device.key.attachment)
            && self.reuses_guitar_library(device)
    }

    pub fn notice_guitar_loss(&mut self) {
        self.guitar_loss
            .get_or_insert(GuitarLoss::Follow(Instant::now()));
    }

    fn reconcile_guitar_loss(&mut self, upstream_observed: bool) {
        // Follow can lose its USB transport before the next presence scan.
        // A host detach within the next scan window accounts for that loss.
        if !upstream_observed
            && matches!(self.guitar_loss, Some(GuitarLoss::Follow(when)) if when.elapsed() <= Duration::from_secs(2))
        {
            self.guitar_loss = None;
        } else if upstream_observed {
            self.guitar_loss.get_or_insert(GuitarLoss::Inventory);
        }
    }

    #[cfg(all(test, feature = "usb", target_os = "linux"))]
    pub fn age_guitar_loss_for_test(&mut self) {
        self.guitar_loss = Some(GuitarLoss::Follow(Instant::now() - Duration::from_secs(3)));
    }

    pub fn guitar_library_checked(&mut self) {
        self.guitar_loss = None;
    }

    fn observe_library_identity(&mut self, device: &DetectedDevice) {
        if device.pod_warning.is_some()
            || matches!(device.support, DeviceSupport::UnverifiedGuitarFirmware(_))
        {
            // Conflicting identity evidence makes the earlier library history.
            self.session_library = None;
        }
    }

    pub fn title(&self) -> String {
        if let Some(device) = &self.device {
            let name = device.device.model;
            return match device.connection {
                Connection::Present if device.device.support == DeviceSupport::IdentityPending => {
                    format!("{name} · identity pending")
                }
                Connection::Present
                    if matches!(device.device.support, DeviceSupport::Refreshing(_)) =>
                {
                    format!("{name} · checking")
                }
                Connection::Present if device.guitar_firmware_notice().is_some() => {
                    format!("{name} · offline only")
                }
                Connection::Present => name.into(),
                Connection::Uncertain => format!("{name} · presence unknown"),
                Connection::Disconnected => format!("{name} · disconnected"),
            };
        }
        let name = self
            .editor
            .source_path()
            .or(self.file.as_deref())
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| self.editor.document_name())
            .unwrap_or_else(|| format!("Untitled {}", self.family.info().title));
        format!("Offline · {name}")
    }
}

#[derive(Default)]
pub(super) struct Tabs {
    pub entries: Vec<TabEntry>,
    pub active: Option<TabId>,
    next: TabId,
    disconnect_sequence: u64,
    dismissed: BTreeSet<DeviceKey>,
    parked: BTreeMap<DeviceKey, TabEntry>,
}

impl Tabs {
    pub fn open(
        &mut self,
        family: &'static dyn ProductFamily,
        defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<TabId, String> {
        let file = match &source {
            TabSource::New => None,
            TabSource::File(path, _) => Some(path.clone()),
        };
        let editor = family.open(defaults, source)?;
        let id = self.next;
        self.next += 1;
        self.active = Some(id);
        self.entries.push(TabEntry {
            id,
            family,
            file,
            device: None,
            editor,
            session_library: None,
            session_library_model: None,
            guitar_loss: None,
            closing: false,
            close_started: None,
        });
        Ok(id)
    }

    pub fn open_device(
        &mut self,
        device: DetectedDevice,
        families: &[&'static dyn ProductFamily],
        defaults: &EditorDefaults,
    ) -> Result<(TabId, bool), String> {
        if let Some(entry) = self.entries.iter().find(|entry| {
            entry.device.as_ref().is_some_and(|tab| {
                tab.device.key == device.key && tab.connection == Connection::Present
            })
        }) {
            self.active = Some(entry.id);
            return Ok((entry.id, false));
        }
        let dismissed = self.dismissed_key(&device.key).cloned();
        let parked = self.parked.remove(&device.key).or_else(|| {
            let previous = dismissed.as_ref()?;
            self.parked
                .get(previous)
                .filter(|entry| entry.reuses_library(&device))?;
            self.parked.remove(previous)
        });
        if let Some(mut entry) = parked {
            if let Some(key) = &dismissed {
                self.dismissed.remove(key);
            }
            let reuse = entry.reuses_library(&device);
            entry.device = Some(DeviceTab::present(device, reuse));
            let id = entry.id;
            self.entries.push(entry);
            self.active = Some(id);
            return Ok((id, false));
        }
        let family = families
            .iter()
            .copied()
            .find(|family| family.info().id == device.key.family_id)
            .ok_or_else(|| format!("No editor is registered for {}.", device.model))?;
        let id = self.open(family, defaults, TabSource::New)?;
        if let Some(key) = &dismissed {
            self.dismissed.remove(key);
        }
        let entry = self.entries.last_mut().expect("the device tab just opened");
        entry.device = Some(DeviceTab::present(device, false));
        Ok((id, true))
    }

    pub fn is_dismissed(&self, key: &DeviceKey) -> bool {
        self.dismissed_key(key).is_some()
    }

    fn dismissed_key(&self, key: &DeviceKey) -> Option<&DeviceKey> {
        self.dismissed.get(key).or_else(|| {
            // A VDI notice can change the guitar key within one USB attachment.
            let upstream = key.podxt_upstream()?;
            self.dismissed.iter().find(|previous| {
                previous.family_id == key.family_id
                    && previous.podxt_upstream().as_ref() == Some(&upstream)
            })
        })
    }

    pub fn index(&self, id: TabId) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == id)
    }

    pub fn close(&mut self, id: TabId) {
        let Some(index) = self.index(id) else {
            return;
        };
        let mut entry = self.entries.remove(index);
        if let Some(device) = &entry.device {
            let key = device.device.key.clone();
            self.dismissed.insert(key.clone());
            if device.connection == Connection::Present
                && matches!(device.device.support, DeviceSupport::Verified(_))
                && entry.has_session_library()
                && !entry.editor.dirty()
            {
                // Retain the document and library under their original key.
                entry.closing = false;
                entry.editor.observe_device(None);
                self.parked.insert(key, entry);
            }
        }
        if self.active == Some(id) {
            self.active = self
                .entries
                .get(index)
                .or_else(|| self.entries.last())
                .map(|entry| entry.id);
        }
    }

    pub fn poll_parked(&mut self, ctx: &egui::Context) {
        for entry in self.parked.values_mut() {
            entry.editor.poll(ctx);
        }
    }

    pub fn mark_presence_uncertain(&mut self) {
        for entry in &mut self.entries {
            if let Some(device) = &mut entry.device
                && device.connection == Connection::Present
            {
                device.connection = Connection::Uncertain;
                device.trace = None;
            }
        }
    }

    pub fn reconcile_devices(
        &mut self,
        detected: Vec<DetectedDevice>,
        families: &[&'static dyn ProductFamily],
        defaults: &EditorDefaults,
    ) -> Result<(), String> {
        let mut remaining: BTreeMap<_, _> = detected
            .into_iter()
            .map(|device| (device.key.clone(), device))
            .collect();
        self.dismissed.retain(|key| {
            remaining.contains_key(key)
                || key
                    .podxt_upstream()
                    .is_some_and(|upstream| remaining.contains_key(&upstream))
        });
        self.parked
            .retain(|key, entry| remaining.contains_key(key) || entry.session_library.is_some());
        let observed_keys: BTreeSet<_> = remaining.keys().cloned().collect();
        for (key, entry) in &mut self.parked {
            if !observed_keys.contains(key)
                && let Some(upstream) = key.podxt_upstream()
            {
                entry.reconcile_guitar_loss(observed_keys.contains(&upstream));
            }
        }
        for entry in &mut self.entries {
            let Some(device) = &entry.device else {
                continue;
            };
            if !observed_keys.contains(&device.device.key)
                && let Some(upstream) = device.device.key.podxt_upstream()
            {
                entry.reconcile_guitar_loss(observed_keys.contains(&upstream));
            }
            let device = entry.device.as_mut().expect("device tab");
            if device.connection == Connection::Disconnected {
                continue;
            }
            if let Some(present) = remaining.remove(&device.device.key) {
                if device.connection != Connection::Present
                    || device.device.support != present.support
                {
                    device.trace = None;
                }
                device.device = present;
                device.connection = Connection::Present;
                if device.device.pod_warning.is_some()
                    || matches!(
                        device.device.support,
                        DeviceSupport::UnverifiedGuitarFirmware(_)
                    )
                {
                    entry.session_library = None;
                    device.reused_session_library = false;
                }
            } else {
                // Keep the editor instance, including any uncommitted input the
                // family keeps outside its applied dirty state.
                self.disconnect_sequence += 1;
                device.connection = Connection::Disconnected;
                device.trace = None;
                device.disconnected_at = Some(self.disconnect_sequence);
                device.reused_session_library = false;
            }
        }
        for (key, device) in remaining {
            if let Some(previous) = self.dismissed_key(&key).cloned() {
                if previous != key
                    && let Some(entry) = self.parked.get_mut(&previous)
                {
                    entry.observe_library_identity(&device);
                }
                continue;
            }
            // A verified return on a new USB attachment can recover a parked RAM library.
            let parked = self.parked.iter().find_map(|(previous, entry)| {
                (previous != &key && previous.same_session_route(&key))
                    .then_some((previous.clone(), entry.reuses_library(&device)))
            });
            if let Some((previous, reuse)) = parked {
                if reuse {
                    let mut entry = self
                        .parked
                        .remove(&previous)
                        .expect("matched parked editor");
                    entry.device = Some(DeviceTab::present(device, true));
                    self.entries.push(entry);
                    continue;
                }
                if matches!(
                    device.support,
                    DeviceSupport::IdentityPending | DeviceSupport::PresenceUncertain
                ) {
                    continue;
                }
                if let Some(entry) = self.parked.get_mut(&previous) {
                    entry.observe_library_identity(&device);
                }
            }
            let recent = self
                .entries
                .iter_mut()
                .filter_map(|entry| {
                    let previous = entry.device.as_ref()?;
                    if entry.closing || previous.device.key.family_id != key.family_id {
                        return None;
                    }
                    let same_route = previous.device.key.same_session_route(&key);
                    if !same_route && entry.has_session_library() {
                        return None;
                    }
                    Some(((same_route, previous.disconnected_at?), entry))
                })
                .max_by_key(|(priority, _)| *priority);
            if let Some((_, entry)) = recent {
                // Keep the old tab offline while an automatic identity is pending.
                if !matches!(
                    device.support,
                    DeviceSupport::Verified(_)
                        | DeviceSupport::FileEditingOnly
                        | DeviceSupport::UnverifiedGuitarFirmware(_)
                ) {
                    continue;
                }
                entry.observe_library_identity(&device);
                let reuse = entry.reuses_library(&device);
                entry.device = Some(DeviceTab::present(device, reuse));
                continue;
            }
            let active = self.active;
            let had_tabs = !self.entries.is_empty();
            self.open_device(device, families, defaults)?;
            // Keep the current workspace selection when editors are open.
            if had_tabs {
                self.active = active;
            }
        }
        Ok(())
    }
}

pub(super) use variax_workbench::open_candidate;
