//! Shared Variax Bass command admission, capture files and writes.

use super::{CommandError, OsString, WorkbenchCommand};
use crate::{
    hardware_gates::{Gate, run_if_unlocked},
    session_log::{Control, Disposition, Endpoint, Operation, ShellAction, ShellInput, UiAction},
};
use line6_devices::family::variax::bass::{
    BassBlock, BassSlot, LivePart, Read, live_refusal, store_refusal,
};
use std::path::Path;

// Switch path: Variax Bass active buffer read
/// Owner authorized GUI read-only availability (#721); Bass 705 CLI passed hardware check (#694).
const APPROVED_BASS_READ_CURRENT: bool = true;
// Switch path: Variax Bass single stored-slot read
/// Owner authorized GUI read-only availability (#721); Bass 705 CLI passed hardware check (#694).
const APPROVED_BASS_READ_SLOT: bool = true;
// Switch path: Variax Bass all stored-slot reads
/// Owner authorized GUI read-only availability (#721); Bass 705 CLI passed hardware check (#694).
const APPROVED_BASS_READ_ALL: bool = true;

// Switch path: Variax Bass store to a user slot
/// Closed pending contributor hardware verification (#723).
const APPROVED_BASS_STORE: bool = false;
// Switch path: Variax Bass RAM-only live edit
/// Closed pending contributor hardware verification (#723).
const APPROVED_BASS_LIVE_EDIT: bool = false;

const WRITE_CONSENT: &str = "Variax Bass writes are declined by default. Supply --yes for device access and --confirm for the named slot or part of the active sound.";
/// An all-slot capture is under 700 KB.
const CAPTURE_LIMIT: u64 = 4 << 20;

/// A write to the bass. A store replaces a user slot in flash. A live edit
/// replaces part of the active sound in RAM until the next program change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
    Store(BassSlot),
    Live(LivePart),
}

/// The Bass write paths open in this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WritePaths {
    pub store: bool,
    pub live: bool,
}

#[cfg(test)]
thread_local! {
    static TEST_PATHS: std::cell::Cell<Option<WritePaths>> = const { std::cell::Cell::new(None) };
}

impl WritePaths {
    fn current() -> Self {
        #[cfg(test)]
        if let Some(paths) = TEST_PATHS.get() {
            return paths;
        }
        Self {
            store: APPROVED_BASS_STORE,
            live: APPROVED_BASS_LIVE_EDIT,
        }
    }

    /// Exercise the code behind the closed switches on this test thread.
    /// The switch constants and every shipped build keep their values.
    #[cfg(test)]
    pub fn with<T>(self, run: impl FnOnce() -> T) -> T {
        struct Restore(Option<WritePaths>);
        impl Drop for Restore {
            fn drop(&mut self) {
                TEST_PATHS.set(self.0);
            }
        }
        let _restore = Restore(TEST_PATHS.replace(Some(self)));
        run()
    }
}

impl Write {
    pub fn available(self) -> bool {
        let paths = WritePaths::current();
        match self {
            Self::Store(_) => paths.store,
            Self::Live(_) => paths.live,
        }
    }

    pub fn action(self) -> ShellAction {
        match self {
            Self::Store(_) => ShellAction::StoreBassSlot,
            Self::Live(LivePart::Filters) => ShellAction::SendBassFilters,
            Self::Live(LivePart::Levels) => ShellAction::SendBassLevels,
            Self::Live(LivePart::Enables) => ShellAction::SendBassEnables,
        }
    }

    /// Why this block cannot be written, checked before any device access.
    fn refusal(self, block: &BassBlock) -> Option<&'static str> {
        match self {
            Self::Store(slot) => store_refusal(slot, block),
            Self::Live(part) => live_refusal(part, block),
        }
    }

    #[cfg_attr(
        any(test, feature = "test-support", not(feature = "usb")),
        allow(dead_code)
    )]
    fn done(self) -> String {
        match self {
            Self::Store(slot) => format!("Stored in {slot} and read back."),
            Self::Live(_) => {
                "Sent to the active sound. Nothing was stored; changing the sound restores it."
                    .into()
            }
        }
    }
}

pub fn any_write_available() -> bool {
    let paths = WritePaths::current();
    paths.store || paths.live
}

/// The name shown for a block, for example in the store confirmation.
pub fn block_name(block: &BassBlock) -> String {
    block.name().filter(|name| !name.is_empty()).map_or_else(
        || format!("the sound from {}", block.slot()),
        |name| format!("“{name}”"),
    )
}

pub enum Target<'a> {
    Unit(Option<&'a str>),
    Attachment(&'a crate::attachment_key::AttachmentKey),
}

pub fn available(read: Read) -> bool {
    match read {
        Read::Current => APPROVED_BASS_READ_CURRENT,
        Read::Slot(slot) => slot.program().is_some() && APPROVED_BASS_READ_SLOT,
        Read::AllSlots => APPROVED_BASS_READ_ALL,
    }
}

pub fn any_available() -> bool {
    APPROVED_BASS_READ_CURRENT || APPROVED_BASS_READ_SLOT || APPROVED_BASS_READ_ALL
}

pub fn action(read: Read) -> ShellAction {
    match read {
        Read::Current => ShellAction::ReadBassCurrent,
        Read::Slot(_) => ShellAction::ReadBassSlot,
        Read::AllSlots => ShellAction::ReadBassAll,
    }
}

pub(super) fn run(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    use WorkbenchCommand as W;
    let usage = || {
        CommandError::usage(format!(
            "Usage: variax-workbench {}",
            command.spec().usage()
        ))
    };
    let (read, rest) = match (command, args) {
        (W::DeviceBassReadCurrent, args) => (Read::Current, args),
        (W::DeviceBassReadAll, args) => (Read::AllSlots, args),
        (W::DeviceBassReadSlot, [slot, args @ ..]) => {
            let slot = slot.to_str().ok_or_else(usage)?;
            (Read::Slot(stored_slot(slot).ok_or_else(usage)?), args)
        }
        _ => return Err(usage()),
    };
    let [output, flags @ ..] = rest else {
        return Err(usage());
    };
    let (consent, unit) = match flags {
        [yes] if yes == "--yes" => (true, None),
        [yes, flag, unit] if yes == "--yes" && flag == "--unit" => {
            (true, Some(unit.to_str().ok_or_else(usage)?))
        }
        [flag, unit, yes] if flag == "--unit" && yes == "--yes" => {
            (true, Some(unit.to_str().ok_or_else(usage)?))
        }
        [] => (false, None),
        _ => return Err(usage()),
    };
    if consent {
        super::require_native_devices()?;
    }
    let _log = crate::session_log::start(crate::output_paths::log());
    let trace = Operation::begin(Endpoint::Variax);
    if !consent {
        record(&trace, read, ShellInput::Cli, Disposition::Blocked);
        return Err(CommandError::refused(super::CONSENT));
    }
    let count = read_to_file(
        read,
        Target::Unit(unit),
        Path::new(output),
        ShellInput::Cli,
        &trace,
        || false,
    )
    .map_err(CommandError::refused)?;
    crate::outputln!("Saved {count} Variax Bass blocks.")?;
    Ok(())
}

fn stored_slot(text: &str) -> Option<BassSlot> {
    let index = u8::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16).ok()?;
    BassSlot::stored(index)
}

#[derive(Debug, PartialEq, Eq)]
struct WriteRequest<'a> {
    write: Write,
    capture: &'a Path,
    from: Option<BassSlot>,
    unit: Option<&'a str>,
    yes: bool,
    confirm: bool,
}

fn parse_write(command: WorkbenchCommand, args: &[OsString]) -> Option<WriteRequest<'_>> {
    let [what, capture, options @ ..] = args else {
        return None;
    };
    let what = what.to_str()?;
    let write = match (command, what) {
        (WorkbenchCommand::DeviceBassStore, _) => {
            Write::Store(stored_slot(what).filter(|slot| !slot.is_factory())?)
        }
        (WorkbenchCommand::DeviceBassLiveEdit, "filters") => Write::Live(LivePart::Filters),
        (WorkbenchCommand::DeviceBassLiveEdit, "levels") => Write::Live(LivePart::Levels),
        (WorkbenchCommand::DeviceBassLiveEdit, "enables") => Write::Live(LivePart::Enables),
        _ => return None,
    };
    if capture.is_empty() || capture.as_encoded_bytes().starts_with(b"-") {
        return None;
    }
    let mut request = WriteRequest {
        write,
        capture: Path::new(capture),
        from: None,
        unit: None,
        yes: false,
        confirm: false,
    };
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.to_str()? {
            "--from" if request.from.is_none() => {
                let slot = options.next()?.to_str()?;
                request.from = Some(if slot.eq_ignore_ascii_case("7f") {
                    BassSlot::CURRENT
                } else {
                    stored_slot(slot)?
                });
            }
            "--unit" if request.unit.is_none() => {
                request.unit = Some(
                    options
                        .next()?
                        .to_str()
                        .filter(|id| !id.is_empty() && !id.starts_with('-'))?,
                );
            }
            "--yes" if !request.yes => request.yes = true,
            "--confirm" if !request.confirm => request.confirm = true,
            _ => return None,
        }
    }
    Some(request)
}

pub(super) fn run_write(command: WorkbenchCommand, args: &[OsString]) -> Result<(), CommandError> {
    let request = parse_write(command, args).ok_or_else(|| {
        CommandError::usage(format!(
            "Usage: variax-workbench {}",
            command.spec().usage()
        ))
    })?;
    let consent = request.yes && request.confirm;
    if consent {
        super::require_native_devices()?;
    }
    let _log = crate::session_log::start(crate::output_paths::log());
    let trace = Operation::begin(Endpoint::Variax);
    let block = if consent {
        load_block(request.capture, request.write, request.from)
    } else {
        Err(WRITE_CONSENT.into())
    }
    .map_err(|reason| {
        record_action(
            &trace,
            request.write.action(),
            ShellInput::Cli,
            Disposition::Blocked,
        );
        CommandError::refused(reason)
    })?;
    let message = write_block(
        request.write,
        &block,
        Target::Unit(request.unit),
        ShellInput::Cli,
        &trace,
        || false,
    )
    .map_err(CommandError::refused)?;
    crate::outputln!("{message}")?;
    Ok(())
}

pub fn read_to_file(
    read: Read,
    target: Target<'_>,
    output: &Path,
    input: ShellInput,
    trace: &Operation,
    stopping: impl Fn() -> bool,
) -> Result<usize, String> {
    if !available(read) {
        record(trace, read, input, Disposition::Blocked);
        return Err("This Variax Bass read is unavailable in this build.".into());
    }
    if output.try_exists().map_err(|error| error.to_string())? {
        record(trace, read, input, Disposition::Blocked);
        return Err("Choose a new file for the Variax Bass capture.".into());
    }
    record(trace, read, input, Disposition::Accepted);
    let result = run_if_unlocked(Gate::OsDiscovery, || {
        run_if_unlocked(Gate::IdentityRequest, || {
            run_if_unlocked(Gate::CurrentSettingsRead, || match read {
                Read::Current => capture(read, target, output, trace, input, &stopping),
                _ => run_if_unlocked(Gate::FullBackupRead, || {
                    capture(read, target, output, trace, input, &stopping)
                }),
            })
        })
    });
    record(trace, read, input, finished(result.is_ok(), stopping()));
    trace.finished(result.is_ok());
    result
}

/// Take the block to write from a capture made by the Bass reads. Without
/// `from`, use its only block or, for a store, the block of the same slot.
pub fn load_block(path: &Path, write: Write, from: Option<BassSlot>) -> Result<BassBlock, String> {
    let mut blocks = load_capture(path)?;
    let wanted = match (from, write) {
        (Some(slot), _) => Some(slot),
        (None, Write::Store(slot)) if blocks.len() > 1 => Some(slot),
        _ => None,
    };
    let index = match wanted {
        Some(slot) => blocks
            .iter()
            .position(|block| block.slot() == slot)
            .ok_or_else(|| format!("This capture has no sound from {slot}."))?,
        None if blocks.len() == 1 => 0,
        None => return Err("Choose a capture with one sound.".into()),
    };
    let block = blocks.swap_remove(index);
    match write.refusal(&block) {
        Some(reason) => Err(reason.into()),
        None => Ok(block),
    }
}

/// Write one admitted block to the selected bass and describe the result.
pub fn write_block(
    write: Write,
    block: &BassBlock,
    target: Target<'_>,
    input: ShellInput,
    trace: &Operation,
    stopping: impl Fn() -> bool,
) -> Result<String, String> {
    let refusal = if write.available() {
        write.refusal(block)
    } else {
        Some("This Variax Bass write is unavailable in this build.")
    };
    if let Some(reason) = refusal {
        record_action(trace, write.action(), input, Disposition::Blocked);
        return Err(reason.into());
    }
    record_action(trace, write.action(), input, Disposition::Accepted);
    let result = run_if_unlocked(Gate::OsDiscovery, || {
        run_if_unlocked(Gate::IdentityRequest, || {
            let send = || send(write, block, target, trace, input, &stopping);
            match write {
                Write::Live(_) => run_if_unlocked(Gate::EditBufferWrite, send),
                // A store reads its slot back.
                Write::Store(_) => run_if_unlocked(Gate::CurrentSettingsRead, || {
                    run_if_unlocked(Gate::FullBackupRead, || {
                        run_if_unlocked(Gate::StoreRestore, send)
                    })
                }),
            }
        })
    });
    let disposition = finished(result.is_ok(), stopping());
    record_action(trace, write.action(), input, disposition);
    trace.finished(result.is_ok());
    result
}

fn finished(succeeded: bool, stopping: bool) -> Disposition {
    if succeeded {
        Disposition::Applied
    } else if stopping {
        Disposition::Cancelled
    } else {
        Disposition::Failed
    }
}

fn record(trace: &Operation, read: Read, input: ShellInput, disposition: Disposition) {
    record_action(trace, action(read), input, disposition);
}

fn record_action(trace: &Operation, id: ShellAction, input: ShellInput, disposition: Disposition) {
    trace.ui(
        Control::ShellCommand,
        UiAction::ShellCommand { id, input },
        disposition,
    );
}

pub fn print_write_help() -> Result<(), CommandError> {
    crate::outputln!(
        "{WRITE_CONSENT}\nUse a capture saved by the Variax Bass reads. --from HEX_SLOT takes one sound from a capture with several; 7F is the active sound. A store replaces a user slot (40–57), waits for the bass to accept it and reads the slot back. A live edit changes only the active sound until the next program change. Use --unit ID from 'device list' when several match. Read all slots to a file before the first store."
    )?;
    Ok(())
}

fn send(
    write: Write,
    block: &BassBlock,
    target: Target<'_>,
    trace: &Operation,
    input: ShellInput,
    stopping: &impl Fn() -> bool,
) -> Result<String, String> {
    super::require_native_devices().map_err(|error| error.detail)?;
    #[cfg(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    {
        let _cancellation = if matches!(input, ShellInput::Cli) {
            Some(super::native::Cancellation::install().map_err(|error| error.detail)?)
        } else {
            None
        };
        super::workflow::bass::write(write, block, target, trace, stopping)?;
        Ok(write.done())
    }
    #[cfg(not(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", windows)
    )))]
    {
        let _ = (write, block, target, trace, input, stopping);
        Err("Variax Bass writes require a supported USB build.".into())
    }
}

fn capture(
    read: Read,
    target: Target<'_>,
    output: &Path,
    trace: &Operation,
    input: ShellInput,
    stopping: &impl Fn() -> bool,
) -> Result<usize, String> {
    super::require_native_devices().map_err(|error| error.detail)?;
    #[cfg(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    {
        let _cancellation = if matches!(input, ShellInput::Cli) {
            Some(super::native::Cancellation::install().map_err(|error| error.detail)?)
        } else {
            None
        };
        super::workflow::bass::capture(read, target, output, trace, stopping)
    }
    #[cfg(not(all(
        not(any(test, feature = "test-support")),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", windows)
    )))]
    {
        let _ = (read, target, output, trace, input, stopping);
        Err("Variax Bass reads require a supported USB build.".into())
    }
}

#[cfg(any(
    test,
    all(
        not(feature = "test-support"),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", windows)
    )
))]
pub(super) fn save_capture(
    path: &Path,
    blocks: &[line6_devices::family::variax::bass::BassBlock],
) -> Result<(), String> {
    #[derive(serde::Serialize)]
    struct Block<'a> {
        member: u16,
        slot: u8,
        words: &'a [u32],
    }

    #[derive(serde::Serialize)]
    struct Capture<'a> {
        version: u8,
        blocks: Vec<Block<'a>>,
    }

    let capture = Capture {
        version: 1,
        blocks: blocks
            .iter()
            .map(|block| Block {
                member: block.member(),
                slot: block.slot().value(),
                words: block.words(),
            })
            .collect(),
    };
    let bytes = serde_json::to_vec(&capture).map_err(|error| error.to_string())?;
    crate::document::save_new(path, &bytes)
}

/// Read a capture written by [`save_capture`]. Every block must be complete
/// and match its checksum.
fn load_capture(path: &Path) -> Result<Vec<BassBlock>, String> {
    #[derive(serde::Deserialize)]
    struct Block {
        member: u16,
        slot: u8,
        words: Vec<u32>,
    }

    #[derive(serde::Deserialize)]
    struct Capture {
        version: u8,
        blocks: Vec<Block>,
    }

    let invalid = |detail: String| format!("This is not a Variax Bass capture: {detail}");
    let size = std::fs::metadata(path)
        .map_err(|error| error.to_string())?
        .len();
    if size > CAPTURE_LIMIT {
        return Err(invalid("the file is too large.".into()));
    }
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let capture: Capture =
        serde_json::from_slice(&bytes).map_err(|error| invalid(error.to_string()))?;
    if capture.version != 1 {
        return Err(invalid(format!("unknown version {}.", capture.version)));
    }
    capture
        .blocks
        .into_iter()
        .map(|block| {
            let slot = if block.slot == BassSlot::CURRENT.value() {
                BassSlot::CURRENT
            } else {
                BassSlot::stored(block.slot)
                    .ok_or_else(|| invalid(format!("unknown slot {:02X}.", block.slot)))?
            };
            BassBlock::from_words(block.member, slot, block.words)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use line6_devices::family::variax::bass::{LOCKING_ENABLE, block_words};

    #[test]
    fn capture_preserves_words_and_refuses_to_replace() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("bass.json");
        let slot = BassSlot::CURRENT;
        let block = BassBlock::from_words(2, slot, vec![0; block_words(2).unwrap()]).unwrap();
        save_capture(&path, std::slice::from_ref(&block)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let capture: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(capture["version"], 1);
        assert_eq!(capture["blocks"][0]["member"], 2);
        assert_eq!(capture["blocks"][0]["slot"], 127);
        assert_eq!(
            capture["blocks"][0]["words"],
            serde_json::json!(block.words())
        );
        assert!(save_capture(&path, &[]).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    const OPEN: WritePaths = WritePaths {
        store: true,
        live: true,
    };

    fn slot(index: u8) -> BassSlot {
        BassSlot::stored(index).unwrap()
    }

    fn block(slot: BassSlot, enables: u32) -> BassBlock {
        let mut words = vec![0; block_words(6).unwrap()];
        words[1] = enables;
        words[1266..1272].fill(0x20_2020);
        words[1266] = 0x46_5254;
        words[1274] = words.iter().sum::<u32>() & 0xff_ffff;
        BassBlock::from_words(6, slot, words).unwrap()
    }

    fn args(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_saved_capture_gives_the_block_a_write_names() {
        let directory = tempfile::tempdir().unwrap();
        let many = directory.path().join("many.json");
        let first = block(slot(0x40), 0xa0);
        let second = block(slot(0x58), 0xa1);
        save_capture(&many, &[first.clone(), second.clone()]).unwrap();
        let store = |index| Write::Store(slot(index));
        assert_eq!(load_block(&many, store(0x40), None), Ok(first));
        // A factory sound can be copied to a user slot when it is named.
        assert_eq!(
            load_block(&many, store(0x57), Some(slot(0x58))),
            Ok(second.clone())
        );
        assert!(
            load_block(&many, store(0x57), None)
                .unwrap_err()
                .contains("no sound from U12 red")
        );
        let live = Write::Live(LivePart::Filters);
        assert!(load_block(&many, live, None).is_err());
        assert_eq!(load_block(&many, live, Some(slot(0x58))), Ok(second));

        // The power-on value of the active buffer is refused before any access.
        let current = directory.path().join("current.json");
        let locked = block(BassSlot::CURRENT, LOCKING_ENABLE);
        save_capture(&current, std::slice::from_ref(&locked)).unwrap();
        assert!(
            load_block(&current, store(0x57), None)
                .unwrap_err()
                .contains("locks the bass")
        );
        assert!(load_block(&current, Write::Live(LivePart::Enables), None).is_err());
        assert_eq!(load_block(&current, live, None), Ok(locked));

        for (name, text) in [
            ("empty.json", r#"{"version":1,"blocks":[]}"#),
            ("version.json", r#"{"version":2,"blocks":[]}"#),
            (
                "slot.json",
                r#"{"version":1,"blocks":[{"member":6,"slot":1,"words":[0]}]}"#,
            ),
            ("other.json", "{}"),
        ] {
            let path = directory.path().join(name);
            std::fs::write(&path, text).unwrap();
            assert!(load_block(&path, store(0x40), None).is_err(), "{name}");
        }
        // One changed word no longer matches the checksum.
        let damaged = directory.path().join("damaged.json");
        let text = std::fs::read_to_string(&many).unwrap();
        std::fs::write(&damaged, text.replacen("160", "161", 1)).unwrap();
        assert!(
            load_block(&damaged, store(0x40), None)
                .unwrap_err()
                .contains("checksum")
        );
    }

    #[test]
    fn writes_stay_unavailable_while_their_switches_are_closed() {
        let block = block(slot(0x40), 0xa0);
        let trace = Operation::begin(Endpoint::Variax);
        let attempt = |write| {
            write_block(
                write,
                &block,
                Target::Unit(None),
                ShellInput::Cli,
                &trace,
                || false,
            )
            .unwrap_err()
        };
        let writes = [Write::Store(slot(0x57))]
            .into_iter()
            .chain(LivePart::ALL.map(Write::Live));
        assert!(!any_write_available());
        for write in writes {
            assert!(!write.available());
            assert!(attempt(write).contains("unavailable in this build"));
            let open = OPEN.with(|| {
                assert!(write.available() && any_write_available());
                attempt(write)
            });
            assert_eq!(open, super::super::TEST_DEVICE_REFUSAL);
        }
        let store_only = WritePaths {
            store: true,
            live: false,
        };
        store_only.with(|| {
            assert!(Write::Store(slot(0x40)).available());
            assert!(!Write::Live(LivePart::Levels).available());
        });
    }

    #[test]
    fn write_commands_name_one_target_and_need_both_consents() {
        use WorkbenchCommand::{DeviceBassLiveEdit as Live, DeviceBassStore as Store};
        let values = args(&[
            "57",
            "all.json",
            "--from",
            "7f",
            "--yes",
            "--unit",
            "a",
            "--confirm",
        ]);
        assert_eq!(
            parse_write(Store, &values),
            Some(WriteRequest {
                write: Write::Store(slot(0x57)),
                capture: Path::new("all.json"),
                from: Some(BassSlot::CURRENT),
                unit: Some("a"),
                yes: true,
                confirm: true,
            })
        );
        for (name, part) in [
            ("filters", LivePart::Filters),
            ("levels", LivePart::Levels),
            ("enables", LivePart::Enables),
        ] {
            let values = args(&[name, "one.json"]);
            assert_eq!(parse_write(Live, &values).unwrap().write, Write::Live(part));
        }
        for (command, values) in [
            (Store, &["58", "a.json"][..]),
            (Store, &["7f", "a.json"]),
            (Store, &["3f", "a.json"]),
            (Store, &["40"]),
            (Store, &["40", "--yes"]),
            (Store, &["40", "a.json", "--from", "3f"]),
            (Store, &["40", "a.json", "--yes", "--yes"]),
            (Store, &["filters", "a.json"]),
            (Live, &["40", "a.json"]),
            (Live, &["pickups", "a.json"]),
        ] {
            assert_eq!(parse_write(command, &args(values)), None, "{values:?}");
        }
    }
}
