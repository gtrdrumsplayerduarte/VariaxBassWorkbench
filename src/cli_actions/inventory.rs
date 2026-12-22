//! Action names come from the same typed vocabulary the GUI passes to the
//! session log. Each match is exhaustive, including parameterized variants.
//! Fields identify the target or value within the mapped action.

use crate::{
    device_probe::Stage as DeviceCheckStage,
    rig_check::diagnostics::{
        Choice as RigCheckChoice, Control as RigCheckControl, Prompt as RigCheckPrompt,
    },
    session_log::{
        Command as VariaxCommand, Control, Decision as VariaxDecision, DeviceCheckAuxAction,
        DeviceCheckIntent, Dialog as VariaxDialog, EditorAction, Hd500xChoices, Hd500xDefaultGroup,
        Hd500xEdit, Hd500xField, Hd500xFileCommand, Hd500xIntent, Hd500xParameter,
        HelpLink as VariaxHelpLink, Inspector as VariaxInspector,
        NumericGesture as VariaxNumericGesture, PodxtAction, PodxtDropDirection, PodxtEditScope,
        PodxtFileControl, PodxtSelection, PodxtStageBlock, RecordingAction, RecordingFormat,
        SharedWidget, ShellAction, TextField as VariaxTextField, Transfer as VariaxTransfer,
        TransferBuffer as VariaxTransferBuffer, UiAction, WorkbenchHdIntent,
    },
};

use super::{Coverage, Split, WorkbenchCommand as W, workbench};

macro_rules! gui_inventory {
    ($($ty:ident { $($coverage:expr => [$($variant:ident,)+];)+ })+) => {
        $(
            const _: fn($ty) -> Coverage = |action| match action {
                $($($ty::$variant { .. } => $coverage,)+)+
            };
        )+
        pub(super) const GROUPS: &[&[(&str, Coverage)]] = &[
            DESKTOP_METADATA,
            $(&[
                $($( (concat!(stringify!($ty), "::", stringify!($variant)), $coverage), )+)+
            ],)+
        ];
    };
}

// Desktop metadata and family-specific coverage for shared actions.
const DESKTOP_METADATA: &[(&str, Coverage)] = &[
    (
        "PodxtAction::UndoStageEdit · while a direct edit is in flight",
        workbench(W::DevicePodxtSession),
    ),
    (
        "PodxtAction::CancelLiveUndo · while a direct edit is in flight",
        workbench(W::DevicePodxtSession),
    ),
    (
        "Workbench HD Save As · edited drafts",
        workbench(W::WorkbenchHdEdit),
    ),
    (
        "PODxt Live channel recall · linked Variax model",
        workbench(W::DeviceRecallLinked),
    ),
    (
        "PodxtAction::ReplaySessionDraft · physical channel selection",
        workbench(W::DeviceFollow),
    ),
    ("Atomic file copy", workbench(W::FileCopy)),
    (
        "ShellAction::OpenFile · Workbench HD preview",
        workbench(W::PresetInspect),
    ),
    ("Desktop launcher help", workbench(W::Help)),
    ("PODxt General preferences", workbench(W::PodxtPreferences)),
    (
        "PodxtAction::ReviewCurrentStore · PODxt Live diagnostics",
        workbench(W::DeviceReviewCurrentStore),
    ),
    (
        "PodxtAction::ApplyName and ApplyMetadata · text changes",
        workbench(W::PodxtEdit),
    ),
    (
        "Desktop launcher compiled log default",
        workbench(W::LogDefaultLevel),
    ),
    ("Desktop launcher version and build", workbench(W::Version)),
    ("Desktop screenshot output", workbench(W::Gui)),
    (
        "ShellAction::OpenConnectedEditors · completed captures via open-downloaded-group",
        workbench(W::Session),
    ),
    (
        "Saved Device Check report copy",
        workbench(W::CheckReportCopy),
    ),
    (
        "Device Check · Variax current settings metadata",
        workbench(W::DeviceReadCurrent),
    ),
    (
        "Device Check · PODxt Live current tone",
        workbench(W::DeviceReadCurrent),
    ),
];

const PODXT_SESSION_PENDING: Coverage = Split::PodxtSession.pending();

const SHELL_LOG_WRAPPER: Coverage = Coverage::Exempt {
    issue: 366,
    reason: "Log wrapper for shell actions with their own coverage rows.",
};

gui_inventory! {
    WorkbenchHdIntent {
      workbench(W::WorkbenchHdEdit) => [SelectPreset, SelectAll, CopyPresets, PastePresets, SetParameter, Undo, Redo, RevertToOriginal,];
      workbench(W::Wb2DialogView) => [ViewPickups, ViewStrings, OpenStringLevels, OpenAltTunings, CloseHdDialog,];
      workbench(W::Wb2SendEdit) => [SendHdEdit,];
      workbench(W::Wb2Store) => [StoreHdSlot,];
      workbench(W::Wb2UploadAll) => [UploadHdAll, CancelHdUpload,];
      workbench(W::Wb2DownloadAll) => [DownloadHdLibrary, CancelHdDownload,];
      workbench(W::Wb2LevelSimulation) => [HdStringLevel, StoreHdStringLevels, CancelHdStringLevels,];
      workbench(W::Wb2PitchSimulation) => [StartHdPitchSimulation, HdPitchOctave, HdPitchCents, HdPitchMix, HdPitchCentsLock, HdPitchMixLock, HdPitchPreset,];
      workbench(W::Wb2TuningSimulation) => [SelectHdGuitarTuning, SelectHdUserTuning, CopyHdTuningToUser, BeginHdUserTuningRename, CancelHdUserTuningRename, RenameHdUserTuning, DeleteHdUserTunings, CloseHdTuningSimulation,];
    }
    Control {
      workbench(W::WorkbenchHdEdit) => [WorkbenchHdEditor,];
      workbench(W::HdInspect) => [HdOpenFile, Hd500xEditor,];
      workbench(W::HdEdit) => [HdEffectEnabled,];
      workbench(W::HdControls) => [HdEffectSlot,];
      workbench(W::VariaxEdit) => [SharedWidget,];
      workbench(W::Session) => [VariaxEditor, PodxtCommand, SaveReplacement,];
      workbench(W::PodxtEdit) => [
        PodxtFileControl,
      ];
      workbench(W::DeviceSelectPodxt) => [
        PodxtChannel,
      ];
      workbench(W::DevicePodxtEdit) => [
        PodxtControl,
      ];
      SHELL_LOG_WRAPPER => [
        ShellCommand,
      ];
      workbench(W::RecordingSession) => [Recording,];
      workbench(W::DeviceCheck) => [
        DeviceCheck,
      ];
    }
    UiAction {
      workbench(W::Session) => [SaveReplacement,];
      workbench(W::WorkbenchHdEdit) => [WorkbenchHdEditor,];
      Coverage::Exempt {
        issue: 366,
        reason: "Generic desktop button activation log wrapper.",
      } => [
        Button,
      ];
      SHELL_LOG_WRAPPER => [
        ShellCommand,
      ];
      workbench(W::RecordingSession) => [Recording,];
      workbench(W::Session) => [
        ShellCloseTab,
      ];
      workbench(W::HdInspect) => [Hd500xEditor,];
      workbench(W::VariaxEdit) => [SharedWidget,];
      workbench(W::Session) => [VariaxEditor, PodxtCommand, PodxtSelection, PodxtDrop,];
      workbench(W::DevicePodxtEdit) => [Switch, Dial, Choice,];
      workbench(W::DeviceCheck) => [
        DeviceCheck,
      ];
      workbench(W::DevicePodxtEdit) => [
        PodxtEdit,
      ];
    }
    ShellAction {
      workbench(W::Wb2DeviceInfo) => [OpenWb2DeviceInfo, CloseWb2DeviceInfo,];
      workbench(W::DeviceList) => [RescanWb2DeviceInfo,];
      workbench(W::Wb2Quit) => [SaveWb2QuitFiles, DeclineWb2QuitFiles,];
      workbench(W::Wb2Factory) => [LoadWb2Factory,];
      workbench(W::Wb2OpenPreset) => [OpenWb2Preset,];
      workbench(W::Wb2OpenBank) => [OpenWb2Bank,];
      workbench(W::Wb2OpenBundle) => [OpenWb2Bundle,];
      workbench(W::Wb2SavePresetAs) => [SaveWb2PresetAs,];
      workbench(W::Wb2SaveBankAs) => [SaveWb2BankAs,];
      workbench(W::Wb2SaveBundleAs) => [SaveWb2BundleAs,];
      workbench(W::Session) => [
        OpenInEditor,
        OpenFile,
        Save,
        SaveAs,
        SaveCopy,
        Undo,
        Redo,
        RevertToOriginal,
        NewOfflineTab,
        OpenOfflineEditor,
        Quit,
        SelectTab,
        CloseTab,
        CancelClose,
        CloseAffectedTab,
        DiscardClose,
        SaveClose,
      ];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop view navigation. CLI commands select the workflow directly.",
      } => [
        Home,
        EditOffline,
      ];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop menu expansion. CLI help lists the commands directly.",
      } => [
        OfflineMenu,
        ToolsMenu,
      ];
      workbench(W::RecordingSession) => [OpenRecording,];
      workbench(W::DiagnosticsStatus) => [
        Diagnostics,
      ];
      workbench(W::LogFolder) => [
        OpenLogFolder,
      ];
      workbench(W::ExportSessionLog) => [
        ExportSessionLog,
      ];
      workbench(W::DeviceList) => [
        DetectDevices,
      ];
      workbench(W::DeviceStatus) => [
        ConfirmDetection,
        RetryPodxtIdentity,
      ];
      workbench(W::DeviceCheck) => [OpenDeviceCheck,];
      workbench(W::DeviceList) => [ToggleUsbDetails,];
      workbench(W::DeviceDownload) => [
        RetryGuitar,
        ConfirmGuitarRecovery,
        CancelEditorRead,
        AllowDownload,
        SkipDownload,
        RetryDownload,
        ShowSyncProgress,
      ];
      workbench(W::Session) => [
        OpenConnectedEditor,
      ];
      Split::DeviceReads.pending() => [
        OpenConnectedEditors,
        HideSyncProgress,
        CloseSyncProgress,
      ];
      workbench(W::EditorHelp) => [
        Help,
        EditorHelpMenu,
        EditorHelpTopic,
      ];
      workbench(W::Version) => [EditorAbout,];
      workbench(W::VariaxPreferences) => [
        EditorPreferences,
        SaveEditorPreferences,
        CancelEditorPreferences,
        ChooseLibraryHome,
        ClearOptionalDialogs,
      ];
      workbench(W::Session) => [EditorEditMenu, EditorWindowMenu, ShowEditorWindow, ShowLibrarian, HideLibrarian,];
    }
    DeviceCheckIntent {
      workbench(W::DeviceCheck) => [
        Consent,
        Close,
        Restart,
        CopyReport,
        SaveReport,
      ];
    }
    DeviceCheckAuxAction {
      workbench(W::Wb2Backup) => [WorkbenchHdBackup,];
      workbench(W::DeviceBackup) => [
        VariaxBackup,
        PodxtBackup,
        VariaxFullBackup,
      ];
      workbench(W::DeviceTryCurrentTone) => [
        TryCurrentTone,
      ];
      workbench(W::DeviceRecall) => [
        PlaySavedTone,
      ];
    }
    DeviceCheckStage {
      workbench(W::DeviceCheck) => [
        UsbRecognition,
        Identification,
        SettingsRead,
        ChangeCheck,
      ];
    }
    PodxtAction {
      workbench(W::DeviceDownload) => [SaveNamedBeforeInitialRefresh, SaveCopyBeforeInitialRefresh, DiscardBeforeInitialRefresh, CancelInitialRefresh,];
      workbench(W::PodxtInspect) => [ToggleFileTones, ToggleToneMetadata,];
      workbench(W::PodxtControls) => [ToggleAirSettings, ToggleMoreToneSettings, OpenStageChoices,];
      workbench(W::PodxtChannelActions) => [OpenChannelMenu,];
      workbench(W::PodxtLiveDiagnostics) => [ToggleLiveDiagnostics, ToggleToneControlValues,];
      workbench(W::PodxtGlobalSettings) => [ToggleGlobalSettings,];
      workbench(W::PodxtRecallComparison) => [ToggleRecallComparison,];
      workbench(W::PodxtStorePreview) => [ToggleStoreConfirmation,];
      workbench(W::PodxtBackupList) => [ToggleLockerBank,];
      workbench(W::PodxtStoreDestinations) => [OpenStoreBankChoices, OpenStoreSlotChoices,];
      workbench(W::Session) => [StartLockerFileDrag, StartLockerDeviceDrag,];
      workbench(W::Session) => [
        EditPlayingCopy,
        BackToPlayingTone,
        ViewChannelCopy,
        OpenChannelCopy,
        ExportDeviceList,
        SaveDroppedDeviceCopy,
        DropLockerTone,
        StageDroppedLockerTone,
        StoreSyncSlot,
        SelectDeviceSlot,
        OpenDeviceCopy,
        CopyDeviceTone,
        StageClipboardTone,
        StageEditorTone,
        StageSlotRename,
        QueueSync,
        ToggleSyncSlot,
        QueueSelectedSlot,
        PrepareSyncSlot,
        CancelSync,
        SelectStoreBank,
        FileActions,
        RevertFileEdits,
        ConfirmFileRevert,
        CancelFileRevert,
        ConfirmTranslationWarning,
        ToggleTranslationWarning,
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
        UndoLibraryBrowserEdit,
        RedoLibraryBrowserEdit,
        RevertLibraryBrowserToOriginal,
        SaveCopyAndOpen,
        DiscardAndOpen,
        CancelOpen,
        KeepEditingOnClose,
        SaveToneAndClose,
        DiscardToneOnClose,
        SaveBankAndClose,
        DiscardBankOnClose,
        ManageEntry,
        OpenToneLocker,
        CloseToneLocker,
      ];
      workbench(W::Session) => [DetachLibraryBrowser, AuditionConnectedLockerTone,];
      PODXT_SESSION_PENDING => [
        DiscardTextDraft,
      ];
      workbench(W::PodxtInspect) => [
        OpenFileEditor,
        OpenToneFile,
        SelectFileBank,
        SelectFileTone,
        OpenLockerFile,
        AuditionLockerFile,
        AuditionBackupCopy,
        AuditionDeviceCopy,
        SelectLockerFile,
      ];
      workbench(W::PodxtControls) => [
        SelectStageBlock,
        ToggleAmpDi,
      ];
      workbench(W::PodxtNewTone) => [
        NewTone,
      ];
      workbench(W::PodxtNewBank) => [
        NewBundle,
      ];
      // The distinct starter collection retains its established CLI command.
      workbench(W::PodxtNewCollection) => [
        NewCollection,
      ];
      workbench(W::PodxtEdit) => [
        ApplyName,
        ApplyMetadata,
        ResetEq,
      ];
      workbench(W::PodxtConvertToLive) => [ConvertToneToLive,];
      workbench(W::Session) => [SaveCopy,];
      workbench(W::PodxtCopy) => [
        CopyLockerFileTone,
        SaveLockerClipboard,
      ];
      workbench(W::PodxtExport) => [
        ExportFileToneList,
      ];
      workbench(W::PodxtDuplicate) => [
        DuplicateEntry,
      ];
      workbench(W::PodxtRemove) => [
        RemoveEntry,
      ];
      workbench(W::PodxtMove) => [
        MoveEntryUp,
        MoveEntryDown,
      ];
      // `podxt library new` corresponds to the empty collection action.
      workbench(W::PodxtLibrary) => [
        AddEmptyBank,
        DeleteEmptyBank,
        OpenLibraryBrowser,
        NewLibraryCollection,
        SelectLibraryItem,
        PreviewLibraryTone,
        PasteLibraryTone,
        AddLibraryFolder,
        RenameLibraryItem,
        DeleteLibraryItems,
        MoveLibraryItem,
        UnlockLibrary,
        SaveLibrary,
        SaveLibraryCopy,
        CloseLibraryBrowser,
        CancelLibraryClose,
      ];
      workbench(W::PodxtExtract) => [CopyLibraryTone,];
      workbench(W::PodxtSaveSelected) => [SaveSelectedLockerTones,];
      workbench(W::Session) => [
        SelectDeviceLockerBank,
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
        SaveDeviceSelected,
        GetDeviceSelectionToBrowser,
        SendDeviceSelectionFromBrowser,
        SendDeviceSelectionFromFile,
        SaveCurrentLockerBundle,
        DiscardLibraryOnTabClose,
      ];
      workbench(W::PodxtFiles) => [
        GoToLockerHome,
        GoToLockerParent,
        EnterLockerFolder,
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
      ];
      workbench(W::PodxtBackupList) => [
        ImportLibraryBackup,
        SelectBackupSlot,
      ];
      workbench(W::PodxtBackupExtract) => [
        OpenBackupCopy,
      ];
      workbench(W::DevicePodxtSession) => [
        EditBufferMenu,
        GetEditBuffer,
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
        DiscardLockerChangesOnClose,
        DiscardDraftsOnClose,
        DiscardStagedEditsOnClose,
        ApplyStagedEdits,
        ToggleStagedTools,
        UndoLiveEdits,
        UndoStageEdit,
        RedoStageEdit,
        RevertStageToOriginal,
        UndoLockerEdit,
        RedoLockerEdit,
        RevertLockerToOriginal,
        CancelLiveUndo,
        DiscardStagedEdits,
        StageDeviceBundle,
        RevertSelectedSlot,
        RevertStagedSlots,
        TapTempo,
        DirectEdit,
        EditLinkedVariax,
        SelectLinkedVariaxPanel,
        ResetLiveEq,
        EnterEdit,
        EnterLive,
        EndEditSession,
        RecoverEditSession,
        ReplaySessionDraft,
        ResendWholeTone,
      ];
      workbench(W::Session) => [
        ApplyPendingAmpOnClose,
        DiscardPendingAmpOnClose,
        ApplyPendingEqResetOnClose,
        DiscardPendingEqResetOnClose,
      ];
      workbench(W::DevicePodxtStage) => [
        ViewStagedTone,
      ];
      workbench(W::PodxtPacks) => [
        OpenModelPacks,
      ];
      workbench(W::DeviceTuner) => [
        OpenTuner,
        StopTuner,
        DismissTuner,
      ];
      workbench(W::DeviceFollow) => [
        FollowPlayingTone,
      ];
      workbench(W::DeviceDownload) => [
        ReadPlayingTone,
        ReadLibrary,
        CancelLibraryRead,
        SaveDeviceBackup,
        ReadStartupTone,
        ReadReconnectTone,
        RefreshToneBank,
        RefreshLibrary,
        RetryEditorLock,
      ];
      workbench(W::DevicePodxtDiagnostic) => [
        CancelDiagnosticRead,
        ReadDiagnosticGlobals,
        ReadDiagnosticPacks,
        ReadDiagnosticTone,
      ];
      workbench(W::DeviceRecall) => [
        CancelChannelSwitch,
        ConfirmChannelSwitch,
      ];
      workbench(W::DeviceReviewLockerChannel) => [
        ReviewLockerChannel,
        DismissLockerChannelReview,
      ];
      workbench(W::DeviceStore) => [
        SelectStoreSlot,
        VerifyOriginalStoreBackup,
        PrepareOriginalStore,
        StoreOriginalSlot,
        CancelStore,
      ];
      workbench(W::DeviceReviewCurrentStore) => [
        ReviewCurrentStore,
        CloseCurrentStore,
      ];
      workbench(W::DeviceVerifyCurrentStoreBackup) => [
        VerifyCurrentStoreBackup,
      ];
      workbench(W::DeviceStoreCurrent) => [
        StoreCurrentTone,
        PrepareCurrentStore,
      ];
      workbench(W::DeviceVerifyWholeToneBackup) => [
        VerifyWholeToneBackup,
      ];
    }
    PodxtFileControl {
      workbench(W::DevicePodxtSession) => [
        LoadAmpDefaults,
      ];
      workbench(W::PodxtEdit) => [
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
        MetalShop,
        CollectorClassics,
        FxJunkie,
        BassExpansion,
      ];
    }
    PodxtEditScope {
      workbench(W::DevicePodxtSession) => [
        Direct,
      ];
      workbench(W::PodxtEdit) => [
        File,
      ];
      workbench(W::DevicePodxtStage) => [
        Staged,
      ];
    }
    PodxtSelection {
      workbench(W::PodxtInspect) => [
        FileBank,
        FileTone,
        LockerFile,
      ];
      workbench(W::PodxtBackupList) => [
        BackupSlot,
      ];
      workbench(W::PodxtControls) => [
        StageBlock,
      ];
      workbench(W::DeviceStore) => [
        StoreSlot,
      ];
      workbench(W::Session) => [
        StoreBank,
        DeviceSlot,
      ];
    }
    PodxtDropDirection {
      workbench(W::Session) => [
        DeviceToFiles,
        FileToFiles,
        FileOutside,
        DeviceOutside,
        FileToDevice,
        DeviceToDevice,
      ];
    }
    PodxtStageBlock {
      workbench(W::PodxtControls) => [
        Gate,
        Wah,
        Stomp,
        Amp,
        Comp,
        Eq,
        Vol,
        Mod,
        Delay,
        Reverb,
      ];
    }
    Hd500xIntent {
      workbench(W::HdInspect) => [File,];
      workbench(W::HdExtract) => [ExtractPreset,];
      workbench(W::HdEdit) => [Edit,];
      workbench(W::Session) => [KeepEditing, DiscardUnsaved,];
    }
    Hd500xFileCommand {
      workbench(W::HdInspect) => [Open,];
      workbench(W::HdSaveCopy) => [SaveCopy,];
      workbench(W::Session) => [SaveAndClose,];
    }
    Hd500xEdit {
      workbench(W::HdControls) => [Select,];
      workbench(W::HdEdit) => [Adjust,];
      workbench(W::HdChoice) => [Stage, Apply, Discard,];
      workbench(W::Session) => [ToggleMenu, KeepEditing,];
    }
    Hd500xField {
      workbench(W::HdInspect) => [LibraryEntry,];
      workbench(W::HdControls) => [EffectSlot, Type1Selector, MappedSelector, NumericSelector,];
      workbench(W::HdExtract) => [SetlistIndex, PresetIndex,];
      workbench(W::HdEdit) => [EffectEnabled, DefaultModel, Parameter,];
      workbench(W::HdChoice) => [Choice,];
      workbench(W::Session) => [ReverbDefaultsPanel,];
    }
    Hd500xDefaultGroup {
      workbench(W::HdEdit) => [Fixed, Distortion, Dynamics, Reverb,];
    }
    Hd500xParameter {
      workbench(W::HdEdit) => [Type1, Mapped, Numeric,];
    }
    Hd500xChoices {
      workbench(W::HdChoice) => [Type8, Type9, Type10, Type11, Type12, Type13, Type19,];
    }
    EditorAction {
      workbench(W::Session) => [
        OfflineEdit,
        OfflineInspect,
        LibraryTransfer,
        Transfer,
        Command,
        PickerAdmission,
        PickerResult,
        CommandResult,
        Decision,
        SlotCommand,
        TextEdited,
      ];
      workbench(W::VariaxInspect) => [
        Selection,
      ];
      workbench(W::VariaxEdit) => [
        AutoSelectControls,
        PickupPosition,
        TuningShifts,
        ResetDetune,
        TuningShift,
        Model,
        ModelEnabled,
        ParameterSwitch,
        ParameterInteger,
        ParameterNumber,
      ];
      workbench(W::Session) => [
        LibrarianAudition,
        LiveDispatch,
        LiveSubmit,
        RenderedSend,
      ];
      workbench(W::DeviceRecallVariax) => [
        SavedRecallLocal,
      ];
      workbench(W::VariaxPanel) => [Inspector,];
      workbench(W::HelpLinks) => [HelpLink,];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop pickup sprite layering.",
      } => [FrontPickup,];
      workbench(W::DeviceFollow) => [
        Follow,
      ];
      workbench(W::DeviceStringVolume) => [
        StringPreview,
        StringLevel,
      ];
      workbench(W::VariaxTunings) => [
        TuningSelection,
      ];
      workbench(W::DeviceVariaxSync) => [SyncRow,];
    }
    VariaxCommand {
      workbench(W::Session) => [
        CloseLibrarian,
        BrowseLibraryDirectory,
        OpenLibraryBrowser,
        DetachLibraryBrowser,
        CloseLibraryBrowser,
        EditLibraryModel,
        PreviewLibraryModel,
        AuditionLibraryModel,
        RenameLibraryRow,
        DropLibraryRows,
        SaveLibraryBrowser,
        SaveLibraryBrowserAs,
        NewLibraryBrowser,
        DeleteLibraryFile,
        RenameLibraryFile,
        SelectLibrarianModel,
        SelectModelForExport,
        SaveSelectedModels,
        OpenCollectionMenu,
        SelectCollectionFolder,
        AddCollectionFolder,
        DeleteCollectionItem,
        MoveCollectionItem,
        ConvertLibrary,
        OpenLibraryTransferMenu,
        Undo,
        Redo,
        RevertToOriginal,
        CopySlot,
        OpenCurrentPatchMenu,
        CopyCurrentPatch,
        PasteCurrentPatch,
        CopyCurrentPatchToSwap,
        PasteCurrentPatchFromSwap,
        SwapCurrentPatch,
        PasteSlot,
      ];
      workbench(W::VariaxPreferences) => [Preferences,];
      workbench(W::VariaxFolder) => [OpenArtworkFolder, OpenBodyDefinitions,];
      workbench(W::VariaxFactoryArchive) => [OpenFactoryArchive,];
      workbench(W::VariaxFactory) => [FactoryReference,];
      workbench(W::RepositoryStatus) => [RefreshRepository,];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop clipboard gesture. CLI Follow prints its own error.",
      } => [CopyFollowError,];
      workbench(W::DeviceFollow) => [OpenFollowError,];
      workbench(W::VariaxModels) => [OpenModelChoices,];
      workbench(W::VariaxChoices) => [
        OpenTaperChoices,
        OpenElectricalChoices,
        OpenBankChoices,
        OpenPlacementChoices,
        OpenPickupPositionChoices,
      ];
      workbench(W::Session) => [OpenFile, ReturnToLibrary,];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop menu expansion. The CLI invokes the selected operation directly.",
      } => [
        OpenModelMenu,
        OpenLibraryMenu,
        OpenSlotMenu,
      ];
      workbench(W::VariaxInspect) => [
        EditSlot,
        LoadSlot,
      ];
      workbench(W::VariaxEdit) => [
        ResetTwelveString,
        PickupPositions,
        Save,
        SaveAs,
        RenameSlot,
        RenameBank,
        AddDefaultModel,
      ];
      workbench(W::VariaxNew) => [
        OpenNewFileMenu,
        NewModel,
        NewLibrary,
        NewCollection,
      ];
      workbench(W::VariaxExtract) => [
        SaveSlot,
      ];
      workbench(W::VariaxReplace) => [
        ReplaceSlot,
        PlaceModel,
      ];
      workbench(W::DeviceVariaxWrite) => [
        WriteToDevice,
      ];
      workbench(W::DeviceVariaxSync) => [
        Sync,
        SelectSyncRow,
      ];
      workbench(W::DeviceVariaxReadUnmodified) => [
        ReadUnmodified,
      ];
      workbench(W::DeviceVariaxRevert) => [
        RevertSlot,
      ];
      workbench(W::DeviceStringVolume) => [
        StringVolume,
      ];
      workbench(W::Session) => [
        OpenDownloadedLibrary,
      ];
      workbench(W::DeviceDownload) => [
        GetEditBuffer,
        Download,
        SaveBackupBundle,
      ];
      Split::DeviceReads.pending() => [
        OpenGuitarMenu,
      ];
      workbench(W::Session) => [
        LiveEditUpdate,
        SendEditBuffer,
      ];
      workbench(W::DeviceRecallVariax) => [
        RecallDeviceModel,
      ];
      workbench(W::DeviceSelectVariax) => [
        SelectDevicePreset,
      ];
      workbench(W::VariaxInspectBackup) => [
        OpenLibraryBackup,
      ];
      workbench(W::VariaxConvertBackup) => [
        ConvertLibraryBackup,
      ];
      workbench(W::VariaxExportHtml) => [
        ExportHtml,
      ];
      workbench(W::VariaxTunings) => [
        ManageTuningPresets,
      ];
    }
    VariaxDialog {
      workbench(W::Session) => [
        UnsavedChanges,
        MatchFilename,
        SlotTransfer,
        LibraryTransfer,
        CollectionEdit,
        LibraryClose,
      ];
      workbench(W::VariaxEdit) => [
        PickupPositions,
        BankRename,
      ];
      workbench(W::DeviceFollow) => [DspOverload,];
      workbench(W::VariaxReplace) => [
        SlotReplacement,
      ];
      workbench(W::VariaxPreferences) => [Preferences,];
      workbench(W::VariaxFactory) => [FactoryReference,];
      workbench(W::DeviceDownload) => [
        Download,
      ];
      workbench(W::DeviceVariaxSync) => [
        Sync,
      ];
      workbench(W::DeviceStringVolume) => [
        StringVolume,
      ];
      workbench(W::VariaxTunings) => [
        TuningPresets,
      ];
      workbench(W::VariaxNew) => [
        NewModelCollision,
      ];
    }
    VariaxDecision {
      workbench(W::Session) => [Discard, Cancel, Confirm, KeepDocument, ReplaceDocument, Retry, MatchFilename, KeepFilename,];
      Coverage::Exempt {
        issue: 366,
        reason: "Desktop dialog dismissal. The CLI returns after reporting the result.",
      } => [Acknowledge,];
      workbench(W::VariaxEdit) => [
        Load,
        Save,
        SaveAs,
      ];
      workbench(W::DeviceVariaxRevert) => [
        ReadUnmodified,
      ];
      workbench(W::DeviceVariaxSync) => [
        Write,
      ];
      workbench(W::VariaxSaveTuning) => [
        Add,
      ];
      workbench(W::VariaxDeleteTuning) => [
        Delete,
      ];
    }
    VariaxTextField {
      workbench(W::VariaxEdit) => [
        ModelName,
        Author,
        Notes,
        BankName,
      ];
      workbench(W::VariaxPreferences) => [
        DefaultAuthor,
      ];
      workbench(W::VariaxSaveTuning) => [
        TuningName,
      ];
    }
    VariaxInspector {
      workbench(W::VariaxPanel) => [
        Body,
        Pickups,
        Controls,
      ];
    }
    VariaxNumericGesture {
      workbench(W::VariaxEdit) => [
        Dial,
        Choice,
        Slider,
        Reset,
      ];
    }
    VariaxTransfer {
      workbench(W::Session) => [
        Copy,
        Paste,
        Swap,
      ];
    }
    VariaxTransferBuffer {
      workbench(W::Session) => [
        ModelClipboard,
        ModelSwap,
        BankClipboard,
        BankSwap,
      ];
    }
    VariaxHelpLink {
      workbench(W::HelpLinks) => [
        G1Procedure,
        G1Test,
        PhaseTwoReview,
        PhaseThreeReview,
        CompletePresets,
        CustomTunings,
        OfflineResults,
        CalculationReference,
        ProjectBoard,
        Issues,
        PullRequests,
      ];
    }
    SharedWidget {
      workbench(W::VariaxEdit) => [
        TuningMixLock,
        TuningReset,
        TuningFlatten,
        TuningSharpen,
        TuningMix,
        BodySelect,
        PickupSelect,
        TuningEnable,
        TuningShiftField,
        TuningShiftLane,
        TuningDetune,
        PickupEnable,
        PickupPosition,
        PickupAngle,
      ];
      workbench(W::DeviceTuner) => [
        TunerView,
      ];
      workbench(W::VariaxTunings) => [
        TuningPresets,
      ];
    }
    RecordingAction {
      workbench(W::RecordingSession) => [
        SelectRoute,
        SelectClock,
        SelectInput,
        InspectPodxt,
        CheckExternal,
        LoadWav,
        Start,
        Feed,
        Stop,
        Cancel,
        Save,
        Close,
        QuitKeep,
        QuitDiscard,
      ];
    }
    RecordingFormat {
      workbench(W::RecordingSession) => [
        Wav,
        Aiff,
      ];
    }
    RigCheckControl {
      workbench(W::RigCheckReportShow) => [TechnicalDetails,];
      workbench(W::RigCheckPractice) => [
        StartNew,
        Mode,
        ReviewResult,
        ReturnToCurrentStep,
        RunSkippedCheck,
        OpenSkippedCheck,
        ReportDifference,
      ];
      workbench(W::RigCheckReportLast) => [
        OpenLastReport,
      ];
      workbench(W::RigCheckReportShow) => [
        ChooseReport,
        BrowseLegacyReports,
        PreviewReport,
        OpenSourceReport,
      ];
      workbench(W::RigCheckReportCopy) => [
        SaveReport,
      ];
      workbench(W::RigCheckContinue) => [
        ResumeReport,
      ];
      workbench(W::RigCheckRun) => [
        StartFresh,
      ];
    }
    RigCheckPrompt {
      workbench(W::RigCheckPractice) => [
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
        Stop,
        ListeningNote,
      ];
      workbench(W::RigCheckReportCopy) => [
        ReportCopy,
      ];
      workbench(W::RigCheckContinue) => [
        Resume,
      ];
      workbench(W::RigCheckRun) => [
        BeforeRun,
      ];
    }
    RigCheckChoice {
      workbench(W::RigCheckPractice) => [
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
      ];
    }
}
