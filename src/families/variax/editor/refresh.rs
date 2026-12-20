use super::diagnostics::{
    self, Command, Decision, Dialog, Disposition, EditorAction, Operation, WidgetInput,
};
use super::{
    EditorDocument, EditorServices, FamilyTab, GuitarPending, LibraryOrigin, OpenDestination,
    VariaxEditor, egui, live_attachment::Attachment,
};
use crate::editor::{
    detection::DeviceKey,
    tabs::{DeviceEvent, DeviceTab, SyncAdmission, SyncRetry, SyncUpdate},
};
use line6_devices::family::variax::{self, Restore, editor_library::PlaybackFailure};
#[cfg(test)]
use line6_devices::session::RouteClass;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, SystemTime},
};
use variax_workbench::editor_download::variax_restore_notice as restore_notice;
use variax_workbench::session_log::{
    CompletedVariaxFetch, ConnectionOutcome, ConnectionReason, ConnectionRoute, ConnectionStage,
};
use variax_workbench::{
    bundle::BundleFile,
    hardware_gates::{Gate, is_locked},
    variax_editor_library::{Action as TransferAction, Transfer},
};

const REFRESH_PREREQUISITES: [Gate; 4] = [
    Gate::OsDiscovery,
    Gate::IdentityRequest,
    Gate::CurrentSettingsRead,
    // Retain the existing allowance for the bank-name read (0x6D).
    Gate::StoreRestore,
];

mod native;
#[cfg(test)]
mod paired_sweep_fixture;

#[derive(Clone, Copy)]
struct DownloadRoute {
    #[cfg(test)]
    download_on_connect: bool,
}

type RouteCapability = Result<DownloadRoute, &'static str>;

struct Capture {
    bundle: BundleFile,
    playback: CapturePlayback,
    release_error: Option<String>,
}

#[cfg_attr(
    any(
        test,
        not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
    ),
    allow(dead_code)
)]
enum CapturePlayback {
    CheckedReturn(Restore),
    EditorRefresh(Option<variax::Preset>),
    ConnectionRefresh {
        selection: variax::editor_library::StartupSelection,
        starting: Box<variax::PresetMetadata>,
        settings: Box<variax::backup::LoadedVariax>,
        bank_names: usize,
        playback_failure: Option<PlaybackFailure>,
    },
    BackupSaved,
}

impl Capture {
    fn diagnostic(&self) -> Option<String> {
        match &self.playback {
            CapturePlayback::CheckedReturn(restore) => {
                cleanup_diagnostic(restore, self.release_error.as_deref())
            }
            _ => self.release_error.clone(),
        }
    }
}

#[derive(Debug)]
struct ReadFailure {
    message: String,
    diagnostic: Option<String>,
    retry: Option<SyncRetry>,
}

impl ReadFailure {
    fn retry(reason: SyncRetry) -> Self {
        Self {
            message: match reason {
                SyncRetry::IdentitySilent => "No reply to the guitar identity request.",
                SyncRetry::IdentityIncompleteReply | SyncRetry::IdentityIncompleteSecondReply => {
                    "The guitar identity reply was incomplete."
                }
                SyncRetry::RouteBusy => "The guitar control route is busy.",
                SyncRetry::VerificationInterrupted => "The guitar verification was interrupted.",
            }
            .into(),
            diagnostic: None,
            retry: Some(reason),
        }
    }
}

impl From<String> for ReadFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            diagnostic: None,
            retry: None,
        }
    }
}

impl From<&str> for ReadFailure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

type ReadResult = Result<Capture, ReadFailure>;
type ReadLibrary = fn(&Attachment, &AtomicBool, &AtomicUsize) -> ReadResult;

enum ReadKind {
    Checked,
    Transfer(
        #[cfg_attr(
            any(
                test,
                not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
            ),
            allow(dead_code)
        )]
        Box<Transfer>,
    ),
    Connection {
        #[cfg_attr(
            not(any(test, target_os = "linux", target_os = "macos", target_os = "windows")),
            allow(dead_code)
        )]
        preferences: Option<PathBuf>,
    },
}

#[derive(Clone)]
struct Attempt {
    attachment: DeviceKey,
    id: u64,
    trace: Operation,
    route: ConnectionRoute,
}

impl PartialEq for Attempt {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.attachment == other.attachment
    }
}

impl Eq for Attempt {}

struct DocumentView {
    bytes: Option<Vec<u8>>,
    selection: Option<(usize, usize)>,
    source: Option<PathBuf>,
    history: Option<(bool, bool, bool)>,
}

impl DocumentView {
    fn capture(editor: &VariaxEditor) -> Self {
        Self {
            bytes: editor.document.as_ref().map(|doc| doc.as_bytes().to_vec()),
            selection: editor.document.as_ref().and_then(EditorDocument::selection),
            source: editor.source_path.clone(),
            history: Self::history(editor),
        }
    }

    fn history(editor: &VariaxEditor) -> Option<(bool, bool, bool)> {
        editor
            .document
            .as_ref()
            .map(|doc| (doc.is_dirty(), doc.can_undo(), doc.can_redo()))
    }

    fn still_open(&self, editor: &VariaxEditor) -> bool {
        self.bytes.as_deref() == editor.document.as_ref().map(EditorDocument::as_bytes)
            && self.selection == editor.document.as_ref().and_then(EditorDocument::selection)
            && self.source == editor.source_path
            && self.history == Self::history(editor)
    }
}

struct DownloadedLibrary {
    bundle: BundleFile,
    settings: Option<Arc<variax::backup::LoadedVariax>>,
    position: Option<(usize, usize)>,
    working: Option<(
        Option<usize>,
        variax_workbench::preset::PresetFile,
        Option<u8>,
    )>,
    captured_at: SystemTime,
    attachment: DeviceKey,
    provenance: CompletedVariaxFetch,
}

impl DownloadedLibrary {
    fn document(&self) -> Result<EditorDocument, String> {
        let mut document =
            EditorDocument::from_bundle(self.bundle.clone(), "Downloaded Variax library".into())?;
        if let Some((bank, preset, matches)) = &self.working {
            document.show_working_buffer(*bank, preset.clone(), *matches)?;
        } else if let Some((bank, slot)) = self.position {
            document.select(bank, slot)?;
        } else {
            return Err("The download has no working buffer or selected slot.".into());
        }
        Ok(document)
    }

    fn origin(&self) -> LibraryOrigin {
        LibraryOrigin::AttachedDownload(self.captured_at, self.attachment.clone())
    }

    fn is_open(&self, origin: Option<&LibraryOrigin>) -> bool {
        matches!(origin, Some(LibraryOrigin::AttachedDownload(time, key))
            if *time == self.captured_at && *key == self.attachment)
    }
}

struct Worker {
    attempt: Attempt,
    replace: Option<DocumentView>,
    stop: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    acquired: Option<Arc<AtomicBool>>,
    thread: JoinHandle<ReadResult>,
}

#[derive(Default)]
pub(super) struct Refresh {
    attachment: Option<Attachment>,
    last_verified: Option<DeviceKey>,
    verification_missing: bool,
    #[cfg(test)]
    route_fixture: Option<RouteClass>,
    #[cfg(test)]
    attempted: Option<DeviceKey>,
    active: Option<Attempt>,
    next_attempt: u64,
    latest_download: Option<DownloadedLibrary>,
    blocked_automatic_route: Option<DeviceKey>,
    #[cfg(test)]
    explicit_download_required: bool,
    #[cfg(test)]
    auto_source: Option<ReadLibrary>,
    #[cfg(test)]
    test_trigger: Option<Operation>,
    confirmation: Option<(ReadLibrary, Operation, bool)>,
    worker: Option<Worker>,
    sync_result: Option<Result<(), ReadFailure>>,
    warning: Option<DeviceEvent>,
    local_cleanup_failed: bool,
}

impl Refresh {
    pub(super) fn observe(&mut self, device: Option<&DeviceTab>, trace: Option<&Operation>) {
        let was_unverified = self.verification_missing;
        self.verification_missing = device.is_some_and(|tab| {
            matches!(
                tab.device.support,
                crate::editor::detection::DeviceSupport::PresenceUncertain
            )
        });
        let attachment = device.and_then(Attachment::verified);
        #[cfg(test)]
        if self.attachment != attachment {
            self.test_trigger = trace.cloned();
        }
        #[cfg(test)]
        if device.is_none_or(|tab| tab.connection == crate::editor::tabs::Connection::Disconnected)
        {
            self.attempted = None;
        }
        if self.attachment != attachment {
            self.cancel();
            self.active = None;
            if let Some((_, trace, _)) = self.confirmation.take()
                && let Some(previous) = &self.attachment
            {
                trace.connection_reason(
                    previous.diagnostic_route(),
                    ConnectionStage::Publication,
                    ConnectionOutcome::Stale,
                    ConnectionReason::VerificationLost,
                );
            }
            if let Some(new_attachment) = &attachment {
                if let Some(trace) = trace {
                    let route = new_attachment.diagnostic_route();
                    if self.last_verified.as_ref() == Some(&new_attachment.key) {
                        if was_unverified {
                            trace.connection_reason(
                                route,
                                ConnectionStage::Publication,
                                ConnectionOutcome::Verified,
                                ConnectionReason::VerificationLost,
                            );
                        }
                    } else if device.is_some_and(DeviceTab::reuses_session_library)
                        && let Some(download) = &self.latest_download
                        && download.attachment != new_attachment.key
                    {
                        trace.variax_library_reused(route, &download.provenance);
                    }
                }
                self.last_verified = Some(new_attachment.key.clone());
            }
            self.attachment = attachment;
        }
    }

    #[cfg(test)]
    pub(super) fn require_explicit_download(&mut self) {
        // A historical library previously suppressed automatic downloads.
        // Keep that behavior when it is skipped during device-tab startup.
        self.explicit_download_required = true;
    }

    pub(super) fn keep_open_document(&mut self) {
        if let Some(worker) = &mut self.worker {
            worker.replace = None;
        }
    }

    fn accepts(&self, attempt: &Attempt) -> bool {
        self.active.as_ref() == Some(attempt)
            && self.attachment.as_ref().is_some_and(|attachment| {
                attachment.key == attempt.attachment && attachment.current_for_companion()
            })
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn connection_read_active(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.acquired.is_some())
    }

    pub(super) fn confirming(&self) -> bool {
        self.confirmation.is_some()
    }

    pub(super) fn cancel(&self) {
        if let Some(worker) = &self.worker {
            worker.stop.store(true, Ordering::Relaxed);
        }
    }

    fn start(
        &mut self,
        read: ReadLibrary,
        replace: Option<DocumentView>,
        trace: Operation,
        kind: ReadKind,
    ) -> Result<(), String> {
        let managed = matches!(kind, ReadKind::Connection { .. });
        let kind = Arc::new(kind);
        let attachment = self
            .attachment
            .clone()
            .ok_or("The verified Variax attachment is no longer available.")?;
        self.next_attempt += 1;
        let route = attachment.diagnostic_route();
        let attempt = Attempt {
            attachment: attachment.key.clone(),
            id: self.next_attempt,
            trace,
            route,
        };
        let worker_trace = attempt.trace.clone();
        if !managed {
            attempt
                .trace
                .connection(route, ConnectionStage::Startup, ConnectionOutcome::Started);
        }
        #[cfg(test)]
        {
            self.attempted = Some(attachment.key.clone());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let worker_stop = stop.clone();
        let worker_progress = progress.clone();
        let acquired = managed.then(|| Arc::new(AtomicBool::new(false)));
        let worker_acquired = acquired.clone();
        let thread = std::thread::Builder::new()
            .name("variax-refresh".into())
            .spawn(move || {
                #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
                if let Some(result) = read_on_companion(
                    &attachment,
                    &worker_stop,
                    &worker_progress,
                    &worker_acquired,
                    &worker_trace,
                    kind.clone(),
                ) {
                    return result;
                }
                if let Some(acquired) = worker_acquired.as_deref() {
                    #[cfg(all(
                        not(test),
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    ))]
                    return worker_trace.observe_device(|| {
                        read_library_with_wait(
                            &attachment,
                            &worker_stop,
                            &worker_progress,
                            Some(acquired),
                            &kind,
                        )
                    });
                    #[cfg(any(
                        test,
                        not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
                    ))]
                    acquired.store(true, Ordering::Release);
                }
                #[cfg(all(
                    not(test),
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                ))]
                if !matches!(*kind, ReadKind::Checked) {
                    return worker_trace.observe_device(|| {
                        read_library_with_wait(
                            &attachment,
                            &worker_stop,
                            &worker_progress,
                            None,
                            &kind,
                        )
                    });
                }
                #[cfg(any(
                    test,
                    not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
                ))]
                if matches!(*kind, ReadKind::Transfer(_)) {
                    return Err("No Variax librarian transfer adapter is available.".into());
                }
                worker_trace.observe_device(|| read(&attachment, &worker_stop, &worker_progress))
            })
            .map_err(|error| {
                attempt.trace.connection_reason(
                    route,
                    ConnectionStage::Publication,
                    ConnectionOutcome::Failed,
                    ConnectionReason::SpawnRefused,
                );
                format!("Could not start Variax Refresh: {error}")
            })?;
        self.sync_result = None;
        self.active = Some(attempt.clone());
        self.worker = Some(Worker {
            attempt,
            replace,
            stop,
            progress,
            acquired,
            thread,
        });
        Ok(())
    }
}

impl Drop for Refresh {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            crate::editor::worker_release::defer(worker.thread);
        }
    }
}

impl VariaxEditor {
    pub(super) fn connected_library_attachment(&self) -> Option<&DeviceKey> {
        self.refresh
            .attachment
            .as_ref()
            .filter(|_| !self.follow.disconnected())
            .map(|attachment| &attachment.key)
    }

    pub(super) fn download_target_ready(&self) -> bool {
        self.refresh.attachment.is_some()
            && !self.follow.disconnected()
            && !self.device_sync.stopped_after_store()
    }

    pub(super) fn download_button(&mut self, ui: &mut egui::Ui) -> egui::Response {
        self.draw_download_button(
            ui,
            read_library,
            TransferAction::Refresh.refusal().is_none(),
        )
    }

    fn draw_download_button(
        &mut self,
        ui: &mut egui::Ui,
        read: ReadLibrary,
        playback: bool,
    ) -> egui::Response {
        let capability = self.download_capability();
        let button = ui.add_enabled(
            capability.is_ok() && self.download_menu_available(),
            egui::Button::new("Download from guitar…")
                .min_size(egui::vec2(0.0, super::theme::TARGET)),
        );
        if self.refresh.attachment.is_some()
            && let Err(reason) = capability
        {
            ui.weak(reason);
        }
        let button = button.on_hover_text(
            "Read the guitar library. The guitar temporarily switches presets during the download.",
        );
        if let Some(input) = variax_workbench::ui::interaction::button_input(&button) {
            let trace = diagnostics::action(
                EditorAction::Command {
                    command: Command::Download,
                    input,
                },
                Disposition::Accepted,
            );
            if self.wait_for_live_send() {
                trace.variax_editor(
                    EditorAction::Command {
                        command: Command::Download,
                        input,
                    },
                    Disposition::Blocked,
                );
            } else {
                self.request_refresh(read, trace, playback);
            }
        }
        button
    }

    fn download_capability(&self) -> RouteCapability {
        let attachment = self
            .refresh
            .attachment
            .as_ref()
            .ok_or("Verify the guitar connection before downloading.")?;
        #[cfg(test)]
        let editor_route = self
            .refresh
            .route_fixture
            .unwrap_or_else(|| native::route(attachment));
        #[cfg(not(test))]
        let editor_route = native::route(attachment);
        let route = native::capability(attachment, editor_route)?;
        if is_locked(Gate::FullBackupRead) || REFRESH_PREREQUISITES.into_iter().any(is_locked) {
            return Err(
                "Guitar download is disabled in this build. Open a saved library for offline editing.",
            );
        }
        Ok(route)
    }

    fn can_request_download(&self) -> bool {
        self.download_menu_available() && !self.live_edit.busy()
    }

    fn download_menu_available(&self) -> bool {
        self.download_target_ready()
            && !self.is_reading()
            && !self.opening_file
            && !self.live_edit.shows_operation_progress()
            && !self.blocking_prompt()
    }

    fn request_refresh(&mut self, read: ReadLibrary, trace: Operation, playback: bool) {
        if !self.can_request_download() || self.download_capability().is_err() {
            trace.connection(
                ConnectionRoute::Unspecified,
                ConnectionStage::Publication,
                ConnectionOutcome::Unavailable,
            );
        } else if playback {
            if self.has_modified_guitar_rows() {
                self.refresh.confirmation = Some((read, trace, playback));
            } else {
                let replace = self.has_current_guitar_library() || self.untouched_startup_view();
                self.start_refresh(read, replace, trace, playback);
            }
        } else if self.has_historical_guitar_library() {
            self.start_refresh(read, false, trace, playback);
        } else if FamilyTab::dirty(self) {
            self.refresh.confirmation = Some((read, trace, playback));
        } else {
            self.start_refresh(read, self.untouched_startup_view(), trace, playback);
        }
    }

    fn prepare_librarian_transfer(&self, destination: Option<PathBuf>) -> Result<Transfer, String> {
        let document = self.document.as_ref();
        let synchronized = document
            .filter(|_| self.has_current_guitar_library())
            .and_then(|document| {
                let (bank, slot) = document.selection()?;
                if destination.is_some() && document.slot_is_unsent(bank, slot) {
                    return None;
                }
                variax::Preset::new(bank.try_into().ok()?, slot.try_into().ok()?)
            });
        let default;
        let model = if let Some(model) = document.and_then(EditorDocument::selected_preset) {
            model
        } else {
            default = super::PresetFile::default_legacy_model_with_author("")?;
            &default
        };
        Transfer::prepare(
            self.preferences_path.as_deref(),
            model,
            synchronized,
            destination,
        )
    }

    pub(super) fn backup_bundle_button(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) {
        let refusal = TransferAction::SaveBackupBundle.refusal();
        let button = ui.add_enabled(
            refusal.is_none()
                && self.download_menu_available()
                && self.download_capability().is_ok(),
            egui::Button::new("Save Backup Bundle…"),
        );
        if let Some(reason) = refusal {
            button.on_disabled_hover_text(reason);
        } else if let Some(trace) = diagnostics::command_button(&button, Command::SaveBackupBundle)
        {
            if self.wait_for_live_send() {
                trace.variax_editor(
                    EditorAction::Command {
                        command: Command::SaveBackupBundle,
                        input: WidgetInput::Other,
                    },
                    Disposition::Blocked,
                );
                return;
            }
            use variax_workbench::rig_check::record::{unix_now, utc_stamp};
            let request = super::PickRequest::SaveWorkbenchFile {
                name: format!("Variax backup {}.vwb", utc_stamp(unix_now())),
                extension: "vwb".into(),
            };
            Self::with_operation(&trace, || {
                diagnostics::request_picker(
                    services,
                    ui.ctx(),
                    request,
                    Command::SaveBackupBundle,
                    |editor: &mut VariaxEditor, path, _| {
                        let Some(path) = path else {
                            return Disposition::Cancelled;
                        };
                        if !editor.can_request_download() || editor.download_capability().is_err() {
                            return Disposition::Blocked;
                        }
                        let result =
                            editor
                                .prepare_librarian_transfer(Some(path))
                                .and_then(|transfer| {
                                    editor.refresh.start(
                                        read_library,
                                        None,
                                        diagnostics::begin(),
                                        ReadKind::Transfer(Box::new(transfer)),
                                    )
                                });
                        match result {
                            Ok(()) => {
                                editor.error = None;
                                editor.status.clear();
                                Disposition::Queued
                            }
                            Err(error) => {
                                editor.error = Some(error);
                                Disposition::Failed
                            }
                        }
                    },
                )
            });
            ui.close();
        }
    }

    fn untouched_startup_view(&self) -> bool {
        !FamilyTab::dirty(self)
            && !self.opening_file
            && self.source_path.is_none()
            && self.parked_library.is_none()
            && self.name_draft.is_none()
            && self.author_draft.is_none()
            && self.document.as_ref().is_none_or(|document| {
                matches!(self.library_origin, Some(LibraryOrigin::Factory))
                    && !document.can_undo()
                    && !document.can_redo()
            })
    }

    fn start_refresh(
        &mut self,
        read: ReadLibrary,
        replace: bool,
        trace: Operation,
        playback: bool,
    ) {
        let replace = (replace
            && !self.opening_file
            && self.name_draft.is_none()
            && self.author_draft.is_none())
        .then(|| DocumentView::capture(self));
        let transfer = playback
            .then(|| self.prepare_librarian_transfer(None))
            .transpose();
        match transfer.and_then(|transfer| {
            self.refresh.start(
                read,
                replace,
                trace,
                transfer.map_or(ReadKind::Checked, |transfer| {
                    ReadKind::Transfer(Box::new(transfer))
                }),
            )
        }) {
            Ok(()) => {
                self.error = None;
                self.status.clear();
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn refresh_confirmation(&mut self, ctx: &egui::Context) {
        let Some((_, _, original)) = self.refresh.confirmation.as_ref() else {
            return;
        };
        let original = *original;
        let dialog = egui::Modal::new(egui::Id::new("variax-refresh-confirmation")).show(ctx, |ui| {
            ui.heading("Replace unsaved changes?");
            ui.label(if original {
                "Refresh overwrites the modified models with the stored guitar settings."
            } else {
                "Download reads the stored presets and bank names. Choose whether to keep this document or replace it after a successful download."
            });
            ui.horizontal(|ui| {
                use variax_workbench::ui::interaction::button_input;
                let cancel = ui.button(if original { "No" } else { "Keep editing" });
                let download = (!original).then(|| ui.button("Download and keep current document"));
                let replace = ui.button(if original { "Yes" } else { "Download and replace" });
                (button_input(&cancel), download.as_ref().and_then(button_input), button_input(&replace))
            }).inner
        });
        let (cancel, download, replace) = dialog.inner;
        let decision = replace
            .map(|input| (Some(true), input))
            .or_else(|| download.map(|input| (Some(false), input)))
            .or_else(|| cancel.map(|input| (None, input)))
            .or_else(|| diagnostics::modal_dismissal(&dialog).map(|input| (None, input)));
        if let Some((replace, input)) = decision {
            self.confirm_refresh(replace, input);
        }
    }

    fn confirm_refresh(&mut self, replace: Option<bool>, input: WidgetInput) {
        if let Some((read, trace, playback)) = self.refresh.confirmation.take() {
            let allowed = self.can_request_download() && self.download_capability().is_ok();
            let outcome = match replace {
                Some(_) if allowed => Disposition::Accepted,
                Some(_) => Disposition::Blocked,
                None => Disposition::Cancelled,
            };
            trace.variax_editor(
                EditorAction::Decision {
                    dialog: Dialog::Download,
                    decision: match replace {
                        Some(true) => Decision::ReplaceDocument,
                        Some(false) => Decision::KeepDocument,
                        None => Decision::Cancel,
                    },
                    input,
                },
                outcome,
            );
            if let Some(replace) = replace
                && allowed
            {
                self.start_refresh(read, replace, trace, playback);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn start_automatic_download(&mut self) {
        #[cfg(test)]
        let Some(read) = self.refresh.auto_source else {
            return;
        };
        if !self
            .download_capability()
            .is_ok_and(|route| route.download_on_connect)
            || self.refresh.explicit_download_required
            || !self.download_target_ready()
            || self.is_reading()
            || self.live_edit.busy()
            || self.blocking_prompt()
            || !self.untouched_startup_view()
            || self
                .refresh
                .attachment
                .as_ref()
                .is_none_or(|attachment| self.refresh.attempted.as_ref() == Some(&attachment.key))
        {
            return;
        }
        // Workbench 1.75 refreshed a missing bundle on connect. The editor
        // here starts only the library read and does not send an edit buffer.
        self.start_refresh(
            read,
            true,
            self.refresh
                .test_trigger
                .clone()
                .unwrap_or_else(diagnostics::begin),
            false,
        );
    }

    pub(super) fn has_session_library(&self) -> bool {
        self.refresh.latest_download.is_some()
    }

    pub(super) fn has_current_download(&self) -> bool {
        self.refresh
            .latest_download
            .as_ref()
            .is_some_and(|download| {
                self.connected_library_attachment() == Some(&download.attachment)
            })
    }

    pub(super) fn connection_sync_admission(&self, consent: bool) -> SyncAdmission {
        if self.has_current_download() {
            return SyncAdmission::Complete;
        }
        if self
            .refresh
            .blocked_automatic_route
            .as_ref()
            .is_some_and(|blocked| {
                self.connected_library_attachment()
                    .is_some_and(|key| blocked.same_session_route(key))
            })
        {
            return SyncAdmission::Blocked(
                "Earlier guitar download could not verify preset return or cleanup. Check the guitar before retrying.",
            );
        }
        if let Err(reason) = self.download_capability() {
            return SyncAdmission::Unavailable(reason);
        }
        #[cfg(test)]
        if self.refresh.auto_source.is_none() {
            return SyncAdmission::Unavailable("No simulated Variax library reader is configured.");
        }
        // The shared sweep temporarily selects stored presets on all current routes.
        if !consent {
            return SyncAdmission::Consent(
                "Download the guitar library? The guitar will temporarily switch presets. Workbench restores the starting working settings when playback is available.",
            );
        }
        if !self.can_request_download() {
            return SyncAdmission::Busy;
        }
        SyncAdmission::Ready(
            variax::Preset::all()
                .count()
                .try_into()
                .expect("Variax presets"),
        )
    }

    pub(super) fn start_connection_sync(&mut self, trace: &Operation) -> Result<(), String> {
        #[cfg(test)]
        let read = self
            .refresh
            .auto_source
            .ok_or("No simulated Variax reader.")?;
        #[cfg(not(test))]
        let read = read_library;
        let replace = self
            .untouched_startup_view()
            .then(|| DocumentView::capture(self));
        self.refresh.start(
            read,
            replace,
            trace.clone(),
            ReadKind::Connection {
                preferences: self.preferences_path.clone(),
            },
        )?;
        self.error = None;
        self.status.clear();
        Ok(())
    }

    pub(super) fn connection_sync_update(&mut self) -> Option<SyncUpdate> {
        if let Some(result) = self.refresh.sync_result.take() {
            return Some(match result {
                Err(failure) if failure.retry.is_some() => {
                    SyncUpdate::Retry(failure.retry.expect("retry reason"))
                }
                result => SyncUpdate::Finished(result.map_err(|failure| failure.message)),
            });
        }
        let worker = self.refresh.worker.as_ref()?;
        let acquired = worker.acquired.as_deref()?;
        Some({
            if self.refresh.accepts(&worker.attempt) && acquired.load(Ordering::Acquire) {
                SyncUpdate::Reading(worker.progress.load(Ordering::Relaxed))
            } else {
                SyncUpdate::WaitingForRig
            }
        })
    }

    pub(super) fn local_sync_phase(
        &self,
    ) -> Option<crate::editor::shell::sync_presentation::Phase> {
        use crate::editor::shell::sync_presentation::Phase;
        let worker = self
            .refresh
            .worker
            .as_ref()
            .filter(|worker| worker.acquired.is_none())?;
        Some(if worker.stop.load(Ordering::Acquire) {
            Phase::Cancelling
        } else {
            Phase::Reading {
                done: worker.progress.load(Ordering::Relaxed),
                total: variax::Preset::all().count(),
            }
        })
    }

    pub(super) fn local_sync_cleanup_failed(&self) -> bool {
        self.refresh.local_cleanup_failed
    }

    pub(super) fn cancel_local_sync(&mut self) {
        self.refresh.local_cleanup_failed = false;
        self.refresh.cancel();
    }

    pub(super) fn permit_connection_retry(&mut self) {
        self.refresh.blocked_automatic_route = None;
    }

    pub(super) fn cancel_connection_sync(&self) {
        if self
            .refresh
            .worker
            .as_ref()
            .is_some_and(|worker| worker.acquired.is_some())
        {
            self.refresh.cancel();
        }
    }

    pub(super) fn take_refresh_warning(&mut self) -> Option<DeviceEvent> {
        self.refresh.warning.take()
    }

    pub(super) fn reconnect_source(
        &self,
    ) -> Option<(Attachment, Arc<variax::backup::LoadedVariax>)> {
        Some((
            self.refresh.attachment.clone()?,
            self.refresh.latest_download.as_ref()?.settings.clone()?,
        ))
    }

    pub(super) fn accept_reconnected_library(&mut self, key: &DeviceKey) {
        if let Some(download) = &mut self.refresh.latest_download {
            let is_open = download.is_open(self.library_origin.as_ref());
            download.attachment = key.clone();
            if is_open {
                self.library_origin = Some(download.origin());
            }
        } else if let Some(LibraryOrigin::AttachedDownload(_, attachment)) =
            &mut self.library_origin
        {
            *attachment = key.clone();
        }
    }

    pub(super) fn remember_sent_bank_names(&mut self, banks: &[u8]) -> Result<(), String> {
        let Some(download) = &mut self.refresh.latest_download else {
            return Ok(());
        };
        let Some(document) = &self.document else {
            return Ok(());
        };
        for bank in banks {
            let index = usize::from(*bank);
            let name = &document
                .banks()
                .and_then(|banks| banks.get(index))
                .ok_or("Bank is no longer in the open library.")?
                .name;
            download.bundle = download.bundle.with_renamed_bank(index, name)?;
            if let Some(settings) = &mut download.settings {
                for (bank_index, bank_name) in &mut Arc::make_mut(settings).bank_names {
                    if *bank_index == *bank {
                        bank_name.name = name.trim_end_matches([' ', '\0']).to_owned();
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn update_reconnect_settings(
        &mut self,
        metadata: &[(variax::Preset, variax::PresetMetadata)],
        names: &[(usize, String)],
        uncertain: bool,
    ) {
        let Some(download) = &mut self.refresh.latest_download else {
            return;
        };
        if uncertain {
            download.settings = None;
        } else if let Some(settings) = &mut download.settings {
            let settings = Arc::make_mut(settings);
            for (position, value) in metadata {
                if let Some((_, stored)) = settings
                    .presets
                    .iter_mut()
                    .find(|(stored, _)| stored == position)
                {
                    *stored = value.clone();
                }
            }
            for (bank, name) in names {
                if let Some((_, stored)) = settings
                    .bank_names
                    .iter_mut()
                    .find(|(stored, _)| usize::from(*stored) == *bank)
                {
                    stored.name = name.trim_end_matches([' ', '\0']).to_owned();
                }
            }
        }
    }

    pub(super) fn poll_refresh(&mut self, ctx: &egui::Context) {
        let Some(worker) = &self.refresh.worker else {
            return;
        };
        if !worker.thread.is_finished() {
            if self.refresh.accepts(&worker.attempt) {
                self.status.clear();
            }
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }
        let worker = self.refresh.worker.take().expect("finished worker");
        let joined = worker.thread.join();
        if worker.acquired.is_none() {
            self.refresh.local_cleanup_failed = match &joined {
                Err(_) => true,
                Ok(Ok(capture)) => capture.diagnostic().is_some(),
                Ok(Err(failure)) => failure.diagnostic.is_some(),
            };
        }
        let result = joined
            .unwrap_or_else(|_| Err("The Variax Refresh worker stopped unexpectedly.".into()));
        let result = self.finish_refresh(
            worker.attempt,
            worker.stop.load(Ordering::Relaxed),
            worker.replace,
            result,
        );
        if worker.acquired.is_some() {
            self.refresh.sync_result = Some(result);
        } else if let Err(failure) = result
            && failure.retry.is_some()
        {
            self.error = Some(failure.message);
            self.status = variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE.into();
        }
    }

    fn finish_refresh(
        &mut self,
        attempt: Attempt,
        cancelled: bool,
        replace: Option<DocumentView>,
        result: ReadResult,
    ) -> Result<(), ReadFailure> {
        let obsolete = !self.refresh.accepts(&attempt);
        let publish = |outcome| {
            attempt
                .trace
                .connection(attempt.route, ConnectionStage::Publication, outcome)
        };
        let disconnected = self.follow.disconnected();
        let diagnostic = match &result {
            Ok(capture) => capture.diagnostic(),
            Err(failure) => failure.diagnostic.clone(),
        };
        if let Some(message) = diagnostic {
            self.refresh.blocked_automatic_route = Some(attempt.attachment.clone());
            if obsolete || disconnected || cancelled {
                self.refresh.warning = Some(DeviceEvent::GuitarCleanupWarning {
                    attachment: attempt.attachment.clone(),
                    message,
                });
            }
        }
        if obsolete {
            attempt.trace.connection_reason(
                attempt.route,
                ConnectionStage::Publication,
                ConnectionOutcome::Stale,
                ConnectionReason::StaleAttempt,
            );
            return match result {
                Err(failure) if failure.diagnostic.is_some() => Err(failure),
                Ok(capture) if capture.diagnostic().is_some() => {
                    Err(capture.diagnostic().expect("cleanup diagnostic").into())
                }
                Ok(_) => Err(ReadFailure::retry(SyncRetry::VerificationInterrupted)),
                Err(failure) => Err(failure),
            };
        }
        self.refresh.active = None;
        if disconnected {
            attempt.trace.connection_reason(
                attempt.route,
                ConnectionStage::Publication,
                ConnectionOutcome::Detached,
                ConnectionReason::ObservedDetach,
            );
            self.status = variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE.into();
            return Err("The guitar disconnected during download.".into());
        }
        let mut playback_warning = None;
        let mut startup = None;
        let mut retained_settings = None;
        let mut bank_name_count = variax::BANKS.len();
        let result = result.and_then(|capture| {
            if let Some(diagnostic) = capture.diagnostic() {
                return Err(diagnostic.into());
            }
            let (position, stored_preset_recalled) = match capture.playback {
                CapturePlayback::CheckedReturn(Restore::Switched { to, verified: true }) => {
                    (Some(to), true)
                }
                CapturePlayback::CheckedReturn(restore) => {
                    return Err(restore_notice(&restore).into());
                }
                CapturePlayback::EditorRefresh(position) => (position, false),
                CapturePlayback::ConnectionRefresh {
                    selection, starting, settings, bank_names, playback_failure
                } => {
                    bank_name_count = bank_names;
                    retained_settings = Some(Arc::new(*settings));
                    attempt.trace.variax_startup_selection(selection);
                    startup = Some((selection, starting));
                    if let Some(failure) = playback_failure {
                        let (reason, message) = match failure {
                            PlaybackFailure::Recall(_) => (
                                ConnectionReason::WorkingBufferRestoreFailed,
                                "Could not restore the guitar's working settings after the download.",
                            ),
                            PlaybackFailure::PostTask(_) => (
                                ConnectionReason::PostRefreshPlaybackFailed,
                                "Could not play the restored guitar settings after the download.",
                            ),
                        };
                        attempt.trace.connection_reason(
                            attempt.route,
                            ConnectionStage::PresetReturn,
                            ConnectionOutcome::Failed,
                            reason,
                        );
                        playback_warning = Some(message);
                    }
                    (None, false)
                }
                CapturePlayback::BackupSaved => return Ok(None),
            };
            Ok(Some((capture.bundle, position, stored_preset_recalled)))
        });
        if cancelled {
            publish(ConnectionOutcome::Cancelled);
            self.status = variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE.into();
            self.error = result
                .err()
                .filter(|failure| failure.retry.is_none())
                .map(|failure| failure.message);
            return Err(self
                .error
                .clone()
                .unwrap_or_else(|| "Guitar download cancelled.".into())
                .into());
        }

        if matches!(result, Ok(None)) {
            publish(ConnectionOutcome::Verified);
            self.error = None;
            self.status = "Saved the Variax backup bundle.".into();
            return Ok(());
        }
        if let Some((selection, _)) = &startup {
            let known = match selection {
                variax::editor_library::StartupSelection::Bank { slot, .. } => *slot,
                _ => None,
            };
            self.reconnect.remember_program(known);
        }
        let result = result.and_then(|capture| {
            let (bundle, position, stored_preset_recalled) = capture.expect("library capture");
            let mut position = position.map(|to| (usize::from(to.bank()), usize::from(to.slot())));
            let working = if let Some((selection, starting)) = startup {
                use variax::editor_library::StartupSelection;
                match selection {
                    StartupSelection::Bank {
                        slot: Some(slot), ..
                    } => {
                        position = Some((usize::from(slot.bank()), usize::from(slot.slot())));
                        None
                    }
                    other => {
                        let (bank, matches) = match other {
                            StartupSelection::Bank { bank, matches, .. } => {
                                (Some(usize::from(bank)), Some(matches))
                            }
                            _ => (None, None),
                        };
                        let metadata = variax_workbench::PresetMetadata::from_bytes(starting.raw)?;
                        let preset = variax_workbench::preset::PresetFile::from_metadata(
                            &metadata,
                            0x0007_0004,
                            0x0310_0000,
                        )?;
                        Some((bank, preset, matches))
                    }
                }
            } else {
                None
            };
            let download = DownloadedLibrary {
                bundle,
                settings: retained_settings,
                position,
                working,
                captured_at: SystemTime::now(),
                attachment: attempt.attachment,
                provenance: attempt.trace.complete_variax_fetch(attempt.route),
            };
            let document = download.document()?;
            Ok((download, document, stored_preset_recalled))
        });
        let (download, document, stored_preset_recalled) = match result {
            Ok(completed) => completed,
            Err(failure) if failure.retry.is_some() => {
                self.error = None;
                self.status = format!(
                    "Waiting to sync · {}",
                    failure.retry.expect("retry reason").reason()
                );
                return Err(failure);
            }
            Err(failure) => {
                attempt.trace.connection_reason(
                    attempt.route,
                    ConnectionStage::Publication,
                    ConnectionOutcome::Failed,
                    ConnectionReason::PublicationFailed,
                );
                self.error = Some(failure.message.clone());
                self.status = variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE.into();
                return Err(failure);
            }
        };

        let origin = download.origin();
        let attachment = download.attachment.clone();
        self.refresh.latest_download = Some(download);
        publish(ConnectionOutcome::Verified);
        self.refresh.blocked_automatic_route = None;
        #[cfg(test)]
        {
            self.refresh.explicit_download_required = false;
        }

        if replace.is_some_and(|view| view.still_open(self))
            && !self.opening_file
            && !self.blocking_prompt()
            && self.parked_library.is_none()
            && self.name_draft.is_none()
            && self.author_draft.is_none()
        {
            self.adopt_document(document, None);
            self.library_origin = Some(origin);
            if stored_preset_recalled {
                self.live_refresh_recalled(&attachment);
            }
            self.status = format!("Read 60 guitar presets and {bank_name_count} bank names.");
            self.hint_download_save();
        } else {
            self.status = format!(
                "Read 60 guitar presets and {bank_name_count} bank names. Choose Open downloaded library… before saving a .vwb file."
            );
        }
        if let Some(warning) = playback_warning {
            self.status.push(' ');
            self.status.push_str(warning);
            self.refresh.warning = Some(DeviceEvent::GuitarPlaybackWarning(warning));
        }
        self.error = None;
        Ok(())
    }

    pub(super) fn open_download_button(&mut self, ui: &mut egui::Ui) {
        if self
            .refresh
            .latest_download
            .as_ref()
            .is_none_or(|download| download.is_open(self.library_origin.as_ref()))
        {
            return;
        }
        let available = !self.is_reading()
            && !self.blocking_prompt()
            && !self.opening_file
            && self.name_draft.is_none()
            && self.author_draft.is_none()
            && self
                .parked_library
                .as_ref()
                .is_none_or(|library| !library.document.is_dirty());
        let open = ui.add_enabled(available, egui::Button::new("Open downloaded library…"));
        #[cfg(test)]
        self.slot_file_buttons
            .insert("open-downloaded-library", open.rect);
        if let Some(trace) = diagnostics::command_button(&open, Command::OpenDownloadedLibrary) {
            if self.wait_for_live_send() {
                trace.variax_editor(
                    EditorAction::Command {
                        command: Command::OpenDownloadedLibrary,
                        input: WidgetInput::Other,
                    },
                    Disposition::Blocked,
                );
                return;
            }
            Self::with_operation(&trace, || {
                if FamilyTab::dirty(self) {
                    self.pend(GuitarPending::Open(OpenDestination::Download));
                } else {
                    self.open_download();
                }
            });
        }
    }

    pub(super) fn open_download(&mut self) {
        let outcome = if let Some(download) = &self.refresh.latest_download {
            match download.document() {
                Ok(document) => {
                    let origin = download.origin();
                    self.reconnect.cancel();
                    self.adopt_document(document, None);
                    self.library_origin = Some(origin);
                    self.status = "Opened the downloaded Variax library.".into();
                    self.hint_download_save();
                    Disposition::Applied
                }
                Err(error) => {
                    self.error = Some(error);
                    Disposition::Failed
                }
            }
        } else {
            Disposition::Blocked
        };
        diagnostics::command_result(Command::OpenDownloadedLibrary, outcome);
    }

    fn hint_download_save(&mut self) {
        let hint = if self
            .document
            .as_ref()
            .and_then(EditorDocument::selection)
            .is_some()
        {
            " Choose Save As… to save a .vwb file."
        } else {
            " Select a bank preset, then choose Save As… to save a .vwb file."
        };
        self.status.push_str(hint);
    }
}

fn cleanup_diagnostic(restore: &Restore, release_error: Option<&str>) -> Option<String> {
    if matches!(restore, Restore::Switched { verified: true, .. }) {
        release_error.map(str::to_owned)
    } else {
        Some(with_release_error(
            restore_notice(restore),
            release_error.map(str::to_owned),
        ))
    }
}

fn with_release_error(message: String, release_error: Option<String>) -> String {
    match release_error {
        Some(error) => format!("{message} {error}"),
        None => message,
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn read_failure(error: variax::backup::RefreshError, usb_release: Option<String>) -> ReadFailure {
    use variax::backup::RefreshError;

    let message = with_release_error(error.to_string(), usb_release.clone());
    if let RefreshError::PreflightMiss(miss) = error
        && usb_release.is_none()
    {
        use variax::backup::PreflightMiss;
        return ReadFailure::retry(match miss {
            PreflightMiss::Silent => SyncRetry::IdentitySilent,
            PreflightMiss::IncompleteReply => SyncRetry::IdentityIncompleteReply,
            PreflightMiss::IncompleteSecondReply => SyncRetry::IdentityIncompleteSecondReply,
        });
    }
    let diagnostic = match error {
        RefreshError::Incomplete {
            restore,
            release_error,
            ..
        } => cleanup_diagnostic(
            &restore,
            combine_releases(release_error, usb_release).as_deref(),
        ),
        RefreshError::Preparation {
            cleanup_failed: true,
            ..
        } => Some(message.clone()),
        RefreshError::Read(_)
        | RefreshError::PreflightMiss(_)
        | RefreshError::Preparation { .. } => usb_release.as_ref().map(|_| message.clone()),
    };
    ReadFailure {
        message,
        diagnostic,
        retry: None,
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn combine_releases(bridge: Option<String>, usb: Option<String>) -> Option<String> {
    match bridge {
        Some(message) => Some(with_release_error(message, usb)),
        None => usb,
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn read_on_companion(
    attachment: &Attachment,
    stop: &Arc<AtomicBool>,
    progress: &Arc<AtomicUsize>,
    acquired: &Option<Arc<AtomicBool>>,
    trace: &Operation,
    kind: Arc<ReadKind>,
) -> Option<ReadResult> {
    use crate::editor::detection::variax_companion::{Completed, Operation};
    use std::time::Instant;
    let companion = attachment.companion.as_ref()?;
    if attachment.key.attachment.usb_registry_id().is_some() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !companion.owns(&attachment.key.attachment) {
            if stop.load(Ordering::Acquire) {
                return Some(Err("Guitar download cancelled.".into()));
            }
            if !companion.direct_fallback_safe(&attachment.key) {
                return Some(Err(
                    "The paired Variax companion is no longer available.".into()
                ));
            }
            if Instant::now() >= deadline {
                return Some(Err(ReadFailure::retry(SyncRetry::RouteBusy)));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    #[cfg(not(test))]
    let request = attachment.clone();
    let progress = Arc::clone(progress);
    let acquired = acquired.clone();
    #[cfg(test)]
    let fixture = Arc::clone(companion);
    #[cfg(test)]
    let route = attachment.route_class();
    let trace = trace.clone();
    let submitted = companion.submit(
        &attachment.key.attachment,
        Some(&attachment.key),
        Operation::Sweep,
        Arc::clone(stop),
        Some(trace.clone()),
        move |rig, _, cancelled| {
            trace.observe_device(|| {
                if let Some(acquired) = acquired {
                    acquired.store(true, Ordering::Release);
                }
                #[cfg(not(test))]
                let (result, cleanup_failed) =
                    read_library_on(rig, &request, &progress, cancelled, &kind, false);
                #[cfg(test)]
                let (result, cleanup_failed) = {
                    let link =
                        paired_sweep_fixture::Input::new(fixture.fixture_take_sweep_miss(), route);
                    let finish = |link: paired_sweep_fixture::Input| {
                        link.finish(|identities, selects, banks| {
                            fixture.fixture_finish_sweep(identities, selects, banks);
                        })
                    };
                    match &*kind {
                        ReadKind::Connection { preferences } => read_connection_exchange(
                            link.on_connect(),
                            &progress,
                            cancelled,
                            preferences.as_deref(),
                            finish,
                        ),
                        _ => read_sweep_exchange(rig, link, &progress, cancelled, finish),
                    }
                };
                let retired_diagnostic = match &result {
                    Ok(capture) => capture.diagnostic().is_some(),
                    Err(failure) => failure.diagnostic.is_some(),
                };
                Completed {
                    result,
                    cleanup_failed,
                    retired_diagnostic,
                }
            })
        },
    );
    match submitted {
        Ok(Some(result)) => Some(
            result
                .recv()
                .unwrap_or_else(|_| Err(ReadFailure::retry(SyncRetry::VerificationInterrupted))),
        ),
        Ok(None) if companion.accepting(&attachment.key) => {
            Some(Err(ReadFailure::retry(SyncRetry::RouteBusy)))
        }
        Ok(None)
            if attachment.key.attachment.usb_registry_id().is_some()
                && companion.direct_fallback_safe(&attachment.key) =>
        {
            Some(Err(ReadFailure::retry(SyncRetry::RouteBusy)))
        }
        Ok(None) if companion.direct_fallback_safe(&attachment.key) => None,
        Ok(None) => Some(Err(
            "The paired Variax companion is no longer available.".into()
        )),
        Err(error) => Some(Err(error.into())),
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    not(test)
))]
fn read_library(attachment: &Attachment, stop: &AtomicBool, progress: &AtomicUsize) -> ReadResult {
    read_library_with_wait(attachment, stop, progress, None, &ReadKind::Checked)
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    not(test)
))]
fn read_library_with_wait(
    attachment: &Attachment,
    stop: &AtomicBool,
    progress: &AtomicUsize,
    acquired: Option<&AtomicBool>,
    kind: &ReadKind,
) -> ReadResult {
    use line6_devices::device_lock::DeviceLock;
    let cancelled = || stop.load(Ordering::Relaxed);
    with_checked_direct_fallback(
        attachment,
        || match acquired {
            Some(acquired) => DeviceLock::acquire_for_download(cancelled, acquired),
            None => DeviceLock::acquire().map_err(|error| error.to_string()),
        },
        |rig| read_library_on(&rig, attachment, progress, &cancelled, kind, true).0,
    )
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn with_checked_direct_fallback<G, T>(
    attachment: &Attachment,
    acquire: impl FnOnce() -> Result<G, String>,
    open: impl FnOnce(G) -> Result<T, ReadFailure>,
) -> Result<T, ReadFailure> {
    let rig = acquire()?;
    if !attachment.direct_fallback_safe() {
        return Err("The paired Variax companion is no longer available."
            .to_owned()
            .into());
    }
    open(rig)
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    not(test)
))]
fn read_library_on(
    rig: &line6_devices::device_lock::DeviceLock,
    attachment: &Attachment,
    progress: &AtomicUsize,
    cancelled: &dyn Fn() -> bool,
    kind: &ReadKind,
    direct: bool,
) -> (ReadResult, bool) {
    use variax_workbench::hardware_gates::run_if_unlocked;
    for gate in REFRESH_PREREQUISITES {
        if let Err(error) = run_if_unlocked(gate, || Ok(())) {
            return (Err(error.into()), false);
        }
    }
    if cancelled() {
        return (
            Err("Guitar refresh cancelled before opening the attachment.".into()),
            false,
        );
    }
    match run_if_unlocked(Gate::FullBackupRead, || {
        Ok(native::open(rig, attachment, cancelled, direct))
    }) {
        Ok(Ok(link)) if let ReadKind::Connection { preferences } = kind => {
            read_connection_exchange(
                link,
                progress,
                cancelled,
                preferences.as_deref(),
                |mut link| link.finish().err(),
            )
        }
        Ok(Ok(link)) if let ReadKind::Transfer(transfer) = kind => {
            use line6_devices::session::{Quiet, Session};
            let mut log = Quiet;
            let policy = transfer.action();
            let mut session = Session::new(link, &policy, &mut log);
            session.log_packets = false;
            let (result, cleanup_failed) = transfer.run(&mut session, cancelled, |_| {
                progress.fetch_add(1, Ordering::Relaxed);
            });
            let release_error = session.link.finish().err();
            let cleanup_failed = cleanup_failed || release_error.is_some();
            if matches!(result, Ok(None)) && !cleanup_failed {
                return (
                    Err(ReadFailure::retry(SyncRetry::VerificationInterrupted)),
                    false,
                );
            }
            let result = result
                .and_then(|bundle| bundle.ok_or_else(|| "Guitar download cancelled.".into()))
                .map_err(|message| {
                    let message = with_release_error(message, release_error.clone());
                    ReadFailure {
                        diagnostic: cleanup_failed.then(|| message.clone()),
                        message,
                        retry: None,
                    }
                })
                .map(|bundle| Capture {
                    bundle,
                    playback: match policy {
                        TransferAction::Refresh => {
                            CapturePlayback::EditorRefresh(transfer.position())
                        }
                        TransferAction::SaveBackupBundle => CapturePlayback::BackupSaved,
                    },
                    release_error,
                });
            (result, cleanup_failed)
        }
        Ok(Ok(link)) => read_sweep_exchange(rig, link, progress, cancelled, |mut link| {
            link.finish().err()
        }),
        Ok(Err(error)) => {
            let diagnostic = error.cleanup_uncertain.then(|| error.message.clone());
            (
                Err(ReadFailure {
                    message: error.message,
                    diagnostic,
                    retry: None,
                }),
                error.cleanup_uncertain,
            )
        }
        Err(error) => (Err(error.into()), false),
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
struct SweepPolicy {
    allow_edit_buffer: bool,
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
impl line6_devices::gate::GatePolicy for SweepPolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        use line6_devices::gate::Operation;
        let gate = match operation {
            Operation::VariaxIdentity => Gate::IdentityRequest,
            Operation::VariaxRead => Gate::CurrentSettingsRead,
            Operation::VariaxLibraryBridge | Operation::VariaxPresetSwitch => Gate::FullBackupRead,
            Operation::VariaxBankNameRead => Gate::StoreRestore,
            Operation::VariaxEditBufferWrite if self.allow_edit_buffer => Gate::EditBufferWrite,
            _ => return false,
        };
        !is_locked(gate)
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn read_connection_exchange<L: line6_devices::session::Link>(
    link: L,
    progress: &AtomicUsize,
    cancelled: &dyn Fn() -> bool,
    preferences: Option<&std::path::Path>,
    finish: impl FnOnce(L) -> Option<String>,
) -> (ReadResult, bool) {
    use line6_devices::{
        family::variax::{backup::identify_for_refresh, editor_library::download_on_connect},
        session::{Quiet, Session},
    };
    use variax_workbench::variax_editor_library::prepare_connection_buffer;
    let policy = SweepPolicy {
        allow_edit_buffer: TransferAction::Refresh.refusal().is_none()
            && !is_locked(Gate::EditBufferWrite),
    };
    let mut log = Quiet;
    let mut session = Session::new(link, &policy, &mut log);
    session.log_packets = false;
    if let Err(error) = identify_for_refresh(&mut session, cancelled) {
        let release_error = finish(session.link);
        let cleanup_failed = release_error.is_some();
        return (Err(read_failure(error, release_error)), cleanup_failed);
    }
    let prepare = policy
        .allow_edit_buffer
        .then_some(|metadata| prepare_connection_buffer(preferences, metadata));
    let (result, cleanup_failed) = download_on_connect(&mut session, prepare, cancelled, |_| {
        progress.fetch_add(1, Ordering::Relaxed);
    });
    let release_error = finish(session.link);
    let cleanup_failed = cleanup_failed || release_error.is_some();
    let result = match result {
        Ok(Some(completed)) => {
            BundleFile::from_editor_variax(&completed.library, "").map(|bundle| Capture {
                bundle,
                playback: CapturePlayback::ConnectionRefresh {
                    selection: completed.startup_selection,
                    starting: Box::new(completed.starting),
                    bank_names: completed.library.bank_names.len(),
                    settings: Box::new(completed.library),
                    playback_failure: completed.playback_failure,
                },
                release_error: release_error.clone(),
            })
        }
        Ok(None) if !cleanup_failed => {
            return (
                Err(ReadFailure::retry(SyncRetry::VerificationInterrupted)),
                false,
            );
        }
        Ok(None) => Err("Guitar download cancelled.".into()),
        Err(error) => Err(error),
    }
    .map_err(|message| {
        let message = with_release_error(message, release_error);
        ReadFailure {
            diagnostic: cleanup_failed.then(|| message.clone()),
            message,
            retry: None,
        }
    });
    (result, cleanup_failed)
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn read_sweep_exchange<L: line6_devices::session::Link>(
    rig: &line6_devices::device_lock::DeviceLock,
    link: L,
    progress: &AtomicUsize,
    cancelled: &dyn Fn() -> bool,
    finish: impl FnOnce(L) -> Option<String>,
) -> (ReadResult, bool) {
    use line6_devices::{
        family::variax::backup::refresh_library,
        session::{Quiet, Session},
    };
    let policy = SweepPolicy {
        allow_edit_buffer: false,
    };
    let mut log = Quiet;
    let mut session = Session::new(link, &policy, &mut log);
    session.log_packets = false;
    let result = refresh_library(rig, &mut session, cancelled, |_| {
        progress.fetch_add(1, Ordering::Relaxed);
    });
    let usb_release = finish(session.link);
    let cleanup_failed;
    let result = match result {
        Err(error) => {
            cleanup_failed = usb_release.is_some()
                || matches!(
                    &error,
                    variax::backup::RefreshError::Incomplete {
                        release_error: Some(_),
                        ..
                    } | variax::backup::RefreshError::Preparation {
                        cleanup_failed: true,
                        ..
                    }
                );
            Err(read_failure(error, usb_release))
        }
        Ok(refreshed) => {
            let release_error = combine_releases(refreshed.release_error, usb_release);
            cleanup_failed = release_error.is_some();
            BundleFile::from_refreshed_variax(refreshed.library, &refreshed.identified.reply)
                .map_err(|error| ReadFailure {
                    diagnostic: cleanup_diagnostic(&refreshed.restore, release_error.as_deref()),
                    message: with_release_error(error, release_error.clone()),
                    retry: None,
                })
                .map(|bundle| Capture {
                    bundle,
                    playback: CapturePlayback::CheckedReturn(refreshed.restore),
                    release_error,
                })
        }
    };
    (result, cleanup_failed)
}

#[cfg(any(
    not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
    test
))]
fn read_library(_: &Attachment, _: &AtomicBool, _: &AtomicUsize) -> ReadResult {
    Err("This build cannot open a USB device for Variax Refresh.".into())
}

#[cfg(test)]
pub(super) mod tests {
    mod checked_completion;
    use super::*;
    use crate::editor::{Scan, detection, tests::app};
    use variax_workbench::device_probe::{OsMetadataSource, PODXT_LIVE_USB, SyntheticSysfs};

    #[test]
    fn direct_fallback_rechecks_companion_after_waiting_for_rig() {
        use std::sync::mpsc;

        let attachment = Attachment::verified(&verified_tab()).unwrap();
        let companion = attachment.companion.as_ref().unwrap().clone();
        assert!(attachment.direct_fallback_safe());
        let (waiting_tx, waiting_rx) = mpsc::channel();
        let (acquired_tx, acquired_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                with_checked_direct_fallback(
                    &attachment,
                    || {
                        waiting_tx.send(()).unwrap();
                        acquired_rx.recv().unwrap();
                        Ok(())
                    },
                    |_| -> Result<(), ReadFailure> {
                        panic!("stale ownership must not open the route")
                    },
                )
            });
            waiting_rx.recv().unwrap();
            companion.stop();
            acquired_tx.send(()).unwrap();
            let error = worker.join().unwrap().unwrap_err();
            assert!(error.message.contains("companion is no longer available"));
        });
    }

    struct VerifiedRig {
        metadata: SyntheticSysfs,
        registry_id: Option<u64>,
    }

    impl detection::PresenceSource for VerifiedRig {
        fn metadata(&self) -> &dyn OsMetadataSource {
            &self.metadata
        }

        fn usb_address(&self, _: &str) -> Option<u8> {
            Some(10)
        }

        fn usb_registry_id(&self, _: &str) -> Option<u64> {
            self.registry_id
        }

        fn simulated_identity(
            &self,
            _: &detection::SimulatedJob,
        ) -> Option<detection::SimulatedOutcome> {
            Some(detection::SimulatedOutcome::Finished {
                pod_firmware: Some("3.01"),
                guitar: detection::SimulatedGuitar::Verified("3.10"),
            })
        }
    }

    pub(crate) fn verified_rig() -> detection::DetectionService {
        verified_rig_with_registry_id(None)
    }

    pub(in crate::editor::variax_panel) fn verified_rig_with_registry_id(
        registry_id: Option<u64>,
    ) -> detection::DetectionService {
        let mut metadata = SyntheticSysfs::new();
        metadata.add_device(
            "8-2.1",
            PODXT_LIVE_USB.0,
            PODXT_LIVE_USB.1,
            "PODxt Live",
            &[],
        );
        detection::DetectionService::new(Box::new(VerifiedRig {
            metadata,
            registry_id,
        }))
    }

    pub(crate) fn verified_tab() -> DeviceTab {
        verified_tab_for(&mut verified_rig())
    }

    pub(crate) fn verified_tab_for(detection: &mut detection::DetectionService) -> DeviceTab {
        let devices = detection
            .refresh(Scan::Automatic, crate::editor::registry::DEVICE_PROFILES)
            .unwrap();
        let mut tabs = crate::editor::Tabs::default();
        tabs.reconcile_devices(
            devices,
            crate::editor::registry::FAMILIES,
            &crate::editor::EditorDefaults {
                artwork: Default::default(),
                preferences: None,
                startup_panel: None,
            },
        )
        .unwrap();
        tabs.entries
            .into_iter()
            .find_map(|tab| {
                tab.device
                    .filter(|device| device.device.key.family_id == "variax")
            })
            .unwrap()
    }

    pub(crate) fn attach(editor: &mut VariaxEditor) {
        editor.observe_device(Some(&verified_tab()));
    }

    pub(in crate::editor::variax_panel) fn allow_fake_automatic_download(
        editor: &mut VariaxEditor,
    ) {
        editor.refresh.auto_source = Some(complete_capture);
    }

    pub(in crate::editor::variax_panel) fn use_startup_refresh_fixture(editor: &mut VariaxEditor) {
        editor.refresh.auto_source = Some(|_, stop, progress| {
            read_connection_exchange(
                paired_sweep_fixture::Input::startup(None),
                progress,
                &|| stop.load(Ordering::Acquire),
                None,
                |link| {
                    link.finish(|identities, selects, banks| {
                        assert_eq!((identities, selects, banks), (1, 60, 12));
                    })
                },
            )
            .0
        });
    }

    static FRAME_READ_RELEASED: AtomicBool = AtomicBool::new(false);

    pub(in crate::editor) fn release_frame_read() {
        FRAME_READ_RELEASED.store(true, Ordering::Release);
    }

    pub(in crate::editor) fn reset_frame_read() {
        FRAME_READ_RELEASED.store(false, Ordering::Release);
    }

    pub(in crate::editor::variax_panel) fn use_held_startup_frame_fixture(
        editor: &mut VariaxEditor,
        mode: u8,
    ) {
        fn wait(stop: &AtomicBool, progress: &AtomicUsize) -> Result<(), ReadFailure> {
            progress.store(17, Ordering::Relaxed);
            while !FRAME_READ_RELEASED.load(Ordering::Acquire) {
                if stop.load(Ordering::Acquire) {
                    return Err("read cancelled".into());
                }
                std::thread::park_timeout(Duration::from_millis(1));
            }
            Ok(())
        }
        fn unique(_: &Attachment, stop: &AtomicBool, progress: &AtomicUsize) -> ReadResult {
            wait(stop, progress)?;
            edited_startup_capture(&[85], stop, progress)
        }
        fn edited(_: &Attachment, stop: &AtomicBool, progress: &AtomicUsize) -> ReadResult {
            wait(stop, progress)?;
            edited_startup_capture(&[], stop, progress)
        }
        editor.refresh.auto_source = Some(if mode == 1 { unique } else { edited });
    }

    #[test]
    fn startup_refresh_publishes_the_final_selection_once() {
        verify_startup_refresh(
            |_, stop, progress| edited_startup_capture(&[], stop, progress),
            0,
        );
        verify_startup_refresh(
            |_, stop, progress| edited_startup_capture(&[85], stop, progress),
            1,
        );
        verify_startup_refresh(
            |_, stop, progress| edited_startup_capture(&[85, 86], stop, progress),
            2,
        );
    }

    #[test]
    fn startup_with_missing_or_duplicate_bank_keeps_the_working_buffer_unselected() {
        for duplicate in [false, true] {
            let (ctx, mut app) = app();
            let editor = app.variax_mut();
            editor.document = None;
            editor.source_path = None;
            editor.observe_device(Some(&verified_tab()));
            let read: ReadLibrary = if duplicate {
                |_, stop, progress| special_startup_capture(true, stop, progress)
            } else {
                |_, stop, progress| special_startup_capture(false, stop, progress)
            };
            editor.refresh.auto_source = Some(read);
            editor.start_connection_sync(&diagnostics::begin()).unwrap();
            wait_for_completion(editor, &ctx);
            let document = editor.document.as_ref().unwrap();
            assert_eq!(document.selection(), None);
            assert!(document.selected_bank().is_none());
            assert_eq!(document.preset().name(), "Preset 85");
            assert!(editor.status.contains("Select a bank preset"));
        }
    }

    fn special_startup_capture(
        duplicate: bool,
        stop: &AtomicBool,
        progress: &AtomicUsize,
    ) -> ReadResult {
        let input = paired_sweep_fixture::Input::startup(None);
        let input = if duplicate {
            input.with_duplicate_bank()
        } else {
            input.without_starting_bank()
        };
        let (result, failed) = read_connection_exchange(
            input,
            progress,
            &|| stop.load(Ordering::Acquire),
            None,
            |link| {
                link.finish(|identity, programs, banks| {
                    assert_eq!((identity, programs, banks), (1, 60, 12))
                })
            },
        );
        assert!(!failed);
        result
    }

    #[test]
    fn startup_selection_is_resolved_before_publication_using_fake_transport() {
        use variax::editor_library::StartupSelection;
        let cases = [
            (paired_sweep_fixture::Input::startup(Some(&[])), 0, false),
            (paired_sweep_fixture::Input::startup(Some(&[85])), 1, false),
            (
                paired_sweep_fixture::Input::startup(Some(&[85, 86])),
                2,
                false,
            ),
            (
                paired_sweep_fixture::Input::startup(None).without_starting_bank(),
                0,
                true,
            ),
            (
                paired_sweep_fixture::Input::startup(None).with_duplicate_bank(),
                0,
                true,
            ),
        ];
        for (input, matches, unknown) in cases {
            let (result, failed) =
                read_connection_exchange(input, &AtomicUsize::new(0), &|| false, None, |link| {
                    link.finish(|identity, programs, banks| {
                        assert_eq!((identity, programs, banks), (1, 60, 12))
                    })
                });
            assert!(!failed);
            let capture = result.unwrap();
            let CapturePlayback::ConnectionRefresh { selection, .. } = capture.playback else {
                panic!("startup capture")
            };
            if unknown {
                assert!(matches!(
                    selection,
                    StartupSelection::Unknown | StartupSelection::DuplicateBank
                ));
            } else {
                assert!(
                    matches!(selection, StartupSelection::Bank { matches: count, slot, .. } if count == matches && slot.is_some() == (matches == 1)),
                    "expected {matches}, got {selection:?}"
                );
            }
        }
    }

    fn edited_startup_capture(
        matches: &'static [u8],
        stop: &AtomicBool,
        progress: &AtomicUsize,
    ) -> ReadResult {
        let (capture, cleanup_failed) = read_connection_exchange(
            paired_sweep_fixture::Input::startup(Some(matches)),
            progress,
            &|| stop.load(Ordering::Acquire),
            None,
            |link| {
                link.finish(|identities, selects, banks| {
                    assert_eq!((identities, selects, banks), (1, 60, 12));
                })
            },
        );
        assert!(!cleanup_failed);
        capture
    }

    fn verify_startup_refresh(read: ReadLibrary, matches: u8) {
        use variax_workbench::session_log::{Endpoint, SessionLog, Severity};

        let (ctx, mut app) = app();
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let editor = app.variax_mut();
        editor.document = None;
        editor.source_path = None;
        editor.observe_device(Some(&verified_tab()));
        editor.refresh.auto_source = Some(read);
        let trace = Operation::with_log(&log, Endpoint::Variax);
        editor.start_connection_sync(&trace).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut visible = None;
        let mut changes = 0;
        while editor.refresh.busy() {
            editor.poll_refresh(&ctx);
            let selection = editor
                .document
                .as_ref()
                .map(|document| document.selection());
            if selection != visible {
                changes += 1;
                visible = selection;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(changes, 1, "the final editor state is published once");

        assert!(matches!(
            editor.connection_sync_update(),
            Some(SyncUpdate::Finished(Ok(())))
        ));
        let library = editor.refresh.latest_download.as_ref().unwrap();
        assert_eq!(library.bundle.banks().len(), 12);
        assert_eq!(library.settings.as_ref().unwrap().presets.len(), 60);
        assert_eq!(library.settings.as_ref().unwrap().bank_names.len(), 12);
        assert_eq!(
            library
                .bundle
                .banks()
                .iter()
                .map(|bank| bank.presets().len())
                .sum::<usize>(),
            60
        );
        assert!(editor.error.is_none());
        assert!(editor.has_current_guitar_library());
        let document = editor.document.as_ref().unwrap();
        assert_eq!(
            document.selection().is_some(),
            matches == 1,
            "expected {matches}, got {:?}",
            document.selection()
        );
        assert!(document.selected_bank().is_some());
        assert_eq!(
            document.working_matches(),
            (matches != 1).then_some(matches)
        );
        assert!(!editor.live_edit.has_recalled_baseline());
        assert!(matches!(
            editor.take_refresh_warning(),
            Some(DeviceEvent::GuitarPlaybackWarning(_))
        ));

        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert!(text.contains("variax_startup_selection"));
        assert!(text.contains(&format!("\"matches\":{matches}")));
        assert!(
            text.lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .any(|entry| entry["stage"] == "preset_return"
                    && entry["reason"] == "working_buffer_restore_failed")
        );
        assert!(!text.contains("Edited model"));
    }

    fn complete_capture(
        attachment: &Attachment,
        _: &AtomicBool,
        progress: &AtomicUsize,
    ) -> ReadResult {
        assert_eq!(
            (attachment.path.as_str(), attachment.address),
            ("8-2.1", 10)
        );
        progress.store(60, Ordering::Relaxed);
        Ok(Capture {
            bundle: BundleFile::new_default_bundle()?,
            playback: CapturePlayback::CheckedReturn(Restore::Switched {
                to: variax::Preset::new(3, 2).unwrap(),
                verified: true,
            }),
            release_error: None,
        })
    }

    fn wait_for_worker(editor: &VariaxEditor) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !editor.refresh.worker.as_ref().unwrap().thread.is_finished() {
            assert!(
                std::time::Instant::now() < deadline,
                "fake Refresh worker did not finish"
            );
            std::thread::yield_now();
        }
    }

    fn wait_for_completion(editor: &mut VariaxEditor, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while editor.refresh.busy() {
            editor.poll_refresh(ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "fake refresh did not finish"
            );
            std::thread::yield_now();
        }
    }

    pub(crate) fn download(editor: &mut VariaxEditor, ctx: &egui::Context) {
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        wait_for_completion(editor, ctx);
        if !editor.has_current_guitar_library() {
            editor.open_download();
        }
        assert!(editor.has_current_guitar_library());
    }

    pub(in crate::editor::variax_panel) fn download_and_keep(
        editor: &mut VariaxEditor,
        ctx: &egui::Context,
    ) {
        // Use the same start path as “Download and keep current document.”
        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        wait_for_worker(editor);
        editor.poll(ctx);
        assert!(!editor.refresh.busy());
    }

    fn attach_macos(editor: &mut VariaxEditor, registry_id: u64) -> DeviceTab {
        editor.refresh.route_fixture = Some(RouteClass::MacVariaxViaPodxtUsb);
        let tab = verified_tab_for(&mut verified_rig_with_registry_id(Some(registry_id)));
        editor.observe_device(Some(&tab));
        tab
    }

    fn download_frame(
        editor: &mut VariaxEditor,
        ctx: &egui::Context,
        read: ReadLibrary,
        events: Vec<egui::Event>,
    ) -> egui::Response {
        let mut button = None;
        let _ = ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    button = Some(editor.draw_download_button(ui, read, false));
                });
            },
        );
        button.unwrap()
    }

    #[test]
    fn macos_explicit_download_button_uses_verified_route_and_shared_result() {
        let (_, mut app) = app();
        let ctx = egui::Context::default();
        let editor = app.variax_mut();
        editor.document = None;
        editor.source_path = None;
        let verified = attach_macos(editor, 984);
        editor.refresh.auto_source = Some(complete_capture);

        editor.poll(&ctx);
        assert!(!editor.refresh.busy());
        assert!(editor.document.is_none());
        let read: ReadLibrary = |attachment, stop, progress| {
            assert_eq!(attachment.key.attachment.usb_registry_id(), Some(984));
            complete_capture(attachment, stop, progress)
        };
        let button = download_frame(editor, &ctx, read, vec![]);
        assert!(button.enabled());
        let pos = button.rect.center();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        download_frame(editor, &ctx, read, vec![egui::Event::PointerMoved(pos)]);
        download_frame(editor, &ctx, read, vec![pointer(true)]);
        assert!(download_frame(editor, &ctx, read, vec![pointer(false)]).clicked());
        assert!(editor.refresh.busy());
        assert!(!download_frame(editor, &ctx, read, vec![]).enabled());
        wait_for_completion(editor, &ctx);

        assert!(editor.has_current_guitar_library());
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().attachment,
            verified.device.key
        );
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.banks().unwrap().len(), 12);
        assert_eq!(document.selection(), Some((3, 2)));
    }

    #[test]
    fn download_confirmation_dismissal_keeps_request_id_and_input_without_starting_read() {
        use variax_workbench::session_log::{SessionLog, Severity};

        let (ctx, mut app) = app();
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let editor = app.variax_mut();
        editor.change(|preset| preset.rename("Private edit"));
        attach_macos(editor, 984);
        assert!(FamilyTab::dirty(editor));
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let read = |_: &Attachment, _: &AtomicBool, _: &AtomicUsize| -> ReadResult {
            panic!("a dismissed download must not start")
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let modal_frame = |editor: &mut VariaxEditor, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024.0, 768.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| editor.refresh_confirmation(ctx),
            );
        };
        diagnostics::with_log(&log, || {
            for input in ["keyboard", "pointer"] {
                let pos = download_frame(editor, &ctx, read, vec![]).rect.center();
                download_frame(editor, &ctx, read, vec![egui::Event::PointerMoved(pos)]);
                download_frame(editor, &ctx, read, vec![pointer(pos, true)]);
                download_frame(editor, &ctx, read, vec![pointer(pos, false)]);
                assert!(editor.refresh.confirming());
                modal_frame(editor, vec![]);
                modal_frame(editor, vec![]);
                if input == "keyboard" {
                    modal_frame(
                        editor,
                        vec![egui::Event::Key {
                            key: egui::Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                } else {
                    let backdrop = egui::pos2(8.0, 650.0);
                    modal_frame(
                        editor,
                        vec![egui::Event::PointerMoved(backdrop), pointer(backdrop, true)],
                    );
                    modal_frame(editor, vec![pointer(backdrop, false)]);
                }
                assert!(!editor.refresh.confirming());
                assert!(!editor.refresh.busy());
                assert_eq!(editor.document.as_ref().unwrap().as_bytes(), before);
            }
        });
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert!(!text.contains("Private edit"));
        let rows: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|row| row["control"] == "variax_editor")
            .collect();
        assert_eq!(rows.len(), 4);
        for (pair, input) in rows.as_chunks::<2>().0.iter().zip(["keyboard", "pointer"]) {
            assert_eq!(pair[0]["action"]["command"], "download");
            assert_eq!(pair[1]["action"]["dialog"], "download");
            assert_eq!(pair[1]["action"]["decision"], "cancel");
            assert_eq!(pair[1]["action"]["input"], input);
            assert_eq!(pair[1]["disposition"], "cancelled");
            assert_eq!(pair[0]["operation"], pair[1]["operation"]);
        }
    }

    #[test]
    fn refresh_button_and_checked_publication_share_one_operation() {
        use variax_workbench::session_log::{SessionLog, Severity};

        let (ctx, mut app) = app();
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let editor = app.variax_mut();
        editor.document = None;
        editor.source_path = None;
        let mut device = attach_macos(editor, 984);
        let read = complete_capture;
        diagnostics::with_log(&log, || {
            let pos = download_frame(editor, &ctx, read, vec![]).rect.center();
            download_frame(editor, &ctx, read, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                download_frame(
                    editor,
                    &ctx,
                    read,
                    vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            wait_for_completion(editor, &ctx);
        });
        let support = device.device.support.clone();
        let verification = Operation::with_log(&log, super::super::diagnostics::Endpoint::Variax);
        device.device.support = crate::editor::detection::DeviceSupport::PresenceUncertain;
        editor.observe_device_with_operation(Some(&device), &verification);
        device.device.support = support;
        editor.observe_device_with_operation(Some(&device), &verification);
        editor.observe_device_with_operation(Some(&device), &verification);
        assert!(!editor.refresh.busy());
        drop(guard);

        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let records: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect();
        let find = |outcome| {
            records
                .iter()
                .find(|record| record["outcome"] == outcome)
                .unwrap()
        };
        let action = records
            .iter()
            .find(|record| record["action"]["command"] == "download")
            .unwrap();
        let fresh = find("fresh_library");
        let checked: Vec<_> = records
            .iter()
            .filter(|record| record["stage"] == "publication" && record["outcome"] == "verified")
            .collect();
        let [published, revalidated] = checked.as_slice() else {
            panic!("{checked:?}")
        };
        assert_eq!(action["operation"], fresh["operation"]);
        assert_eq!(published["operation"], fresh["operation"]);
        assert_eq!(fresh["route"], "mac_variax_via_podxt_usb");
        assert_ne!(revalidated["operation"], fresh["operation"]);
        assert_eq!(revalidated["reason"], "verification_lost");
        assert!(
            !records
                .iter()
                .any(|record| record["outcome"] == "session_library_reused")
        );
        assert!(!text.contains("8-2.1"));
    }

    #[test]
    fn download_capability_explains_missing_macos_attachment_and_missing_adapter() {
        let (_, mut app) = app();
        let ctx = egui::Context::default();
        let editor = app.variax_mut();
        attach(editor);
        editor.refresh.route_fixture = Some(RouteClass::MacVariaxViaPodxtUsb);
        assert!(editor.connected_library_attachment().is_some());
        assert!(matches!(
            editor.download_capability(),
            Err(
                "Download needs a verified macOS USB attachment. Reconnect the PODxt Live and check the guitar again."
            )
        ));
        assert!(!download_frame(editor, &ctx, complete_capture, vec![]).enabled());
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(!editor.refresh.busy());

        attach_macos(editor, 984);
        editor.refresh.route_fixture = Some(RouteClass::Unspecified);
        assert!(editor.connected_library_attachment().is_some());
        assert!(matches!(
            editor.download_capability(),
            Err(
                "Guitar download requires a native USB adapter. Open a saved library for offline editing."
            )
        ));
        assert!(!download_frame(editor, &ctx, complete_capture, vec![]).enabled());
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(!editor.refresh.busy());
    }

    #[test]
    fn macos_replacement_invalidates_a_prompt_and_completed_read_on_the_same_route() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let first = attach_macos(editor, 984);
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        let previous = editor.refresh.latest_download.as_ref().unwrap().captured_at;
        editor.change(|preset| preset.rename("Keep this edit"));
        let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(editor.refresh.confirming());
        let second = attach_macos(editor, 985);
        assert_eq!(first.verified_attachment(), second.verified_attachment(),);
        assert_ne!(first.device.key, second.device.key);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        assert!(!editor.refresh.busy());

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        wait_for_worker(editor);
        attach_macos(editor, 986);
        wait_for_completion(editor, &ctx);
        let retained = editor.refresh.latest_download.as_ref().unwrap();
        assert_eq!(retained.captured_at, previous);
        assert_eq!(retained.attachment, first.device.key);
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.as_bytes(), bytes);
        assert!(document.is_dirty() && document.can_undo());
    }

    #[test]
    fn macos_busy_return_release_and_cancel_keep_dirty_document_and_last_download() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach_macos(editor, 984);
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        let previous = editor.refresh.latest_download.as_ref().unwrap().captured_at;
        editor.change(|preset| preset.rename("Keep this edit"));
        let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();

        let busy: ReadLibrary = |_, _, _| Err("PODxt Live is busy with another operation.".into());
        let failed_cleanup: ReadLibrary = |attachment, stop, progress| {
            let mut capture = complete_capture(attachment, stop, progress)?;
            capture.playback = CapturePlayback::CheckedReturn(Restore::Switched {
                to: variax::Preset::new(3, 2).unwrap(),
                verified: false,
            });
            capture.release_error = Some("Could not release USB interface 1.".into());
            Ok(capture)
        };
        let cleanup_errors = [
            "read-back did not verify",
            "Could not release USB interface 1.",
        ];
        for (read, cancel, expected_errors) in [
            (busy, false, &["PODxt Live is busy"][..]),
            (failed_cleanup, false, &cleanup_errors),
            (failed_cleanup, true, &cleanup_errors),
            (complete_capture as ReadLibrary, true, &[]),
        ] {
            editor.request_refresh(read, diagnostics::begin(), false);
            editor.confirm_refresh(Some(true), WidgetInput::Other);
            wait_for_worker(editor);
            if cancel {
                editor.cancel_operation();
            }
            wait_for_completion(editor, &ctx);
            assert_eq!(editor.error.is_none(), expected_errors.is_empty());
            for expected in expected_errors {
                assert!(editor.error.as_deref().unwrap().contains(expected));
            }
            if cancel {
                assert_eq!(
                    editor.status,
                    variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE
                );
            }
            let document = editor.document.as_ref().unwrap();
            assert_eq!(document.as_bytes(), bytes);
            assert!(document.is_dirty() && document.can_undo());
            assert_eq!(
                editor.refresh.latest_download.as_ref().unwrap().captured_at,
                previous
            );
        }

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        editor.confirm_refresh(Some(false), WidgetInput::Other);
        wait_for_completion(editor, &ctx);
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.as_bytes(), bytes);
        assert!(document.is_dirty() && document.can_undo());
        assert!(editor.status.contains("Choose Open downloaded library…"));
    }

    #[test]
    fn a_verified_connection_downloads_once_and_cancel_remains_available() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.document = None;
        editor.source_path = None;
        editor.refresh.auto_source = Some(|attachment, stop, progress| {
            progress.store(19, Ordering::Relaxed);
            while !stop.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            complete_capture(attachment, stop, progress)
        });
        editor.poll(&ctx);
        assert!(!editor.refresh.busy());

        attach(editor);
        editor.poll(&ctx);
        assert!(editor.refresh.busy());
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !matches!(
            editor.local_sync_phase(),
            Some(crate::editor::shell::sync_presentation::Phase::Reading {
                done: 19,
                total: 60
            })
        ) {
            editor.poll(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        editor.cancel_operation();
        wait_for_completion(editor, &ctx);
        assert!(editor.document.is_none());
        editor.poll(&ctx);
        assert!(
            !editor.refresh.busy(),
            "cancel should persist for this connection"
        );

        editor.observe_device(None);
        attach(editor);
        editor.refresh.auto_source = Some(complete_capture);
        editor.poll(&ctx);
        wait_for_completion(editor, &ctx);
        assert!(matches!(
            editor.library_origin,
            Some(super::super::LibraryOrigin::AttachedDownload(..))
        ));
        assert_eq!(editor.document.as_ref().unwrap().banks().unwrap().len(), 12);
    }

    #[test]
    fn download_provenance_expires_when_the_guitar_on_the_same_bridge_changes() {
        let (ctx, _) = app();
        let directory = tempfile::tempdir().unwrap();
        let defaults = super::super::EditorDefaults {
            artwork: directory.path().join("artwork"),
            preferences: Some(directory.path().join("editor-preferences.txt")),
            startup_panel: None,
        };
        let mut rig = verified_rig();
        let first = verified_tab_for(&mut rig);
        let mut editor = VariaxEditor::new(&defaults);
        editor.observe_device(Some(&first));
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(&mut editor, &ctx);
        let downloaded = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let connected_label = editor.library_label().unwrap();
        assert!(connected_label.starts_with("Downloaded on this connection · "));
        assert!(editor.has_current_guitar_library());

        // The same bridge and model/firmware answer after a guitar disconnect.
        let profiles = crate::editor::registry::DEVICE_PROFILES;
        rig.report_guitar_disconnect(&first.device.key, profiles)
            .unwrap();
        assert!(rig.queue_guitar_refresh(&first.device.key.attachment, false));
        let second = verified_tab_for(&mut rig);
        assert_eq!(first.device.key.attachment, second.device.key.attachment);
        assert_eq!(first.device.support, second.device.support);
        assert_ne!(first.device.key, second.device.key);

        editor.change(|preset| preset.rename("Keep this edit"));
        let edited = editor.document.as_ref().unwrap().as_bytes().to_vec();
        editor.observe_device(Some(&second));
        let historical = editor.library_label().unwrap();
        assert!(historical.starts_with("Earlier guitar download · "));
        assert!(historical.ends_with("Source guitar unverified for this connection"));
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), edited);
        assert!(editor.dirty());
        assert!(!editor.has_current_guitar_library());
        assert!(!editor.sync_ready(super::super::device_sync::Action::ReadUnmodified));
        assert!(editor.download_target_ready());
        editor.refresh.auto_source = Some(complete_capture);
        editor.poll(&ctx);
        assert!(!editor.refresh.busy());

        editor.undo();
        editor.poll(&ctx);
        assert!(!editor.refresh.busy());
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), downloaded);

        let mut reopened = VariaxEditor::new(&defaults);
        reopened.load_initial_library(&defaults);
        assert!(!reopened.has_document());
        assert!(reopened.library_label().is_none());
        reopened.observe_device(Some(&first));
        assert!(!reopened.has_historical_guitar_library());
        assert!(!reopened.sync_ready(super::super::device_sync::Action::ReadUnmodified));

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(&mut editor, &ctx);
        assert!(!editor.has_current_guitar_library());
        editor.open_download();
        assert!(editor.has_current_guitar_library());
        if cfg!(target_os = "linux") {
            assert!(editor.sync_ready(super::super::device_sync::Action::ReadUnmodified));
        }
        assert!(
            editor
                .library_label()
                .unwrap()
                .starts_with("Downloaded on this connection · ")
        );
    }

    #[test]
    fn automatic_download_respects_saved_libraries_files_and_dirty_factory_edits() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.refresh.auto_source = Some(complete_capture);
        attach(editor);
        editor.poll(&ctx);
        assert!(
            !editor.refresh.busy(),
            "an explicitly opened file stays open"
        );

        editor.source_path = None;
        editor.library_origin = Some(super::super::LibraryOrigin::Download(SystemTime::now()));
        editor.poll(&ctx);
        assert!(
            !editor.refresh.busy(),
            "a saved download already supplies the library"
        );

        editor.library_origin = Some(super::super::LibraryOrigin::Backup(
            variax_workbench::variax_library::BackupSource::ImportedBackup,
            SystemTime::now(),
        ));
        editor.poll(&ctx);
        assert!(
            !editor.refresh.busy(),
            "an import already supplies the library"
        );

        editor.library_origin = Some(super::super::LibraryOrigin::Factory);
        editor.change(|preset| preset.rename("Keep these edits"));
        editor.poll(&ctx);
        assert!(!editor.refresh.busy());
        editor.undo();
        editor.poll(&ctx);
        assert!(
            !editor.refresh.busy(),
            "keep the factory document's redo history"
        );

        editor
            .adopt_startup_library(
                BundleFile::new_default_bundle().unwrap(),
                LibraryOrigin::Factory,
            )
            .unwrap();
        editor.poll(&ctx);
        wait_for_completion(editor, &ctx);
        assert!(matches!(
            editor.library_origin,
            Some(super::super::LibraryOrigin::AttachedDownload(..))
        ));
    }

    #[test]
    fn verified_refresh_confirms_dirty_replacement_and_loads_a_clean_bundle() {
        let (ctx, mut app) = app();
        let directory = tempfile::tempdir().unwrap();
        let defaults = super::super::EditorDefaults {
            artwork: directory.path().join("artwork"),
            preferences: Some(directory.path().join("editor-preferences.txt")),
            startup_panel: None,
        };
        let editor = app.variax_mut();
        editor.preferences_path.clone_from(&defaults.preferences);
        editor.change(|preset| preset.rename("Unsaved edit"));
        let old = editor.document.as_ref().unwrap().as_bytes().to_vec();
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(!editor.refresh.busy() && !editor.refresh.confirming());

        attach(editor);
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(editor.blocking_prompt() && !editor.refresh.busy());
        editor.confirm_refresh(None, WidgetInput::Other);
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), old);

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), old);
        wait_for_completion(editor, &ctx);

        let document = editor.document.as_ref().unwrap();
        assert!(
            editor
                .status
                .contains("Choose Save As… to save a .vwb file")
        );
        assert_eq!(document.selection(), Some((3, 2)));
        assert!(!document.is_dirty());
        assert!(!document.can_undo());
        assert!(!document.slot_is_dirty(3, 2));
        assert!(editor.source_path().is_none());

        let mut reopened = VariaxEditor::new(&defaults);
        reopened.load_initial_library(&defaults);
        assert!(!reopened.has_document());
        assert!(reopened.library_origin.is_none());
        assert!(!reopened.has_session_library());
        assert!(!directory.path().join("variax-library-snapshots").exists());

        let target = directory.path().join("Guitar.vwb");
        std::fs::write(&target, b"original").unwrap();
        editor.change(|preset| preset.rename("Edit after reading"));
        assert!(editor.dirty());
        assert!(!editor.save_copy_to(target.clone(), false));
        assert!(editor.dirty());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        let new = directory.path().join("Copy");
        assert!(editor.save_copy_to(new.clone(), false));
        assert!(!editor.dirty());
        let saved = new.with_extension("vwb");
        reopened.load(&saved);
        assert_eq!(reopened.source_path(), Some(saved.as_path()));
        let banks = reopened.document.as_ref().unwrap().banks().unwrap();
        assert_eq!(banks.len(), 12);
        assert!(banks.iter().all(|bank| bank.presets().len() == 5));
        assert_eq!(banks[3].presets()[2].name(), "Edit after reading");
    }

    #[test]
    fn refresh_after_reconnect_keeps_the_selected_bank_edit_and_recovers_a_separate_library() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.document = None;
        editor.source_path = None;
        let mut rig = verified_rig();
        let first = verified_tab_for(&mut rig);
        editor.observe_device(Some(&first));
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        editor.document.as_mut().unwrap().select(4, 2).unwrap();
        editor.change(|preset| preset.rename("Keep this edit"));
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();

        let profiles = crate::editor::registry::DEVICE_PROFILES;
        rig.report_guitar_disconnect(&first.device.key, profiles)
            .unwrap();
        assert!(rig.queue_guitar_refresh(&first.device.key.attachment, false));
        let second = verified_tab_for(&mut rig);
        editor.observe_device(Some(&second));
        assert!(editor.has_session_library());
        assert!(editor.has_historical_guitar_library());
        assert!(!editor.has_current_guitar_library());

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        assert!(!editor.refresh.confirming());
        wait_for_completion(editor, &ctx);

        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.as_bytes(), before);
        assert_eq!(document.selection(), Some((4, 2)));
        assert!(document.is_dirty() && document.can_undo());
        assert!(editor.has_historical_guitar_library());
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().attachment,
            second.device.key
        );
        assert!(editor.status.contains("Choose Open downloaded library…"));
    }

    #[test]
    fn submitted_bank_name_updates_the_retained_library() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        download(editor, &ctx);
        let doc = editor.document.as_mut().unwrap();
        let bank = doc.selection().unwrap().0;
        doc.rename_selected_bank("Written name").unwrap();
        editor.remember_sent_bank_names(&[bank as u8]).unwrap();
        assert_eq!(
            editor
                .refresh
                .latest_download
                .as_ref()
                .unwrap()
                .bundle
                .banks()[bank]
                .name,
            "Written name"
        );
    }

    #[test]
    fn download_retains_a_complete_library_while_an_open_file_stays_in_use() {
        let (ctx, mut app) = app();
        let directory = tempfile::tempdir().unwrap();
        let preferences = directory.path().join("editor-preferences.txt");
        let file = directory.path().join("Open guitar.vwb");
        let mut original =
            EditorDocument::from_bundle(BundleFile::new_default_bundle().unwrap(), file.clone())
                .unwrap();
        original.apply(|preset| preset.rename("My file")).unwrap();
        std::fs::write(&file, original.as_bytes()).unwrap();

        let editor = app.variax_mut();
        editor.preferences_path = Some(preferences.clone());
        editor.load(&file);
        attach(editor);
        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        assert_eq!(editor.source_path(), Some(file.as_path()));
        assert_eq!(
            editor.document.as_ref().unwrap().as_bytes(),
            original.as_bytes()
        );
        assert_eq!(std::fs::read(&file).unwrap(), original.as_bytes());
        assert!(!editor.has_current_guitar_library());

        let retained = editor.refresh.latest_download.as_ref().unwrap();
        let bytes = retained.document().unwrap().as_bytes().to_vec();
        let defaults = super::super::EditorDefaults {
            artwork: directory.path().join("artwork"),
            preferences: Some(preferences),
            startup_panel: None,
        };
        let mut offline = VariaxEditor::new(&defaults);
        offline.load_initial_library(&defaults);
        assert!(!offline.has_document());
        editor.change(|model| model.rename("Discard this draft"));
        let capture = diagnostics::TestCapture::open();
        let test_log = capture.activate();
        let frame = |editor: &mut VariaxEditor, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| editor.open_download_button(ui));
                },
            );
        };
        frame(editor, vec![]);
        let pos = editor.slot_file_buttons["open-downloaded-library"].center();
        for pressed in [true, false] {
            frame(
                editor,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.has_prompt());
        crate::editor::tests::click_prompt(&ctx, &mut app, "discard");
        let editor = app.variax();
        drop(test_log);
        let (text, records) = capture.finish();
        assert!(!text.contains("Discard this draft"));
        let result = records
            .iter()
            .find(|row| {
                row["action"]["command"] == "open_downloaded_library"
                    && row["action"]["id"] == "command_result"
            })
            .unwrap();
        assert_eq!(result["disposition"], "applied");
        assert!(
            records
                .iter()
                .any(|row| row["operation"] == result["operation"]
                    && row["action"]["decision"] == "discard")
        );
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), bytes);
        assert!(
            editor
                .status
                .contains("Choose Save As… to save a .vwb file")
        );
        assert!(editor.has_current_guitar_library());
    }

    #[test]
    fn open_file_can_be_edited_and_saved_during_connection_read() {
        let (ctx, mut app) = app();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("offline.vwb");
        let document =
            EditorDocument::from_bundle(BundleFile::new_default_bundle().unwrap(), path.clone())
                .unwrap();
        std::fs::write(&path, document.as_bytes()).unwrap();
        let editor = app.variax_mut();
        editor.load(&path);
        attach(editor);
        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        editor.refresh.worker.as_mut().unwrap().acquired = Some(Arc::new(AtomicBool::new(true)));
        editor.observe_sync_pending(true);
        assert!(editor.is_reading());
        assert!(editor.menu_busy());
        assert!(!editor.file_menu_busy());
        assert!(!editor.sync_ready(super::super::device_sync::Action::WriteSelected));
        editor.change(|preset| preset.rename("Edited offline"));
        assert!(editor.dirty());
        editor.undo();
        editor.redo();
        assert!(editor.dirty());
        app.test_action(|editor: &mut VariaxEditor, services| {
            editor.save_file(&ctx, services, false);
        });
        assert_eq!(
            EditorDocument::open(&path).unwrap().preset().name(),
            "Edited offline"
        );
        let editor = app.variax_mut();
        wait_for_completion(editor, &ctx);
        assert_eq!(editor.source_path(), Some(path.as_path()));
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Edited offline"
        );
    }

    #[test]
    fn an_old_snapshot_path_is_untouched_by_a_successful_download() {
        let (ctx, mut app) = app();
        let directory = tempfile::tempdir().unwrap();
        let preferences = directory.path().join("editor-preferences.txt");
        std::fs::write(directory.path().join("variax-library-snapshots"), b"keep").unwrap();
        let editor = app.variax_mut();
        editor.preferences_path = Some(preferences);
        attach(editor);

        editor.request_refresh(complete_capture, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        assert!(editor.status.starts_with("Read 60 guitar presets"));
        assert!(editor.error.is_none());
        assert_eq!(
            std::fs::read(directory.path().join("variax-library-snapshots")).unwrap(),
            b"keep",
        );
        assert!(!editor.has_current_guitar_library());
        editor.open_download();
        assert!(editor.has_current_guitar_library());
    }

    #[test]
    fn completion_keeps_a_late_file_open_even_when_the_document_bytes_match() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        editor.source_path = None;
        editor.library_origin = Some(LibraryOrigin::Factory);
        let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let reopened =
            EditorDocument::from_file_bytes(bytes.clone(), std::path::Path::new("same.vwb"))
                .unwrap();

        editor.start_refresh(complete_capture, true, diagnostics::begin(), false);
        // Simulate delivery of another document while the worker is active.
        editor.adopt_opened_document(reopened, None);
        wait_for_completion(editor, &ctx);
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), bytes);
        assert!(editor.library_origin.is_none());
        assert!(editor.refresh.latest_download.is_some());
    }

    #[test]
    fn completion_keeps_edits_and_drafts_added_after_replacement_was_confirmed() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        for late_edit in [true, false] {
            editor.change(|preset| preset.rename("Confirmed edit"));
            editor.request_refresh(complete_capture, diagnostics::begin(), false);
            editor.confirm_refresh(Some(true), WidgetInput::Other);
            if late_edit {
                // Synthetic editor update between authorization and result delivery.
                editor
                    .document
                    .as_mut()
                    .unwrap()
                    .apply(|preset| preset.rename("Later edit"))
                    .unwrap();
            } else {
                editor.name_draft = Some("Unfinished name".into());
            }
            let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();
            wait_for_completion(editor, &ctx);
            let document = editor.document.as_ref().unwrap();
            assert_eq!(document.as_bytes(), bytes);
            assert!(document.is_dirty() && document.can_undo());
            assert_eq!(
                editor.name_draft.as_deref(),
                (!late_edit).then_some("Unfinished name")
            );
            assert!(editor.refresh.latest_download.is_some());
            assert!(!editor.has_current_guitar_library());
        }
    }

    #[test]
    fn queued_follow_disconnect_wins_over_refresh_completion_in_the_same_poll() {
        use crate::editor::tabs::DeviceEvent;

        let (ctx, mut app) = app();
        let directory = tempfile::tempdir().unwrap();
        let preferences = directory.path().join("editor-preferences.txt");
        let snapshots = preferences.with_file_name("variax-library-snapshots");
        let editor = app.variax_mut();
        editor.preferences_path = Some(preferences);
        attach(editor);
        editor.start_refresh(complete_capture, true, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        let prior = editor.refresh.latest_download.as_ref().unwrap();
        let prior_time = prior.captured_at;
        let prior_bytes = prior.bundle.as_bytes().to_vec();
        assert!(!snapshots.exists());

        editor.change(|preset| preset.rename("Keep this edit"));
        let document = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let next_capture: ReadLibrary = |attachment, stop, progress| {
            let mut capture = complete_capture(attachment, stop, progress)?;
            let mut library = EditorDocument::from_bundle(capture.bundle, PathBuf::new())?;
            library.apply(|preset| preset.rename("Obsolete read"))?;
            capture.bundle = BundleFile::parse(library.as_bytes().to_vec())?;
            Ok(capture)
        };
        editor.request_refresh(next_capture, diagnostics::begin(), false);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        wait_for_worker(editor);
        editor.follow.queue_disconnect(&ctx);
        assert!(!editor.follow.disconnected());

        FamilyTab::poll(editor, &ctx);

        assert!(editor.follow.disconnected());
        assert!(matches!(
            editor.take_device_event(),
            Some(DeviceEvent::GuitarDisconnected(key))
                if key == editor.refresh.attachment.as_ref().unwrap().key
        ));
        assert!(!editor.refresh.busy());
        assert!(editor.refresh.active.is_none());
        let retained = editor.refresh.latest_download.as_ref().unwrap();
        assert!(
            retained.bundle.as_bytes() == prior_bytes,
            "a disconnected result replaced the retained library"
        );
        assert_eq!(retained.captured_at, prior_time);
        let current = editor.document.as_ref().unwrap();
        assert!(
            current.as_bytes() == document,
            "the edited document changed"
        );
        assert!(current.is_dirty() && current.can_undo());
        assert!(matches!(
            editor.library_origin.as_ref(),
            Some(LibraryOrigin::AttachedDownload(time, key))
                if *time == prior_time && *key == retained.attachment
        ));
        assert!(!snapshots.exists());
    }

    #[test]
    fn an_incomplete_preflight_with_failed_release_is_terminal() {
        use variax::backup::{PreflightMiss, RefreshError};

        let miss = || RefreshError::PreflightMiss(PreflightMiss::IncompleteSecondReply);
        let checked = read_failure(miss(), None);
        assert!(matches!(
            checked.retry,
            Some(SyncRetry::IdentityIncompleteSecondReply)
        ));
        assert!(checked.diagnostic.is_none());
        let unsafe_release = read_failure(miss(), Some("USB release failed.".into()));
        assert!(unsafe_release.retry.is_none());
        assert!(
            unsafe_release
                .diagnostic
                .unwrap()
                .contains("USB release failed")
        );
    }

    #[test]
    fn retired_refresh_reports_return_bridge_and_usb_cleanup_without_publishing() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let mut rig = verified_rig();
        let old = verified_tab_for(&mut rig);
        editor.observe_device(Some(&old));
        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        let previous = editor.refresh.latest_download.as_ref().unwrap().captured_at;
        editor.change(|preset| preset.rename("Keep edited model"));
        let prior_document = editor.document.as_ref().unwrap().as_bytes().to_vec();

        let interrupted: ReadLibrary = |_, _, _| {
            Err(read_failure(
                variax::backup::RefreshError::Incomplete {
                    reason: "Missing preset reply".into(),
                    restore: Restore::NoUniqueMatch { matches: 0 },
                    release_error: Some("Bridge release failed.".into()),
                },
                Some("USB release failed.".into()),
            ))
        };
        editor.start_refresh(interrupted, false, diagnostics::begin(), false);
        // Leave the completed transport result uncollected, then retire this
        // attachment. This exercises cleanup reporting, not rejection before open.
        wait_for_worker(editor);
        let profiles = crate::editor::registry::DEVICE_PROFILES;
        rig.report_guitar_disconnect(&old.device.key, profiles)
            .unwrap();
        assert!(rig.queue_guitar_refresh(&old.device.key.attachment, false));
        let replacement = verified_tab_for(&mut rig);
        editor.observe_device(Some(&replacement));
        assert_ne!(old.device.key, replacement.device.key);
        wait_for_completion(editor, &ctx);

        let Some(DeviceEvent::GuitarCleanupWarning {
            attachment,
            message,
        }) = editor.take_refresh_warning()
        else {
            panic!("retired refresh should report its cleanup failure");
        };
        assert_eq!(attachment, old.device.key);
        assert!(message.contains("No preset was reselected"));
        assert!(message.contains("Bridge release failed"));
        assert!(message.contains("USB release failed"));
        assert!(editor.local_sync_cleanup_failed());
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().captured_at,
            previous
        );
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), prior_document);
        assert!(matches!(
            editor.connection_sync_admission(true),
            SyncAdmission::Blocked(_)
        ));
        assert!(editor.take_refresh_warning().is_none());
    }

    #[test]
    fn obsolete_attachment_and_attempt_cannot_publish_or_replace_a_library() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let mut rig = verified_rig();
        let first = verified_tab_for(&mut rig);
        editor.observe_device(Some(&first));
        let capture = || {
            complete_capture(
                &Attachment::verified(&first).unwrap(),
                &AtomicBool::new(false),
                &AtomicUsize::new(0),
            )
        };

        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        let old = editor.refresh.worker.as_ref().unwrap().attempt.clone();
        wait_for_completion(editor, &ctx);
        let previous = editor.refresh.latest_download.as_ref().unwrap().captured_at;

        editor.start_refresh(complete_capture, true, diagnostics::begin(), false);
        let current = editor.refresh.worker.as_ref().unwrap().attempt.clone();
        let view = DocumentView::capture(editor);
        assert!(
            editor
                .finish_refresh(old, false, Some(view), capture())
                .is_err()
        );
        assert!(editor.refresh.accepts(&current));
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().captured_at,
            previous
        );

        let profiles = crate::editor::registry::DEVICE_PROFILES;
        rig.report_guitar_disconnect(&first.device.key, profiles)
            .unwrap();
        assert!(rig.queue_guitar_refresh(&first.device.key.attachment, false));
        let second = verified_tab_for(&mut rig);
        editor.observe_device(Some(&second));
        assert_eq!(first.device.key.attachment, second.device.key.attachment);
        assert_ne!(first.device.key, second.device.key);
        let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();
        wait_for_completion(editor, &ctx);
        assert!(
            editor
                .finish_refresh(current, false, None, capture())
                .is_err()
        );
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().captured_at,
            previous
        );
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), bytes);
        assert!(!editor.has_current_guitar_library());

        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().attachment,
            second.device.key
        );
    }

    #[test]
    fn final_bank_name_return_release_and_late_cancellation_keep_the_last_complete_library() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        editor.start_refresh(complete_capture, false, diagnostics::begin(), false);
        wait_for_completion(editor, &ctx);
        let previous = editor.refresh.latest_download.as_ref().unwrap().captured_at;
        let failures: [ReadLibrary; 3] = [
            |_, _, progress| {
                progress.store(60, Ordering::Relaxed);
                Err("Missing the final bank name.".into())
            },
            |attachment, stop, progress| {
                let mut capture = complete_capture(attachment, stop, progress)?;
                capture.playback =
                    CapturePlayback::CheckedReturn(Restore::NoUniqueMatch { matches: 2 });
                Ok(capture)
            },
            |attachment, stop, progress| {
                let mut capture = complete_capture(attachment, stop, progress)?;
                capture.release_error = Some("Failed to release the bridge.".into());
                Ok(capture)
            },
        ];
        for (read, expected) in failures.into_iter().zip([
            "Missing the final bank name",
            "Found 2 matches",
            "Failed to release the bridge",
        ]) {
            editor.start_refresh(read, true, diagnostics::begin(), false);
            wait_for_completion(editor, &ctx);
            assert!(editor.error.as_deref().unwrap().contains(expected));
            assert_eq!(
                editor.refresh.latest_download.as_ref().unwrap().captured_at,
                previous
            );
        }

        editor.start_refresh(complete_capture, true, diagnostics::begin(), false);
        wait_for_worker(editor);
        editor.cancel_operation();
        wait_for_completion(editor, &ctx);
        assert_eq!(
            editor.status,
            variax_workbench::editor_download::VARIAX_DOWNLOAD_INCOMPLETE
        );
        assert_eq!(
            editor.refresh.latest_download.as_ref().unwrap().captured_at,
            previous
        );
        assert!(!editor.has_current_guitar_library());
    }

    #[test]
    fn a_failed_or_cancelled_refresh_keeps_the_existing_document_and_history() {
        use variax_workbench::session_log::{Endpoint, SessionLog, Severity};
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let trace = Operation::with_log(&log, Endpoint::Variax);
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.change(|preset| preset.rename("Keep this"));
        let prior = editor.document.as_ref().unwrap().as_bytes().to_vec();
        attach(editor);

        let partial: ReadLibrary = |_, _, progress| {
            progress.store(19, Ordering::Relaxed);
            Err("Missing preset reply after 19 slots.".into())
        };
        editor.request_refresh(partial, trace, false);
        editor.confirm_refresh(Some(true), WidgetInput::Other);
        wait_for_completion(editor, &ctx);
        assert_eq!(
            editor.error.as_deref(),
            Some("Missing preset reply after 19 slots.")
        );
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), prior);

        let finishes_after_stop: ReadLibrary = |attachment, stop, progress| {
            while !stop.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
            complete_capture(attachment, stop, progress)
        };
        for disconnect in [false, true] {
            editor.request_refresh(finishes_after_stop, diagnostics::begin(), false);
            editor.confirm_refresh(Some(true), WidgetInput::Other);
            if disconnect {
                editor.observe_device(None);
            } else {
                editor.cancel_operation();
            }
            wait_for_completion(editor, &ctx);
            let document = editor.document.as_ref().unwrap();
            assert_eq!(document.as_bytes(), prior);
            assert!(document.is_dirty() && document.can_undo());
        }
        assert!(editor.refresh.attachment.is_none());
        attach(editor);
        assert!(editor.refresh.attachment.is_some());
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(rows.iter().any(|row| row["stage"] == "publication"
            && row["outcome"] == "failed"
            && row["reason"] == "publication_failed"
            && row["severity"] == "ERROR"));
        assert!(!text.contains("Missing preset reply after 19 slots"));
    }
}
