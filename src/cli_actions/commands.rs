use std::ffi::OsString;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Workbench,
    Preset,
    Podxt,
    Device,
    Diagnostics,
    RigCheck,
    File,
    Variax,
    Hd500x,
    WorkbenchHd,
    Recording,
    LegacyFiles,
    LegacyAnalysis,
    LegacyRetired,
}

#[derive(Clone, Copy)]
pub struct CommandSpec {
    pub path: &'static [&'static str],
    pub arguments: &'static str,
    pub description: &'static str,
    pub section: Section,
}

impl CommandSpec {
    pub fn usage(self) -> String {
        let name = self.path.join(" ");
        if self.arguments.is_empty() {
            name
        } else {
            format!("{name} {}", self.arguments)
        }
    }
}

macro_rules! command_specs {
    ($ty:ident { $($(#[$attr:meta])* $variant:ident => [$($word:literal),+], $arguments:literal, $description:literal, $section:ident;)+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $ty { $($(#[$attr])* $variant),+ }

        impl $ty {
            pub const ALL: &[Self] = &[$($(#[$attr])* Self::$variant),+];

            pub const fn spec(self) -> CommandSpec {
                match self {
                    $($(#[$attr])* Self::$variant => CommandSpec {
                        path: &[$($word),+],
                        arguments: $arguments,
                        description: $description,
                        section: Section::$section,
                    }),+
                }
            }
        }
    };
}

command_specs! { WorkbenchCommand {
    Gui => ["gui"], "[OPTIONS]", "Launch the desktop app (requires the gui feature)", Workbench;
    Help => ["help"], "", "Show this help (also -h and --help)", Workbench;
    Version => ["version"], "", "Print the Workbench version and build (also --version)", Workbench;
    Session => ["session"], "[SCRIPT]", "Run a tabbed editor session from stdin or a script", Workbench;
    Coverage => ["coverage"], "", "Print the CLI action coverage inventory as Markdown", Workbench;
    PresetInspect => ["preset", "inspect"], "FILE", "Show preset metadata or list Workbench HD WB2P/WB2K/WB2B preset names", Preset;
    PresetRename => ["preset", "rename"], "INPUT OUTPUT NAME", "Save a renamed preset copy to a new file", Preset;
    FileCopy => ["file", "copy"], "INPUT (OUTPUT | --cancel)", "Atomically copy a regular file to a new path", File;
    VariaxInspect => ["variax", "inspect"], "INPUT [--slot BANK SLOT]", "Inspect a Variax model, bank or collection", Variax;
    VariaxExtract => ["variax", "extract"], "INPUT BANK SLOT (OUTPUT [--replace] | --cancel)", "Save a selected bank or collection model (replacement requires --replace)", Variax;
    VariaxReplace => ["variax", "replace"], "INPUT BANK SLOT MODEL (OUTPUT --confirm | --cancel)", "Replace a model slot in a new copy of a bank or collection", Variax;
    VariaxEdit => ["variax", "edit"], "INPUT [--slot BANK SLOT] [EDIT...] (--output FILE [--replace] | --save --confirm | --cancel)", "Edit a Variax document and save the requested result", Variax;
    VariaxNew => ["variax", "new"], "model|bank|collection (OUTPUT | --cancel) [--author AUTHOR] [--replace]", "Create a default Workbench model, bank or collection (replacement requires --replace)", Variax;
    VariaxChoices => ["variax", "choices"], "electrical | banks FILE | placement FILE | pickup-positions FILE [--slot BANK SLOT] [--body-definitions DIR]", "List Variax selector choices from the editor", Variax;
    VariaxModels => ["variax", "models"], "", "List supported body and pickup model IDs and names", Variax;
    VariaxTunings => ["variax", "tunings"], "[LIBRARY_DIR | --cancel]", "List built-in and optionally saved tuning presets", Variax;
    VariaxSaveTuning => ["variax", "save-tuning"], "INPUT [--slot BANK SLOT] (LIBRARY_DIR NAME [--confirm] | --cancel)", "Save a model's tuning, with confirmation for replacement", Variax;
    VariaxDeleteTuning => ["variax", "delete-tuning"], "LIBRARY_DIR NAME (--confirm | --cancel)", "Delete a saved tuning by publishing a new library revision", Variax;
    VariaxInspectBackup => ["variax", "inspect-backup"], "BACKUP_DIR | --cancel", "Open a verified Variax backup and list its saved models", Variax;
    VariaxImportBackup => ["variax", "import-backup"], "BACKUP_DIR (OUTPUT.vwb | --cancel)", "Import a complete verified Variax backup to a new editor bank", Variax;
    VariaxConvertBackup => ["variax", "convert-backup"], "BACKUP_DIR (OUTPUT.vwb | --cancel)", "Convert a verified 60-slot settings backup, allowing missing bank names", Variax;
    VariaxExportHtml => ["variax", "export-html"], "INPUT (OUTPUT.html | --cancel)", "Export a Variax model, bank or collection as an HTML model list", Variax;
    Wb2OpenPreset => ["workbench-hd", "open-preset"], "FILE | --cancel", "Open a Workbench HD preset and list its model name", WorkbenchHd;
    Wb2DeviceInfo => ["workbench-hd", "device-info"], "", "Show available Workbench HD device information", WorkbenchHd;
    Wb2DialogView => ["workbench-hd", "dialog-view"], "pickups|strings|levels|tunings|close", "Show an offline Workbench HD panel or dialog", WorkbenchHd;
    Wb2LevelSimulation => ["workbench-hd", "simulate-levels"], "[--set STRING DB]... --store|--cancel", "Simulate HD string levels without a device (0=Hi E, 5=Lo E)", WorkbenchHd;
    Wb2PitchSimulation => ["workbench-hd", "simulate-pitch-fx"], "[--octave STRING on|off | --cents STRING VALUE | --mix STRING VALUE | --cents-lock on|off | --mix-lock on|off | --preset PITCH1..6 MIX1..6]...", "Simulate HD Pitch FX without a device", WorkbenchHd;
    Wb2TuningSimulation => ["workbench-hd", "simulate-tunings"], "[--source WBAT] [--save-as NEW_WBAT] [--guitar INDEX | --user INDEX | --toggle-guitar INDEX | --toggle-user INDEX | --range-guitar INDEX | --range-user INDEX | --copy | --begin-rename | --rename NAME | --cancel-rename | --delete --confirm]... --close", "Simulate HD tuning lists without a device", WorkbenchHd;
    Wb2OpenBank => ["workbench-hd", "open-bank"], "FILE | --cancel", "Open a Workbench HD bank and list its model names", WorkbenchHd;
    Wb2OpenBundle => ["workbench-hd", "open-bundle"], "FILE | --cancel", "Open a Workbench HD bundle and list its model names", WorkbenchHd;
    Wb2SavePresetAs => ["workbench-hd", "save-preset-as"], "INPUT (OUTPUT [--replace] | --cancel)", "Save a Workbench HD preset (replacement requires --replace)", WorkbenchHd;
    Wb2SaveBankAs => ["workbench-hd", "save-bank-as"], "INPUT (OUTPUT [--replace] | --cancel)", "Save a Workbench HD bank (replacement requires --replace)", WorkbenchHd;
    Wb2SaveBundleAs => ["workbench-hd", "save-bundle-as"], "INPUT (OUTPUT [--replace] | --cancel)", "Save a Workbench HD bundle (replacement requires --replace)", WorkbenchHd;
    PodxtInspect => ["podxt", "inspect"], "INPUT [BANK:TONE]", "Inspect a tone, bank, collection or selected entry", Podxt;
    PodxtControls => ["podxt", "controls"], "INPUT [BANK:TONE] [--packs MASK] [--block BLOCK]", "List available edit keys, values, ranges and choices", Podxt;
    PodxtChannelActions => ["podxt", "channel-actions"], "BACKUP_DIR BANK:TONE", "Show the channel menu for a captured channel", Podxt;
    PodxtLiveDiagnostics => ["podxt", "live-diagnostics"], "[BACKUP_DIR [--controls]]", "Show diagnostic read options or a captured playing tone", Podxt;
    PodxtGlobalSettings => ["podxt", "global-settings"], "[ID=RAW|ID=- ...]", "List global IDs or display supplied PODxt global replies", Podxt;
    PodxtRecallComparison => ["podxt", "recall-comparison"], "BACKUP_DIR BANK:TONE", "Compare captured playing and saved tones offline", Podxt;
    PodxtStoreDestinations => ["podxt", "store-destinations"], "[BANK]", "List Store banks or slots in a bank", Podxt;
    PodxtStorePreview => ["podxt", "store-preview"], "BACKUP_DIR BANK:TONE [--playing]", "Preview Store confirmation from captured tones offline", Podxt;
    PodxtNewTone => ["podxt", "new-tone"], "OUTPUT [NAME]", "Create the editor's initial tone in a new file", Podxt;
    PodxtNewBank => ["podxt", "new-bank"], "OUTPUT", "Create an editor starter bank in a new file", Podxt;
    PodxtNewCollection => ["podxt", "new-collection"], "OUTPUT", "Create a starter collection containing one tone in a new file", Podxt;
    PodxtEdit => ["podxt", "edit"], "INPUT OUTPUT [--entry BANK:TONE] [--packs MASK] [--load-amp-defaults|--keep-amp-settings] [--name NAME | --metadata FIELD TEXT | --set KEY VALUE | --choice KEY ID | --whammy-heel POSITION | --whammy-toe POSITION | --reset-eq --confirm]...", "Apply edits and save a new document. Pro FX Loop uses --choice FXLOOP_ENABLE 0|1", Podxt;
    PodxtConvertToLive => ["podxt", "convert-to-live"], "INPUT (OUTPUT | --cancel)", "Save an individual Guitar XT tone with the PODxt Live target", Podxt;
    PodxtCopy => ["podxt", "copy"], "INPUT OUTPUT", "Save an exact copy of a tone, bank or collection", Podxt;
    PodxtExtract => ["podxt", "extract"], "INPUT OUTPUT BANK:TONE", "Save one entry from a bank or collection as a tone file", Podxt;
    PodxtDuplicate => ["podxt", "duplicate"], "INPUT OUTPUT BANK:TONE", "Duplicate a tone in a collection folder", Podxt;
    PodxtRemove => ["podxt", "remove"], "INPUT OUTPUT BANK:TONE --confirm", "Remove a collection entry in a new copy", Podxt;
    PodxtMove => ["podxt", "move"], "INPUT OUTPUT BANK:TONE TO", "Move a tone to a final position in the same bank or folder", Podxt;
    PodxtExport => ["podxt", "export"], "INPUT OUTPUT", "Export the editor's HTML tone list to a new file", Podxt;
    PodxtLibrary => ["podxt", "library"], "ACTION ...", "Browse, edit and export Tone Locker library copies", Podxt;
    PodxtSaveSelected => ["podxt", "save-selected"], "INPUT DIRECTORY BANK:TONE...", "Save selected tones as separate files", Podxt;
    PodxtFiles => ["podxt", "files"], "DIRECTORY [--parent|--sort-type] | mkdir DIRECTORY NAME | rename DIRECTORY ITEM NAME | delete DIRECTORY ITEM... --confirm [--include-folders | --folder-decisions yes,no,yes-all,no-all,cancel]", "Browse and manage local Tone Locker files", Podxt;
    PodxtBackupList => ["podxt", "backup-list"], "DIRECTORY [BANK:TONE | --bank BANK]", "Verify and list a complete saved PODxt library backup", Podxt;
    PodxtBackupExtract => ["podxt", "backup-extract"], "DIRECTORY OUTPUT BANK:TONE", "Save a tone or setup from a verified library backup", Podxt;
    DeviceList => ["device", "list"], "[--json]", "List OS-observed units and possible bridge routes", Device;
    DeviceStatus => ["device", "status"], "[FAMILY] [--unit ID] [--json] [--yes] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Verify a connected unit's identity and available operations", Device;
    DeviceRecall => ["device", "recall"], "podxt CHANNEL --yes --confirm [--discard-playing-edits] [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Recall a saved PODxt Live channel and verify the playing tone", Device;
    DeviceStore => ["device", "store"], "podxt SLOT [BACKUP_DIR] --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Store a PODxt Live slot's saved tone and check read-back", Device;
    DeviceReviewLockerChannel => ["device", "review-locker-channel"], "podxt CHANNEL --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Review a Tone Locker channel and its linked-guitar warning", Device;
    DeviceReviewCurrentStore => ["device", "review-current-store"], "podxt --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Review diagnostic storage of the playing PODxt tone in its current channel", Device;
    DeviceVerifyCurrentStoreBackup => ["device", "verify-current-store-backup"], "podxt BACKUP_DIR --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Verify a full library backup for storing the playing PODxt tone", Device;
    DeviceVerifyWholeToneBackup => ["device", "verify-whole-tone-backup"], "podxt BACKUP_DIR --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Verify a full library backup for whole-tone resend", Device;
    DeviceStoreCurrent => ["device", "store-current"], "podxt CHANNEL [BACKUP_DIR] --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Store the playing PODxt tone to its current channel and check read-back", Device;
    DeviceSelectPodxt => ["device", "select", "podxt"], "CHANNEL --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Select a PODxt Live channel with one Program Change", Device;
    DeviceSelectVariax => ["device", "select", "variax"], "BANK SLOT [--unit ID] [--json] [--yes] [--confirm]", "Select a Variax preset with one Program Change", Device;
    DeviceRecallVariax => ["device", "recall", "variax"], "BANK SLOT [--unit ID] [--json] [--yes] [--confirm]", "Recall a verified stored Variax preset", Device;
    DeviceRecallLinked => ["device", "recall", "variax-linked"], "CHANNEL [--unit ID] [--json] [--yes] [--confirm]", "Recall a stored PODxt Live channel and verify its linked Variax model", Device;
    DeviceReadCurrent => ["device", "read-current"], "variax|podxt [--unit ID] [--json] [--yes] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Read verified Variax settings or the PODxt Live current tone", Device;
    DevicePodxtDiagnostic => ["device", "podxt-diagnostic"], "globals|packs|tone [--unit ID] [--json] [--yes] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Read a verified PODxt Live diagnostic snapshot", Device;
    DeviceStringVolume => ["device", "string-volume"], "preview|store (--current | LOW_E A D G B HIGH_E) [--unit ID] [--yes] [--confirm] | test preview|store BACKUP_DIR LOW_E A D G B HIGH_E [--unit ID] [--yes] [--confirm] | --cancel", "Preview or request storage of Variax global string levels", Device;
    DeviceCheck => ["device", "check"], "[--simulation changed|unchanged | --startup-backup [DIRECTORY] | --skip-startup-backup] [--report] [--save-report FILE]", "Run the guided Device Check with separate consent for each step", Device;
    DeviceTryCurrentTone => ["device", "try-current-tone"], "[--unit ID] --yes --confirm [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel", "Try temporary PODxt Live control changes and verify restoration", Device;
    DeviceDownload => ["device", "download"], "variax|podxt [--library|--tone-bank|--startup-tone|--startup-refresh|--refresh|--edit-buffer|--adopt-edit-buffer|--backup-bundle|--retry-guitar|--recover-driver] (--yes [--unit ID] [--output FILE] [--edited-output FILE] [--if-dirty save|discard|cancel] [--dirty-save-as FILE] [--playing-model FILE] [--playing-slot BANK SLOT] [--retry] | --skip) [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Read a connected editor document or verify guitar recovery", Device;
    DeviceBackup => ["device", "backup"], "variax|podxt [--output DIRECTORY] [--full] [--unit ID] [--json] [--yes] | variax|podxt --skip", "Back up a device library into a new folder. Variax changes presets while reading", Device;
    DevicePodxtStage => ["device", "stage"], "podxt CONTROL VALUE --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Validate and preview a PODxt Live control against the playing tone", Device;
    DevicePodxtEdit => ["device", "edit"], "podxt CONTROL VALUE --yes --confirm [--unit ID] [--json] [--startup-backup [DIRECTORY] | --skip-startup-backup] | --cancel [--json]", "Send one checked PODxt Live working-buffer edit and verify read-back", Device;
    DevicePodxtSession => ["device", "edit-session"], "podxt [--unit ID] [SCRIPT]", "Stage and apply PODxt Live controls, manage the edit session and replay retained drafts", Device;
    DeviceVariaxWrite => ["device", "write-to-device", "variax"], "DRAFT.vwb [BASELINE_DIR] (--slot BANK SLOT | --bank BANK)... [--playing-slot BANK SLOT] [--playing-model FILE] --yes --confirm [--unit ID] [--json] | --cancel [--json]", "Store selected Variax models or bank names", Device;
    DeviceVariaxReadUnmodified => ["device", "read-unmodified", "variax"], "DRAFT.vwb NEW.vwb (--slot BANK SLOT | --bank BANK)... [--playing-slot BANK SLOT] [--playing-model FILE] --yes --confirm [--unit ID] [--json] | --cancel [--json]", "Reload saved Variax models or bank names into a new library copy", Device;
    DeviceVariaxRevert => ["device", "revert", "variax"], "DRAFT.vwb NEW.vwb (--slot BANK SLOT | --bank BANK)... [--playing-slot BANK SLOT] [--playing-model FILE] --yes --confirm [--unit ID] [--json] | --cancel [--json]", "Revert selected models or bank names to saved guitar values in a new library copy", Device;
    DeviceVariaxSync => ["device", "sync", "variax"], "DRAFT.vwb [BASELINE_DIR] (--slot BANK SLOT | --bank BANK)... [--playing-slot BANK SLOT] [--playing-model FILE] --yes --confirm [--unit ID] [--json] | --cancel [--json]", "Store selected modified Variax models or bank names", Device;
    DeviceFollow => ["device", "follow"], "variax|podxt --yes [--unit ID] [--json] [--draft FILE --confirm [--draft-channel CHANNEL | --backup DIR] [--if-unsaved save|discard|cancel]] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Stream Follow events and optionally replay Variax or PODxt Live drafts", Device;
    DeviceTuner => ["device", "tuner"], "podxt --yes [--unit ID] [--json | --analog] [--startup-backup [DIRECTORY] | --skip-startup-backup]", "Stream the PODxt Live tuner until stopped", Device;
    DeviceCapabilities => ["device", "capabilities"], "[FAMILY]", "List declared models, firmware and capabilities offline", Device;
    EditorHelp => ["editor-help"], "variax|podxt [--topic TOPIC]", "Print local editor help", Workbench;
    PodxtPreferences => ["podxt", "preferences"], "[--data-dir DIR] [--author AUTHOR | --double-click-opens on|off | --home DIR | --clear-optional-dialogs | --json | --cancel]", "Read or update the PODxt General preferences", Podxt;
    HelpLinks => ["diagnostics", "help-links"], "", "Print the desktop Help links without opening them", Diagnostics;
    RepositoryStatus => ["diagnostics", "repository"], "[CHECKOUT] [--json]", "Refresh local Git details without fetching", Diagnostics;
    CheckReportCopy => ["diagnostics", "device-check-report"], "REPORT [--output NEW_FILE] | --cancel", "Print a sanitized Device Check report or save an atomic copy", Diagnostics;
    DeviceFirmware => ["device", "firmware"], "variax|podxt|hd500x ARCHIVE", "Inspect a local firmware container without contacting a device", Device;
    HdDescriptor => ["hd500x", "device-descriptor"], "FILE", "Inspect an offline HD500X Windows driver device descriptor", Hd500x;
    VariaxPreferences => ["variax", "preferences"], "[--data-dir DIR] [--author AUTHOR | --double-click-opens on|off | --home DIR | --clear-optional-dialogs | [--general] --json | --cancel [--json]]", "Read or update the Variax General preferences", Variax;
    VariaxFolder => ["variax", "folder"], "artwork|body-definitions [--data-dir DIR] [--open | --set FOLDER | --cancel]", "Inspect, open or remember an editor folder", Variax;
    VariaxFactory => ["variax", "factory-reference"], "BANK [--archive FILE | --data-dir DIR] [--json]", "Inspect the Variax 3.10 factory selector positions from a local archive", Variax;
    VariaxFactoryArchive => ["variax", "factory-archive"], "[--data-dir DIR] [--set FILE | --cancel]", "Inspect or remember the factory firmware archive", Variax;
    Wb2Quit => ["workbench-hd", "quit"], "DATA_DIR [--source-dir DIR] --yes|--decline", "Resolve Workbench HD session file saves offline", WorkbenchHd;
    Wb2Factory => ["workbench-hd", "factory"], "DATA_DIR", "Load the local Workbench HD factory library", WorkbenchHd;
    Wb2Backup => ["workbench-hd", "backup"], "", "Back up the Workbench HD library when a verified route is available", WorkbenchHd;
    Wb2SendEdit => ["workbench-hd", "send-to-guitar"], "", "Send the HD edit buffer when a supported route is available", WorkbenchHd;
    Wb2Store => ["workbench-hd", "write-to-slot"], "--confirm", "Store an HD preset when a supported route is available", WorkbenchHd;
    Wb2UploadAll => ["workbench-hd", "upload-all"], "--confirm", "Back up and upload the HD library when a supported route is available", WorkbenchHd;
    Wb2DownloadAll => ["workbench-hd", "download-all"], "", "Download the Workbench HD library when a supported route is available", WorkbenchHd;
    VariaxPanel => ["variax", "panel"], "body|pickups|controls FILE [--slot BANK SLOT] [--json]", "Show a Variax editor inspector panel as text or JSON", Variax;
    PodxtPacks => ["podxt", "model-packs"], "", "List the model pack names and masks used by the offline editor", Podxt;
    DiagnosticsStatus => ["diagnostics", "status"], "[--log FILE]", "Show CLI logging status or inspect a selected session log", Diagnostics;
    LogFolder => ["diagnostics", "log-folder"], "[--data-dir DIR] [--open]", "Print the log folder and optionally open it in the file manager", Diagnostics;
    LogList => ["diagnostics", "logs"], "[--data-dir DIR]", "List existing session logs for explicit selection", Diagnostics;
    ExportSessionLog => ["diagnostics", "export-log"], "(--log FILE --output FILE | [--log FILE] --cancel)", "Copy a selected session log to a new file or cancel the destination", Diagnostics;
    LogDefaultLevel => ["diagnostics", "log-default-level"], "", "Print this build's default session log level", Diagnostics;
    RigCheckPractice => ["rig-check", "practice"], "NEW_REPORT.txt", "Run the interactive simulation and save its report", RigCheck;
    RigCheckSpiderV30Identity => ["rig-check", "spider-v30-identity"], "", "Run only the Spider V30 identity check on Linux", RigCheck;
    RigCheckSpiderV60Identity => ["rig-check", "spider-v60-identity"], "", "Run the Spider V60 identity check on Linux (untested on hardware)", RigCheck;
    RigCheckSpiderV120Identity => ["rig-check", "spider-v120-identity"], "", "Run the Spider V120 identity check on Linux (untested on hardware)", RigCheck;
    RigCheckSpiderV240Identity => ["rig-check", "spider-v240-identity"], "", "Run the Spider V240 identity check on Linux (untested on hardware)", RigCheck;
    RigCheckSpiderV240HCIdentity => ["rig-check", "spider-v240hc-identity"], "", "Run the Spider V240HC identity check on Linux (untested on hardware)", RigCheck;
    RigCheckSpiderV20Identity => ["rig-check", "spider-v20-identity"], "", "Run the Spider V20 identity check on Linux (untested on hardware)", RigCheck;
    RigCheckRun => ["rig-check", "run"], "", "Start an interactive Real Rig Check", RigCheck;
    RigCheckContinue => ["rig-check", "continue"], "REPORT", "Validate and continue an interactive Real Rig Check", RigCheck;
    RigCheckReportShow => ["rig-check", "report-show"], "REPORT", "Read a saved Practice or Real report", RigCheck;
    RigCheckReportLast => ["rig-check", "report-last"], "DIR", "Read the newest valid .txt report in DIR", RigCheck;
    RigCheckReportCopy => ["rig-check", "report-copy"], "REPORT [NEW_FILE]", "Save an atomic report copy; omit NEW_FILE to choose or cancel", RigCheck;
    RecordingSession => ["recording", "session"], "", "Run the offline recorder and inspect recording plans through stdin", Recording;
    HdTransformRecord => ["hd500x", "transform-record"], "INPUT.json [NEW_OUTPUT.json] | --cancel", "Run the offline policy-1 record transform on initialized bytes", Hd500x;
    WorkbenchHdEdit => ["workbench-hd", "edit"], "FILE [--slot BANK SLOT | --select-all | --copy | --paste | --set GROUP INDEX uint|float VALUE | --undo | --redo | --revert-to-original]... [--list | --save-as OUTPUT [--replace]]", "Edit Workbench HD drafts and optionally save them (replacement requires --replace)", WorkbenchHd;
    HdInspect => ["hd500x", "inspect"], "FILE", "Inspect an offline HD Edit preset, setlist or bundle", Hd500x;
    HdControls => ["hd500x", "controls"], "FILE SLOT", "List the selected preset slot's offline controls", Hd500x;
    HdExtract => ["hd500x", "extract"], "INPUT OUTPUT SETLIST PRESET", "Extract an HD Edit child preset to a new file", Hd500x;
    HdSaveCopy => ["hd500x", "save-copy"], "INPUT OUTPUT [--replace]", "Save an exact HD Edit file copy (replacement requires --replace)", Hd500x;
    HdEdit => ["hd500x", "edit"], "INPUT OUTPUT SLOT EDIT [VALUES...]", "Edit an offline H5EP effect and save a new copy", Hd500x;
    HdChoice => ["hd500x", "choice"], "INPUT SLOT TYPE MODEL KEY INDEX [--apply OUTPUT | --discard --confirm-discard]", "Preview, apply or discard an offline H5EP choice", Hd500x;
}}

command_specs! { LegacyCommand {
    Inspect => ["inspect"], "PRESET.vwm", "", LegacyFiles;
    InspectBundle => ["inspect-bundle"], "BANK.vwb", "", LegacyFiles;
    InspectWorkbenchAsset => ["inspect-workbench-asset"], "FILE.ast", "", LegacyFiles;
    Roundtrip => ["roundtrip"], "INPUT OUTPUT", "", LegacyFiles;
    Rename => ["rename"], "INPUT OUTPUT NAME", "", LegacyFiles;
    Set => ["set"], "INPUT OUTPUT SLOT_HEX PARAM_HEX int|float VALUE", "", LegacyFiles;
    ExtractPreset => ["extract-preset"], "BANK OUTPUT BANK_INDEX PRESET_INDEX", "", LegacyFiles;
    ReplacePreset => ["replace-preset"], "BANK PRESET NEW_BANK BANK_INDEX PRESET_INDEX --confirm", "", LegacyFiles;
    RenderPreset => ["render-preset"], "INPUT.vwm MODELS.tsv NEW.packed [muted]", "", LegacyFiles;
    MathProfile => ["math-profile"], "", "", LegacyAnalysis;
    AudioCapabilities => ["audio-capabilities"], "", "", LegacyAnalysis;
    AudioRouteDeclarations => ["audio-route-declarations"], "", "", LegacyAnalysis;
    Preview => ["preview"], "", "", LegacyAnalysis;
    Decode => ["decode"], "", "", LegacyAnalysis;
    ReadCurrent => ["read-current"], "--help", "Show replacements for the retired top-level command", LegacyRetired;
    HostGenerateBatch => ["host-generate-batch"], "", "", LegacyAnalysis;
    HostGenerate => ["host-generate"], "", "", LegacyAnalysis;
    DspBlock => ["dsp-block"], "", "", LegacyAnalysis;
    DspFilterBlock => ["dsp-filter-block"], "", "", LegacyAnalysis;
    DspResonanceBlock => ["dsp-resonance-block"], "", "", LegacyAnalysis;
    DspBodyVariant => ["dsp-body-variant"], "", "", LegacyAnalysis;
    DspEqualizer => ["dsp-equalizer"], "", "", LegacyAnalysis;
    DspBiquad => ["dsp-biquad"], "", "", LegacyAnalysis;
    DspResponse => ["dsp-response"], "", "", LegacyAnalysis;
    DspGeometry => ["dsp-geometry"], "", "", LegacyAnalysis;
    DspScalar => ["dsp-scalar"], "", "", LegacyAnalysis;
    VxFloat => ["vx-float"], "", "", LegacyAnalysis;
    PickupLevels => ["pickup-levels"], "", "", LegacyAnalysis;
    PickupPlace => ["pickup-place"], "", "", LegacyAnalysis;
    PickupProject => ["pickup-project"], "", "", LegacyAnalysis;
    BodyPoleOffsets => ["body-pole-offsets"], "", "", LegacyAnalysis;
    PickupTables => ["pickup-tables"], "", "", LegacyAnalysis;
    PickupCalculated => ["pickup-calculated"], "", "", LegacyAnalysis;
    PickupFilter2 => ["pickup-filter2"], "", "", LegacyAnalysis;
    PickupBandpass => ["pickup-bandpass"], "", "", LegacyAnalysis;
    PickupBiquadResponse => ["pickup-biquad-response"], "", "", LegacyAnalysis;
    PickupResponse => ["pickup-response"], "", "", LegacyAnalysis;
    PickupFilter1 => ["pickup-filter1"], "", "", LegacyAnalysis;
    CombinePickups => ["combine-pickups"], "", "", LegacyAnalysis;
    BlendBody => ["blend-body"], "", "", LegacyAnalysis;
    InterpolateBody => ["interpolate-body"], "", "", LegacyAnalysis;
    BodyRoundtrip => ["body-roundtrip"], "", "", LegacyAnalysis;
    NormalizeBody => ["normalize-body"], "", "", LegacyAnalysis;
    BodyPlan => ["body-plan"], "", "", LegacyAnalysis;
    DspEqBlock => ["dsp-eq-block"], "", "", LegacyAnalysis;
    DspCoefficient => ["dsp-coefficient"], "", "", LegacyAnalysis;
}}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Workbench(WorkbenchCommand),
    Legacy(LegacyCommand),
}

impl Command {
    pub const fn spec(self) -> CommandSpec {
        match self {
            Self::Workbench(command) => command.spec(),
            Self::Legacy(command) => command.spec(),
        }
    }

    pub fn all() -> impl Iterator<Item = Self> {
        WorkbenchCommand::ALL
            .iter()
            .copied()
            .map(Self::Workbench)
            .chain(LegacyCommand::ALL.iter().copied().map(Self::Legacy))
    }

    pub fn resolve(args: &[OsString]) -> Option<Self> {
        if matches!(args, [help] if help == "--help" || help == "-h") {
            return Some(Self::Workbench(WorkbenchCommand::Help));
        }
        if matches!(args, [version] if version == "--version") {
            return Some(Self::Workbench(WorkbenchCommand::Version));
        }
        Self::all()
            .filter(|command| {
                let path = command.spec().path;
                args.get(..path.len())
                    .is_some_and(|prefix| prefix.iter().zip(path).all(|(arg, word)| arg == *word))
            })
            .max_by_key(|command| command.spec().path.len())
    }
}
