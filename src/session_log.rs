//! Local Workbench session diagnostics. Producers submit typed, redacted facts.
//! The file worker owns serialization, writes, retention and explicit exports.

mod connection;
mod connection_diagnostics;
mod diagnostics;
mod hd500x;
mod podxt_ui;
mod profile;
mod sink;
#[cfg(test)]
pub(crate) mod tests;
mod transport;
mod widget;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use line6_devices::family::podxt::LiveControl;
use serde::Serialize;

use crate::device_probe::{Consent, Stage, StageStatus};
use crate::workbench_hd_editor::{ParameterKey, PresetSlot};
use crate::workbench_hd_tuning::SelectionMode;
use transport::serialize_observation;

pub use crate::families::variax::diagnostics::*;
pub use connection::{
    CleanupCause, CompletedVariaxFetch, ConnectionOutcome, ConnectionReason, ConnectionRoute,
    ConnectionStage,
};
pub use connection_diagnostics::{
    ConnectionCardState, PresenceLogger, RouteResource, RouteUse, TimedCheckOutcome,
    TimedCheckPurpose,
};
pub use diagnostics::{export_error, open_folder, open_program, status_message};
pub use hd500x::{
    Hd500xChoices, Hd500xDefaultGroup, Hd500xEdit, Hd500xField, Hd500xFileCommand, Hd500xFilePhase,
    Hd500xIntent, Hd500xParameter, Hd500xSurface, Hd500xValue,
};
pub use podxt_ui::{PodxtCommandInput, PodxtDropDirection, PodxtSelection, PodxtStageBlock};
pub use profile::{DEFAULT_LEVEL, Severity};
pub use sink::{
    Export, LogStatus, SelectedLogStatus, SessionGuard, SessionLog, SinkState, current, data_root,
    default_data_root, export_current, export_selected, inspect_selected, legacy_log_folder,
    session_files, start, status,
};

pub use widget::{
    DetuneCents, MixFraction, Pickup, PickupDegrees, PickupInches, Semitones, SharedWidget,
    TunerView, TuningString, WidgetGesture, WidgetInput,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Endpoint {
    Workbench,
    Variax,
    Podxt,
    Hd500x,
    WorkbenchHd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Accepted,
    Queued,
    Coalesced,
    Blocked,
    Cancelled,
    Applied,
    Failed,
    NoOp,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    HdOpenFile,
    HdEffectEnabled,
    HdEffectSlot,
    Hd500xEditor,
    WorkbenchHdEditor,
    PodxtChannel,
    PodxtControl,
    PodxtFileControl,
    PodxtCommand,
    ShellCommand,
    SaveReplacement,
    DeviceCheck,
    SharedWidget,
    VariaxEditor,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "intent", rename_all = "snake_case")]
pub enum WorkbenchHdIntent {
    SelectPreset {
        #[serde(flatten)]
        slot: PresetSlot,
    },
    SelectAll,
    CopyPresets {
        count: usize,
    },
    PastePresets {
        start: Option<PresetSlot>,
        count: usize,
    },
    SetParameter {
        #[serde(flatten)]
        key: ParameterKey,
    },
    Undo,
    Redo,
    RevertToOriginal,
    ViewPickups,
    ViewStrings,
    OpenStringLevels,
    OpenAltTunings,
    CloseHdDialog,
    HdStringLevel {
        string: u8,
    },
    StoreHdStringLevels,
    CancelHdStringLevels,
    DownloadHdLibrary,
    CancelHdDownload,
    SendHdEdit,
    StoreHdSlot,
    UploadHdAll,
    CancelHdUpload,
    SelectHdGuitarTuning {
        index: usize,
        mode: SelectionMode,
    },
    SelectHdUserTuning {
        index: usize,
        mode: SelectionMode,
    },
    CopyHdTuningToUser {
        count: usize,
    },
    RenameHdUserTuning,
    BeginHdUserTuningRename,
    CancelHdUserTuningRename,
    DeleteHdUserTunings {
        count: usize,
    },
    CloseHdTuningSimulation,
    StartHdPitchSimulation,
    HdPitchOctave {
        string: usize,
    },
    HdPitchCents {
        string: usize,
    },
    HdPitchMix {
        string: usize,
    },
    HdPitchCentsLock,
    HdPitchMixLock,
    HdPitchPreset,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveReplacement {
    Replaced,
    Cancelled,
    Refused,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UiAction {
    SaveReplacement {
        decision: SaveReplacement,
    },
    Button,
    Hd500xEditor {
        input: WidgetInput,
        #[serde(flatten)]
        intent: Hd500xIntent,
    },
    WorkbenchHdEditor {
        input: WidgetInput,
        #[serde(flatten)]
        intent: WorkbenchHdIntent,
    },
    ShellCommand {
        id: ShellAction,
        input: ShellInput,
    },
    ShellCloseTab {
        id: ShellAction,
        tab: u64,
    },
    DeviceCheck {
        #[serde(flatten)]
        intent: DeviceCheckIntent,
    },
    SharedWidget {
        input: WidgetInput,
        gesture: WidgetGesture,
        #[serde(flatten)]
        widget: SharedWidget,
    },
    VariaxEditor {
        #[serde(flatten)]
        action: EditorAction,
    },
    Switch {
        old: bool,
        new: bool,
    },
    Dial {
        old: i32,
        new: i32,
    },
    Choice {
        old: u16,
        new: u16,
    },
    PodxtCommand {
        input: PodxtCommandInput,
    },
    PodxtSelection {
        input: PodxtCommandInput,
        #[serde(flatten)]
        selection: PodxtSelection,
    },
    PodxtDrop {
        input: PodxtCommandInput,
        direction: PodxtDropDirection,
    },
    PodxtEdit {
        scope: PodxtEditScope,
        gesture: PodxtGesture,
        old: Option<PodxtEditValue>,
        new: PodxtEditValue,
    },
}

/// Normal Device Check actions. Stage refers to the pending or running step.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "id", rename_all = "snake_case")]
pub enum DeviceCheckIntent {
    Consent {
        #[serde(with = "DeviceCheckStageName")]
        stage: Stage,
        #[serde(with = "DeviceCheckConsentName")]
        choice: Consent,
    },
    Close {
        #[serde(serialize_with = "optional_device_check_stage")]
        stage: Option<Stage>,
    },
    Restart {
        #[serde(serialize_with = "optional_device_check_stage")]
        stage: Option<Stage>,
    },
    CopyReport,
    SaveReport {
        restart: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCheckAuxAction {
    VariaxBackup,
    VariaxFullBackup,
    PodxtBackup,
    WorkbenchHdBackup,
    TryCurrentTone,
    PlaySavedTone,
}

impl DeviceCheckAuxAction {
    pub const fn endpoint(self) -> Endpoint {
        match self {
            Self::VariaxBackup | Self::VariaxFullBackup => Endpoint::Variax,
            Self::PodxtBackup | Self::TryCurrentTone | Self::PlaySavedTone => Endpoint::Podxt,
            Self::WorkbenchHdBackup => Endpoint::WorkbenchHd,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum DeviceCheckAuxEvent {
    OpenConsent,
    StartupOffer,
    StartupSelection {
        selected: bool,
    },
    RevealBackupFolder,
    StartupChoice {
        accepted: bool,
    },
    Consent {
        #[serde(with = "DeviceCheckConsentName")]
        choice: Consent,
    },
    PickerAdmission,
    PickerResult,
    WorkerAdmission,
    WorkerStarted,
    WorkerCompleted,
    StopRequested,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum DeviceCheckStageEvent {
    Started,
    Completed {
        #[serde(with = "DeviceCheckStatusName")]
        status: StageStatus,
    },
}

#[derive(Serialize)]
#[serde(remote = "Stage", rename_all = "snake_case")]
enum DeviceCheckStageName {
    UsbRecognition,
    Identification,
    SettingsRead,
    ChangeCheck,
}

fn optional_device_check_stage<S: serde::Serializer>(
    stage: &Option<Stage>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match stage {
        Some(stage) => DeviceCheckStageName::serialize(stage, serializer),
        None => serializer.serialize_none(),
    }
}

#[derive(Serialize)]
#[serde(remote = "Consent", rename_all = "snake_case")]
enum DeviceCheckConsentName {
    No,
    Yes,
    Cancel,
}

#[derive(Serialize)]
#[serde(remote = "StageStatus", rename_all = "snake_case")]
enum DeviceCheckStatusName {
    NotRun,
    Passed,
    Stopped,
}

/// Logical commands accepted by the shell and connection UI.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellAction {
    OpenInEditor,
    OpenFile,
    OpenWb2Preset,
    OpenWb2Bank,
    OpenWb2Bundle,
    SaveWb2PresetAs,
    SaveWb2BankAs,
    SaveWb2BundleAs,
    Save,
    SaveAs,
    SaveCopy,
    Undo,
    Redo,
    RevertToOriginal,
    Quit,
    Home,
    SelectTab,
    CloseTab,
    CancelClose,
    CloseAffectedTab,
    DiscardClose,
    SaveClose,
    LoadWb2Factory,
    OpenWb2DeviceInfo,
    CloseWb2DeviceInfo,
    RescanWb2DeviceInfo,
    SaveWb2QuitFiles,
    DeclineWb2QuitFiles,
    OfflineMenu,
    NewOfflineTab,
    ToolsMenu,
    ToggleUsbDetails,
    OpenDeviceCheck,
    ReadBassCurrent,
    ReadBassSlot,
    ReadBassAll,
    StoreBassSlot,
    SendBassFilters,
    SendBassLevels,
    SendBassEnables,
    Help,
    EditorHelpMenu,
    EditorHelpTopic,
    EditorAbout,
    EditorPreferences,
    SaveEditorPreferences,
    CancelEditorPreferences,
    ChooseLibraryHome,
    ClearOptionalDialogs,
    EditorWindowMenu,
    EditorEditMenu,
    ShowEditorWindow,
    ShowLibrarian,
    HideLibrarian,
    Diagnostics,
    OpenLogFolder,
    OpenZadig,
    ShowDriverRestore,
    ExportSessionLog,
    DetectDevices,
    ConfirmDetection,
    RetryGuitar,
    ConfirmGuitarRecovery,
    CancelEditorRead,
    OpenConnectedEditor,
    OpenConnectedEditors,
    EditOffline,
    OpenOfflineEditor,
    AllowDownload,
    SkipDownload,
    RetryDownload,
    RetryPodxtIdentity,
    ShowSyncProgress,
    HideSyncProgress,
    CloseSyncProgress,
}

impl From<crate::HistoryAction> for ShellAction {
    fn from(action: crate::HistoryAction) -> Self {
        match action {
            crate::HistoryAction::Undo => Self::Undo,
            crate::HistoryAction::Redo => Self::Redo,
            crate::HistoryAction::RevertToOriginal => Self::RevertToOriginal,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellInput {
    Cli,
    Button,
    Shortcut,
    Window,
    Dialog,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtEditScope {
    File,
    Direct,
    Staged,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtInput {
    Pointer,
    Keyboard,
    Other,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "widget", content = "input", rename_all = "snake_case")]
pub enum PodxtGesture {
    Switch(PodxtInput),
    Dial(PodxtInput),
    Choice(PodxtInput),
    Tap(PodxtInput),
}

/// Canonical values of known controls. File and direct values use the host
/// domain. Staged values use the controller domain.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "encoding", content = "value", rename_all = "snake_case")]
pub enum PodxtEditValue {
    Switch(bool),
    Integer(u32),
    Float32(f32),
    ModelId(u32),
    Controller(u16),
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtFileControl {
    FxLoopEnable,
    VolumePedalLevel,
    DelayCrossover,
    DelayHeads,
    DelayBits,
    StompWave,
    StompWhammyHeel,
    StompWhammyToe,
    StompHarmony1M335,
    StompHarmony1457,
    DiToModel,
    DiDelay,
    VariaxFamily,
    VariaxFamily0Model,
    VariaxFamily0Param1,
    VariaxFamily1Model,
    VariaxFamily1Param1,
    VariaxFamily1Param2,
    VariaxFamily2Model,
    VariaxFamily2Param1,
    VariaxFamily2Param2,
    VariaxFamily2Param3,
    VariaxFamily3Model,
    VariaxFamily3Param1,
    VariaxFamily4Model,
    VariaxFamily4Param1,
    LoadAmpDefaults,
    MetalShop,
    CollectorClassics,
    FxJunkie,
    BassExpansion,
}

/// Logical commands from the normal PODxt editor. Values are independent of
/// widget labels, device responses, file paths and preset metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtAction {
    FileActions,
    OpenFileEditor,
    OpenToneFile,
    ImportLibraryBackup,
    NewTone,
    NewBundle,
    NewCollection,
    ExportFileToneList,
    SaveCopy,
    ConvertToneToLive,
    RevertFileEdits,
    ConfirmFileRevert,
    CancelFileRevert,
    ConfirmTranslationWarning,
    ToggleTranslationWarning,
    EditBufferMenu,
    GetEditBuffer,
    GetCurrentPatchFrom,
    SendCurrentPatchTo,
    SaveAmpSetup,
    SaveFxSetup,
    ApplyLockerSetup,
    ContinueLockerSetupModels,
    LockerSetupModelPacksLink,
    ConfirmPatchTransfer,
    CancelPatchTransfer,
    ConfirmAmpOverwrite,
    DeclineAmpFlash,
    ConfirmAmpFlash,
    EditFxSetupName,
    SendEditBuffer,
    CopyEditBufferToSwap,
    PasteSwapToEditBuffer,
    ExchangeEditBufferWithSwap,
    ReportGetEditBufferModels,
    ContinueGetEditBufferModels,
    GetEditBufferModelPacksLink,
    SaveBeforeGetEditBuffer,
    DiscardBeforeGetEditBuffer,
    CancelGetEditBuffer,
    OpenToneSettings,
    CopyCurrentSettings,
    PasteCurrentSettings,
    PasteSwapSettings,
    SaveNamedTone,
    SaveNamedToneAndOpen,
    MatchToneFilename,
    KeepToneFilename,
    CancelToneFilename,
    CaptureSwapBuffer,
    SwapToneSettings,
    UndoFileEdit,
    RedoFileEdit,
    RevertFileToOriginal,
    UndoStageEdit,
    RedoStageEdit,
    RevertStageToOriginal,
    UndoLockerEdit,
    RedoLockerEdit,
    RevertLockerToOriginal,
    UndoLibraryBrowserEdit,
    RedoLibraryBrowserEdit,
    RevertLibraryBrowserToOriginal,

    SaveCopyAndOpen,
    DiscardAndOpen,
    CancelOpen,
    SaveNamedBeforeInitialRefresh,
    SaveCopyBeforeInitialRefresh,
    DiscardBeforeInitialRefresh,
    CancelInitialRefresh,
    ApplyName,
    ApplyMetadata,
    KeepEditingOnClose,
    DiscardLockerChangesOnClose,
    DiscardStagedEditsOnClose,
    DiscardDraftsOnClose,
    DiscardTextDraft,
    SaveToneAndClose,
    DiscardToneOnClose,
    ApplyPendingAmpOnClose,
    DiscardPendingAmpOnClose,
    ApplyPendingEqResetOnClose,
    DiscardPendingEqResetOnClose,
    SaveBankAndClose,
    DiscardBankOnClose,
    EditPlayingCopy,
    BackToPlayingTone,
    ViewChannelCopy,
    OpenChannelCopy,
    SelectFileBank,
    SelectFileTone,
    ManageEntry,
    ToggleFileTones,
    ToggleAirSettings,
    ToggleAmpDi,
    ToggleMoreToneSettings,
    ToggleToneMetadata,
    OpenChannelMenu,
    ToggleLiveDiagnostics,
    ToggleStagedTools,
    ToggleGlobalSettings,
    ToggleToneControlValues,
    ToggleRecallComparison,
    ToggleStoreConfirmation,
    ToggleLockerBank,
    OpenStageChoices,
    OpenStoreBankChoices,
    OpenStoreSlotChoices,
    StartLockerFileDrag,
    StartLockerDeviceDrag,
    AddEmptyBank,
    DeleteEmptyBank,
    DuplicateEntry,
    RemoveEntry,
    MoveEntryUp,
    MoveEntryDown,
    SelectStageBlock,
    ResetEq,
    ResetLiveEq,
    DirectEdit,
    EditLinkedVariax,
    SelectLinkedVariaxPanel,
    OpenModelPacks,
    TapTempo,
    EnterEdit,
    EnterLive,
    ReadPlayingTone,
    ViewStagedTone,
    ApplyStagedEdits,
    UndoLiveEdits,
    CancelLiveUndo,
    DiscardStagedEdits,
    ConfirmChannelSwitch,
    CancelChannelSwitch,
    ReviewCurrentStore,
    CloseCurrentStore,
    VerifyCurrentStoreBackup,
    PrepareCurrentStore,
    PrepareOriginalStore,
    StoreCurrentTone,
    StoreSyncSlot,
    CancelStore,
    OpenTuner,
    StopTuner,
    DismissTuner,
    OpenToneLocker,
    OpenLibraryBrowser,
    DetachLibraryBrowser,
    SelectDeviceLockerBank,
    SaveDeviceSelected,
    GetDeviceSelectionToBrowser,
    SendDeviceSelectionFromBrowser,
    SendDeviceSelectionFromFile,
    SaveCurrentLockerBundle,
    NewLibraryCollection,
    SelectLibraryItem,
    PreviewLibraryTone,
    CopyLibraryTone,
    PasteLibraryTone,
    AddLibraryFolder,
    RenameLibraryItem,
    DeleteLibraryItems,
    MoveLibraryItem,
    UnlockLibrary,
    SaveLibrary,
    SaveLibraryCopy,
    SaveSelectedLockerTones,
    CloseLibraryBrowser,
    DiscardLibraryOnTabClose,
    CancelLibraryClose,
    GoToLockerHome,
    GoToLockerParent,
    EnterLockerFolder,
    CloseToneLocker,
    ChooseFileFolder,
    NewLockerFolder,
    RenameLockerPath,
    DeleteLockerPath,
    ConfirmLockerFolder,
    ConfirmAllLockerFolders,
    SkipLockerFolder,
    SkipAllLockerFolders,
    CancelLockerDelete,
    SortLockerFiles,
    SelectLockerFile,
    OpenLockerFile,
    AuditionLockerFile,
    AuditionConnectedLockerTone,
    AuditionBackupCopy,
    AuditionDeviceCopy,
    CopyLockerFileTone,
    SaveLockerClipboard,
    SelectBackupSlot,
    OpenBackupCopy,
    ReadLibrary,
    CancelLibraryRead,
    SaveDeviceBackup,
    StageDeviceBundle,
    ExportDeviceList,
    SelectDeviceSlot,
    OpenDeviceCopy,
    CopyDeviceTone,
    StageClipboardTone,
    StageEditorTone,
    ReviewLockerChannel,
    DismissLockerChannelReview,
    StageSlotRename,
    QueueSync,
    ToggleSyncSlot,
    QueueSelectedSlot,
    RevertSelectedSlot,
    RevertStagedSlots,
    PrepareSyncSlot,
    CancelSync,
    CancelDiagnosticRead,
    SaveDroppedDeviceCopy,
    StageDroppedLockerTone,
    DropLockerTone,
    EndEditSession,
    FollowPlayingTone,
    ReadDiagnosticGlobals,
    ReadDiagnosticPacks,
    ReadDiagnosticTone,
    ReadStartupTone,
    ReadReconnectTone,
    RecoverEditSession,
    RefreshToneBank,
    RefreshLibrary,
    ReplaySessionDraft,
    RetryEditorLock,
    ResendWholeTone,
    SelectStoreBank,
    SelectStoreSlot,
    StoreOriginalSlot,
    VerifyOriginalStoreBackup,
    VerifyWholeToneBackup,
}

impl PodxtAction {
    pub fn file_history(action: crate::HistoryAction) -> Self {
        match action {
            crate::HistoryAction::Undo => Self::UndoFileEdit,
            crate::HistoryAction::Redo => Self::RedoFileEdit,
            crate::HistoryAction::RevertToOriginal => Self::RevertFileToOriginal,
        }
    }

    pub fn stage_history(action: crate::HistoryAction) -> Self {
        match action {
            crate::HistoryAction::Undo => Self::UndoStageEdit,
            crate::HistoryAction::Redo => Self::RedoStageEdit,
            crate::HistoryAction::RevertToOriginal => Self::RevertStageToOriginal,
        }
    }

    pub fn browser_history(action: crate::HistoryAction) -> Self {
        match action {
            crate::HistoryAction::Undo => Self::UndoLibraryBrowserEdit,
            crate::HistoryAction::Redo => Self::RedoLibraryBrowserEdit,
            crate::HistoryAction::RevertToOriginal => Self::RevertLibraryBrowserToOriginal,
        }
    }

    pub fn locker_history(action: crate::HistoryAction) -> Self {
        match action {
            crate::HistoryAction::Undo => Self::UndoLockerEdit,
            crate::HistoryAction::Redo => Self::RedoLockerEdit,
            crate::HistoryAction::RevertToOriginal => Self::RevertLockerToOriginal,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
struct PodxtControl {
    id: &'static str,
    cc: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    low_cc: Option<u8>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtStoreOutcome {
    Verified,
    Acknowledged,
    SlotStateUnknown,
}

/// Local observation of a complete save-notification frame, not a physical
/// store acknowledgement.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSaveNotificationPhase {
    Arrived,
    Completed,
    Discarded,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSaveGapCause {
    ForegroundYield,
    ListenerStopped,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSaveGapPhase {
    Started,
    Ended,
    AttachmentInvalidated,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum PodxtSaveBoundary {
    ObserverBookkeeping,
}

/// Coverage at selection; busy means sampling would have required a wait.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSaveCoverage {
    Active,
    Unavailable,
    Busy,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSyncReason {
    Requested,
    PendingEdits,
    CacheUnavailable,
    NameDifference,
    ControlDifference,
    VolatileDifference,
    OpaqueDifference,
    ConfirmationRequired,
    Confirmed,
    Cancelled,
    Expired,
    RetainedDraft,
    Verified,
    Sent,
    Failed,
    Superseded,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtSyncEvidence {
    None,
    EditorQueue,
    CachedSlot,
    RetainedRoute,
    AddressedSlot,
    VerifiedPlaying,
    CheckedRelease,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PodxtDraftOrigin {
    DeviceBuffer,
    EditorEdit,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct PodxtChannel(u8);

impl PodxtChannel {
    /// Zero-based protocol address.
    pub const fn new(address: u8) -> Option<Self> {
        if address < 128 {
            Some(Self(address))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CcClass {
    Named,
    Unknown,
    Volatile,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Difference {
    Cc {
        number: u8,
        playing: u8,
        saved: u8,
        class: CcClass,
    },
    OpaqueBits {
        offset: u8,
        changed_bits: u8,
    },
}

/// A single bounded control comparison. The caller may emit multiple facts
/// under one operation. Opaque data is represented by offsets and changed
/// bit positions only.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(transparent)]
pub struct ControlDifference(Difference);

impl ControlDifference {
    pub const fn cc(number: u8, playing: u8, saved: u8, class: CcClass) -> Option<Self> {
        if number < 128 && playing < 128 && saved < 128 && playing != saved {
            Some(Self(Difference::Cc {
                number,
                playing,
                saved,
                class,
            }))
        } else {
            None
        }
    }

    pub const fn opaque_bits(offset: u8, changed_bits: u8) -> Option<Self> {
        if offset >= 23 && offset <= 38 && changed_bits != 0 {
            Some(Self(Difference::OpaqueBits {
                offset,
                changed_bits,
            }))
        } else {
            None
        }
    }
}

#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WindowEvent {
    Hidden,
    Shown,
    Minimized,
    Restored,
    Focused,
    Unfocused,
    #[cfg(target_os = "linux")]
    MinimizeRequested,
    #[cfg(target_os = "linux")]
    RestoreRequested,
}

#[cfg(feature = "gui")]
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WindowSource {
    Viewport,
    #[cfg(target_os = "linux")]
    Hyprland,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VariaxStartupBankMatch {
    Missing,
    Duplicate,
    Unique,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VariaxReconnectCase {
    DifferentOrUnconfirmed,
    ProgramUnknown,
    Unchanged,
    GuitarChanged,
    AppChangedClean,
    AppChangedDirty,
    BothChanged,
}

const BULK_REQUEST_KINDS: &[&str] = &[
    "PodxtStoredTone",
    "VariaxMetadataFirst",
    "VariaxMetadataSecond",
    "VariaxBankName",
    "VariaxPresetSpan",
    "VariaxSlotRead",
];
const BULK_REPLY_KINDS: &[&str] = &[
    "Identity",
    "VariaxSysEx",
    "PodxtSysEx",
    "PodxtTone",
    "PodxtGlobal",
    "PodxtStoreAck",
    "PodxtStoredReadEnd",
    "OtherSysEx",
    "ProgramChange",
    "Controller",
    "OtherMidi",
    "Multiple",
];

#[derive(Clone, Copy)]
struct BulkCounts {
    counts: [u32; 12],
    kinds: &'static [&'static str],
}

impl BulkCounts {
    fn new(
        counts: std::collections::BTreeMap<&'static str, u64>,
        kinds: &'static [&'static str],
    ) -> Self {
        let mut result = Self {
            counts: [0; 12],
            kinds,
        };
        for (key, value) in counts {
            if let Some(index) = kinds.iter().position(|kind| *kind == key) {
                result.counts[index] = u32::try_from(value).unwrap_or(u32::MAX);
            }
        }
        result
    }
}

impl Serialize for BulkCounts {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.kinds.iter().zip(self.counts) {
            if value != 0 {
                map.serialize_entry(key, &value)?;
            }
        }
        map.end()
    }
}

/// Shareable measurements from the read-only Variax connection test.
#[cfg_attr(
    not(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", windows)
        )
    )),
    allow(dead_code)
)]
#[derive(Clone, Copy, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub(crate) enum VariaxConnectRow {
    Route {
        route: &'static str,
        timing: &'static str,
    },
    ReceivedByte {
        byte: u8,
        elapsed_us: u64,
        since_previous_us: Option<u64>,
    },
    Identity {
        answered: bool,
        product: Option<&'static str>,
        family: Option<u16>,
        member: Option<u16>,
        #[serde(serialize_with = "connect_firmware")]
        firmware: Option<[u8; 4]>,
    },
    QuietAfterReply {
        duration_us: u64,
        at_least: bool,
    },
    Result {
        outcome: crate::cli_output::Status,
        conclusion: &'static str,
    },
}

fn connect_firmware<S: serde::Serializer>(
    firmware: &Option<[u8; 4]>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    firmware
        .map(|version| {
            line6_devices::identity::Identity {
                manufacturer: line6_devices::identity::LINE6,
                family: 0,
                member: 0,
                version,
            }
            .version_text()
        })
        .serialize(serializer)
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "category", rename_all = "snake_case")]
enum Event {
    VariaxConnectTest {
        #[serde(flatten)]
        row: VariaxConnectRow,
    },
    WindowsDriverBinding {
        node: &'static str,
        service: &'static str,
    },
    WindowsDriverSetup {
        step: &'static str,
        outcome: &'static str,
    },
    PodxtEarlyIdentity {
        family: u16,
        member: u16,
        major: u8,
        minor: u8,
    },
    VariaxReconnect {
        case: VariaxReconnectCase,
    },
    VariaxStartupSelection {
        bank_match: VariaxStartupBankMatch,
        matches: Option<u8>,
    },
    #[cfg(feature = "gui")]
    Window {
        event: WindowEvent,
        source: WindowSource,
    },
    SessionStarted,
    SessionFinished,
    QueueOverflow {
        dropped: u64,
        dropped_by_severity: sink::DroppedBySeverity,
    },
    SizeLimit {
        dropped_records: u64,
        dropped_bytes: u64,
        next_part: u64,
    },
    Ui {
        control: Control,
        action: UiAction,
        #[serde(skip_serializing_if = "Option::is_none")]
        podxt_control: Option<PodxtControl>,
        #[serde(skip_serializing_if = "Option::is_none")]
        podxt_file_control: Option<PodxtFileControl>,
        #[serde(skip_serializing_if = "Option::is_none")]
        podxt_action: Option<PodxtAction>,
        disposition: Disposition,
    },
    DeviceCheckAux {
        action: DeviceCheckAuxAction,
        #[serde(flatten)]
        lifecycle: DeviceCheckAuxEvent,
        disposition: Disposition,
    },
    DeviceCheckStage {
        #[serde(with = "DeviceCheckStageName")]
        stage: Stage,
        #[serde(flatten)]
        lifecycle: DeviceCheckStageEvent,
    },
    PodxtStore {
        bank: &'static str,
        slot_index: u16,
        outcome: PodxtStoreOutcome,
    },
    PodxtSaveNotification {
        phase: PodxtSaveNotificationPhase,
        boundary: PodxtSaveBoundary,
        bank: &'static str,
        slot_index: u16,
    },
    PodxtSaveGap {
        phase: PodxtSaveGapPhase,
        cause: PodxtSaveGapCause,
    },
    PodxtSaveSelection {
        target: PodxtChannel,
        coverage: PodxtSaveCoverage,
        #[serde(skip_serializing_if = "Option::is_none")]
        observer_operation: Option<OperationId>,
    },
    PodxtRecallBaseline {
        target: PodxtChannel,
        history_reset: bool,
    },
    PodxtSync {
        source: Option<PodxtChannel>,
        target: PodxtChannel,
        reason: PodxtSyncReason,
        evidence: PodxtSyncEvidence,
        difference: Option<ControlDifference>,
        #[serde(skip_serializing_if = "Option::is_none")]
        draft_origin: Option<PodxtDraftOrigin>,
    },
    Connection {
        route: ConnectionRoute,
        stage: ConnectionStage,
        outcome: ConnectionOutcome,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<ConnectionReason>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cleanup_cause: Option<connection::CleanupCause>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recovers: Option<OperationId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        retry: Option<connection::Retry>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caused_by: Option<OperationId>,
    },
    ConnectionCard {
        card: u64,
        generation: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        upstream_card: Option<u64>,
        #[serde(flatten)]
        state: ConnectionCardState,
    },
    RouteUse {
        route: ConnectionRoute,
        resource: RouteResource,
        #[serde(flatten)]
        transition: RouteUse,
        #[serde(skip_serializing_if = "Option::is_none")]
        holder_operation: Option<OperationId>,
    },
    TimedCheck {
        route: ConnectionRoute,
        purpose: TimedCheckPurpose,
        #[serde(flatten)]
        outcome: TimedCheckOutcome,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    PresenceSummary {
        route: ConnectionRoute,
        checks: u64,
        elapsed_ms: u64,
        max_duration_ms: u64,
    },
    InventorySummary {
        scans: u64,
        elapsed_ms: u64,
        max_duration_ms: u64,
    },
    BulkReadStarted,
    BulkReadFinished {
        success: bool,
        elapsed_ms: u64,
        requests: BulkCounts,
        replies: BulkCounts,
        received_bytes: u64,
        slowest_ms: u64,
        slowest_request: Option<&'static str>,
        slowest_sequence: Option<u64>,
    },
    Transport {
        #[serde(serialize_with = "serialize_observation")]
        observation: line6_devices::session::Observation,
    },
    #[serde(rename = "transport")]
    TransportSummary {
        #[serde(serialize_with = "serialize_observation")]
        observation: line6_devices::session::Observation,
        repeated: u64,
        total_duration_ms: u64,
    },
    CheckedRelease {
        success: bool,
        duration_ms: u64,
    },
    OperationFinished {
        success: bool,
    },
    GuiStartupFailed,
}

#[derive(Clone, Copy, Serialize)]
struct Record {
    unix_ms: u64,
    severity: Severity,
    endpoint: Endpoint,
    operation: Option<OperationId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_operation: Option<OperationId>,
    #[serde(flatten)]
    event: Event,
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn unix_ms() -> u64 {
    millis(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default(),
    )
}

/// A producer operation identifier. Pair with the log's session ID across files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct OperationId(u64);

static NEXT_OPERATION: AtomicU64 = AtomicU64::new(1);

/// Carry this handle through queues, confirmations and worker results to keep
/// records correlated. Creating an operation never opens a log or a device.
#[derive(Clone)]
pub struct Operation {
    sink: Option<SessionLog>,
    id: OperationId,
    parent: Option<OperationId>,
    endpoint: Endpoint,
    public_error: Arc<AtomicBool>,
}

impl Operation {
    pub fn inventory_summary(&self, scans: u64, elapsed: Duration, max_duration: Duration) {
        self.record(
            Severity::Info,
            Event::InventorySummary {
                scans,
                elapsed_ms: millis(elapsed),
                max_duration_ms: millis(max_duration),
            },
        );
    }
    pub fn begin(endpoint: Endpoint) -> Self {
        Self::new(current().cloned(), endpoint, None)
    }

    pub fn with_log(log: &SessionLog, endpoint: Endpoint) -> Self {
        Self::new(Some(log.clone()), endpoint, None)
    }

    pub const fn id(&self) -> OperationId {
        self.id
    }

    pub fn child(&self, endpoint: Endpoint) -> Self {
        Self::new(self.sink.clone(), endpoint, Some(self.id))
    }

    fn new(sink: Option<SessionLog>, endpoint: Endpoint, parent: Option<OperationId>) -> Self {
        Self {
            sink,
            id: OperationId(NEXT_OPERATION.fetch_add(1, Ordering::Relaxed)),
            parent,
            endpoint,
            public_error: Arc::new(AtomicBool::new(false)),
        }
    }

    fn record(&self, severity: Severity, event: Event) {
        if let Some(sink) = &self.sink
            && sink.record(severity, self.endpoint, Some(self.id), self.parent, event)
            && severity >= Severity::Error
        {
            self.public_error.store(true, Ordering::Release);
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn window(&self, event: WindowEvent, source: WindowSource) {
        self.record(Severity::Info, Event::Window { event, source });
    }

    pub(crate) fn windows_driver_binding(&self, node: &'static str, service: &'static str) {
        self.record(
            Severity::Info,
            Event::WindowsDriverBinding { node, service },
        );
    }

    pub(crate) fn windows_driver_setup(&self, step: &'static str, outcome: &'static str) {
        self.record(Severity::Info, Event::WindowsDriverSetup { step, outcome });
    }

    pub fn save_replacement(&self, decision: SaveReplacement) {
        let disposition = match decision {
            SaveReplacement::Replaced => Disposition::Applied,
            SaveReplacement::Cancelled => Disposition::Cancelled,
            SaveReplacement::Refused => Disposition::Blocked,
        };
        self.ui(
            Control::SaveReplacement,
            UiAction::SaveReplacement { decision },
            disposition,
        );
    }

    pub fn ui(&self, control: Control, action: UiAction, disposition: Disposition) {
        self.record_ui(Severity::Trace, control, action, disposition);
    }

    fn record_ui(
        &self,
        severity: Severity,
        control: Control,
        action: UiAction,
        disposition: Disposition,
    ) {
        self.record(
            severity,
            Event::Ui {
                control,
                action,
                podxt_control: None,
                podxt_file_control: None,
                podxt_action: None,
                disposition,
            },
        );
    }

    pub(crate) fn workbench_hd_editor(
        &self,
        input: WidgetInput,
        intent: WorkbenchHdIntent,
        disposition: Disposition,
    ) {
        let severity = if disposition == Disposition::Failed {
            Severity::Warn
        } else {
            Severity::Trace
        };
        self.record_ui(
            severity,
            Control::WorkbenchHdEditor,
            UiAction::WorkbenchHdEditor { input, intent },
            disposition,
        );
    }

    pub fn device_check(&self, intent: DeviceCheckIntent, disposition: Disposition) {
        self.ui(
            Control::DeviceCheck,
            UiAction::DeviceCheck { intent },
            disposition,
        );
    }

    pub fn device_check_aux(
        &self,
        action: DeviceCheckAuxAction,
        lifecycle: DeviceCheckAuxEvent,
        disposition: Disposition,
    ) {
        let severity = match (lifecycle, disposition) {
            (_, Disposition::Failed) => Severity::Warn,
            (DeviceCheckAuxEvent::WorkerCompleted, Disposition::Applied) => Severity::Info,
            _ => Severity::Trace,
        };
        self.record(
            severity,
            Event::DeviceCheckAux {
                action,
                lifecycle,
                disposition,
            },
        );
    }

    pub fn device_check_stage_started(&self, stage: Stage) {
        self.record(
            Severity::Trace,
            Event::DeviceCheckStage {
                stage,
                lifecycle: DeviceCheckStageEvent::Started,
            },
        );
    }

    pub fn device_check_stage_completed(&self, stage: Stage, status: StageStatus) {
        self.record(
            match status {
                StageStatus::Passed => Severity::Info,
                StageStatus::Stopped | StageStatus::NotRun => Severity::Warn,
            },
            Event::DeviceCheckStage {
                stage,
                lifecycle: DeviceCheckStageEvent::Completed { status },
            },
        );
    }

    pub fn variax_editor(&self, action: EditorAction, disposition: Disposition) {
        if let EditorAction::ParameterNumber { new, .. } = action
            && !new.is_finite()
        {
            return;
        }
        self.ui(
            Control::VariaxEditor,
            UiAction::VariaxEditor { action },
            disposition,
        );
    }

    pub fn variax_startup_selection(
        &self,
        selection: line6_devices::family::variax::editor_library::StartupSelection,
    ) {
        use line6_devices::family::variax::editor_library::StartupSelection;
        let (bank_match, matches) = match selection {
            StartupSelection::Unknown => (VariaxStartupBankMatch::Missing, None),
            StartupSelection::DuplicateBank => (VariaxStartupBankMatch::Duplicate, None),
            StartupSelection::Bank { matches, .. } => {
                (VariaxStartupBankMatch::Unique, Some(matches))
            }
        };
        self.record(
            Severity::Info,
            Event::VariaxStartupSelection {
                bank_match,
                matches,
            },
        );
    }

    pub(crate) fn variax_connect_test(&self, row: VariaxConnectRow) {
        self.record(Severity::Info, Event::VariaxConnectTest { row });
    }

    pub fn variax_reconnect(&self, case: VariaxReconnectCase) {
        self.record(Severity::Info, Event::VariaxReconnect { case });
    }

    pub fn podxt_action(&self, action: PodxtAction, disposition: Disposition) {
        self.record_podxt_command(action, UiAction::Button, disposition);
    }

    pub fn podxt_command(
        &self,
        action: PodxtAction,
        input: PodxtCommandInput,
        disposition: Disposition,
    ) {
        self.record_podxt_command(action, UiAction::PodxtCommand { input }, disposition);
    }

    pub fn podxt_selection(
        &self,
        selection: PodxtSelection,
        input: PodxtCommandInput,
        disposition: Disposition,
    ) {
        self.record_podxt_command(
            selection.action(),
            UiAction::PodxtSelection { input, selection },
            disposition,
        );
    }

    pub fn podxt_drop(
        &self,
        direction: PodxtDropDirection,
        input: PodxtCommandInput,
        disposition: Disposition,
    ) {
        self.record_podxt_command(
            direction.action(),
            UiAction::PodxtDrop { input, direction },
            disposition,
        );
    }

    fn record_podxt_command(&self, id: PodxtAction, action: UiAction, disposition: Disposition) {
        self.record(
            Severity::Trace,
            Event::Ui {
                control: Control::PodxtCommand,
                action,
                podxt_control: None,
                podxt_file_control: None,
                podxt_action: Some(id),
                disposition,
            },
        );
    }

    pub fn podxt_control(&self, control: LiveControl, action: UiAction, disposition: Disposition) {
        self.record(
            Severity::Trace,
            Event::Ui {
                control: Control::PodxtControl,
                action,
                podxt_control: Some(PodxtControl {
                    id: control.name(),
                    cc: control.cc(),
                    low_cc: control.low_cc(),
                }),
                podxt_file_control: None,
                podxt_action: None,
                disposition,
            },
        );
    }

    pub fn podxt_file_control(
        &self,
        id: PodxtFileControl,
        gesture: PodxtGesture,
        old: Option<PodxtEditValue>,
        new: PodxtEditValue,
        disposition: Disposition,
    ) {
        self.podxt_extended_control(id, PodxtEditScope::File, gesture, old, new, disposition);
    }

    pub fn podxt_extended_control(
        &self,
        id: PodxtFileControl,
        scope: PodxtEditScope,
        gesture: PodxtGesture,
        old: Option<PodxtEditValue>,
        new: PodxtEditValue,
        disposition: Disposition,
    ) {
        self.record(
            Severity::Trace,
            Event::Ui {
                control: Control::PodxtFileControl,
                action: UiAction::PodxtEdit {
                    scope,
                    gesture,
                    old,
                    new,
                },
                podxt_control: None,
                podxt_file_control: Some(id),
                podxt_action: None,
                disposition,
            },
        );
    }

    pub fn podxt_store(
        &self,
        slot: line6_devices::family::podxt::Location,
        outcome: PodxtStoreOutcome,
    ) {
        self.record(
            match outcome {
                PodxtStoreOutcome::Verified | PodxtStoreOutcome::Acknowledged => Severity::Info,
                PodxtStoreOutcome::SlotStateUnknown => Severity::Warn,
            },
            Event::PodxtStore {
                bank: slot.kind().slug(),
                slot_index: slot.index(),
                outcome,
            },
        );
    }

    /// Record the identity reported during a possible cold start.
    pub fn podxt_early_identity(&self, family: u16, member: u16, major: u8, minor: u8) {
        self.record(
            Severity::Info,
            Event::PodxtEarlyIdentity {
                family,
                member,
                major,
                minor,
            },
        );
    }

    /// Record receipt or processing of one complete, decoded save notice.
    pub fn podxt_save_notification(
        &self,
        slot: line6_devices::family::podxt::Location,
        phase: PodxtSaveNotificationPhase,
    ) {
        self.record(
            Severity::Trace,
            Event::PodxtSaveNotification {
                phase,
                boundary: PodxtSaveBoundary::ObserverBookkeeping,
                bank: slot.kind().slug(),
                slot_index: slot.index(),
            },
        );
    }

    pub fn podxt_save_gap(&self, phase: PodxtSaveGapPhase, cause: PodxtSaveGapCause) {
        self.record(Severity::Trace, Event::PodxtSaveGap { phase, cause });
    }

    /// Link a selection operation to the same attachment's save observer.
    pub fn podxt_save_selection(
        &self,
        target: PodxtChannel,
        observer: &Operation,
        coverage: PodxtSaveCoverage,
    ) {
        self.record(
            Severity::Trace,
            Event::PodxtSaveSelection {
                target,
                coverage,
                observer_operation: self.related_operation(observer),
            },
        );
    }

    /// Report which selection established the current/original snapshot and
    /// whether the separate Undo history was reset from a fetched tone.
    pub fn podxt_recall_baseline(&self, target: PodxtChannel, history_reset: bool) {
        self.record(
            Severity::Trace,
            Event::PodxtRecallBaseline {
                target,
                history_reset,
            },
        );
    }

    pub fn podxt_sync(
        &self,
        source: Option<PodxtChannel>,
        target: PodxtChannel,
        reason: PodxtSyncReason,
        evidence: PodxtSyncEvidence,
        difference: Option<ControlDifference>,
    ) {
        let severity = match reason {
            PodxtSyncReason::Requested => Severity::Trace,
            PodxtSyncReason::Verified | PodxtSyncReason::Sent | PodxtSyncReason::RetainedDraft => {
                Severity::Info
            }
            PodxtSyncReason::Failed => Severity::Error,
            _ => Severity::Debug,
        };
        self.record(
            severity,
            Event::PodxtSync {
                source,
                target,
                reason,
                evidence,
                difference,
                draft_origin: None,
            },
        );
    }

    /// Record a retained draft after the first checked release and before
    /// continuing recall. Keep the same operation handle through continuation.
    pub fn podxt_retained_draft(
        &self,
        source: PodxtChannel,
        target: PodxtChannel,
        origin: PodxtDraftOrigin,
    ) {
        self.record(
            Severity::Info,
            Event::PodxtSync {
                source: Some(source),
                target,
                reason: PodxtSyncReason::RetainedDraft,
                evidence: PodxtSyncEvidence::CheckedRelease,
                difference: None,
                draft_origin: Some(origin),
            },
        );
    }

    pub fn finished(&self, success: bool) {
        self.record(
            if success {
                Severity::Info
            } else {
                Severity::Error
            },
            Event::OperationFinished { success },
        );
    }

    pub fn transport(&self, observation: line6_devices::session::Observation) {
        if !transport::collect_bulk(self, observation) {
            self.transport_event(observation, Event::Transport { observation });
        }
    }

    pub(crate) fn transport_summary(
        &self,
        observation: line6_devices::session::Observation,
        repeated: u64,
        total_duration_ms: u64,
    ) {
        self.transport_event(
            observation,
            Event::TransportSummary {
                observation,
                repeated,
                total_duration_ms,
            },
        );
    }

    fn transport_event(&self, observation: line6_devices::session::Observation, event: Event) {
        use line6_devices::family::podxt::diagnostic::Observation as PodxtFact;
        use line6_devices::family::variax::diagnostic::Operation as VariaxOperation;
        use line6_devices::session::{Outcome, ReplyKind, RequestKind, Stage};
        if transport::routine_podxt_addressed_poll(&observation)
            && matches!(event, Event::Transport { .. })
        {
            return;
        }
        let severity = match observation.outcome {
            Outcome::Quarantined => Severity::Error,
            // A primitive can fail and still be retried, yielded or recovered
            // by its owning operation. Only an owner can report terminal failure.
            Outcome::Failed
            | Outcome::Timeout
            | Outcome::Incomplete
            | Outcome::OrphanQuiet
            | Outcome::Rejected => Severity::Warn,
            Outcome::Sent
                if observation.stage == Stage::Send
                    && matches!(
                        (self.endpoint, observation.request_kind),
                        (
                            Endpoint::Variax | Endpoint::Podxt,
                            Some(RequestKind::Identity)
                        ) | (
                            Endpoint::Podxt,
                            Some(RequestKind::PodxtStoreTone | RequestKind::PodxtStoreCommit)
                        )
                    ) =>
            {
                Severity::Info
            }
            Outcome::Reply
                if self.endpoint == Endpoint::Podxt
                    && observation.stage == Stage::WaitForReply
                    && observation.reply_kind == Some(ReplyKind::PodxtStoreAck) =>
            {
                Severity::Info
            }
            Outcome::Started
                if matches!(
                    observation.stage,
                    Stage::Retry
                        | Stage::Podxt(
                            PodxtFact::Retry { .. }
                                | PodxtFact::Bank { .. }
                                | PodxtFact::Refresh { .. }
                        )
                        | Stage::Variax(
                            line6_devices::family::variax::diagnostic::Observation {
                                retry: true,
                                ..
                            } | line6_devices::family::variax::diagnostic::Observation {
                                operation: VariaxOperation::CaptureLibrary,
                                ..
                            }
                        )
                ) =>
            {
                Severity::Info
            }
            Outcome::Succeeded | Outcome::Blocked
                if matches!(
                    observation.stage,
                    Stage::Open
                        | Stage::Release
                        | Stage::Podxt(PodxtFact::Verify { .. })
                        | Stage::Variax(line6_devices::family::variax::diagnostic::Observation {
                            operation: VariaxOperation::Preflight
                                | VariaxOperation::LibrarySweep
                                | VariaxOperation::PresetReturn
                                | VariaxOperation::FollowSetup
                                | VariaxOperation::CaptureLibrary
                                | VariaxOperation::CaptureOpen
                                | VariaxOperation::CaptureContinuity
                                | VariaxOperation::CaptureStartPosition
                                | VariaxOperation::CaptureReturnPosition
                                | VariaxOperation::CaptureRelease
                                | VariaxOperation::CaptureLateCancellation,
                            ..
                        })
                ) =>
            {
                Severity::Info
            }
            _ => Severity::Trace,
        };
        self.record(severity, event);
    }

    /// Call with the result of the existing checked release.
    pub fn checked_release(&self, success: bool, duration: Duration) {
        self.record(
            if success {
                Severity::Info
            } else {
                Severity::Error
            },
            Event::CheckedRelease {
                success,
                duration_ms: millis(duration),
            },
        );
    }
}

impl line6_devices::session::Log for Operation {
    fn line(&mut self, _: String) {}

    fn observing(&self) -> bool {
        self.sink.as_ref().is_some_and(SessionLog::accepting)
    }

    fn observe(&mut self, observation: line6_devices::session::Observation) {
        self.transport(observation);
    }
}
