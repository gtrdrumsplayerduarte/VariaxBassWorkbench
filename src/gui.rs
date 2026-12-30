//! Offline Rust editor using recovered Workbench artwork and file semantics.
use eframe::egui::{self, Color32, Pos2, Rect, Sense, TextureHandle, Vec2};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use variax_workbench::device_probe::{
    self, Consent, HostRig, LinuxSysfs, ProbeBackend, ProbeMode, ProbeSession, RigBackend, Stage,
    StageStatus,
};
use variax_workbench::firmware_notice::{Device as FirmwareDevice, FirmwareNotice};
use variax_workbench::hardware_gates;
#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
use variax_workbench::hardware_gates::Gate;
use variax_workbench::pod_preset;
#[cfg(test)]
use variax_workbench::rig::ProductProfile;
use variax_workbench::rig::{Rejection, RoleKind, Session};
use variax_workbench::session_log::{
    DeviceCheckAuxAction, DeviceCheckAuxEvent, DeviceCheckIntent, Disposition, Operation,
};
use variax_workbench::{
    document::EditorDocument, preset::PresetFile, variax_library::BackupResult,
};

#[path = "families/variax/editor/mod.rs"]
mod variax_panel;
use variax_workbench::ui::{connections::Connections, theme};

#[cfg(test)]
#[path = "families/hd500x/editor/mod.rs"]
mod hd500x_panel;
#[path = "families/podxt/editor/mod.rs"]
mod podxt_panel;
#[path = "families/workbench_hd/editor/mod.rs"]
mod workbench_hd_panel;

use variax_workbench::file_picker::{FileFilter, PickFuture, PickRequest, Picker};

#[path = "app/detection/mod.rs"]
pub(crate) mod detection;
use detection::{DetectionService, Scan};

#[path = "app/registry.rs"]
mod registry;
#[path = "app/shell/mod.rs"]
pub(crate) mod shell;
#[path = "app/shell/tabs.rs"]
mod tabs;
#[path = "app/shell/worker_release.rs"]
mod worker_release;

use tabs::{
    CloseResult, EditorDefaults, EditorServices, FamilyInfo, FamilyTab, ProductFamily, TabEntry,
    TabId, TabSource, Tabs,
};

#[path = "app/shell/window.rs"]
mod window;
use window::WindowPreferences;

use shell::{CloseRequest, DetectConfirmation};

trait FileDialogs {
    fn start_picker(&mut self, request: PickRequest) -> PickFuture;

    #[cfg(test)]
    fn open_pod_tone(&mut self) -> Option<PathBuf>;
    #[cfg(test)]
    fn save_pod_tone(&mut self, suggested: &str) -> Option<PathBuf>;
    #[cfg(test)]
    fn pick_folder(&mut self) -> Option<PathBuf>;
    #[cfg(test)]
    fn queue_pod_save(&mut self, _path: Option<PathBuf>) {
        panic!("POD save queue is available only on fake dialogs");
    }
}

#[cfg(not(test))]
struct NativeDialogs;
#[cfg(not(test))]
impl FileDialogs for NativeDialogs {
    fn start_picker(&mut self, request: PickRequest) -> PickFuture {
        request.native()
    }
}

#[cfg(test)]
#[derive(Default)]
struct FakeDialogs {
    next_picker: Option<PickFuture>,
    open: std::collections::VecDeque<Option<PathBuf>>,
    save: std::collections::VecDeque<Option<PathBuf>>,
    artwork: std::collections::VecDeque<Option<PathBuf>>,
    pod_open: std::collections::VecDeque<Option<PathBuf>>,
    pod_save: std::collections::VecDeque<Option<PathBuf>>,
    #[cfg_attr(test, allow(dead_code))]
    folder: std::collections::VecDeque<Option<PathBuf>>,
}
#[cfg(test)]
impl FileDialogs for FakeDialogs {
    fn start_picker(&mut self, request: PickRequest) -> PickFuture {
        if let Some(future) = self.next_picker.take() {
            return future;
        }
        let path = match request {
            PickRequest::EditorSave { request, .. } => return self.start_picker(*request),
            PickRequest::OpenEditorFile(filters) => {
                debug_assert!(
                    filters
                        .iter()
                        .all(|filter| !filter.name.is_empty() && !filter.extensions.is_empty())
                );
                self.open.pop_front().expect("unexpected open picker")
            }
            PickRequest::OpenWorkbenchFile(home) => {
                debug_assert!(home.is_none_or(|home| home.is_absolute()));
                self.open.pop_front().expect("unexpected open picker")
            }
            PickRequest::SaveWorkbenchFile { name, extension } => {
                debug_assert!(!name.is_empty() && !extension.is_empty());
                self.save.pop_front().expect("unexpected save picker")
            }
            PickRequest::SaveSessionLog => self.save.pop_front().expect("unexpected log picker"),
            PickRequest::SaveDeviceCheckReport { name } => {
                debug_assert!(!name.is_empty());
                self.save.pop_front().expect("unexpected report picker")
            }
            PickRequest::Artwork => self.artwork.pop_front().expect("unexpected artwork picker"),
            PickRequest::OpenTone => self.open_pod_tone(),
            PickRequest::SaveTone { name } => self.save_pod_tone(&name),
            PickRequest::Folder => self.pick_folder(),
        };
        Box::pin(std::future::ready(path))
    }

    fn open_pod_tone(&mut self) -> Option<PathBuf> {
        self.pod_open
            .pop_front()
            .expect("unexpected POD tone dialog")
    }
    fn save_pod_tone(&mut self, _: &str) -> Option<PathBuf> {
        self.pod_save
            .pop_front()
            .expect("unexpected POD save dialog")
    }
    fn pick_folder(&mut self) -> Option<PathBuf> {
        self.folder.pop_front().expect("unexpected folder dialog")
    }
    fn queue_pod_save(&mut self, path: Option<PathBuf>) {
        self.pod_save.push_back(path);
    }
}

type TabPickerResult =
    Box<dyn FnOnce(&mut dyn FamilyTab, Option<PathBuf>, &mut EditorServices<'_>)>;

enum PickerAction {
    OpenFile,
    OpenWorkbenchHd(variax_workbench::workbench_hd_preview::FileKind),
    ExportSessionLog,
    BassRead {
        read: line6_devices::family::variax::bass::Read,
        attachment: variax_workbench::attachment_key::AttachmentKey,
    },
    BassWrite {
        write: variax_workbench::cli_device::bass::Write,
        attachment: variax_workbench::attachment_key::AttachmentKey,
    },
    LibraryHome,
    Backup {
        choice: BackupChoice,
        target: Option<detection::DeviceKey>,
        invocation: DeviceCheckAux,
    },
    StartupBackup(Vec<SelectedStartupBackup>),
    SaveReport {
        restart: bool,
        operation: Operation,
    },
    #[allow(dead_code)] // Editor-lane migration, see docs/reference/non-blocking-pickers.md.
    Tab {
        id: TabId,
        complete: TabPickerResult,
        editor_save: Option<EditorSaveSelection>,
        discard: Box<dyn FnOnce()>,
    },
}

struct EditorSaveSelection {
    match_extension: bool,
    extension: Option<String>,
    prompt_open: bool,
    replace: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum BackupChoice {
    Variax,
    VariaxFull,
    Podxt,
    WorkbenchHd,
}

impl BackupChoice {
    fn family(self) -> &'static str {
        match self {
            Self::Variax | Self::VariaxFull => "variax",
            Self::Podxt => "podxt",
            Self::WorkbenchHd => "workbench-hd",
        }
    }

    fn needs_verified_target(self) -> bool {
        self == Self::VariaxFull || cfg!(windows) && matches!(self, Self::Variax | Self::Podxt)
    }

    fn verified_target_name(self) -> &'static str {
        if self == Self::VariaxFull {
            Self::Variax.name()
        } else {
            self.name()
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Variax => "Variax",
            Self::VariaxFull => "Variax full program",
            Self::Podxt => "PODxt Live",
            Self::WorkbenchHd => "Workbench HD",
        }
    }
}

struct StartupBackupOffer {
    choice: BackupChoice,
    checked: bool,
    target: detection::DeviceKey,
    invocation: DeviceCheckAux,
}

struct SelectedStartupBackup {
    choice: BackupChoice,
    target: detection::DeviceKey,
    invocation: DeviceCheckAux,
}

struct StartupBackupRun {
    root: PathBuf,
    remaining: VecDeque<SelectedStartupBackup>,
}

struct BackupFeedback {
    headline: String,
    detail: String,
    folder: Option<PathBuf>,
    invocation: DeviceCheckAux,
}

impl From<BackupChoice> for DeviceCheckAuxAction {
    fn from(choice: BackupChoice) -> Self {
        match choice {
            BackupChoice::Variax => Self::VariaxBackup,
            BackupChoice::VariaxFull => Self::VariaxFullBackup,
            BackupChoice::Podxt => Self::PodxtBackup,
            BackupChoice::WorkbenchHd => Self::WorkbenchHdBackup,
        }
    }
}

#[derive(Clone)]
struct DeviceCheckAux {
    action: DeviceCheckAuxAction,
    operation: Operation,
}

impl DeviceCheckAux {
    fn record(&self, event: DeviceCheckAuxEvent, disposition: Disposition) {
        self.operation
            .device_check_aux(self.action, event, disposition);
    }

    #[cfg(any(test, feature = "usb"))]
    fn child(&self) -> Self {
        Self {
            action: self.action,
            operation: self.operation.child(self.action.endpoint()),
        }
    }
}

struct DeviceOperationJob<T> {
    receiver: std::sync::mpsc::Receiver<DeviceOperationEvent<T>>,
    invocation: DeviceCheckAux,
}

#[cfg(any(test, feature = "usb"))]
fn start_device_operation<T: Send + 'static>(
    parent: DeviceCheckAux,
    run: impl FnOnce(&std::sync::mpsc::Sender<DeviceOperationEvent<T>>) -> Result<T, String>
    + Send
    + 'static,
) -> DeviceOperationJob<T> {
    let (tx, receiver) = std::sync::mpsc::channel();
    let invocation = parent.child();
    let worker = invocation.clone();
    std::thread::spawn(move || {
        worker.record(DeviceCheckAuxEvent::WorkerStarted, Disposition::Accepted);
        let result = worker.operation.observe_device(|| run(&tx));
        let _ = tx.send(DeviceOperationEvent::Finished(result));
    });
    DeviceOperationJob {
        receiver,
        invocation,
    }
}

impl<T> DeviceOperationJob<T> {
    fn poll(&self, notice: &mut String, folder: &mut Option<PathBuf>) -> Option<Result<T, String>> {
        use std::sync::mpsc::TryRecvError;
        let result = loop {
            match self.receiver.try_recv() {
                Ok(DeviceOperationEvent::Progress(line)) => *notice = line,
                Ok(DeviceOperationEvent::Saved(path)) => *folder = Some(path),
                Ok(DeviceOperationEvent::Finished(result)) => break result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    break Err("The device operation ended without a result.".into());
                }
            }
        };
        self.invocation.record(
            DeviceCheckAuxEvent::WorkerCompleted,
            if result.is_ok() {
                Disposition::Applied
            } else {
                Disposition::Failed
            },
        );
        Some(result)
    }
}

#[cfg_attr(any(test, not(feature = "usb")), allow(dead_code))]
enum DeviceOperationEvent<T> {
    Progress(String),
    Saved(PathBuf),
    Finished(Result<T, String>),
}

fn backup_offered(choice: BackupChoice) -> bool {
    #[cfg(feature = "usb")]
    {
        use variax_workbench::library_backup::{Which, full_variax_offered, offered_for};
        match choice {
            BackupChoice::Podxt => offered_for(Which::Podxt),
            BackupChoice::Variax => offered_for(Which::Variax),
            BackupChoice::VariaxFull => full_variax_offered(),
            BackupChoice::WorkbenchHd => cfg!(test),
        }
    }
    #[cfg(not(feature = "usb"))]
    {
        let _ = choice;
        false
    }
}

fn tone_offered() -> bool {
    #[cfg(feature = "usb")]
    {
        variax_workbench::podxt_live::offered()
    }
    #[cfg(not(feature = "usb"))]
    {
        false
    }
}

fn device_check_platform_notice() -> Option<&'static str> {
    if cfg!(all(test, target_os = "macos")) {
        Some(variax_workbench::MAC_CONNECTION_UNAVAILABLE)
    } else if device_probe::windows_podxt_check_available() {
        None
    } else {
        variax_workbench::offline_device_notice()
    }
}

fn parse_tone_channel(text: &str) -> Result<String, String> {
    #[cfg(feature = "usb")]
    {
        variax_workbench::podxt_live::parse_channel(text).map(|location| location.label())
    }
    #[cfg(not(feature = "usb"))]
    {
        let _ = text;
        Err(variax_workbench::TONE_CHECK_UNAVAILABLE.into())
    }
}

fn channel_does(label: &str) -> String {
    format!(
        "Switches the PODxt Live to channel {label}, like the footswitch, and leaves it there. \
         The app reads the saved tones first. If the current tone has unsaved edits, nothing is \
         switched. Nothing is saved. This can take a few minutes. Leave this window open until \
         it finishes."
    )
}

const BACKUP_INTRO: &str = "Backup is separate from the steps above. Step 4 stays off. Nothing is written back to either device. No is the default. Backups go to Documents/Rig Check/backup unless you choose another folder.";
const BACKUP_VARIAX: &str = "Back up the Variax";
const BACKUP_PODXT: &str = "Back up the PODxt Live";
const BACKUP_VARIAX_DOES: &str = "Reads all 60 guitar presets. The guitar changes preset while this runs, then the app tries to put the original preset back. Leave this window open until it finishes.";
const BACKUP_PODXT_DOES: &str = "Reads the stored tones and setups. The current tone is not changed on purpose. It also asks which model packs are installed. Leave this window open until it finishes.";
const BACKUP_VARIAX_FULL: &str = "Back up all Variax program bytes";
const BACKUP_VARIAX_FULL_DOES: &str = "Reads 60 presets and 35 data chunks per preset (2,100 reads). Allow several minutes. The guitar changes presets while the backup runs. The app then tries to reselect the original. Leave the guitar controls alone.";
const BACKUP_VARIAX_FULL_YES: &str = "Yes, back up all program bytes";
const BACKUP_VARIAX_YES: &str = "Yes, back up the Variax";
const BACKUP_PODXT_YES: &str = "Yes, back up the PODxt Live";
const TONE_INTRO: &str = "Tone checks are separate from the steps above. Step 4 stays off. No is the default. Nothing is saved onto the PODxt.";
const TONE_TRY: &str = "Try a change and put it back";
const TONE_TRY_DOES: &str = "Changes treble, mid, one EQ band, and the modulation, delay and reverb switches, and moves modulation before or after the amp. It reads them back, then puts the original values back. The stomp is not changed. Nothing is saved. Leave this window open until it finishes.";
const TONE_TRY_YES: &str = "Yes, try it and put it back";
const TONE_CHANNEL: &str = "Play a saved tone";
const TONE_CHANNEL_YES: &str = "Yes, play that saved tone";
const TONE_KEEP: &str = "Leaving a change on the PODxt stays off.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToneChoice {
    Try,
    Channel,
}

impl From<ToneChoice> for DeviceCheckAuxAction {
    fn from(choice: ToneChoice) -> Self {
        match choice {
            ToneChoice::Try => Self::TryCurrentTone,
            ToneChoice::Channel => Self::PlaySavedTone,
        }
    }
}

#[cfg(test)]
type DeviceCheckBackupFixture = Box<
    dyn FnOnce(
            BackupChoice,
            &Path,
            &std::sync::mpsc::Sender<DeviceOperationEvent<BackupResult>>,
        ) -> Result<BackupResult, String>
        + Send,
>;
#[cfg(test)]
type DeviceCheckToneFixture = Box<dyn FnOnce(ToneChoice, String) -> Result<String, String> + Send>;

struct Workbench {
    dialogs: Box<dyn FileDialogs>,
    picker: Picker<PickerAction>,
    // Present only while the shared slot belongs to a logged shell command.
    shell_picker: Option<shell::ShellInvocation>,
    bass_read_job: Option<shell::BassReadJob>,
    bass_read_result: Option<shell::BassReadResult>,
    bass_store_confirmation: Option<shell::BassStoreConfirmation>,
    help: bool,
    editor_chrome: shell::EditorChrome,
    session_log_panel: shell::SessionLogPanel,
    permit_close: bool,
    theme_polled: Instant,
    theme_text: String,
    window_preferences: Option<WindowPreferences>,
    screenshot: Option<PathBuf>,
    frame_count: u32,
    device_check_open: bool,
    device_check_notice: String,
    /// Backup question waiting for Yes or No. Nothing is sent until Yes.
    backup_choice: Option<BackupChoice>,
    backup_root: Option<PathBuf>,
    startup_backup_decisions: std::collections::HashMap<BackupChoice, bool>,
    startup_backup: Vec<StartupBackupOffer>,
    startup_backup_run: Option<StartupBackupRun>,
    backup_active: Option<BackupChoice>,
    backup_progress: String,
    backup_saved: Option<PathBuf>,
    backup_results: Vec<BackupFeedback>,
    backup_reveal: Option<(
        std::sync::mpsc::Receiver<std::io::Result<()>>,
        DeviceCheckAux,
    )>,
    startup_backup_enabled: bool,
    backup_rx: Option<DeviceOperationJob<variax_workbench::variax_library::BackupResult>>,
    backup_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Tone question waiting for Yes or No. Nothing is sent until Yes.
    tone_choice: Option<ToneChoice>,
    tone_channel: String,
    tone_rx: Option<DeviceOperationJob<String>>,
    /// True only after the step 2 report from this session was saved. A later
    /// answer of step 2 clears it. Restarting for the G1 check requires it.
    device_check_step_two_saved: bool,
    device_check: Option<ProbeSession<RigBackend>>,
    device_check_stage: Option<shell::DeviceCheckStage>,
    #[cfg(test)]
    device_check_backup_fixture: Option<DeviceCheckBackupFixture>,
    #[cfg(test)]
    device_check_tone_fixture: Option<DeviceCheckToneFixture>,
    #[cfg(test)]
    device_check_before_stage: Option<Box<dyn FnOnce() + Send>>,
    device_check_focus: Option<Stage>,
    last_stage_yes_click: Option<Pos2>,
    #[cfg(test)]
    pending_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    tools_menu_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    #[cfg(test)]
    device_check_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    device_check_button_ids: HashMap<&'static str, egui::Id>,
    #[cfg(test)]
    device_check_visible: String,
    tabs: Tabs,
    connections: Connections,
    #[cfg(target_os = "windows")]
    windows_driver_status: Option<(
        Instant,
        Result<Vec<variax_workbench::windows_driver_status::DriverBinding>, String>,
    )>,
    startup_connection: bool,
    connection_inventory: shell::ConnectionInventory,
    detection: Option<DetectionService>,
    physical_usb: Option<line6_devices::transport::physical_usb::Monitor>,
    detect_confirmation: Option<DetectConfirmation>,
    inventory_refresh: detection::InventoryRefresh,
    next_detection: Instant,
    detection_status: Option<String>,
    #[cfg(test)]
    detection_buttons: HashMap<&'static str, Rect>,
    defaults: EditorDefaults,
    shell_error: Option<String>,
    shell_status: String,
    close_request: Option<CloseRequest>,
    close_invocation: Option<shell::ShellInvocation>,
    queued_quit: Option<shell::ShellInvocation>,
    close_release_failed: bool,
    quit_release_warning_until: Option<Instant>,
    waiting_for_hardware: bool,
    closing_tab: Option<TabId>,
    close_discards: Vec<tabs::DeferredDiscard>,
    wb2_factory_names: Option<Vec<String>>,
    wb2_quit_files: Option<variax_workbench::workbench_hd_quit::SessionFiles>,
    #[cfg(test)]
    tab_buttons: HashMap<&'static str, Rect>,
    /// When set, the header uses the macOS traffic-light inset. Production
    /// macOS always does; Linux tests turn this on to measure that inset.
    #[cfg(test)]
    clear_window_controls: bool,
}

impl Workbench {
    fn refresh_theme(&mut self, ctx: &egui::Context) {
        if self.theme_polled.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.theme_polled = Instant::now();
        let text = std::env::var_os("HOME")
            .and_then(|home| {
                fs::read_to_string(
                    Path::new(&home).join(".local/state/omarchy/current/theme/colors.toml"),
                )
                .ok()
            })
            .unwrap_or_default();
        if text != self.theme_text {
            self.theme_text = text;
            let color = |key: &str, default| {
                self.theme_text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once('=')?;
                        if name.trim() != key {
                            return None;
                        }
                        let value = value.trim().trim_matches('"').strip_prefix('#')?;
                        let value = u32::from_str_radix(value, 16).ok()?;
                        Some(Color32::from_rgb(
                            (value >> 16) as u8,
                            (value >> 8) as u8,
                            value as u8,
                        ))
                    })
                    .unwrap_or(default)
            };
            let accent = color("accent", Color32::from_rgb(255, 214, 10));
            let background = color("background", Color32::from_rgb(26, 27, 38));
            ctx.style_mut(|style| {
                style.visuals.selection.bg_fill = accent.gamma_multiply(0.35);
                style.visuals.hyperlink_color = accent;
                style.visuals.panel_fill = background;
            });
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

impl eframe::App for Workbench {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(window) = &mut self.window_preferences {
            ctx.input(|input| window.observe(input.viewport(), input.viewport_rect().size()));
        }
        self.render(ctx);
    }

    #[cfg(not(windows))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.finish_exit();
    }

    #[cfg(windows)]
    fn on_exit(&mut self) {
        self.finish_exit();
    }
}

impl Workbench {
    fn finish_exit(&mut self) {
        if let Some(job) = self.bass_read_job.take() {
            job.stop_and_join();
        }
        self.release_devices_on_exit();
        if self.permit_close
            && let Some(window) = &self.window_preferences
            && let Err(error) = window.save()
        {
            eprintln!("Could not save window preferences: {error}");
        }
    }

    fn device_check_button(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        label: &str,
    ) -> egui::Response {
        let response = ui.add(
            egui::Button::new(egui::RichText::new(label).size(theme::BODY))
                .min_size(egui::vec2(theme::TARGET, theme::TARGET)),
        );
        #[cfg(test)]
        {
            self.device_check_buttons.insert(id, response.rect);
            self.device_check_button_ids.insert(id, response.id);
        }
        #[cfg(not(test))]
        let _ = id;
        response
    }

    fn new_device_check() -> ProbeSession<RigBackend> {
        #[cfg(not(test))]
        let reader = LinuxSysfs::new();
        #[cfg(test)]
        let reader = {
            // The default headless window uses a private empty fixture. Tests
            // needing a reply inject either a fake tree or a scripted rig.
            static FIXTURE: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
            LinuxSysfs::with_root(FIXTURE.get_or_init(|| tempfile::tempdir().unwrap()).path())
        };
        let rig = HostRig::new(reader);
        #[cfg(not(test))]
        let rig = rig.with_native_editor_route();
        ProbeSession::new(RigBackend::ThisComputer(rig))
    }

    fn device_check(&self) -> &ProbeSession<RigBackend> {
        self.device_check
            .as_ref()
            .expect("the Device Check stage worker owns the session until it finishes")
    }

    fn restart_device_check(&mut self) {
        #[cfg(not(test))]
        let probe = Self::new_device_check();
        #[cfg(test)]
        let probe = ProbeSession::new(match self.device_check().backend() {
            RigBackend::ThisComputer(rig) => {
                RigBackend::ThisComputer(HostRig::new(rig.reader().clone()))
            }
            RigBackend::Simulated(rig) => {
                RigBackend::Simulated(device_probe::SimulatedRig::new(rig.scenario()))
            }
        });
        self.device_check = Some(probe);
        self.device_check_focus = None;
        self.last_stage_yes_click = None;
        self.device_check_step_two_saved = false;
        self.device_check_notice.clear();
    }

    /// Saves the sanitized report only. A failure is shown as a fixed phrase
    /// and does not answer or rerun a stage.
    fn note_sanitized_report_save(&mut self, path: &Path) -> Disposition {
        match self.device_check().save_sanitized_report(path) {
            Ok(()) => {
                if self.device_check().identification_answered() {
                    self.device_check_step_two_saved = true;
                }
                self.device_check_notice = "Steps 1–2 report saved.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.device_check_notice = error.to_string();
                Disposition::Failed
            }
        }
    }

    fn poll_backup(&mut self, ctx: &egui::Context) {
        if let Some((reveal, invocation)) = &self.backup_reveal {
            match reveal.try_recv() {
                Ok(result) => {
                    invocation.record(
                        DeviceCheckAuxEvent::RevealBackupFolder,
                        if result.is_ok() {
                            Disposition::Applied
                        } else {
                            Disposition::Failed
                        },
                    );
                    self.backup_reveal = None;
                    if let Err(error) = result {
                        self.shell_error =
                            Some(format!("Could not reveal the backup folder. {error}"));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    invocation.record(DeviceCheckAuxEvent::RevealBackupFolder, Disposition::Failed);
                    self.backup_reveal = None;
                }
            }
        }
        if let Some(job) = &self.backup_rx {
            let Some(result) = job.poll(&mut self.backup_progress, &mut self.backup_saved) else {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            };
            let invocation = job.invocation.clone();
            let choice = self.backup_active.take().expect("backup job has a device");
            self.backup_rx = None;
            self.backup_cancel = None;
            let (outcome, detail) = match result {
                Ok(BackupResult::Variax { backup, notice }) => {
                    self.backup_saved = Some(backup.folder().to_owned());
                    ("succeeded", notice)
                }
                Ok(BackupResult::Podxt { backup, notice }) => {
                    self.backup_saved = Some(backup.folder().to_owned());
                    ("succeeded", notice)
                }
                Ok(BackupResult::WorkbenchHd { folder, notice }) => {
                    self.backup_saved = Some(folder);
                    ("succeeded", notice)
                }
                Err(detail) => ("failed", detail),
            };
            self.record_backup_feedback(choice, invocation, outcome, detail);
        }
        let quitting = self.close_request.is_some() || self.permit_close;
        while self.backup_rx.is_none()
            && let Some(run) = &mut self.startup_backup_run
        {
            if quitting {
                run.remaining.clear();
            }
            let Some(selected) = run.remaining.pop_front() else {
                break;
            };
            let root = run.root.clone();
            self.start_backup_in(
                selected.choice,
                Some(selected.target),
                Some(root),
                selected.invocation,
            );
        }
    }

    fn record_backup_feedback(
        &mut self,
        choice: BackupChoice,
        invocation: DeviceCheckAux,
        outcome: &str,
        detail: String,
    ) {
        let headline = format!("{} backup {outcome}.", choice.name());
        self.shell_status = headline.clone();
        self.backup_results.push(BackupFeedback {
            headline,
            detail,
            folder: self.backup_saved.take(),
            invocation,
        });
    }

    fn show_backup_feedback(&mut self, ui: &mut egui::Ui) -> String {
        let mut visible = String::new();
        if let Some(choice) = self.backup_active {
            ui.strong(format!("Backing up {}", choice.name()));
            ui.label(&self.backup_progress);
            visible.push_str(&self.backup_progress);
            if let Some(cancel) = &self.backup_cancel {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    ui.label("Stopping after the current request and returning the driver.");
                } else if self
                    .device_check_button(ui, "backup-stop", "Cancel backup")
                    .clicked()
                {
                    self.cancel_full_backup();
                }
            }
        }
        let mut reveal = None;
        for (index, result) in self.backup_results.iter().enumerate() {
            ui.strong(&result.headline);
            ui.label(&result.detail);
            visible.push_str(&format!("\n{}\n{}", result.headline, result.detail));
            if let Some(folder) = &result.folder {
                let display = folder.display().to_string();
                if !result.detail.contains(&display) {
                    ui.label(&display);
                }
                visible.push_str(&format!("\n{}", folder.display()));
                if ui
                    .push_id(index, |ui| {
                        ui.add_enabled(
                            self.backup_reveal.is_none(),
                            egui::Button::new("Reveal folder"),
                        )
                    })
                    .inner
                    .clicked()
                {
                    reveal = Some((folder.clone(), result.invocation.clone()));
                }
            }
        }
        if let Some((folder, invocation)) = reveal {
            match shell::open_folder_async(folder) {
                Ok(receiver) => {
                    invocation.record(DeviceCheckAuxEvent::RevealBackupFolder, Disposition::Queued);
                    self.backup_reveal = Some((receiver, invocation));
                }
                Err(error) => {
                    invocation.record(DeviceCheckAuxEvent::RevealBackupFolder, Disposition::Failed);
                    self.shell_error = Some(format!("Could not reveal the backup folder. {error}"));
                }
            }
        }
        visible
    }

    fn firmware_notices(&self) -> impl Iterator<Item = FirmwareNotice> + '_ {
        self.detection
            .iter()
            .flat_map(DetectionService::firmware_notices)
            .chain(
                self.device_check
                    .as_ref()
                    .and_then(ProbeSession::firmware_notice)
                    .or_else(|| {
                        self.device_check_stage
                            .as_ref()
                            .and_then(|job| job.firmware_notice)
                    }),
            )
    }

    fn firmware_unverified(&self, device: FirmwareDevice) -> bool {
        self.firmware_notices()
            .any(|notice| notice.device() == device)
    }

    fn backup_firmware_blocked(&self, choice: BackupChoice) -> bool {
        if choice == BackupChoice::WorkbenchHd {
            return false;
        }
        self.firmware_notices().any(|notice| match notice.device() {
            FirmwareDevice::Podxt => true,
            FirmwareDevice::Variax => choice != BackupChoice::Podxt && !notice.read_only_profile(),
        })
    }

    fn verified_backup_guitar(&self) -> Option<&detection::DeviceKey> {
        self.verified_backup_device(BackupChoice::Variax)
    }

    fn start_backup(&mut self, ctx: &egui::Context, choice: BackupChoice, choose_folder: bool) {
        let invocation = self.device_check_aux(choice, Consent::Yes);
        self.backup_results.clear();
        if self.backup_firmware_blocked(choice) {
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            return;
        }
        let target = if choice.needs_verified_target() {
            let Some(device) = self.verified_backup_device(choice) else {
                self.device_check_notice = format!(
                    "Wait for a verified {} connection.",
                    choice.verified_target_name()
                );
                invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
                return;
            };
            Some(device.clone())
        } else {
            None
        };
        if !choose_folder {
            if let Some(root) = self.backup_root.clone() {
                self.backup_choice = None;
                self.start_backup_in(choice, target, Some(root), invocation);
            } else {
                self.device_check_notice =
                    "The default backup folder is unavailable. Choose another folder.".into();
                invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            }
            return;
        }
        if self.request_picker(
            ctx,
            PickRequest::Folder,
            PickerAction::Backup {
                choice,
                target,
                invocation: invocation.clone(),
            },
        ) {
            self.backup_choice = None;
            invocation.record(DeviceCheckAuxEvent::PickerAdmission, Disposition::Queued);
        } else {
            invocation.record(DeviceCheckAuxEvent::PickerAdmission, Disposition::Blocked);
        }
    }

    fn startup_backup_choices(&mut self, root: &Path) -> Vec<BackupChoice> {
        [
            BackupChoice::Variax,
            BackupChoice::Podxt,
            BackupChoice::WorkbenchHd,
        ]
        .into_iter()
        .filter(|&choice| {
            if !backup_offered(choice)
                || self.backup_firmware_blocked(choice)
                || self.verified_backup_device(choice).is_none()
            {
                return false;
            }
            !*self
                .startup_backup_decisions
                .entry(choice)
                .or_insert_with(|| {
                    variax_workbench::startup_backup_decided_in(
                        root,
                        self.backup_root.as_deref(),
                        choice.family(),
                    )
                })
        })
        .collect()
    }

    fn verified_backup_device(&self, choice: BackupChoice) -> Option<&detection::DeviceKey> {
        let mut verified = self
            .tabs
            .entries
            .iter()
            .filter_map(|entry| entry.device.as_ref())
            .filter(|tab| {
                tab.device.key.family_id == choice.family()
                    && (tab.verified_attachment().is_some()
                        || (choice.family() == "variax"
                            && tab.device.key.attachment.usb_location().is_some()
                            && tab
                                .guitar_firmware_notice()
                                .is_some_and(|notice| notice.read_only_profile())))
            });
        match (verified.next(), verified.next()) {
            (Some(tab), None) => Some(&tab.device.key),
            _ => None,
        }
    }

    fn startup_backup_dialog(&mut self, ctx: &egui::Context) {
        if self.has_prompt() || self.permit_close || self.picker.is_open() {
            return;
        }
        if let Some(run) = &self.startup_backup_run {
            let done = run.remaining.is_empty() && self.backup_rx.is_none();
            let modal = egui::Modal::new(egui::Id::new("startup-library-backup")).show(ctx, |ui| {
                ui.set_max_width(460.0_f32.min(ctx.content_rect().width() - 32.0));
                ui.heading("Library backup");
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 120.0).max(100.0))
                    .show(ui, |ui| self.show_backup_feedback(ui));
                done && self
                    .device_check_button(ui, "backup-done", "Done")
                    .clicked()
            });
            if done && (modal.inner || modal.should_close()) {
                self.startup_backup_run = None;
            }
            return;
        }
        if !self.startup_backup_enabled
            || self.startup_connection
            || self.backup_rx.is_some()
            || self.device_check_open
            || self.tone_rx.is_some()
        {
            return;
        }
        let Some(root) = self
            .defaults
            .preferences
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
        else {
            return;
        };
        let available = self.startup_backup_choices(&root);
        let opening = self.startup_backup.is_empty();
        let targets: Vec<_> = available
            .into_iter()
            .filter_map(|choice| {
                self.verified_backup_device(choice)
                    .cloned()
                    .map(|target| (choice, target))
            })
            .collect();
        self.startup_backup.retain(|offer| {
            targets
                .iter()
                .any(|(choice, target)| *choice == offer.choice && *target == offer.target)
        });
        for (choice, target) in targets {
            if !self
                .startup_backup
                .iter()
                .any(|offer| offer.choice == choice)
            {
                let invocation = self.device_check_aux_invocation(choice);
                invocation.record(DeviceCheckAuxEvent::StartupOffer, Disposition::Accepted);
                self.startup_backup.push(StartupBackupOffer {
                    choice,
                    checked: true,
                    target,
                    invocation,
                });
            }
        }
        if self.startup_backup.is_empty() {
            return;
        }
        let modal = egui::Modal::new(egui::Id::new("startup-library-backup")).show(ctx, |ui| {
            ui.heading("Back up device libraries?");
            for offer in &mut self.startup_backup {
                let response = ui.checkbox(&mut offer.checked, offer.choice.name());
                #[cfg(test)]
                self.device_check_buttons
                    .insert(offer.choice.family(), response.rect);
                if response.changed() {
                    offer.invocation.record(
                        DeviceCheckAuxEvent::StartupSelection {
                            selected: offer.checked,
                        },
                        Disposition::Applied,
                    );
                }
                if offer.choice == BackupChoice::Variax {
                    ui.label("The guitar changes presets while it is backed up.");
                }
            }
            let selected = self.startup_backup.iter().any(|offer| offer.checked);
            ui.horizontal_wrapped(|ui| {
                let backup = ui
                    .add_enabled_ui(selected && self.backup_root.is_some(), |ui| {
                        self.device_check_button(ui, "startup-backup-yes", "Back up")
                    })
                    .inner;
                if selected && (opening || ctx.memory(|memory| memory.focused().is_none())) {
                    backup.request_focus();
                }
                let alternate = ui
                    .add_enabled_ui(selected, |ui| {
                        self.device_check_button(
                            ui,
                            "startup-backup-folder",
                            "Back up to another folder…",
                        )
                    })
                    .inner;
                let skip = self.device_check_button(ui, "startup-backup-skip", "Skip");
                if backup.clicked() {
                    Some((true, false))
                } else if alternate.clicked() {
                    Some((true, true))
                } else if skip.clicked() {
                    Some((false, false))
                } else {
                    None
                }
            })
            .inner
        });
        if let Some((accept, choose_folder)) = modal
            .inner
            .or_else(|| modal.should_close().then_some((false, false)))
        {
            let offer = std::mem::take(&mut self.startup_backup);
            let choices: Vec<_> = offer
                .iter()
                .map(|row| (row.choice.family(), accept && row.checked))
                .collect();
            let saved = variax_workbench::remember_startup_backup_offer(&root, &choices);
            let mut selected = Vec::new();
            for row in offer {
                self.startup_backup_decisions.insert(row.choice, true);
                let accepted = accept && row.checked;
                row.invocation.record(
                    DeviceCheckAuxEvent::StartupChoice { accepted },
                    if saved.is_err() {
                        Disposition::Failed
                    } else if accepted {
                        Disposition::Accepted
                    } else {
                        Disposition::Cancelled
                    },
                );
                if accepted {
                    row.invocation.record(
                        DeviceCheckAuxEvent::Consent {
                            choice: Consent::Yes,
                        },
                        Disposition::Accepted,
                    );
                    selected.push(SelectedStartupBackup {
                        choice: row.choice,
                        target: row.target,
                        invocation: row.invocation,
                    });
                }
            }
            if let Err(error) = saved {
                self.shell_error = Some(error);
                self.startup_backup_enabled = false;
            } else if !selected.is_empty() && !choose_folder {
                self.start_startup_backups(selected, self.backup_root.clone());
                ctx.request_repaint();
            } else if !selected.is_empty() {
                let invocations: Vec<_> = selected
                    .iter()
                    .map(|selected| selected.invocation.clone())
                    .collect();
                let admitted = self.request_picker(
                    ctx,
                    PickRequest::Folder,
                    PickerAction::StartupBackup(selected),
                );
                for invocation in invocations {
                    invocation.record(
                        DeviceCheckAuxEvent::PickerAdmission,
                        if admitted {
                            Disposition::Queued
                        } else {
                            Disposition::Blocked
                        },
                    );
                }
            }
        }
    }

    fn start_startup_backups(
        &mut self,
        choices: Vec<SelectedStartupBackup>,
        root: Option<PathBuf>,
    ) {
        self.backup_results.clear();
        if let Some(root) = root {
            self.startup_backup_run = Some(StartupBackupRun {
                root,
                remaining: choices.into(),
            });
        } else {
            for SelectedStartupBackup {
                choice, invocation, ..
            } in choices
            {
                self.record_backup_feedback(
                    choice,
                    invocation,
                    "cancelled",
                    "No folder chosen. Nothing was read.".into(),
                );
            }
            self.startup_backup_run = Some(StartupBackupRun {
                root: PathBuf::new(),
                remaining: VecDeque::new(),
            });
        }
    }

    fn start_backup_in(
        &mut self,
        choice: BackupChoice,
        target: Option<detection::DeviceKey>,
        root: Option<PathBuf>,
        invocation: DeviceCheckAux,
    ) {
        if self.backup_firmware_blocked(choice)
            || (self.startup_backup_run.is_some()
                && (self.verified_backup_device(choice) != target.as_ref()
                    || target.as_ref().is_some_and(|target| {
                        target.attachment.standalone_variax
                            && target.attachment.usb_location().is_none()
                    })))
        {
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            self.record_backup_feedback(
                choice,
                invocation,
                "failed",
                "The device is no longer verified. Nothing was read.".into(),
            );
            return;
        }
        let Some(root) = root else {
            self.device_check_notice = "No folder chosen. Nothing was sent.".into();
            return;
        };
        if choice.needs_verified_target()
            && (target.is_none() || self.verified_backup_device(choice) != target.as_ref())
        {
            self.device_check_notice = format!(
                "The verified {} connection changed. Nothing was sent.",
                choice.verified_target_name()
            );
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            return;
        }
        self.backup_progress = "Starting backup…".into();
        self.backup_saved = None;
        #[cfg(test)]
        if let Some(run) = self.device_check_backup_fixture.take() {
            self.backup_active = Some(choice);
            self.backup_rx = Some(start_device_operation(invocation, move |tx| {
                run(choice, &root, tx)
            }));
            return;
        }
        #[cfg(all(not(test), feature = "usb"))]
        {
            use variax_workbench::library_backup::{self, Which};
            use variax_workbench::variax_library::LibraryPreferences;

            let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            if choice == BackupChoice::VariaxFull {
                self.backup_cancel = Some(cancelled.clone());
            }
            self.device_check_notice.clear();
            self.backup_active = Some(choice);
            let preferences = self.defaults.preferences.clone();
            self.backup_rx = Some(start_device_operation(invocation, move |tx| {
                let progress = |line: &str| {
                    let _ = tx.send(DeviceOperationEvent::Progress(line.to_owned()));
                };
                let saved = |path: &Path| {
                    let _ = tx.send(DeviceOperationEvent::Saved(path.to_owned()));
                };
                let mut result = match choice {
                    BackupChoice::Variax | BackupChoice::Podxt => {
                        let which = if choice == BackupChoice::Variax {
                            Which::Variax
                        } else {
                            Which::Podxt
                        };
                        library_backup::run(
                            which,
                            &root,
                            target.as_ref().map(|key| &key.attachment),
                            progress,
                            saved,
                        )
                    }
                    BackupChoice::VariaxFull => target
                        .as_ref()
                        .and_then(|key| {
                            key.attachment.usb_location().map(|(path, address)| {
                                (key, (path, address, key.attachment.usb_attachment_token()))
                            })
                        })
                        .ok_or_else(|| "No verified Variax attachment.".to_owned())
                        .and_then(|(key, location)| {
                            library_backup::run_full_variax(
                                &root,
                                location,
                                key.attachment.standalone_variax,
                                &cancelled,
                                progress,
                                saved,
                            )
                        }),
                    BackupChoice::WorkbenchHd => Err(
                        "Workbench HD backup is unavailable until the native route is verified."
                            .into(),
                    ),
                };
                if let Some(path) = preferences.as_deref()
                    && let Ok(backup_result) = &mut result
                {
                    let preferences = LibraryPreferences::new(path);
                    let (saved, notice) = match backup_result {
                        BackupResult::Variax { backup, notice } => {
                            (preferences.remember_backup(backup), notice)
                        }
                        BackupResult::Podxt { backup, notice } => {
                            (preferences.remember_podxt_backup(backup), notice)
                        }
                        BackupResult::WorkbenchHd { .. } => {
                            unreachable!("native HD backup is not admitted")
                        }
                    };
                    if let Err(error) = saved {
                        notice.push_str(&format!(
                            " Could not remember this library for startup: {error}"
                        ));
                    }
                }
                result
            }));
        }
        #[cfg(any(test, not(feature = "usb")))]
        {
            let _ = root;
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            self.device_check_notice = variax_workbench::LIBRARY_BACKUP_UNAVAILABLE.into();
        }
    }

    fn cancel_full_backup(&self) {
        if let Some(cancel) = &self.backup_cancel {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(job) = &self.backup_rx {
                job.invocation
                    .record(DeviceCheckAuxEvent::StopRequested, Disposition::Accepted);
            }
        }
    }

    fn poll_tone(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.tone_rx else {
            return;
        };
        if let Some(result) = job.poll(&mut self.device_check_notice, &mut None) {
            self.tone_rx = None;
            self.device_check_notice = match result {
                Ok(text) => text,
                Err(text) => text,
            };
            self.shell_status = "Tone check finished. See Device check for the result.".into();
        } else {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn start_tone(&mut self, choice: ToneChoice) {
        let invocation = self.device_check_aux(choice, Consent::Yes);
        self.tone_choice = None;
        if self.firmware_unverified(FirmwareDevice::Podxt) {
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            return;
        }
        if self.backup_rx.is_some() || self.tone_rx.is_some() {
            self.device_check_notice = "Wait until the current check finishes.".into();
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            return;
        }
        #[cfg(test)]
        if let Some(run) = self.device_check_tone_fixture.take() {
            let channel = self.tone_channel.clone();
            self.tone_rx = Some(start_device_operation(invocation, move |_| {
                run(choice, channel)
            }));
            return;
        }
        #[cfg(all(not(test), feature = "usb"))]
        {
            let channel = self.tone_channel.clone();
            self.device_check_notice = "Tone check started. Leave this window open.".into();
            self.tone_rx = Some(start_device_operation(invocation, move |tx| {
                let progress = |line: &str| {
                    let _ = tx.send(DeviceOperationEvent::Progress(line.to_owned()));
                };
                match choice {
                    ToneChoice::Try => variax_workbench::podxt_live::run_try(progress),
                    ToneChoice::Channel => {
                        variax_workbench::podxt_live::run_channel(&channel, progress)
                    }
                }
            }));
        }
        #[cfg(any(test, not(feature = "usb")))]
        {
            invocation.record(DeviceCheckAuxEvent::WorkerAdmission, Disposition::Blocked);
            self.device_check_notice = variax_workbench::TONE_CHECK_UNAVAILABLE.into();
        }
    }

    fn device_check_yes_clicked(&mut self, yes: &egui::Response, repeated_key: bool) -> bool {
        if !yes.clicked() {
            return false;
        }
        if yes.clicked_by(egui::PointerButton::Primary) {
            let pos = yes.interact_pointer_pos();
            // egui counts successive clicks across widgets. Reject only a
            // repeat of the previous Yes gesture at the same pointer spot.
            if (yes.double_clicked() || yes.triple_clicked())
                && pos
                    .zip(self.last_stage_yes_click)
                    .is_some_and(|(pos, last)| pos.distance(last) <= 6.0)
            {
                return false;
            }
            self.last_stage_yes_click = pos;
        } else if repeated_key {
            return false;
        } else {
            self.last_stage_yes_click = None;
        }
        true
    }

    fn device_check_frame(ctx: &egui::Context) -> egui::Window<'static> {
        // Reserve the top-bar offset. egui accounts for the window title
        // within these bounds, then the scroll area can shrink to its content.
        let mut bounds = ctx.content_rect().shrink(8.0);
        bounds.min.y = (bounds.min.y + 48.0).min(bounds.max.y);
        // The title bar grows with the 32px target and the theme margin. Keep the
        // frame margin at egui's 6 so this window still ends inside a short screen.
        let frame = egui::Frame::new()
            .fill(theme::RAISED)
            .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
            .corner_radius(theme::RADIUS_PANEL)
            .inner_margin(egui::Margin::same(6))
            .shadow(ctx.style().visuals.window_shadow);
        egui::Window::new("Device check")
            .collapsible(false)
            .resizable(false)
            .frame(frame)
            .default_width(640.0)
            .min_height(bounds.height())
            .constrain_to(bounds)
            .anchor(egui::Align2::CENTER_TOP, egui::Vec2::ZERO)
    }

    fn device_check_window(&mut self, ctx: &egui::Context) {
        self.poll_backup(ctx);
        self.poll_tone(ctx);
        if !self.device_check_open {
            return;
        }
        #[cfg(test)]
        {
            self.device_check_buttons.retain(|id, _| *id == "open");
            self.device_check_button_ids.clear();
        }
        if self.device_check_stage.is_some() {
            self.device_check_running_window(ctx);
            return;
        }
        let pod_unverified = self.firmware_unverified(FirmwareDevice::Podxt);
        let variax_backup_blocked = self.backup_firmware_blocked(BackupChoice::Variax);
        let mut notices: Vec<_> = self.firmware_notices().collect();
        let staged_notice = self.device_check().firmware_notice();
        notices.retain(|notice| Some(*notice) != staged_notice);
        if self
            .backup_choice
            .is_some_and(|choice| self.backup_firmware_blocked(choice))
        {
            self.backup_choice = None;
        }
        if pod_unverified {
            self.tone_choice = None;
        }
        let mut open = true;
        let mut answer = None;
        let mut restart = false;
        let mut verify_g1 = false;
        let mut save_report = false;
        let mut backup = None;
        let timed_out = self.device_check().identification_timed_out();
        let mut draw = |ui: &mut egui::Ui, app: &mut Self| {
            if app.has_prompt() || app.picker.is_open() {
                ui.disable();
            }
            if app.device_check().mode() == ProbeMode::ThisComputer
                && let Some(notice) = device_check_platform_notice()
            {
                ui.label(notice);
                #[cfg(test)]
                {
                    app.device_check_visible = notice.into();
                }
                return;
            }
            let mut visible = String::new();
            let banner = device_probe::availability_banner();
            visible.push_str(&banner);
            let mut gate_notes = vec![banner];
            let label = device_probe::this_computer_label();
            ui.label(label);
            visible.push_str(&format!("\n{label}"));
            ui.weak(
                "Each step asks first, the answer is No unless you choose Yes, and a passed \
                     step never starts the next one.",
            );
            ui.label(device_probe::step_two_preflight());
            ui.label(device_probe::CANCEL_LIMIT);
            visible.push_str(&format!(
                "\n{}\n{}",
                device_probe::step_two_preflight(),
                device_probe::CANCEL_LIMIT
            ));
            for notice in &notices {
                let text = notice.message();
                ui.colored_label(theme::AMBER, &text);
                visible.push_str(&format!("\n{text}"));
            }
            if !timed_out {
                restart = app
                    .device_check_button(ui, "restart", "Start over")
                    .clicked();
            }
            ui.separator();
            for stage in Stage::LADDER {
                let status = app.device_check().status(stage);
                let waiting = app.device_check().awaiting() == Some(stage);
                let unavailable = app.device_check().locked(stage);
                let gate_locked = hardware_gates::is_locked(stage.gate());
                let (mark, colour, state) = match status {
                    StageStatus::Passed => ("✔", theme::OK, status.label()),
                    StageStatus::Stopped => ("■", theme::DANGER, status.label()),
                    StageStatus::NotRun if unavailable && gate_locked => {
                        ("○", theme::DIM, "locked in this build")
                    }
                    StageStatus::NotRun if unavailable => {
                        ("○", theme::DIM, "unavailable in this build")
                    }
                    StageStatus::NotRun if waiting => {
                        ("▶", theme::AMBER, "waiting for your answer")
                    }
                    StageStatus::NotRun => ("○", theme::DIM, status.label()),
                };
                let lock = if device_probe::live_stage_available(stage) {
                    "real device: open"
                } else if gate_locked {
                    "real device: locked"
                } else {
                    "real device: unavailable"
                };
                visible.push_str(&format!("\nstep {} {state} {lock}", stage.number()));
                gate_notes.push(format!(
                    "Step {} · {} ({}) · {lock}",
                    stage.number(),
                    stage.title(),
                    stage.gate_label()
                ));
                ui.horizontal(|ui| {
                    ui.colored_label(colour, mark);
                    ui.label(
                        egui::RichText::new(format!("Step {} · {}", stage.number(), stage.title()))
                            .size(theme::BODY)
                            .strong()
                            .color(theme::TEXT),
                    );
                    ui.label(egui::RichText::new(state).size(theme::STATUS).color(colour));
                });
                if !(timed_out && stage == Stage::Identification)
                    && let Some(detail) = app.device_check().detail(stage)
                {
                    ui.indent(("device-check-detail", stage.number()), |ui| {
                        ui.label(detail);
                    });
                    visible.push_str(&format!(": {detail}"));
                }
            }
            ui.collapsing("Details", |ui| {
                for note in &gate_notes {
                    ui.label(note);
                }
            });
            ui.separator();
            if let Some(stage) = app.device_check().awaiting() {
                ui.heading(format!("Step {}: {}", stage.number(), stage.title()));
                ui.strong("What it does");
                let action = app.device_check().stage_action(stage);
                let risk = app.device_check().stage_risk(stage);
                ui.label(action);
                ui.strong("Risk");
                ui.label(risk);
                visible.push_str(&format!("\n{action}\n{risk}"));
                ui.add_space(6.0);
                ui.push_id(stage.number(), |ui| {
                    ui.horizontal(|ui| {
                        let repeated_key = ui.input(|input| {
                            input.events.iter().any(|event| {
                                matches!(
                                    event,
                                    egui::Event::Key {
                                        key: egui::Key::Enter | egui::Key::Space,
                                        pressed: true,
                                        repeat: true,
                                        ..
                                    }
                                )
                            })
                        });
                        let no = app.device_check_button(ui, "no", "No, stop");
                        if ui.is_enabled()
                            && (app.device_check_focus != Some(stage)
                                || ui.memory(|memory| memory.focused().is_none()))
                        {
                            no.request_focus();
                            if !ui.clip_rect().contains_rect(no.rect) {
                                no.scroll_to_me_animation(
                                    None,
                                    egui::style::ScrollAnimation::none(),
                                );
                            }
                            app.device_check_focus = Some(stage);
                        }
                        if no.clicked()
                            && (!repeated_key || no.clicked_by(egui::PointerButton::Primary))
                        {
                            answer = Some(Consent::No);
                        }
                        let yes = app
                            .device_check()
                            .stage_yes_label(ProbeMode::ThisComputer, stage);
                        visible.push_str(yes);
                        let enabled = (stage != Stage::SettingsRead
                            || app.device_check().backend().podxt_only()
                            || !variax_backup_blocked)
                            && app.backup_rx.is_none()
                            && app.tone_rx.is_none();
                        ui.add_enabled_ui(enabled, |ui| {
                            let yes = app.device_check_button(ui, "yes", yes);
                            if answer.is_none() && app.device_check_yes_clicked(&yes, repeated_key)
                            {
                                answer = Some(Consent::Yes);
                            }
                        });
                    })
                });
            } else if !timed_out
                && app.device_check().status(Stage::UsbRecognition) != StageStatus::NotRun
            {
                let outcome = match app.device_check().stopped() {
                    Some((stage, _)) => format!(
                        "Stopped at step {}. Nothing further runs; choose Start over to try again.",
                        stage.number()
                    ),
                    None => device_probe::this_computer_finished_message().into(),
                };
                ui.label(&outcome);
                visible.push_str(&format!("\n{outcome}"));
            }
            if backup_offered(BackupChoice::Podxt) || backup_offered(BackupChoice::Variax) {
                ui.separator();
                ui.heading("Backup");
                ui.label(BACKUP_INTRO);
                visible.push_str(BACKUP_INTRO);
                visible.push_str(&app.show_backup_feedback(ui));
                if app.backup_rx.is_none()
                    && let Some(choice) = app.backup_choice
                {
                    let (does, yes) = match choice {
                        BackupChoice::Variax => (BACKUP_VARIAX_DOES, BACKUP_VARIAX_YES),
                        BackupChoice::VariaxFull => {
                            (BACKUP_VARIAX_FULL_DOES, BACKUP_VARIAX_FULL_YES)
                        }
                        BackupChoice::Podxt => (BACKUP_PODXT_DOES, BACKUP_PODXT_YES),
                        BackupChoice::WorkbenchHd => unreachable!("HD uses the startup offer only"),
                    };
                    ui.label(does);
                    visible.push_str(does);
                    ui.horizontal(|ui| {
                        let no = app.device_check_button(ui, "backup-no", "No, stop");
                        if no.clicked() {
                            app.device_check_aux(choice, Consent::No);
                            app.backup_choice = None;
                            app.device_check_notice = "Nothing was read.".into();
                        }
                        if app.device_check_button(ui, "backup-yes", yes).clicked() {
                            backup = Some((choice, false));
                        }
                        if app
                            .device_check_button(
                                ui,
                                "backup-other-folder",
                                "Back up to another folder…",
                            )
                            .clicked()
                        {
                            backup = Some((choice, true));
                        }
                    });
                    visible.push_str(yes);
                } else if app.backup_rx.is_none() {
                    ui.horizontal(|ui| {
                        if backup_offered(BackupChoice::Variax) && !variax_backup_blocked {
                            visible.push_str(BACKUP_VARIAX);
                            if app
                                .device_check_button(ui, "backup-variax", BACKUP_VARIAX)
                                .clicked()
                            {
                                app.backup_choice = Some(BackupChoice::Variax);
                                app.device_check_aux_invocation(BackupChoice::Variax)
                                    .record(DeviceCheckAuxEvent::OpenConsent, Disposition::Applied);
                            }
                        }
                        if backup_offered(BackupChoice::Podxt) && !pod_unverified {
                            visible.push_str(BACKUP_PODXT);
                            if app
                                .device_check_button(ui, "backup-podxt", BACKUP_PODXT)
                                .clicked()
                            {
                                app.backup_choice = Some(BackupChoice::Podxt);
                                app.device_check_aux_invocation(BackupChoice::Podxt)
                                    .record(DeviceCheckAuxEvent::OpenConsent, Disposition::Applied);
                            }
                        }
                    });
                    if backup_offered(BackupChoice::VariaxFull)
                        && !variax_backup_blocked
                        && app.verified_backup_guitar().is_some()
                    {
                        if app
                            .device_check_button(ui, "backup-variax-full", BACKUP_VARIAX_FULL)
                            .clicked()
                        {
                            app.backup_choice = Some(BackupChoice::VariaxFull);
                            app.device_check_aux_invocation(BackupChoice::VariaxFull)
                                .record(DeviceCheckAuxEvent::OpenConsent, Disposition::Applied);
                        }
                        visible.push_str(BACKUP_VARIAX_FULL);
                    }
                }
            }
            if tone_offered() && (!pod_unverified || app.tone_rx.is_some()) {
                ui.separator();
                ui.heading("PODxt Live tone");
                ui.label(TONE_INTRO);
                visible.push_str(TONE_INTRO);
                ui.label(TONE_KEEP);
                visible.push_str(TONE_KEEP);
                if app.tone_rx.is_some() {
                    ui.label("The tone check is running. Leave this window open.");
                    visible.push_str("\nThe tone check is running.");
                } else if let Some(choice) = app.tone_choice {
                    let (does, yes) = match choice {
                        ToneChoice::Try => (TONE_TRY_DOES.to_owned(), TONE_TRY_YES),
                        ToneChoice::Channel => {
                            (channel_does(app.tone_channel.trim()), TONE_CHANNEL_YES)
                        }
                    };
                    ui.label(&does);
                    visible.push_str(&does);
                    ui.horizontal(|ui| {
                        let no = app.device_check_button(ui, "tone-no", "No, stop");
                        if no.clicked() {
                            app.device_check_aux(choice, Consent::No);
                            app.tone_choice = None;
                            app.device_check_notice = "Nothing was changed.".into();
                        }
                        if app.device_check_button(ui, "tone-yes", yes).clicked() {
                            app.start_tone(choice);
                        }
                    });
                    visible.push_str(yes);
                } else {
                    ui.horizontal(|ui| {
                        if app.device_check_button(ui, "tone-try", TONE_TRY).clicked() {
                            app.tone_choice = Some(ToneChoice::Try);
                            app.device_check_aux_invocation(ToneChoice::Try)
                                .record(DeviceCheckAuxEvent::OpenConsent, Disposition::Applied);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Channel");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.tone_channel)
                                .desired_width(80.0)
                                .hint_text("1A"),
                        );
                        if app
                            .device_check_button(ui, "tone-channel", TONE_CHANNEL)
                            .clicked()
                        {
                            let disposition = match parse_tone_channel(&app.tone_channel) {
                                Ok(label) => {
                                    app.tone_channel = label;
                                    app.tone_choice = Some(ToneChoice::Channel);
                                    Disposition::Applied
                                }
                                Err(error) => {
                                    app.device_check_notice = error;
                                    Disposition::Blocked
                                }
                            };
                            app.device_check_aux_invocation(ToneChoice::Channel)
                                .record(DeviceCheckAuxEvent::OpenConsent, disposition);
                        }
                    });
                    visible.push_str(TONE_TRY);
                    visible.push_str(TONE_CHANNEL);
                    visible.push_str(&app.tone_channel);
                }
            }
            #[cfg(feature = "usb")]
            if app.backup_rx.is_none() && app.tone_rx.is_none() {
                let mut podxts = app.tabs.entries.iter().filter(|entry| {
                    entry.family.info().id == "podxt"
                        && entry
                            .device
                            .as_ref()
                            .and_then(tabs::DeviceTab::verified_attachment)
                            .is_some()
                });
                if let (Some(id), None) = (podxts.next().map(|entry| entry.id), podxts.next()) {
                    app.with_tab(id, |entry, services| {
                        if let Some(editor) = (&mut *entry.editor as &mut dyn std::any::Any)
                            .downcast_mut::<podxt_panel::PodxtEditor>()
                        {
                            editor.device_check_panel(ui, services);
                        }
                    });
                }
            }
            let report = app.device_check().report();
            let sanitized = app.device_check().sanitized_report();
            ui.horizontal(|ui| {
                if app
                    .device_check_button(ui, "copy", "Copy detailed report (#125)")
                    .clicked()
                {
                    ui.ctx().copy_text(report.clone());
                    app.device_check_operation()
                        .device_check(DeviceCheckIntent::CopyReport, Disposition::Applied);
                }
            });
            let reports_note = device_probe::reports_panel_note();
            ui.collapsing("Reports", |ui| {
                ui.label("Detailed report (schema 1), for issue #125.");
                ui.monospace(&report);
                ui.label(reports_note);
                ui.monospace(&sanitized);
            });
            visible.push_str(reports_note);
            if !timed_out {
                save_report = app
                    .device_check_button(ui, "save-report", "Save steps 1–2 report")
                    .clicked();
                if app.device_check().identification_answered() {
                    visible.push_str(device_probe::SAVE_THEN_CHECK_AGAIN);
                    verify_g1 = app
                        .device_check_button(ui, "verify-g1", device_probe::SAVE_THEN_CHECK_AGAIN)
                        .clicked();
                }
                if !app.device_check_notice.is_empty() {
                    ui.label(&app.device_check_notice);
                    visible.push_str(&format!("\n{}", app.device_check_notice));
                }
            }
            #[cfg(test)]
            {
                app.device_check_visible = visible;
            }
            #[cfg(not(test))]
            let _ = visible;
        };
        let mut timeout_restart = false;
        let mut timeout_save = None;
        Self::device_check_frame(ctx)
            .open(&mut open)
            .show(ctx, |ui| {
                if timed_out {
                    ui.add_enabled_ui(!self.has_prompt() && !self.picker.is_open(), |ui| {
                        ui.strong("Step 2 · Variax identity timed out");
                        if let Some(detail) = self.device_check().detail(Stage::Identification) {
                            ui.label(detail);
                        }
                        ui.horizontal_wrapped(|ui| {
                            if self.device_check_step_two_saved {
                                timeout_restart = self
                                    .device_check_button(ui, "retry-g1", "Start over")
                                    .clicked();
                            } else if self
                                .device_check_button(ui, "verify-g1", "Save report and start over")
                                .clicked()
                            {
                                timeout_save = Some(true);
                            }
                            if self
                                .device_check_button(ui, "save-report", "Save report")
                                .clicked()
                            {
                                timeout_save = Some(false);
                            }
                        });
                        if !self.device_check_notice.is_empty() {
                            ui.label(&self.device_check_notice);
                        }
                    });
                    ui.separator();
                }
                egui::ScrollArea::vertical().show(ui, |ui| draw(ui, self));
            });
        restart |= timeout_restart;
        if let Some(retry) = timeout_save {
            verify_g1 = retry;
            save_report = !retry;
        }
        // Close and Quit take precedence over consent in the same frame.
        if !open {
            self.device_check_operation().device_check(
                DeviceCheckIntent::Close {
                    stage: self.device_check().awaiting(),
                },
                Disposition::Applied,
            );
            self.finish_device_check_close();
        } else if !self.has_prompt() && !self.permit_close && !self.picker.is_open() {
            if let Some(consent) = answer {
                self.answer_device_check(ctx, consent);
                return;
            }
            if let Some((choice, choose_folder)) = backup {
                self.start_backup(ctx, choice, choose_folder);
                return;
            }
            if verify_g1 || save_report {
                let operation = self.device_check_operation();
                if self.request_picker(
                    ctx,
                    PickRequest::SaveDeviceCheckReport {
                        name: variax_workbench::probe_report::report_file_name_now(),
                    },
                    PickerAction::SaveReport {
                        restart: verify_g1,
                        operation: operation.clone(),
                    },
                ) {
                    operation.device_check(
                        DeviceCheckIntent::SaveReport { restart: verify_g1 },
                        Disposition::Queued,
                    );
                }
            } else if restart {
                let intent = DeviceCheckIntent::Restart {
                    stage: self.device_check().awaiting(),
                };
                let disposition = if self.device_check().identification_answered()
                    && !self.device_check_step_two_saved
                {
                    self.device_check_notice = device_probe::SAVE_BEFORE_RESTART.into();
                    Disposition::Blocked
                } else {
                    self.restart_device_check();
                    Disposition::Applied
                };
                self.device_check_operation()
                    .device_check(intent, disposition);
            }
        }
    }

    /// Write the step 2 report, then start a fresh step 1. A failed or
    /// cancelled save leaves the current check in place.
    fn save_step_two_report_then_restart(&mut self, path: &Path) -> Disposition {
        match self.device_check().save_sanitized_report(path) {
            Ok(()) => {
                self.device_check_step_two_saved = true;
                self.restart_device_check();
                self.device_check_notice = "Steps 1–2 report saved. Step 1 is ready again.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.device_check_notice = error.to_string();
                Disposition::Failed
            }
        }
    }
}

pub(crate) const USAGE: &str = "Usage: variax-workbench-gui [FILE | --preset FILE] [--data-dir DIRECTORY] [--artwork EDITOR_IMAGE_FOLDER] [--tab body|pickups|controls] [--display auto|x11|wayland (Linux)] [--screenshot OUTPUT.png]\n       variax-workbench-gui --version | --log-default-level";

fn save_screenshot(path: &Path, pixels: &[u8], width: u32, height: u32) -> Result<(), String> {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(pixels, width, height, image::ColorType::Rgba8.into())
        .map_err(|e| e.to_string())?;
    variax_workbench::document::save_new(path, &bytes)
}

struct GuiOptions {
    preset: Option<PathBuf>,
    artwork: PathBuf,
    preferences: PathBuf,
    screenshot: Option<PathBuf>,
    tab: Option<&'static str>,
    display: String,
}

fn editor_preferences_path(data_root: Option<&Path>) -> PathBuf {
    data_root
        .map(Path::to_path_buf)
        .unwrap_or_else(default_data_root)
        .join("editor-preferences.txt")
}

#[cfg(not(test))]
use variax_workbench::variax_preferences::{absolute_env, default_data_root};

#[cfg(test)]
fn default_data_root() -> PathBuf {
    panic!("GUI tests must supply a temporary --data-dir")
}

fn parse_options(
    arguments: impl IntoIterator<Item = String>,
    default_artwork: &Path,
) -> Result<GuiOptions, String> {
    let mut options = GuiOptions {
        preset: None,
        artwork: default_artwork.to_owned(),
        preferences: PathBuf::new(),
        screenshot: None,
        tab: None,
        display: "auto".into(),
    };
    let mut data_root = None;
    let mut artwork = None;
    let mut args = arguments.into_iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') {
            if options.preset.replace(PathBuf::from(arg)).is_some() {
                return Err("Open one file at a time".into());
            }
            continue;
        }
        if !matches!(
            arg.as_str(),
            "--preset" | "--data-dir" | "--artwork" | "--screenshot" | "--tab" | "--display"
        ) {
            return Err(format!("Unknown argument: {arg}"));
        }
        let value = args
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("{arg} requires a value"))?;
        match arg.as_str() {
            "--preset" => {
                if options.preset.replace(PathBuf::from(value)).is_some() {
                    return Err("Open one file at a time".into());
                }
            }
            "--data-dir" => data_root = Some(PathBuf::from(value)),
            "--artwork" => artwork = Some(PathBuf::from(value)),
            "--display" => {
                if !matches!(value.as_str(), "auto" | "x11" | "wayland") {
                    return Err(format!("Unknown display backend: {value}"));
                }
                if !cfg!(target_os = "linux") && value != "auto" {
                    return Err("Explicit X11/Wayland selection is Linux-only".into());
                }
                options.display = value;
            }
            "--screenshot" => {
                let path = PathBuf::from(value);
                if path.extension().and_then(|e| e.to_str()) != Some("png") {
                    return Err("Screenshot output must have a .png extension".into());
                }
                options.screenshot = Some(path);
            }
            "--tab" => {
                options.tab = Some(match value.as_str() {
                    "body" => "body",
                    "pickups" => "pickups",
                    "tuning" => "pickups", // Tuning is always visible.
                    "controls" => "controls",
                    _ => return Err(format!("Unknown editor tab: {value}")),
                });
            }
            _ => unreachable!(),
        }
    }
    options.preferences = editor_preferences_path(data_root.as_deref());
    if let Some(artwork) = artwork.or_else(|| data_root.map(|root| root.join("artwork"))) {
        options.artwork = artwork;
    }
    Ok(options)
}

#[cfg(not(test))]
fn default_artwork() -> PathBuf {
    let installed = default_data_root().join("artwork");
    if absolute_env("VARIAX_WORKBENCH_DATA_DIR").is_some() {
        return installed;
    }
    default_artwork_from_checkout(installed, Path::new(env!("CARGO_MANIFEST_DIR")))
}

#[cfg(test)]
fn default_artwork() -> PathBuf {
    default_data_root().join("artwork")
}

use variax_workbench::variax_preferences::default_artwork_from_checkout;

pub(crate) fn run(title: &str, arguments: impl IntoIterator<Item = String>) -> eframe::Result {
    let arguments: Vec<_> = arguments
        .into_iter()
        .filter(|arg| !cfg!(target_os = "macos") || !arg.starts_with("-psn_"))
        .collect();
    let arguments = match parse_options(arguments, &default_artwork()) {
        Ok(options) => options,
        #[cfg(windows)]
        Err(error) => {
            return Err(eframe::Error::AppCreation(
                format!("{error}\n{USAGE}").into(),
            ));
        }
        #[cfg(not(windows))]
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            std::process::exit(1);
        }
    };
    let window = arguments
        .screenshot
        .is_none()
        .then(|| WindowPreferences::load(arguments.preferences.with_file_name("window.txt")));
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("variax-workbench")
        .with_inner_size([1120.0, 760.0])
        .with_min_inner_size([960.0, 680.0]);
    if let Some(window) = &window {
        viewport = window.apply(viewport);
    }
    let backend = arguments.display.clone();
    eprintln!("Opening {title}");
    let result = variax_workbench::ui::native::run(
        title,
        viewport,
        &backend,
        variax_workbench::session_log::Endpoint::Workbench,
        Box::new(move |cc| {
            let mut app = Workbench::from_options(&cc.egui_ctx, arguments);
            app.window_preferences = window;
            Ok(Box::new(app))
        }),
    );
    worker_release::wait_after_event_loop();
    result
}

#[cfg(test)]
use hd500x_panel::HdEditor;
#[cfg(test)]
use podxt_panel::PodxtEditor;
#[cfg(test)]
use variax_panel::{GuitarPending, Tab, VariaxEditor};

#[cfg(test)]
enum Pending {
    Open,
    ReadCurrent,
    Quit,
    QuitPod,
    QuitHd,
}

#[cfg(test)]
impl Workbench {
    fn with_context(
        ctx: &egui::Context,
        preset: Option<PathBuf>,
        artwork: PathBuf,
        panel: Option<&'static str>,
    ) -> Self {
        let mut app = Self::new(
            ctx,
            EditorDefaults {
                artwork,
                preferences: None,
                startup_panel: panel,
            },
        );
        for &family in registry::FAMILIES {
            app.new_tab(family);
        }
        app.select_test_editor::<VariaxEditor>();
        if let Some(path) = preset {
            let editor = app.variax_mut();
            editor.document = None;
            if panel.is_none() {
                editor.tab = Tab::Body;
            }
            editor.load(&path);
        }
        app
    }

    fn test_editor_id<T: FamilyTab>(&self) -> TabId {
        self.tabs
            .entries
            .iter()
            .find_map(|entry| {
                ((entry.editor.as_ref() as &dyn std::any::Any).is::<T>()).then_some(entry.id)
            })
            .expect("fixture tab")
    }

    fn test_editor_is_active<T: FamilyTab>(&self) -> bool {
        self.tabs.active == Some(self.test_editor_id::<T>())
    }

    fn select_test_editor<T: FamilyTab>(&mut self) {
        self.tabs.active = Some(self.test_editor_id::<T>());
    }

    fn editor<T: FamilyTab>(&self) -> &T {
        let id = self.test_editor_id::<T>();
        let any = self.tabs.entries[self.tabs.index(id).unwrap()]
            .editor
            .as_ref() as &dyn std::any::Any;
        any.downcast_ref::<T>().unwrap()
    }

    fn editor_mut<T: FamilyTab>(&mut self) -> &mut T {
        let id = self.test_editor_id::<T>();
        let index = self.tabs.index(id).unwrap();
        let any = self.tabs.entries[index].editor.as_mut() as &mut dyn std::any::Any;
        any.downcast_mut::<T>().unwrap()
    }

    fn variax(&self) -> &VariaxEditor {
        self.editor()
    }
    fn variax_mut(&mut self) -> &mut VariaxEditor {
        self.editor_mut()
    }
    fn podxt(&self) -> &PodxtEditor {
        self.editor()
    }
    fn podxt_mut(&mut self) -> &mut PodxtEditor {
        self.editor_mut()
    }
    fn hd(&self) -> &HdEditor {
        self.editor()
    }
    fn hd_mut(&mut self) -> &mut HdEditor {
        self.editor_mut()
    }

    fn test_pending(&self) -> Option<Pending> {
        if let Some(id) = self.closing_tab {
            return Some(if id == self.test_editor_id::<PodxtEditor>() {
                Pending::QuitPod
            } else if self.tabs.entries.iter().any(|entry| {
                entry.id == id && (entry.editor.as_ref() as &dyn std::any::Any).is::<HdEditor>()
            }) {
                Pending::QuitHd
            } else {
                Pending::Quit
            });
        }
        match self.variax().pending {
            Some(GuitarPending::Open(_)) => Some(Pending::Open),
            Some(GuitarPending::Select(..)) => Some(Pending::Open),
            #[cfg(feature = "usb")]
            Some(GuitarPending::Follow(_)) => Some(Pending::Open),
            Some(GuitarPending::ReadCurrent) => Some(Pending::ReadCurrent),
            Some(GuitarPending::Quit) => Some(Pending::Quit),
            None => None,
        }
    }

    fn force_test_quit<T: FamilyTab>(&mut self) {
        let id = self.test_editor_id::<T>();
        self.tabs.active = Some(id);
        self.close_request = Some(CloseRequest::Quit {
            approved: Vec::new(),
        });
        self.closing_tab = Some(id);
    }

    fn cancel_test_prompt(&mut self) {
        self.cancel_close();
        self.variax_mut().pending = None;
    }

    fn test_action<T: FamilyTab, R>(
        &mut self,
        f: impl FnOnce(&mut T, &mut EditorServices<'_>) -> R,
    ) -> R {
        let id = self.test_editor_id::<T>();
        let mut result = None;
        self.with_tab(id, |entry, services| {
            let any = entry.editor.as_mut() as &mut dyn std::any::Any;
            result = Some(f(any.downcast_mut::<T>().unwrap(), services));
        });
        result.unwrap()
    }

    fn open_dialog(&mut self) {
        let ctx = egui::Context::default();
        self.test_action(|editor: &mut VariaxEditor, services| editor.open_dialog(&ctx, services));
        self.poll_picker(&ctx);
    }
    fn save_dialog(&mut self) {
        let ctx = egui::Context::default();
        self.test_action(|editor: &mut VariaxEditor, services| editor.save_copy(&ctx, services));
        self.poll_picker(&ctx);
    }
    fn artwork_dialog(&mut self) {
        let ctx = egui::Context::default();
        self.test_action(|editor: &mut VariaxEditor, services| {
            editor.artwork_dialog(&ctx, services)
        });
        self.poll_picker(&ctx);
    }
    fn guitar_workspace(&mut self, ui: &mut egui::Ui) {
        self.test_action(|editor: &mut VariaxEditor, services| {
            editor.guitar_workspace(services, ui)
        });
    }
    fn load_pod_tone(&mut self) {
        let ctx = egui::Context::default();
        self.test_action(|editor: &mut PodxtEditor, services| editor.load_pod_tone(&ctx, services));
        self.poll_picker(&ctx);
    }
    fn load_hd_editor_file(&mut self) {
        let ctx = egui::Context::default();
        self.test_action(|editor: &mut HdEditor, services| {
            editor.load_hd_editor_file(&ctx, services)
        });
        self.poll_picker(&ctx);
    }
    fn write_hd_copy(&mut self, ctx: &egui::Context, index: usize) -> bool {
        self.test_action(|editor: &mut HdEditor, services| {
            editor.write_hd_copy(ctx, services, index)
        });
        let _ = ctx.run(egui::RawInput::default(), |ctx| self.poll_picker(ctx));
        self.hd().hd_message.starts_with("Saved an offline copy")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn app() -> (egui::Context, Workbench) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let context = egui::Context::default();
        let mut app = Workbench::with_context(
            &context,
            Some(root.join("tests/fixtures/editor-preset.vwm")),
            root.join("assets/original-ui/modules/variax/editor/images"),
            None,
        );
        // These tests exercise egui directly, without a display or theme polling.
        app.theme_polled = Instant::now();
        (context, app)
    }

    pub(super) fn prompt_frame(
        context: &egui::Context,
        app: &mut Workbench,
        events: Vec<egui::Event>,
    ) {
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1120., 760.))),
                events,
                ..Default::default()
            },
            |ctx| {
                app.poll_picker(ctx);
                app.pending_dialog(ctx);
            },
        );
    }

    pub(super) fn click_prompt(context: &egui::Context, app: &mut Workbench, action: &'static str) {
        // Let a newly created or resized centered prompt settle before clicking.
        prompt_frame(context, app, vec![]);
        prompt_frame(context, app, vec![]);
        let pos = app.pending_buttons[action].center();
        prompt_frame(
            context,
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        prompt_frame(
            context,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        app.poll_picker(context);
    }

    pub(super) fn workbench_frame(
        context: &egui::Context,
        app: &mut Workbench,
        events: Vec<egui::Event>,
    ) {
        // Tall enough for the PODxt Live pedalboard plus the controls under it.
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 8000.0))),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }

    pub(super) fn workbench_frame_tall(
        context: &egui::Context,
        app: &mut Workbench,
        events: Vec<egui::Event>,
    ) {
        let _ = context.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 8000.0))),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }

    fn click_device_check(context: &egui::Context, app: &mut Workbench, id: &'static str) {
        if id == "open" {
            click_toolbar_tools(context, app);
        }
        workbench_frame(context, app, vec![]);
        workbench_frame(context, app, vec![]);
        click_workbench_frame(context, app, app.device_check_buttons[id].center());
        if id == "yes" {
            finish_device_check_stage(context, app);
        }
    }

    fn finish_device_check_stage(context: &egui::Context, app: &mut Workbench) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while app.device_check_stage.is_some() {
            assert!(Instant::now() < deadline, "Device Check did not finish");
            workbench_frame(context, app, vec![]);
            std::thread::sleep(Duration::from_millis(1));
        }
        workbench_frame(context, app, vec![]);
    }

    pub(super) fn click_toolbar_tools(context: &egui::Context, app: &mut Workbench) {
        workbench_frame(context, app, vec![]);
        workbench_frame(context, app, vec![]);
        click_workbench_frame(context, app, app.tools_menu_buttons["tools-menu"].center());
    }

    pub(super) fn click_workbench_frame(context: &egui::Context, app: &mut Workbench, pos: Pos2) {
        workbench_frame(
            context,
            app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        );
        workbench_frame(
            context,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        workbench_frame(context, app, vec![]);
    }

    fn device_check_app() -> (egui::Context, Workbench) {
        let (context, mut app) = app();
        context.style_mut(|style| style.animation_time = 0.0);
        click_device_check(&context, &mut app, "open");
        assert!(app.device_check_open);
        (context, app)
    }

    fn scripted_device_check_app(scenario: device_probe::Scenario) -> (egui::Context, Workbench) {
        let (context, mut app) = device_check_app();
        app.device_check = Some(ProbeSession::new(RigBackend::Simulated(
            device_probe::SimulatedRig::new(scenario),
        )));
        app.device_check_focus = None;
        // Let the injected session draw its consent buttons and focus No
        // before sending the first keyboard event.
        workbench_frame(&context, &mut app, vec![]);
        (context, app)
    }

    fn capture_device_check_log(
        app: &mut Workbench,
        folder: &Path,
    ) -> (
        variax_workbench::session_log::SessionLog,
        variax_workbench::session_log::SessionGuard,
    ) {
        use variax_workbench::session_log::{SessionLog, Severity};

        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.to_owned()), Severity::Trace);
        app.session_log_panel.use_log(log.clone());
        (log, guard)
    }

    fn device_check_log_records(
        log: variax_workbench::session_log::SessionLog,
        guard: variax_workbench::session_log::SessionGuard,
    ) -> (String, Vec<serde_json::Value>) {
        drop(guard);
        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let records = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|record| {
                record["control"] == "device_check" || record["category"] == "device_check_stage"
            })
            .collect();
        (text, records)
    }

    #[test]
    fn device_check_stage_transport_follows_g2_and_g3_consent_without_extra_calls() {
        for trace_enabled in [true, false] {
            let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
            let dir = tempfile::tempdir().unwrap();
            let log = trace_enabled.then(|| capture_device_check_log(&mut app, dir.path()));
            for stage in [
                Stage::UsbRecognition,
                Stage::Identification,
                Stage::SettingsRead,
            ] {
                assert_eq!(app.device_check().awaiting(), Some(stage));
                click_device_check(&context, &mut app, "yes");
                assert_eq!(app.device_check().status(stage), StageStatus::Passed);
            }
            assert_eq!(
                app.device_check().backend().calls(),
                device_probe::BackendCalls {
                    os_reads: 1,
                    identity_requests: 1,
                    settings_reads: 1,
                }
            );

            let Some((log, guard)) = log else { continue };
            drop(guard);
            let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
            let rows: Vec<serde_json::Value> = text
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let stage = |name: &str| {
                rows.iter()
                    .find(|row| {
                        row["category"] == "device_check_stage"
                            && row["phase"] == "started"
                            && row["stage"] == name
                    })
                    .unwrap()
            };
            let transports = |name: &str| {
                rows.iter()
                    .filter(|row| {
                        row["category"] == "transport"
                            && row["parent_operation"] == stage(name)["operation"]
                    })
                    .collect::<Vec<_>>()
            };
            assert!(transports("usb_recognition").is_empty());
            let g2 = transports("identification");
            let g3 = transports("settings_read");
            for (transport, expected_kinds) in [
                (&g2, &["Identity"][..]),
                (
                    &g3,
                    &[
                        "Identity",
                        "VariaxSessionOn",
                        "VariaxMetadataFirst",
                        "VariaxMetadataSecond",
                        "VariaxSessionOff",
                    ][..],
                ),
            ] {
                let sends: Vec<_> = transport
                    .iter()
                    .filter(|row| row["observation"]["outcome"] == "Sent")
                    .map(|row| row["observation"]["request_kind"].as_str().unwrap())
                    .collect();
                assert_eq!(sends, expected_kinds, "{text}");
            }
            assert!(rows.iter().any(|row| row["category"] == "checked_release"
                && row["parent_operation"] == stage("identification")["operation"]
                && row["success"] == true));
            assert!(!text.contains("3.10"));
        }
    }

    fn assert_stage_events(
        records: &[serde_json::Value],
        stage: &str,
        queued_action: Option<&str>,
        status: &str,
    ) {
        use serde_json::json;

        assert_eq!(records.len(), 3 + usize::from(queued_action.is_some()));
        let consent = &records[0];
        let operation = consent["operation"].as_u64().unwrap();
        assert_eq!(consent["category"], "ui");
        assert_eq!(consent["disposition"], "queued");
        assert_eq!(
            consent["action"],
            json!({"kind": "device_check", "id": "consent", "stage": stage, "choice": "yes"})
        );
        assert_eq!(records[1]["phase"], "started");
        let completed = records.last().unwrap();
        assert_eq!(completed["phase"], "completed");
        assert_eq!(completed["status"], status);
        for event in [&records[1], completed] {
            assert_eq!(event["category"], "device_check_stage");
            assert_eq!(event["stage"], stage);
        }
        if let Some(action) = queued_action {
            assert_eq!(records[2]["disposition"], "queued");
            assert_eq!(
                records[2]["action"],
                json!({"kind": "device_check", "id": action, "stage": stage})
            );
        }
        for event in records {
            assert_eq!(event["endpoint"], "workbench");
            assert_eq!(event["operation"], operation);
        }
    }

    fn assert_report_events(records: &[serde_json::Value], restart: bool, outcomes: &[&str]) {
        assert_eq!(records.len(), outcomes.len() * 2, "{records:?}");
        let mut operations = HashSet::new();
        for (pair, outcome) in records.as_chunks::<2>().0.iter().zip(outcomes) {
            for event in pair {
                assert_eq!(
                    event["action"],
                    serde_json::json!({"kind": "device_check", "id": "save_report", "restart": restart})
                );
            }
            assert_eq!(pair[0]["disposition"], "queued");
            assert_eq!(pair[1]["disposition"], *outcome);
            assert!(operations.insert(pair[0]["operation"].as_u64().unwrap()));
            assert_eq!(pair[0]["operation"], pair[1]["operation"]);
        }
    }

    #[cfg(target_os = "linux")]
    fn inject_device_check_tree(app: &mut Workbench, tree: &tempfile::TempDir) {
        app.device_check = Some(ProbeSession::new(RigBackend::ThisComputer(HostRig::new(
            LinuxSysfs::with_root(tree.path()),
        ))));
        app.device_check_focus = None;
    }

    #[test]
    fn device_check_save_failure_is_shown_and_does_not_rerun() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        click_device_check(&context, &mut app, "yes");
        click_device_check(&context, &mut app, "yes");
        let calls = app.device_check().backend().calls();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("SECRET-USER-report.txt");
        let (log, guard) = capture_device_check_log(&mut app, &dir.path().join("logs"));
        app.dialogs = Box::new(FakeDialogs {
            save: [Some(path.clone()), Some(path.clone())].into(),
            ..FakeDialogs::default()
        });
        click_device_check(&context, &mut app, "copy");
        click_device_check(&context, &mut app, "save-report");
        let saved = fs::read(&path).unwrap();
        click_device_check(&context, &mut app, "save-report");
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert!(
            app.device_check_visible
                .contains("report with that name already exists")
        );
        assert!(!app.device_check_visible.contains("SECRET"));
        assert!(!app.device_check_notice.contains("SECRET"));
        assert_eq!(app.device_check().backend().calls(), calls);

        let (text, records) = device_check_log_records(log, guard);
        assert!(!text.contains("SECRET-USER"));
        assert!(!text.contains("report with that name already exists"));
        assert_eq!(
            records[0]["action"],
            serde_json::json!({"kind": "device_check", "id": "copy_report"})
        );
        assert_eq!(records[0]["disposition"], "applied");
        assert_report_events(&records[1..], false, &["applied", "failed"]);
    }

    #[test]
    fn device_check_discarded_report_picker_is_logged_once_and_does_not_save() {
        use std::{cell::Cell, rc::Rc, task::Poll};

        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = capture_device_check_log(&mut app, &dir.path().join("logs"));
        let path = dir.path().join("PRIVATE-discarded.txt");
        let ready = Rc::new(Cell::new(false));
        let select = ready.clone();
        let selected = path.clone();
        app.dialogs = Box::new(FakeDialogs {
            next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
                if select.get() {
                    Poll::Ready(Some(selected.clone()))
                } else {
                    Poll::Pending
                }
            }))),
            ..FakeDialogs::default()
        });

        click_device_check(&context, &mut app, "save-report");
        assert!(app.picker.is_open());
        click_device_check(&context, &mut app, "yes");
        click_device_check(&context, &mut app, "restart");
        click_device_check(&context, &mut app, "save-report");
        let window = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .unwrap();
        click_workbench_frame(
            &context,
            &mut app,
            Pos2::new(window.right() - 20.0, window.top() + 18.0),
        );
        assert!(!app.device_check_open);
        assert!(app.picker.is_open(), "the picker still owns the slot");
        ready.set(true);
        workbench_frame(&context, &mut app, vec![]);
        workbench_frame(&context, &mut app, vec![]);
        assert!(!app.picker.is_open());
        assert!(!path.exists());
        assert_eq!(app.device_check().backend().calls(), Default::default());

        let (text, records) = device_check_log_records(log, guard);
        assert!(!text.contains("PRIVATE-discarded"));
        assert_eq!(records.len(), 3, "{records:?}");
        assert_eq!(
            records[1]["action"],
            serde_json::json!({"kind": "device_check", "id": "close", "stage": "usb_recognition"})
        );
        assert_eq!(records[1]["disposition"], "applied");
        assert_ne!(records[0]["operation"], records[1]["operation"]);
        assert_report_events(
            &[records[0].clone(), records[2].clone()],
            false,
            &["cancelled"],
        );
    }

    #[test]
    fn device_check_window_opens_on_this_computer_and_declines_by_default() {
        let (context, mut app) = device_check_app();
        assert_eq!(app.device_check().mode(), ProbeMode::ThisComputer);
        if let Some(notice) = device_check_platform_notice() {
            assert_eq!(app.device_check_visible, notice);
            assert!(app.device_check().finished());
            assert!(!app.device_check_buttons.contains_key("yes"));
            assert!(!app.device_check_buttons.contains_key("no"));
            assert_eq!(app.device_check().backend().calls(), Default::default());
            return;
        }
        assert!(
            app.device_check_visible
                .contains(device_probe::this_computer_label())
        );
        assert!(!app.device_check_visible.contains("Simulation"));
        assert!(
            app.device_check_visible
                .contains(&device_probe::availability_banner())
        );

        // Rendering alone never runs a step.
        for _ in 0..5 {
            workbench_frame(&context, &mut app, vec![]);
        }
        assert_eq!(app.device_check().backend().calls(), Default::default());
        assert!(app.device_check().locked(Stage::ChangeCheck));
        if device_probe::live_stage_available(Stage::UsbRecognition) {
            assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
            assert!(
                app.device_check_visible
                    .contains(Stage::UsbRecognition.action())
            );
            assert!(
                app.device_check_visible
                    .contains(Stage::UsbRecognition.risk())
            );
            press_device_check_enter(&context, &mut app);
            assert_eq!(
                app.device_check().status(Stage::UsbRecognition),
                StageStatus::Stopped
            );
            assert!(app.device_check_visible.contains("Stopped at step 1"));
        } else {
            assert!(app.device_check().finished());
            assert!(!app.device_check_buttons.contains_key("yes"));
            assert!(!app.device_check_visible.contains("real device: open"));
        }
        assert_eq!(app.device_check().backend().calls(), Default::default());
        assert!(app.variax().read_worker.is_none());
    }

    fn device_check_key(key: egui::Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers: Default::default(),
        }
    }

    fn press_device_check_enter(context: &egui::Context, app: &mut Workbench) {
        for pressed in [true, false] {
            workbench_frame(
                context,
                app,
                vec![device_check_key(egui::Key::Enter, pressed, false)],
            );
        }
        finish_device_check_stage(context, app);
    }

    #[test]
    fn device_check_defaults_to_no_on_each_new_consent() {
        if let Some(notice) = device_check_platform_notice() {
            let (context, mut app) = device_check_app();
            press_device_check_enter(&context, &mut app);
            assert_eq!(app.device_check_visible, notice);
            for stage in Stage::LADDER {
                assert_eq!(app.device_check().status(stage), StageStatus::NotRun);
            }
            assert_eq!(app.device_check().backend().calls(), Default::default());
        }

        for index in 0..3 {
            let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
            for _ in 0..index {
                workbench_frame(&context, &mut app, vec![]);
                let yes_id = app.device_check_button_ids["yes"];
                context.memory_mut(|memory| memory.request_focus(yes_id));
                press_device_check_enter(&context, &mut app);
            }
            let stage = Stage::LADDER[index];
            assert_eq!(app.device_check().awaiting(), Some(stage));
            let calls = app.device_check().backend().calls();
            press_device_check_enter(&context, &mut app);
            assert_eq!(app.device_check().status(stage), StageStatus::Stopped);
            assert!(app.device_check_visible.contains("You chose No"));
            assert_eq!(app.device_check().backend().calls(), calls);
        }
    }

    #[test]
    fn device_check_scrolls_to_the_report_on_a_short_viewport() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        let frame = |app: &mut Workbench, height, events| {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, height))),
                    events,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        };
        // Layout the shorter viewport before injecting a wheel event.
        frame(&mut app, 330.0, vec![]);
        frame(&mut app, 330.0, vec![]);
        assert!(app.device_check_buttons["save-report"].bottom() > 330.0);
        let window = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .unwrap();
        let pos = window.center();
        for _ in 0..12 {
            frame(
                &mut app,
                330.0,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: Vec2::new(0.0, -500.0),
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        let report = app.device_check_buttons["save-report"];
        assert!(
            window.contains_rect(report),
            "{window:?} does not contain {report:?}"
        );
        assert!(
            report.bottom() <= 330.0,
            "{report:?} is outside the viewport"
        );
        frame(&mut app, 1200.0, vec![]);
        frame(&mut app, 1200.0, vec![]);
        let expanded = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .unwrap();
        assert!(expanded.height() > window.height());
        assert!(expanded.contains_rect(app.device_check_buttons["restart"]));
        assert!(expanded.contains_rect(app.device_check_buttons["save-report"]));
        assert_eq!(app.device_check().backend().calls(), Default::default());
    }

    #[test]
    fn device_check_timeout_keeps_save_and_retry_visible_on_a_short_viewport() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        app.device_check = Some(ProbeSession::new(RigBackend::Simulated(
            device_probe::SimulatedRig::with_identity(
                device_probe::Scenario::Connected,
                variax_workbench::identity_stage::happy_script().silent(),
            ),
        )));
        click_device_check(&context, &mut app, "yes");
        click_device_check(&context, &mut app, "yes");
        assert!(app.device_check().identification_timed_out());
        let calls = app.device_check().backend().calls();
        assert_eq!(calls.identity_requests, 1);

        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = capture_device_check_log(&mut app, &dir.path().join("logs"));
        let path = dir.path().join("PRIVATE-step2-timeout.txt");
        app.dialogs = Box::new(FakeDialogs {
            save: [None, Some(path.clone())].into(),
            ..FakeDialogs::default()
        });
        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 330.0));
        let frame = |app: &mut Workbench, events| {
            let _ = context.run(
                egui::RawInput {
                    screen_rect: Some(viewport),
                    events,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        };
        let click_retry = |app: &mut Workbench| {
            frame(app, vec![]);
            frame(app, vec![]);
            let retry = app.device_check_buttons["verify-g1"];
            assert!(viewport.contains_rect(retry), "{retry:?}");
            assert!(viewport.contains_rect(app.device_check_buttons["save-report"]));
            let pos = retry.center();
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
            frame(app, vec![]);
            frame(app, vec![]);
        };

        click_retry(&mut app);
        assert!(app.device_check_notice.contains("Report save canceled"));
        assert!(app.device_check().identification_timed_out());
        assert_eq!(app.device_check().backend().calls(), calls);
        assert!(!path.exists());

        click_retry(&mut app);
        let report = std::fs::read_to_string(&path).unwrap();
        assert!(report.contains("stop=timed-out"), "{report}");
        assert!(report.contains("cleanup=ok"), "{report}");
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert_eq!(app.device_check().backend().calls(), Default::default());
        frame(&mut app, vec![]);
        assert!(viewport.contains_rect(app.device_check_buttons["no"]));
        assert_eq!(
            context.memory(|memory| memory.focused()),
            Some(app.device_check_button_ids["no"]),
        );

        let (text, records) = device_check_log_records(log, guard);
        assert!(!text.contains("PRIVATE-step2-timeout"));
        assert_report_events(&records, true, &["cancelled", "applied"]);
    }

    fn dispatch_device_check_yes(context: &egui::Context, app: &mut Workbench) {
        workbench_frame(context, app, vec![]);
        let yes = app.device_check_button_ids["yes"];
        context.memory_mut(|memory| memory.request_focus(yes));
        workbench_frame(
            context,
            app,
            vec![device_check_key(egui::Key::Enter, true, false)],
        );
        assert!(
            app.device_check_stage.is_some(),
            "Yes must schedule a worker"
        );
    }

    fn delayed_identity(
        fail_release: bool,
        log: &variax_workbench::session_log::SessionLog,
    ) -> (egui::Context, Workbench, std::sync::mpsc::Sender<()>) {
        use std::sync::mpsc;
        use variax_workbench::identity_stage::happy_script;

        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        app.session_log_panel.use_log(log.clone());
        let (at_release, reached_release) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let script = happy_script().with_release_pause(at_release, resume);
        let script = if fail_release {
            script.fail_release()
        } else {
            script
        };
        app.device_check = Some(ProbeSession::new(RigBackend::Simulated(
            device_probe::SimulatedRig::with_identity(device_probe::Scenario::Connected, script),
        )));
        click_device_check(&context, &mut app, "yes");
        assert_eq!(app.device_check().awaiting(), Some(Stage::Identification));
        dispatch_device_check_yes(&context, &mut app);
        reached_release
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        (context, app, release)
    }

    #[test]
    fn device_check_yes_keeps_normal_frames_responsive_and_rejects_duplicate_input() {
        use variax_workbench::session_log::{SessionLog, Severity};

        let dir = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(dir.path().join("logs")), Severity::Trace);
        let (context, mut app, release) = delayed_identity(false, &log);
        workbench_frame(&context, &mut app, vec![]);
        assert!(app.device_check_visible.contains("Step 2 is running"));
        assert!(!app.device_check_buttons.contains_key("yes"));
        assert!(!app.device_check_buttons.contains_key("restart"));
        assert!(!app.device_check_buttons.contains_key("save-report"));
        let frame = app.frame_count;
        let output = context.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 8000.0))),
                events: vec![
                    device_check_key(egui::Key::Enter, true, true),
                    device_check_key(egui::Key::Questionmark, true, false),
                ],
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        assert!(app.frame_count > frame);
        assert!(!output.shapes.is_empty());
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                <= Duration::from_millis(25)
        );
        assert!(
            app.help,
            "Help input is handled while checked release is held"
        );
        assert!(app.device_check_stage.is_some());

        release.send(()).unwrap();
        finish_device_check_stage(&context, &mut app);
        let check = app.device_check();
        assert_eq!(check.status(Stage::Identification), StageStatus::Passed);
        assert_eq!(check.awaiting(), Some(Stage::SettingsRead));
        assert_eq!(check.backend().calls().os_reads, 1);
        assert_eq!(check.backend().calls().identity_requests, 1);
        assert!(check.sanitized_report().contains("cleanup=ok"));

        // An Enter still held down across the result cannot answer the new question.
        let next_yes = app.device_check_button_ids["yes"];
        context.memory_mut(|memory| memory.request_focus(next_yes));
        workbench_frame(
            &context,
            &mut app,
            vec![device_check_key(egui::Key::Enter, true, true)],
        );
        assert!(app.device_check_stage.is_none());
        assert_eq!(app.device_check().awaiting(), Some(Stage::SettingsRead));
        assert_eq!(app.device_check().backend().calls().settings_reads, 0);
        workbench_frame(
            &context,
            &mut app,
            vec![device_check_key(egui::Key::Enter, false, false)],
        );
        let next_no = app.device_check_button_ids["no"];
        context.memory_mut(|memory| memory.request_focus(next_no));
        press_device_check_enter(&context, &mut app);
        assert_eq!(
            app.device_check().stopped(),
            Some((Stage::SettingsRead, device_probe::StopReason::Declined))
        );
        assert_eq!(app.device_check().backend().calls().settings_reads, 0);

        let (text, records) = device_check_log_records(log, guard);
        assert!(!text.contains("Variax 600"));
        assert!(!text.contains("cleanup=ok"));
        assert_eq!(records.len(), 7, "{records:?}");
        assert_stage_events(&records[..3], "usb_recognition", None, "passed");
        assert_stage_events(&records[3..6], "identification", None, "passed");
        assert_ne!(records[0]["operation"], records[3]["operation"]);
        assert_eq!(records[6]["disposition"], "cancelled");
        assert_eq!(
            records[6]["action"],
            serde_json::json!({
                "kind": "device_check", "id": "consent", "stage": "settings_read", "choice": "no"
            })
        );
    }

    #[test]
    fn device_check_restart_supersedes_a_held_step_one_result() {
        use std::sync::mpsc;

        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::TwoPods);
        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = capture_device_check_log(&mut app, &dir.path().join("logs"));
        let (release, held) = mpsc::channel();
        app.device_check_before_stage = Some(Box::new(move || {
            let _ = held.recv_timeout(Duration::from_secs(5));
        }));
        dispatch_device_check_yes(&context, &mut app);
        click_device_check(&context, &mut app, "restart");
        assert!(app.device_check_stage.is_some());
        assert!(app.device_check_visible.contains("before starting over"));
        release.send(()).unwrap();
        finish_device_check_stage(&context, &mut app);
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert_eq!(app.device_check().backend().calls(), Default::default());
        assert!(!app.device_check_visible.contains("2 PODxt Live devices"));
        assert_eq!(
            context.memory(|memory| memory.focused()),
            Some(app.device_check_button_ids["no"]),
        );

        let (text, records) = device_check_log_records(log, guard);
        assert!(!text.contains("2 PODxt Live devices"));
        assert_stage_events(&records, "usb_recognition", Some("restart"), "stopped");
    }

    #[test]
    fn device_check_close_waits_for_checked_cleanup_and_withdraws_next_consent() {
        use variax_workbench::session_log::{SessionLog, Severity};

        let dir = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(dir.path().join("logs")), Severity::Trace);
        let (context, mut app, release) = delayed_identity(false, &log);
        workbench_frame(&context, &mut app, vec![]);
        let window = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .unwrap();
        let close_at = Pos2::new(window.right() - 20.0, window.top() + 18.0);
        click_workbench_frame(&context, &mut app, close_at);
        assert!(app.device_check_open);
        assert!(app.device_check_stage.is_some());
        assert!(app.device_check_visible.contains("before closing"));

        click_workbench_frame(&context, &mut app, close_at);
        assert!(app.device_check_stage.is_some());

        release.send(()).unwrap();
        finish_device_check_stage(&context, &mut app);
        assert!(!app.device_check_open);
        assert!(app.device_check().sanitized_report().contains("cleanup=ok"));
        assert_eq!(
            app.device_check().stopped(),
            Some((Stage::SettingsRead, device_probe::StopReason::Cancelled))
        );
        click_device_check(&context, &mut app, "open");
        assert!(app.device_check_open);
        assert!(!app.device_check_buttons.contains_key("yes"));
        assert_eq!(app.device_check().backend().calls().settings_reads, 0);

        let (_, records) = device_check_log_records(log, guard);
        assert_eq!(records.len(), 7, "{records:?}");
        assert_stage_events(&records[..3], "usb_recognition", None, "passed");
        assert_stage_events(&records[3..], "identification", Some("close"), "passed");
    }

    #[test]
    fn device_check_quit_waits_and_keeps_worker_failure_from_checked_release() {
        use variax_workbench::session_log::{SessionLog, Severity};

        for native_close in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (log, guard) =
                SessionLog::open_lossless_for_test(Some(dir.path().join("logs")), Severity::Trace);
            let (context, mut app, release) = delayed_identity(true, &log);
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 8000.0))),
                ..Default::default()
            };
            if native_close {
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .events
                    .push(egui::ViewportEvent::Close);
            } else {
                input.modifiers = egui::Modifiers::CTRL;
                input.events.push(egui::Event::Key {
                    key: egui::Key::Q,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: input.modifiers,
                });
            }
            let output = context.run(input, |ctx| app.render(ctx));
            let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(commands.contains(&egui::ViewportCommand::CancelClose));
            assert!(!commands.contains(&egui::ViewportCommand::Close));
            assert!(app.waiting_for_hardware);
            assert!(!app.permit_close);
            assert!(app.device_check_stage.is_some());

            release.send(()).unwrap();
            finish_device_check_stage(&context, &mut app);
            assert!(app.permit_close);
            assert!(!app.device_check_open);
            let check = app.device_check();
            assert_eq!(
                check.stopped(),
                Some((Stage::Identification, device_probe::StopReason::Failed))
            );
            assert_eq!(check.backend().calls().identity_requests, 1);
            assert_eq!(check.backend().calls().settings_reads, 0);
            assert!(check.sanitized_report().contains("cleanup=failed"));
            assert!(
                check
                    .detail(Stage::Identification)
                    .unwrap()
                    .contains("Release")
            );

            let (text, records) = device_check_log_records(log, guard);
            assert!(!text.contains("cleanup=failed"));
            assert_eq!(records.len(), 6, "{records:?}");
            assert_stage_events(&records[..3], "usb_recognition", None, "passed");
            assert_stage_events(&records[3..], "identification", None, "stopped");
        }
    }

    #[test]
    fn device_check_decline_button_stops_without_running() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        click_device_check(&context, &mut app, "no");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Stopped
        );
        assert!(app.device_check().finished());
        assert_eq!(app.device_check().backend().calls(), Default::default());
        assert!(app.device_check_visible.contains("You chose No"));
    }

    #[test]
    fn device_check_passed_step_does_not_advance_by_itself() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        click_device_check(&context, &mut app, "yes");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Passed
        );
        assert_eq!(app.device_check().awaiting(), Some(Stage::Identification));
        for _ in 0..5 {
            workbench_frame(&context, &mut app, vec![]);
        }
        assert_eq!(
            app.device_check().status(Stage::Identification),
            StageStatus::NotRun
        );
        assert_eq!(app.device_check().backend().calls().identity_requests, 0);
        let marker = if device_probe::live_stage_available(Stage::Identification) {
            "open"
        } else {
            "unavailable"
        };
        assert!(app.device_check_visible.contains(&format!(
            "step 2 waiting for your answer real device: {marker}"
        )));
        assert!(app.device_check_visible.contains("0e41:4650"));
        for _ in 0..3 {
            click_device_check(&context, &mut app, "yes");
        }
        for stage in Stage::LADDER {
            assert_eq!(app.device_check().status(stage), StageStatus::Passed);
        }
        assert!(app.device_check().finished());
        assert!(matches!(
            app.device_check().backend(),
            RigBackend::Simulated(_)
        ));
    }

    #[test]
    fn device_check_stops_on_failure_and_start_over_resets() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::TwoPods);
        click_device_check(&context, &mut app, "yes");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Stopped
        );
        assert!(app.device_check().finished());
        assert!(app.device_check_visible.contains("2 PODxt Live devices"));
        assert!(!app.device_check_visible.contains("waiting for your answer"));
        assert_eq!(app.device_check().backend().calls().identity_requests, 0);
        let dir = tempfile::tempdir().unwrap();
        let (log, guard) = capture_device_check_log(&mut app, &dir.path().join("logs"));
        click_device_check(&context, &mut app, "restart");
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert_eq!(app.device_check().backend().calls(), Default::default());

        let (_, records) = device_check_log_records(log, guard);
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0]["disposition"], "applied");
        assert_eq!(
            records[0]["action"],
            serde_json::json!({"kind": "device_check", "id": "restart", "stage": null})
        );
    }

    /// A temporary fake `/sys` + `/proc` tree with `units` PODxt Live devices.
    /// Tests never point the reader anywhere else.
    #[cfg(target_os = "linux")]
    fn fake_host_tree(units: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let write = |path: PathBuf, text: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let devices = root.path().join("sys/bus/usb/devices");
        for name in units {
            let base = devices.join(name);
            write(base.join("idVendor"), "0e41\n");
            write(base.join("idProduct"), "4650\n");
            write(base.join("bcdDevice"), "0001\n");
            write(base.join("product"), "PODxt Live\n");
            write(base.join("serial"), "SECRET-SERIAL\n");
            for (number, driver) in [(0, "snd-usb-pod"), (1, "snd-usb-variax")] {
                let interface = devices.join(format!("{name}:1.{number}"));
                write(
                    interface.join("bInterfaceNumber"),
                    &format!("{number:02x}\n"),
                );
                std::fs::create_dir_all(root.path().join("sys/bus/usb/drivers").join(driver))
                    .unwrap();
                std::os::unix::fs::symlink(
                    format!("../../../bus/usb/drivers/{driver}"),
                    interface.join("driver"),
                )
                .unwrap();
            }
        }
        std::fs::create_dir_all(&devices).unwrap();
        write(
            root.path().join("proc/asound/cards"),
            " 0 [PODxtLive      ]: Line6-POD - PODxt Live\n                      Line 6 PODxt Live at USB 1-2:1.0\n",
        );
        root
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn device_check_this_computer_runs_only_step_one_on_an_injected_tree() {
        assert!(device_probe::live_stage_available(Stage::UsbRecognition));
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        assert_eq!(app.device_check().mode(), ProbeMode::ThisComputer);
        let RigBackend::ThisComputer(rig) = app.device_check().backend() else {
            panic!("expected This computer mode");
        };
        assert_eq!(rig.reader().root(), tree.path());
        // Opening the window reads nothing; step 1 waits at the default No.
        assert_eq!(app.device_check().backend().calls(), Default::default());
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert!(
            app.device_check_visible
                .contains(&device_probe::availability_banner())
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::this_computer_label())
        );
        if device_probe::live_stage_available(Stage::Identification) {
            assert!(
                app.device_check_visible
                    .contains("step 2 not run real device: open")
            );
        } else {
            assert!(
                app.device_check_visible
                    .contains("step 2 unavailable in this build")
            );
        }
        if device_probe::live_stage_available(Stage::SettingsRead) {
            assert!(
                app.device_check_visible
                    .contains("step 3 not run real device: open"),
                "step 3: {}",
                app.device_check_visible
            );
        } else {
            assert!(
                app.device_check_visible
                    .contains("step 3 unavailable in this build"),
                "step 3: {}",
                app.device_check_visible
            );
        }
        assert!(
            app.device_check_visible
                .contains("step 4 unavailable in this build"),
            "step 4: {}",
            app.device_check_visible
        );
        click_device_check(&context, &mut app, "yes");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Passed
        );
        // A usb build offers step 2. Answer No. Do not send the identity request.
        if device_probe::live_stage_available(Stage::Identification) {
            assert_eq!(app.device_check().awaiting(), Some(Stage::Identification));
            assert!(app.device_check().g1_expected_binding());
            assert!(
                app.device_check_visible
                    .contains(device_probe::STEP_TWO_YES)
            );
            click_device_check(&context, &mut app, "no");
            assert_eq!(
                app.device_check().status(Stage::Identification),
                StageStatus::Stopped
            );
            assert!(app.device_check_visible.contains("Stopped at step 2"));
            assert!(device_probe::reports_panel_note().contains("steps 1–3"));
        } else {
            assert_eq!(app.device_check().awaiting(), None);
            assert!(!app.device_check_buttons.contains_key("yes"));
            assert!(!app.device_check_buttons.contains_key("no"));
            assert_eq!(
                app.device_check().status(Stage::Identification),
                StageStatus::NotRun
            );
            assert!(app.device_check().locked(Stage::Identification));
            assert!(app.device_check_visible.contains("Step 1 finished"));
            assert!(
                app.device_check_visible
                    .contains(device_probe::this_computer_finished_message())
            );
            assert!(device_probe::reports_panel_note().contains("This build offers step 1."));
        }
        assert_eq!(
            app.device_check().status(Stage::SettingsRead),
            StageStatus::NotRun
        );
        assert_eq!(
            app.device_check().locked(Stage::SettingsRead),
            !device_probe::live_stage_available(Stage::SettingsRead)
        );
        assert_eq!(
            app.device_check().status(Stage::ChangeCheck),
            StageStatus::NotRun
        );
        assert!(app.device_check().locked(Stage::ChangeCheck));
        let calls = app.device_check().backend().calls();
        assert_eq!(
            (
                calls.os_reads,
                calls.identity_requests,
                calls.settings_reads
            ),
            (1, 0, 0)
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::reports_panel_note())
        );
        assert!(app.device_check_visible.contains("0e41:4650"));
        let report = app.device_check().report();
        assert!(report.contains(&format!(
            "mode=this-computer {}",
            device_probe::open_gates().token()
        )));
        assert!(report.contains("interface 1 driver snd-usb-variax"));
        assert!(!report.contains("SECRET"), "serial number leaked");
        assert!(
            !report.contains(&*tree.path().to_string_lossy()),
            "path leaked"
        );
        assert!(app.variax().read_worker.is_none());
    }

    #[cfg(all(target_os = "linux", feature = "usb"))]
    #[test]
    fn device_check_backup_asks_before_it_reads() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        assert!(app.device_check_visible.contains(BACKUP_VARIAX));
        assert!(app.device_check_visible.contains(BACKUP_PODXT));
        assert!(
            app.device_check_visible
                .contains("step 4 unavailable in this build")
        );
        click_device_check(&context, &mut app, "backup-variax");
        assert!(app.device_check_visible.contains(BACKUP_VARIAX_DOES));
        click_device_check(&context, &mut app, "backup-no");
        assert!(app.device_check_notice.contains("Nothing was read"));
        assert!(app.backup_rx.is_none());
        click_device_check(&context, &mut app, "backup-podxt");
        assert!(app.device_check_visible.contains(BACKUP_PODXT_DOES));
        app.backup_root = Some(tree.path().join("Documents/Rig Check/backup"));
        click_device_check(&context, &mut app, "backup-yes");
        assert!(app.device_check_notice.contains("nothing was sent"));
        assert!(app.backup_rx.is_none());
        assert_eq!(app.device_check().backend().calls().identity_requests, 0);
        assert_eq!(app.device_check().backend().calls().settings_reads, 0);
    }

    #[test]
    fn device_check_cancelled_or_discarded_picker_never_starts_backup() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        app.dialogs = Box::new(FakeDialogs {
            folder: [None, Some(PathBuf::from("ignored-root"))].into(),
            ..FakeDialogs::default()
        });
        app.start_backup(&context, BackupChoice::Variax, true);
        assert!(app.picker.is_open());
        app.poll_picker(&context);
        assert_eq!(
            app.device_check_notice,
            "No folder chosen. Nothing was sent."
        );
        assert!(app.backup_rx.is_none());

        app.start_backup(&context, BackupChoice::Variax, true);
        let window = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .unwrap();
        let close = Pos2::new(window.right() - 20.0, window.top() + 18.0);
        let click = |pressed| egui::Event::PointerButton {
            pos: close,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        workbench_frame(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(close), click(true), click(false)],
        );
        assert!(!app.device_check_open);
        assert_eq!(
            app.device_check_notice,
            "No folder chosen. Nothing was sent."
        );
        assert!(app.backup_rx.is_none());
        assert!(!app.picker.is_open());
    }

    #[cfg(all(target_os = "linux", feature = "usb"))]
    #[test]
    fn device_check_aux_buttons_log_prompt_admission_without_device_traffic_or_channel_text() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        let calls = app.device_check().backend().calls();
        let (log, guard) = capture_device_check_log(&mut app, &tree.path().join("logs"));

        click_device_check(&context, &mut app, "backup-variax");
        click_device_check(&context, &mut app, "backup-no");
        click_device_check(&context, &mut app, "backup-podxt");
        click_device_check(&context, &mut app, "backup-no");
        click_device_check(&context, &mut app, "tone-try");
        click_device_check(&context, &mut app, "tone-no");
        app.tone_channel = "private-invalid-channel".into();
        click_device_check(&context, &mut app, "tone-channel");
        app.tone_channel = "24C".into();
        click_device_check(&context, &mut app, "tone-channel");
        for _ in 0..3 {
            workbench_frame(&context, &mut app, vec![]);
        }
        assert_eq!(app.device_check().backend().calls(), calls);
        assert!(app.backup_rx.is_none() && app.tone_rx.is_none());

        drop(guard);
        let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
        let records: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|e| e["category"] == "device_check_aux" && e["phase"] == "open_consent")
            .collect();
        assert_eq!(records.len(), 5, "{text}");
        for (event, (action, disposition)) in records.iter().zip([
            ("variax_backup", "applied"),
            ("podxt_backup", "applied"),
            ("try_current_tone", "applied"),
            ("play_saved_tone", "blocked"),
            ("play_saved_tone", "applied"),
        ]) {
            assert_eq!(event["action"], action);
            assert_eq!(event["disposition"], disposition);
        }
        assert!(!text.contains("private-invalid-channel"));
        assert!(!text.contains("24C"));
    }

    #[cfg(all(target_os = "linux", feature = "usb"))]
    #[test]
    fn device_check_tone_actions_ask_before_they_send() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        assert!(app.device_check_visible.contains(TONE_TRY));
        assert!(app.device_check_visible.contains(TONE_CHANNEL));
        assert!(app.device_check_visible.contains(TONE_KEEP));
        assert!(
            app.device_check_visible
                .contains("step 4 unavailable in this build")
        );
        click_device_check(&context, &mut app, "tone-try");
        assert!(app.device_check_visible.contains(TONE_TRY_DOES));
        click_device_check(&context, &mut app, "tone-no");
        assert!(app.device_check_notice.contains("Nothing was changed"));
        assert!(app.tone_rx.is_none());
        click_device_check(&context, &mut app, "tone-try");
        click_device_check(&context, &mut app, "tone-yes");
        assert!(app.device_check_notice.contains("nothing was sent"));
        assert!(app.tone_rx.is_none());
        app.tone_channel = "nope".into();
        click_device_check(&context, &mut app, "tone-channel");
        assert!(app.device_check_notice.contains("1A"));
        assert!(app.tone_choice.is_none());
        app.tone_channel = "2C".into();
        click_device_check(&context, &mut app, "tone-channel");
        assert!(app.device_check_visible.contains("2C"));
        click_device_check(&context, &mut app, "tone-yes");
        assert!(app.device_check_notice.contains("nothing was sent"));
        assert_eq!(app.device_check().backend().calls().identity_requests, 0);
        assert_eq!(app.device_check().backend().calls().settings_reads, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn device_check_this_computer_decline_and_two_units_stop() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        click_device_check(&context, &mut app, "no");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Stopped
        );
        assert_eq!(app.device_check().backend().calls(), Default::default());
        let two = fake_host_tree(&["1-2", "1-3"]);
        inject_device_check_tree(&mut app, &two);
        click_device_check(&context, &mut app, "restart");
        assert_eq!(app.device_check().mode(), ProbeMode::ThisComputer);
        click_device_check(&context, &mut app, "yes");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Stopped
        );
        assert!(app.device_check_visible.contains("2 PODxt Live devices"));
        assert_eq!(app.device_check().backend().calls().identity_requests, 0);
        click_device_check(&context, &mut app, "restart");
        assert_eq!(app.device_check().mode(), ProbeMode::ThisComputer);
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert_eq!(app.device_check().backend().calls(), Default::default());
    }

    /// Enter on the focused Yes button is a real Yes. The close regression
    /// below uses that same key, so a zero-read result means Close won.
    #[cfg(target_os = "linux")]
    #[test]
    fn device_check_enter_on_focused_yes_reads_the_injected_tree() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        let yes_id = app.device_check_button_ids["yes"];
        context.memory_mut(|memory| memory.request_focus(yes_id));
        workbench_frame(
            &context,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        finish_device_check_stage(&context, &mut app);
        assert_eq!(app.device_check().backend().calls().os_reads, 1);
        assert!(app.device_check().report().contains("decision=yes"));
    }

    /// Yes and Close in one frame go through `device_check_window`'s dispatch.
    /// Close is handled first, so the injected reader is never called.
    #[cfg(target_os = "linux")]
    #[test]
    fn device_check_close_in_the_same_frame_as_yes_reads_nothing() {
        let tree = fake_host_tree(&["1-2"]);
        let (context, mut app) = device_check_app();
        inject_device_check_tree(&mut app, &tree);
        workbench_frame(&context, &mut app, vec![]);
        assert_eq!(app.device_check().mode(), ProbeMode::ThisComputer);
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert_eq!(app.device_check().backend().calls(), Default::default());
        let yes_id = app.device_check_button_ids["yes"];
        context.memory_mut(|memory| memory.request_focus(yes_id));
        let window = context
            .memory(|memory| memory.area_rect(egui::Id::new("Device check")))
            .expect("device check window");
        let close_at = Pos2::new(window.right() - 20.0, window.top() + 18.0);
        workbench_frame(
            &context,
            &mut app,
            vec![
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
                egui::Event::PointerMoved(close_at),
                egui::Event::PointerButton {
                    pos: close_at,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos: close_at,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
        );
        assert!(!app.device_check_open, "closing the window must win");
        assert_eq!(
            app.device_check().status(Stage::UsbRecognition),
            StageStatus::Stopped
        );
        assert_eq!(app.device_check().awaiting(), None);
        let report = app.device_check().report();
        assert!(report.contains("decision=cancel"), "{report}");
        assert!(!report.contains("decision=yes"), "{report}");
        assert_eq!(
            app.device_check().backend().calls(),
            Default::default(),
            "the injected reader must record zero calls"
        );
        assert!(app.variax().read_worker.is_none());
    }

    #[test]
    fn consent_preflight_step_two_screen_saves_before_g1() {
        let (context, mut app) = scripted_device_check_app(device_probe::Scenario::Connected);
        click_device_check(&context, &mut app, "yes");
        assert_eq!(app.device_check().awaiting(), Some(Stage::Identification));
        assert!(app.device_check().g1_expected_binding());
        assert!(
            app.device_check_visible
                .contains(device_probe::STEP_TWO_YES),
            "{}",
            app.device_check_visible
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::CANCEL_LIMIT)
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::APP_REQUEST_VERSUS_LINUX)
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::STEP_TWO_PREFLIGHT)
        );
        assert!(app.device_check_buttons.contains_key("no"));
        assert_eq!(device_probe::DEFAULT_CONSENT, device_probe::Consent::No);
        click_device_check(&context, &mut app, "yes");
        assert_eq!(
            app.device_check().status(Stage::Identification),
            StageStatus::Passed
        );
        assert!(app.device_check().identification_answered());
        assert!(
            app.device_check_visible
                .contains(device_probe::SAVE_THEN_CHECK_AGAIN)
        );
        let RigBackend::Simulated(rig) = app.device_check().backend() else {
            panic!("simulation");
        };
        assert_eq!(rig.identity_calls(), 9);
        click_device_check(&context, &mut app, "restart");
        assert_eq!(
            app.device_check().status(Stage::Identification),
            StageStatus::Passed
        );
        assert!(
            app.device_check_visible
                .contains(device_probe::SAVE_BEFORE_RESTART),
            "{}",
            app.device_check_visible
        );
        let RigBackend::Simulated(rig) = app.device_check().backend() else {
            panic!("simulation");
        };
        assert_eq!(rig.identity_calls(), 9);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("step2-report.txt");
        app.dialogs = Box::new(FakeDialogs {
            save: [Some(path.clone())].into(),
            ..FakeDialogs::default()
        });
        click_device_check(&context, &mut app, "verify-g1");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(
            saved.contains(device_probe::open_gates().token()),
            "{saved}"
        );
        assert!(saved.contains("guitar=variax-600-3.10"), "{saved}");
        assert!(saved.contains("stage=2"), "{saved}");
        assert!(!saved.contains("SECRET"));
        assert_eq!(app.device_check().awaiting(), Some(Stage::UsbRecognition));
        assert!(!app.device_check().g1_expected_binding());
        assert!(!app.device_check().identification_answered());
        assert!(app.device_check_visible.contains("Step 1 is ready again."));
        assert_eq!(app.device_check().backend().calls(), Default::default());
        let RigBackend::Simulated(rig) = app.device_check().backend() else {
            panic!("fresh simulation");
        };
        assert_eq!(rig.identity_calls(), 0);
    }

    #[test]
    fn invalid_arguments_return_errors_instead_of_panicking() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for args in [
            vec!["--preset"],
            vec!["--artwork", "--preset"],
            vec!["--unknown"],
            vec!["--tab", "invalid"],
            vec!["--screenshot", "image.jpg"],
            vec!["--display", "unknown"],
        ] {
            assert!(parse_options(args.into_iter().map(str::to_owned), root).is_err());
        }
        let options = parse_options(
            [
                "--tab",
                "controls",
                "--preset",
                "model.vwm",
                "--screenshot",
                "preview.png",
                "--data-dir",
                root.to_str().unwrap(),
            ]
            .into_iter()
            .map(str::to_owned),
            root,
        )
        .unwrap();
        assert_eq!(options.tab, Some("controls"));
        assert_eq!(options.preset.as_deref(), Some(Path::new("model.vwm")));
    }

    #[test]
    fn fresh_install_opens_the_example_without_assets_and_can_open_a_file() {
        let directory = tempfile::tempdir().unwrap();
        let options = parse_options(
            [
                "--data-dir".to_owned(),
                directory.path().display().to_string(),
            ],
            &directory.path().join("artwork"),
        )
        .unwrap();
        assert!(options.preset.is_none());
        let context = egui::Context::default();
        let mut app =
            Workbench::with_context(&context, options.preset, options.artwork, options.tab);
        app.theme_polled = Instant::now();
        let _ = context.run(egui::RawInput::default(), |ctx| app.render(ctx));
        assert!(app.variax().error.is_none());
        assert_eq!(app.variax().tab, Tab::Pickups);
        assert_eq!(
            app.variax().document.as_ref().unwrap().preset().name(),
            "Spank example"
        );
        assert!(app.variax().read_worker.is_none());
        let textures = &app.variax().textures;
        assert!(textures.contains_key("bodies/strat.png"));
        assert!(textures.contains_key("pickups/strat.png"));
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
        app.dialogs = Box::new(FakeDialogs {
            open: [Some(file.clone())].into(),
            ..Default::default()
        });
        app.open_dialog();
        assert!(app.variax().error.is_none());
        let before = fs::read(file).unwrap();
        let _ = context.run(egui::RawInput::default(), |ctx| app.render(ctx));
        assert!(app.variax().error.is_none());
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);
        assert!(!app.variax().dirty());
    }

    #[test]
    fn startup_honors_the_requested_file_and_tab() {
        let directory = tempfile::tempdir().unwrap();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/editor-preset.vwm");
        let artwork = directory.path().join("artwork");
        let context = egui::Context::default();

        let example = Workbench::with_context(&context, None, artwork.clone(), Some("controls"));
        assert_eq!(example.variax().tab, Tab::Controls);
        assert_eq!(
            example.variax().document.as_ref().unwrap().preset().name(),
            "Spank example"
        );

        let supplied = Workbench::with_context(&context, Some(file.clone()), artwork.clone(), None);
        assert_eq!(supplied.variax().tab, Tab::Body);
        assert_eq!(
            supplied.variax().document.as_ref().unwrap().as_bytes(),
            fs::read(file).unwrap()
        );

        let missing = directory.path().join("missing.vwm");
        let failed = Workbench::with_context(&context, Some(missing), artwork, None);
        assert!(failed.variax().document.is_none());
        assert!(
            failed
                .variax()
                .error
                .as_deref()
                .unwrap()
                .contains("missing.vwm")
        );
    }

    #[test]
    fn desktop_file_argument_and_explicit_artwork_override_data_directory() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let chosen = root.to_str().unwrap();
        let parse = |args: &[&str]| parse_options(args.iter().map(|s| (*s).to_owned()), root);
        let options = parse(&["a preset.vwm", "--data-dir", chosen]).unwrap();
        assert_eq!(options.preset.as_deref(), Some(Path::new("a preset.vwm")));
        assert_eq!(options.artwork, root.join("artwork"));
        for args in [
            vec!["--artwork", "images", "--data-dir", chosen],
            vec!["--data-dir", chosen, "--artwork", "images"],
        ] {
            assert_eq!(parse(&args).unwrap().artwork, Path::new("images"));
        }
        assert!(parse(&["one.vwm", "two.vwm"]).is_err());
        assert!(parse(&["one.vwm", "--preset", "two.vwm"]).is_err());
        assert!(parse(&["--data-dir"]).is_err());
    }

    #[test]
    #[should_panic(expected = "GUI tests must supply a temporary --data-dir")]
    fn tests_refuse_to_resolve_the_real_data_root() {
        let directory = tempfile::tempdir().unwrap();
        let _ = parse_options(Vec::new(), directory.path());
    }

    #[test]
    fn artwork_lookup_uses_the_checkout_when_the_installed_folder_is_absent() {
        let directory = tempfile::tempdir().unwrap();
        let installed = directory.path().join("user-data/artwork");
        let checkout = directory.path().join("source checkout");
        let extracted = checkout.join("assets/original-ui/modules/variax/editor/images");
        let resolve = || default_artwork_from_checkout(installed.clone(), &checkout);

        assert_eq!(resolve(), installed);
        assert!(!installed.exists());
        fs::create_dir_all(&extracted).unwrap();
        assert_eq!(resolve(), extracted);
        fs::create_dir_all(&installed).unwrap();
        assert_eq!(resolve(), installed);
    }

    #[test]
    fn screenshot_output_creates_a_png_and_never_replaces_existing_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preview.png");
        save_screenshot(&path, &[0, 0, 0, 255], 1, 1).unwrap();
        let original = fs::read(&path).unwrap();
        assert!(original.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(save_screenshot(&path, &[255, 0, 0, 255], 1, 1).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[cfg(test)]
#[path = "app/shell/tests.rs"]
mod shell_tests;
