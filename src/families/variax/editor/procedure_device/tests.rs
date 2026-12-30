use super::*;
use line6_devices::{
    gate::{GatePolicy, Operation},
    session::{Link, Path, Quiet, RouteClass},
};
use std::{
    collections::VecDeque,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use variax_workbench::variax_live_buffer::{Previous, send_on};

const HEADER: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0];
const BRIDGE_ON: &[u8] = &[0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7];
const BRIDGE_OFF: &[u8] = &[0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7];
const ACK: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 4, 0x71, 0xf7];
const NAME: &str = "Original";

#[test]
fn editor_store_prepares_models_and_bank_only_writes_without_a_backup() {
    use variax_workbench::variax_device_sync::{Action, prepare_stores};

    let root = tempfile::tempdir().unwrap();
    let preferences = root.path().join("editor-preferences.txt");
    let target = Target {
        position: Preset::new(0, 0).unwrap(),
        model: PresetFile::default_legacy_model().unwrap(),
    };
    let models = std::slice::from_ref(&target);
    for action in [Action::WriteSelected, Action::Sync] {
        assert!(
            prepare_stores(action, None, &[], || Ok(()))
                .unwrap()
                .unwrap()
                .is_empty()
        );
        if variax_workbench::variax_live_buffer::editor_math_profile_allowed() {
            assert_eq!(
                prepare_stores(action, Some(&preferences), models, || Ok(()))
                    .unwrap()
                    .unwrap()
                    .len(),
                1
            );
        }
    }
    assert!(
        prepare_stores(Action::ReadUnmodified, None, models, || {
            panic!("read-only tasks do not prepare writes");
        })
        .unwrap()
        .is_none()
    );
}

fn guitar(payload: &[u8]) -> Vec<u8> {
    [HEADER, payload, &[0xf7]].concat()
}

fn nibbles(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[a, b, c]| [c & 15, c >> 4, b & 15, b >> 4, a & 15, a >> 4])
        .collect()
}

#[derive(Default)]
struct Wire {
    route: Option<RouteClass>,
    expected: VecDeque<(Vec<u8>, Vec<u8>)>,
    inbox: VecDeque<Vec<u8>>,
    time: Duration,
    pauses: Vec<Duration>,
    upload_ended: Option<Duration>,
    store_delays: Vec<Duration>,
    whole_packets: bool,
}

impl Wire {
    fn for_recording() -> Self {
        Self {
            whole_packets: true,
            ..Self::default()
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.reply(bytes, &[]);
    }

    fn reply(&mut self, bytes: &[u8], response: &[u8]) {
        self.expected.push_back((bytes.into(), response.into()));
    }

    fn wrapped(&mut self, bytes: &[u8]) {
        self.send(HEADER);
        self.send(bytes);
        self.send(&[0xf7]);
    }

    fn metadata(&mut self, image: &Image) {
        for (start, address) in [(851, [3, 5, 3]), (883, [3, 7, 3])] {
            let request = guitar(&[
                0x3c, 0, 2, 0, 0, 0, 0, address[0], address[1], address[2], 0, 0, 0,
            ]);
            let data = nibbles(&image[start * 3..(start + 32) * 3]);
            self.reply(&request, &guitar(&[&[0x3c], data.as_slice()].concat()));
        }
    }

    fn enter_editor(&mut self) {
        self.send(BRIDGE_ON);
        self.send(&guitar(&[0x2a, 1]));
    }

    fn leave_editor(&mut self) {
        self.send(&guitar(&[0x2a, 0]));
        self.send(BRIDGE_OFF);
    }

    fn enter_block(&mut self) {
        self.send(BRIDGE_ON);
        self.wrapped(&[0x2a, 1]);
        self.wrapped(&[0x4c, 1]);
    }

    fn leave_block(&mut self) {
        self.wrapped(&[0x4c, 0]);
        self.wrapped(&[0x2a, 0]);
        self.send(BRIDGE_OFF);
    }

    fn upload(&mut self, image: &Image) {
        let data = nibbles(image);
        let message = guitar(&[&[0x43, 4, 4, 4, 0, 0, 0], data.as_slice()].concat());
        for chunk in message.chunks(256) {
            self.send(chunk);
        }
    }

    fn difference(&mut self) {
        // One changed word at address zero from the owner's difference fixture.
        self.send(HEADER);
        self.send(&[0x3b, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 6]);
        self.send(&[0xf7]);
    }

    fn run(
        &mut self,
        image: &Image,
        transition: Option<&Image>,
        previous: Option<&Previous>,
    ) -> Result<Image, String> {
        let mut log = Quiet;
        let mut session = Session::new(&mut *self, &EditOnly, &mut log);
        let result = send_on(&mut session, NAME, image, transition, previous, || false);
        assert!(self.expected.is_empty(), "missing requests");
        assert!(self.inbox.is_empty(), "unconsumed reply bytes");
        result
    }
}

impl Link for Wire {
    fn path(&self) -> Path {
        Path::VariaxViaPodxt
    }

    fn route_class(&self) -> RouteClass {
        self.route.unwrap_or(RouteClass::Unspecified)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (expected, response) = self.expected.pop_front().expect("unexpected request");
        assert_eq!(bytes, expected);
        if bytes.len() > 8 && bytes.last() == Some(&0xf7) {
            self.upload_ended = Some(self.time);
        }
        if matches!(bytes, [0x61, _]) {
            self.store_delays
                .push(self.time - self.upload_ended.take().expect("full upload"));
        }
        let packet = if self.whole_packets { usize::MAX } else { 16 };
        self.inbox
            .extend(response.chunks(packet).map(<[u8]>::to_vec));
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        let packet = self.inbox.pop_front();
        if packet.is_none()
            && self.route.is_some()
            && timeout == crate::editor::variax_panel::held::EDITOR_RECEIVE_WAIT
        {
            // Give the test driver time to submit commands before moving the
            // scripted operation clock.
            thread::sleep(Duration::from_millis(1));
            return Ok(None);
        }
        self.time += if packet.is_some() {
            Duration::from_millis(4)
        } else {
            timeout
        };
        Ok(packet)
    }

    fn elapsed(&self) -> Duration {
        self.time
    }

    fn pause(&mut self, duration: Duration) {
        self.time += duration;
        self.pauses.push(duration);
    }
}

struct EditOnly;

impl GatePolicy for EditOnly {
    fn allows(&self, operation: Operation) -> bool {
        matches!(
            operation,
            Operation::VariaxRead | Operation::VariaxEditBufferWrite
        )
    }
}

fn image(first: u8) -> Image {
    let mut image = [0; procedures::PROGRAM_BYTES];
    image[0] = first;
    let start = procedures::METADATA.start;
    image[start..start + 18].fill(b' ');
    image[start..start + NAME.len()].copy_from_slice(NAME.as_bytes());
    procedures::set_firmware_checksum(&mut image);
    image
}

#[test]
fn manual_full_send_uploads_once() {
    let mut wire = Wire::default();
    let image = image(1);
    wire.enter_editor();
    wire.upload(&image);
    wire.leave_editor();
    assert_eq!(wire.run(&image, None, None).unwrap(), image);
}

#[test]
fn difference_uses_the_sent_baseline_without_waiting_for_ack() {
    let mut wire = Wire::default();
    let previous = Previous {
        image: Box::new(image(1)),
        tuning_transition: false,
    };
    let next = image(102);
    let mut sent = next;
    sent[3273..].copy_from_slice(&previous.image[3273..]);
    wire.enter_editor();
    wire.difference();
    wire.leave_editor();
    assert_eq!(wire.run(&next, None, Some(&previous)).unwrap(), sent);
    assert_eq!(wire.time, Duration::from_millis(1100));
}

#[test]
fn tuning_transition_sends_difference_then_full_upload_without_ack() {
    let mut wire = Wire::default();
    let previous = Previous {
        image: Box::new(image(1)),
        tuning_transition: true,
    };
    let muted = image(102);
    let next = image(103);
    wire.enter_editor();
    wire.difference();
    wire.upload(&next);
    wire.leave_editor();
    assert_eq!(
        wire.run(&next, Some(&muted), Some(&previous)).unwrap(),
        next
    );
    assert_eq!(wire.time, Duration::from_millis(1100));
}

#[derive(Default)]
struct Outgoing(Vec<Vec<u8>>);

impl Link for Outgoing {
    fn path(&self) -> Path {
        Path::VariaxViaPodxt
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.push(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
        panic!("ordinary editor sends have no reply wait")
    }

    fn elapsed(&self) -> Duration {
        Duration::ZERO
    }

    fn pause(&mut self, _: Duration) {}
}

#[test]
fn recalled_tuning_shifts_and_both_toggle_directions_use_the_held_editor_transcript() {
    use crate::editor::variax_panel::TUNING;
    use line6_devices::midi::{Assembler, Event};
    use variax_workbench::{
        bundle::BundleFile,
        host::ModelLibrary,
        variax_live_buffer::{prepare_recalled_send, prepare_send, render},
        variax_tuning::{PITCH, set_shifts},
    };

    if !matches!(
        variax_workbench::math::PROFILE,
        "pinned-glibc-corpus-v1" | "host-std-v1"
    ) {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let preferences = directory.path().join("preferences");
    let bundle = BundleFile::new_default_bundle().unwrap();
    let mut before = bundle.banks()[0].presets()[0].clone();
    before.set_enabled(TUNING, false).unwrap();
    set_shifts(&mut before, [0; 6], false).unwrap();
    let mut shifted = before.clone();
    set_shifts(&mut shifted, [-1; 6], false).unwrap();
    let (prepared, recalled) =
        prepare_recalled_send(Some(&preferences), &shifted, &before).unwrap();

    let mut log = Quiet;
    let mut session = Session::new(Outgoing::default(), &EditOnly, &mut log);
    let sent = prepared
        .send_connected(&mut session, Some(&recalled), None, || false)
        .unwrap();

    // #459 baseline. All six shifts occupy two metadata words.
    let shifts = 874 * 3..876 * 3;
    let encoded = nibbles(&sent[shifts.clone()]);
    let expected = guitar(
        &[
            &[0x3b, 2, 0, 0, 0, 0, 0, 10, 6, 3, 0, 0, 0],
            encoded.as_slice(),
        ]
        .concat(),
    );
    assert_eq!(expected.len() - 5, 27);
    assert_eq!(session.sent, [expected]);
    assert_eq!(sent[shifts.clone()], [0xff; 6]);
    assert_eq!(sent[..shifts.start], recalled.image[..shifts.start]);
    assert_eq!(sent[shifts.end..], recalled.image[shifts.end..]);

    let mut enabled = shifted.clone();
    enabled.set_enabled(TUNING, true).unwrap();
    let previous = Previous::new(Box::new(sent), &shifted, &enabled);
    let prepared = prepare_send(Some(&preferences), &enabled, Some(&previous)).unwrap();
    let sent = prepared
        .send_connected(&mut session, Some(&previous), None, || false)
        .unwrap();
    let mut assembler = Assembler::default();
    let frames: Vec<_> = session
        .link
        .0
        .iter()
        .flat_map(|chunk| assembler.feed(chunk).unwrap())
        .collect();
    let [Event::Sysex(shift), Event::Sysex(muted), Event::Sysex(full)] = frames.as_slice() else {
        panic!("expected disabled shift, muted transition and full upload");
    };
    assert_eq!((shift[6], muted[6], full[6]), (0x3b, 0x3b, 0x43));
    let models = ModelLibrary::built_in().unwrap();
    let mut muted_words = nibbles(previous.image.as_slice());
    let mut runs = muted[7..muted.len() - 1].as_chunks::<6>().0;
    let word_number = |word: &[u8; 6]| {
        word.iter()
            .rev()
            .fold(0, |value, digit| value * 16 + usize::from(*digit))
    };
    while let [count, start, rest @ ..] = runs {
        let (count, start) = (word_number(count), word_number(start));
        muted_words[start * 6..(start + count) * 6].copy_from_slice(rest[..count].as_flattened());
        runs = &rest[count..];
    }
    let checksum = muted_words.len() - 6;
    let expected_mute = nibbles(&render(&enabled, models, true).unwrap());
    assert_eq!(&muted_words[..checksum], &expected_mute[..checksum]);
    assert_eq!(&full[13..full.len() - 1], nibbles(&sent));
    assert_eq!(sent, render(&enabled, models, false).unwrap());

    // First string maps to the sixth DSP pitch-ratio word. Compare against
    // the same enabled model at zero shift to exercise the rendered pitch.
    let pitch = (0xaa0 / 4 + 5) * 3;
    let mut zero_shift = enabled.clone();
    zero_shift.set_parameter(TUNING, PITCH, 0, 0).unwrap();
    let unshifted = render(&zero_shift, models, false).unwrap();
    assert_ne!(&sent[pitch..][..3], &unshifted[pitch..][..3]);

    // Disable on the same held connection and keep the shift in the model.
    let previous = Previous::new(Box::new(sent), &enabled, &shifted);
    let prepared = prepare_send(Some(&preferences), &shifted, Some(&previous)).unwrap();
    session.link.0.clear();
    let sent = prepared
        .send_connected(&mut session, Some(&previous), None, || false)
        .unwrap();
    let mut assembler = Assembler::default();
    let frames: Vec<_> = session
        .link
        .0
        .iter()
        .flat_map(|chunk| assembler.feed(chunk).unwrap())
        .collect();
    let [Event::Sysex(muted), Event::Sysex(full)] = frames.as_slice() else {
        panic!("expected muted difference and one full upload on disable");
    };
    assert_eq!((muted[6], full[6]), (0x3b, 0x43));
    assert_eq!(&full[13..full.len() - 1], nibbles(&sent));
    assert_eq!(sent, render(&shifted, models, false).unwrap());
}

// Use the real renderer and encoder behind the editor's fake attachment.
#[derive(Default)]
pub(in crate::editor::variax_panel) struct TuningWire {
    writes: std::sync::Mutex<Vec<Vec<u8>>>,
}

impl super::super::live_edit::EditBufferDevice for TuningWire {
    fn send(
        &self,
        _: &Attachment,
        model: &PresetFile,
        baseline: Option<&EditBaseline>,
        _: &Arc<AtomicBool>,
    ) -> Result<Image, String> {
        let directory = tempfile::tempdir().unwrap();
        let preferences = directory.path().join("preferences");
        let recalled;
        let (prepared, previous) = match baseline {
            Some(EditBaseline::Recalled(model_before)) => {
                let (send, before) =
                    prepare_recalled_send(Some(&preferences), model, model_before)?;
                recalled = before;
                (send, Some(&recalled))
            }
            Some(EditBaseline::Sent(previous)) => (
                prepare_send(Some(&preferences), model, Some(previous))?,
                Some(previous),
            ),
            None => (prepare_send(Some(&preferences), model, None)?, None),
        };
        let mut log = Quiet;
        let mut session = Session::new(Outgoing::default(), &EditOnly, &mut log);
        let sent = prepared.send_connected(&mut session, previous, None, || false)?;
        self.writes.lock().unwrap().extend(session.sent);
        Ok(sent)
    }

    fn tone(&self, _: &Attachment, _: f32, _: &Arc<AtomicBool>) -> Result<(), String> {
        panic!("unexpected tone send")
    }

    fn program(
        &self,
        _: &Attachment,
        _: Preset,
        _: &Arc<AtomicBool>,
    ) -> Result<ProgramSend, String> {
        panic!("unexpected selection")
    }

    fn get(&self, _: &Attachment, _: &Arc<AtomicBool>) -> Result<PresetFile, String> {
        panic!("unexpected read")
    }
}

impl TuningWire {
    pub(in crate::editor::variax_panel) fn assert_no_writes(&self) {
        assert!(self.writes.lock().unwrap().is_empty());
    }

    pub(in crate::editor::variax_panel) fn assert_transition(&self, preset: &PresetFile) {
        use variax_workbench::{host::ModelLibrary, variax_live_buffer::render};

        let writes = std::mem::take(&mut *self.writes.lock().unwrap());
        let [muting, upload] = writes.as_slice() else {
            panic!("expected a muted difference and one full upload");
        };
        assert_eq!(muting[6], 0x3b);
        let image = render(preset, ModelLibrary::built_in().unwrap(), false).unwrap();
        assert_eq!(
            *upload,
            guitar(&[&[0x43, 4, 4, 4, 0, 0, 0], nibbles(&image).as_slice()].concat())
        );
    }
}

#[test]
fn tone_position_sends_only_cc_79_with_truncated_scaling() {
    let mut wire = Wire::default();
    wire.enter_editor();
    wire.send(&[0xb0, 79, 63]);
    wire.leave_editor();
    variax_workbench::variax_live_buffer::send_tone(
        &mut Session::new(&mut wire, &EditOnly, &mut Quiet),
        0.5,
        || false,
    )
    .unwrap();
    assert!(wire.expected.is_empty());
    assert_eq!(wire.time, Duration::from_millis(1100));
}

#[test]
fn unchanged_render_sends_nothing() {
    let mut wire = Wire::default();
    let previous = Previous {
        image: Box::new(image(1)),
        tuning_transition: false,
    };
    assert_eq!(
        wire.run(&previous.image, None, Some(&previous)).unwrap(),
        *previous.image
    );
    assert_eq!(wire.time, Duration::ZERO);
}

#[test]
fn get_reads_two_metadata_spans_without_pc_or_retry() {
    let mut wire = Wire::default();
    wire.enter_editor();
    wire.metadata(&image(1));
    wire.leave_editor();
    let mut log = Quiet;
    let mut session = Session::new(&mut wire, &EditOnly, &mut log);
    assert_eq!(
        get_on(&mut session, &AtomicBool::new(false))
            .unwrap()
            .name(),
        NAME
    );
    assert!(wire.expected.is_empty() && wire.inbox.is_empty());

    let mut wire = Wire::default();
    wire.enter_editor();
    wire.send(&guitar(&[0x3c, 0, 2, 0, 0, 0, 0, 3, 5, 3, 0, 0, 0]));
    wire.leave_editor();
    let mut session = Session::new(&mut wire, &EditOnly, &mut log);
    assert!(get_on(&mut session, &AtomicBool::new(false)).is_err());
    assert!(wire.expected.is_empty());
    assert_eq!(wire.time, Duration::from_millis(3600));
}

#[test]
fn get_uses_the_held_route_with_the_same_metadata_reads_on_linux_and_macos() {
    use crate::editor::variax_panel::refresh::tests::{
        verified_rig_with_registry_id, verified_tab_for,
    };
    use std::{thread, time::Instant};
    use variax_workbench::device_stream::VariaxFollowPolicy;

    let device = EditorDevice::new(None);
    let held = Arc::new(Held::default());
    let tab = verified_tab_for(&mut verified_rig_with_registry_id(Some(123)));
    let mut attachment = Attachment::verified(&tab).unwrap();
    assert_eq!(attachment.route_class(), RouteClass::MacVariaxViaPodxtUsb);
    assert!(device.supports_get(&attachment));
    attachment.held = Some(held.clone());

    let read_on = |route| {
        let mut wire = Wire {
            route: Some(route),
            ..Wire::default()
        };
        wire.reply(
            &line6_devices::identity::REQUEST,
            &variax_workbench::identity_stage::guitar_reply(),
        );
        wire.enter_editor();
        wire.metadata(&image(1));
        wire.leave_editor();

        let cancel = Arc::new(AtomicBool::new(false));
        let model = thread::scope(|scope| {
            let connection = scope.spawn(|| {
                let mut quiet = Quiet;
                let mut session =
                    Session::new(&mut wire as &mut dyn Link, &VariaxFollowPolicy, &mut quiet);
                let stopping = || cancel.load(Ordering::Acquire);
                variax::with_editor_connection(
                    &mut session,
                    stopping,
                    || panic!("scripted cleanup failed"),
                    |miss| panic!("scripted identity failed: {miss:?}"),
                    |session| held.serve(session, &stopping, |_| {}),
                )
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while !held.ready() && !connection.is_finished() && Instant::now() < deadline {
                thread::yield_now();
            }
            let model = device.get(&attachment, &cancel);
            cancel.store(true, Ordering::Release);
            connection.join().unwrap().unwrap();
            model.unwrap()
        });
        assert!(wire.expected.is_empty() && wire.inbox.is_empty());
        model
    };

    let linux = read_on(RouteClass::LinuxVariaxViaPodxtUsb);
    let macos = read_on(RouteClass::MacVariaxViaPodxtUsb);
    assert_eq!(linux.name(), NAME);
    assert_eq!(macos.as_bytes(), linux.as_bytes());
    let windows = read_on(RouteClass::WindowsVariaxViaPodxtUsb);
    assert_eq!(windows.as_bytes(), linux.as_bytes());
}

struct LibraryOnly;

impl GatePolicy for LibraryOnly {
    fn allows(&self, operation: Operation) -> bool {
        matches!(
            operation,
            Operation::VariaxRead | Operation::VariaxPresetSwitch | Operation::VariaxStoreRestore
        )
    }
}

impl Wire {
    fn store(&mut self, slot: u8, image: &Image, reply: &[u8]) {
        self.upload(image);
        self.send(HEADER);
        self.send(&[0x61, slot]);
        self.reply(&[0xf7], reply);
    }

    fn run_sync(&mut self, targets: &[Target], stores: Option<&[Image]>) -> (Report, Vec<String>) {
        let mut notes = Vec::new();
        let mut log = Quiet;
        let mut session = Session::new(&mut *self, &LibraryOnly, &mut log);
        let report = sync_on(
            &mut session,
            targets,
            stores,
            || false,
            |message| notes.push(message),
        );
        assert!(self.expected.is_empty(), "missing requests");
        assert!(self.inbox.is_empty(), "unconsumed reply bytes");
        (report, notes)
    }
}

fn target(slot: u8) -> Target {
    let mut model = PresetFile::default_legacy_model().unwrap();
    model.rename(NAME).unwrap();
    Target {
        position: line6_devices::family::variax::Preset::new(2, slot).unwrap(),
        model,
    }
}

#[test]
fn write_and_sync_use_one_dsp_block_and_ack_per_slot() {
    for count in [1, 2] {
        let mut wire = Wire::default();
        let targets = [target(0), target(1)];
        let stores = [1, 2].map(image);
        wire.enter_block();
        for (i, images) in stores[..count].iter().enumerate() {
            wire.store(14 - i as u8, images, ACK);
        }
        wire.leave_block();
        let (report, _) = wire.run_sync(&targets[..count], Some(&stores[..count]));
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(report.verified.len(), count);
        assert_eq!(wire.store_delays, vec![Duration::from_millis(100); count]);
    }
}

#[test]
fn write_and_sync_upload_edited_shifts_with_alternate_tuning_disabled() {
    use variax_workbench::{
        edit::TUNING,
        variax_device_sync::{Action, Batch, prepare_editor_stores},
        variax_live_buffer::editor_math_profile_allowed,
        variax_tuning::set_shifts,
    };

    if !editor_math_profile_allowed() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let preferences = root.path().join("editor-preferences.txt");
    let mut edited = target(0);
    edited.model.set_enabled(TUNING, false).unwrap();
    set_shifts(&mut edited.model, [-7, -3, -1, 2, 5, 9], false).unwrap();
    let targets = [edited];
    let batch = Batch {
        models: &targets,
        banks: &[],
        stores: None,
    };

    for action in [Action::WriteSelected, Action::Sync] {
        // GUI Write to Device and Sync share this preparation and store path.
        // The CLI uses the same candidate renderer and batch implementation.
        let stores = prepare_editor_stores(action, Some(&preferences), &batch, || Ok(()))
            .unwrap()
            .unwrap();
        let [upload] = stores.as_slice() else {
            panic!("expected one full-program candidate for {action:?}");
        };
        // Workbench metadata byte 68 is Enable. The next six signed bytes
        // are the stored shifts in string order (program words 874–875).
        let enable_byte = procedures::METADATA.start + 68;
        assert_eq!(
            &upload[enable_byte..enable_byte + 7],
            &[0, 0xf9, 0xfd, 0xff, 2, 5, 9],
            "{action:?}"
        );

        // The low-level store still requires the caller's store permission.
        let mut denied_wire = Wire::default();
        let denied = sync_on(
            &mut Session::new(&mut denied_wire, &EditOnly, &mut Quiet),
            &targets,
            Some(&stores),
            || false,
            |_| {},
        );
        assert!(denied.verified.is_empty());
        assert!(denied.error.unwrap().contains("VariaxStoreRestore"));

        let mut wire = Wire::default();
        wire.enter_block();
        wire.store(14, upload, ACK);
        wire.leave_block();
        let (report, _) = wire.run_sync(&targets, Some(&stores));
        assert!(report.error.is_none(), "{:?}: {:?}", action, report.error);
        assert_eq!(report.verified.len(), 1);
        assert_eq!(wire.store_delays, [Duration::from_millis(100)]);
    }
}

#[test]
fn silent_or_wrong_store_ack_stops_the_batch_without_resending() {
    let targets = [target(0), target(1), target(2)];
    let stores = [1, 2, 3].map(image);
    for (reply, wait) in [
        (&[][..], Duration::from_secs(15)),
        (
            &[0xf0, 0, 1, 0x0c, 7, 4, 0x4d, 0xf7][..],
            Duration::from_millis(4),
        ),
    ] {
        let mut wire = Wire::default();
        wire.enter_block();
        wire.store(14, &stores[0], ACK);
        wire.store(13, &stores[1], reply);
        wire.leave_block();
        let (report, _) = wire.run_sync(&targets, Some(&stores));
        assert_eq!(report.verified.len(), 1);
        assert!(report.store_unknown);
        assert!(report.error.unwrap().contains("Slot state is unknown"));
        assert_eq!(wire.time, Duration::from_millis(304) + wait);
    }
}

#[test]
fn read_unmodified_selects_and_reads_only_saved_metadata() {
    let mut wire = Wire::default();
    let target = target(1);
    let mut saved = image(0);
    let model_start = procedures::METADATA.start;
    saved[model_start..model_start + 18].fill(b' ');
    saved[model_start..model_start + 5].copy_from_slice(b"Saved");
    wire.enter_block();
    wire.send(&[0xc0, 68]);
    wire.metadata(&saved);
    wire.leave_block();
    let (report, _) = wire.run_sync(&[target], None);
    assert!(report.error.is_none(), "{:?}", report.error);
    let [(bank, slot, model)] = report.verified.as_slice() else {
        panic!("expected one model");
    };
    assert_eq!((*bank, *slot, model.name()), (2, 1, "Saved"));
}

impl Wire {
    fn with_held<R>(&mut self, run: impl FnOnce(Arc<Held>) -> R) -> R {
        self.route = Some(RouteClass::MacVariaxViaPodxtUsb);
        let held = Arc::new(Held::default());
        let stop = AtomicBool::new(false);
        let stopped = || stop.load(Ordering::Acquire);
        struct Stop<'a>(&'a AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        let result = thread::scope(|scope| {
            scope.spawn(|| {
                let mut log = Quiet;
                let mut session = Session::new(
                    self as &mut dyn Link,
                    &variax_workbench::device_stream::VariaxFollowPolicy,
                    &mut log,
                );
                held.serve(&mut session, &stopped, |_| {}).unwrap();
            });
            let _stop = Stop(&stop);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !held.ready() {
                assert!(Instant::now() < deadline, "holder did not start");
                thread::yield_now();
            }
            run(Arc::clone(&held))
        });
        assert!(self.expected.is_empty(), "missing requests");
        assert!(self.inbox.is_empty(), "unconsumed reply bytes");
        result
    }
}

#[test]
fn mac_library_route_reads_saved_metadata_and_refuses_stores_without_backup() {
    use super::super::{
        device_sync::{Action, execute},
        refresh::tests::{verified_rig_with_registry_id, verified_tab_for},
    };
    use variax_workbench::variax_device_sync::{BankTarget, Batch};

    let mut rig = verified_rig_with_registry_id(Some(984));
    let mut attachment = Attachment::verified(&verified_tab_for(&mut rig)).unwrap();
    assert_eq!(attachment.route_class(), RouteClass::MacVariaxViaPodxtUsb);
    let mut wire = Wire::default();
    let mut bank_reply = [0; 19];
    bank_reply[0] = 0x6d;
    bank_reply[1..11].copy_from_slice(b"Saved Bank");
    for _ in 0..2 {
        wire.wrapped(&[0x4c, 1]);
        wire.send(&[0xc0, 69]);
        wire.send(HEADER);
        wire.send(&[0x6d]);
        wire.reply(&[0xf7], &guitar(&bank_reply));
        wire.send(&[0xc0, 68]);
        wire.metadata(&image(0));
        wire.wrapped(&[0x4c, 0]);
    }
    wire.with_held(|held| {
        attachment.held = Some(held);
        let capture = super::super::diagnostics::TestCapture::open();
        let _capture_scope = capture.activate();
        let trace = super::super::diagnostics::begin();
        attachment.command_trace = Some(trace.clone());

        let models = [target(1)];
        let banks = [BankTarget {
            bank: 2,
            name: "Draft Bank".into(),
        }];
        let run = |action| {
            let (status, notices) = mpsc::channel();
            let report = execute(
                action,
                &attachment,
                None,
                Batch {
                    models: &models,
                    banks: if action == Action::ReadUnmodified {
                        &banks
                    } else {
                        &[]
                    },
                    stores: None,
                },
                None,
                &Arc::new(AtomicBool::new(false)),
                status,
            );
            (report, notices.try_iter().collect::<Vec<_>>())
        };
        for action in [Action::WriteSelected, Action::Sync] {
            let (report, notices) = run(action);
            assert!(
                report
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("local app data directory"))
            );
            assert!(report.verified.is_empty() && notices.is_empty());
        }
        for _ in 0..2 {
            let (report, notices) = run(Action::ReadUnmodified);
            assert!(report.error.is_none(), "{:?}", report.error);
            let [(bank, slot, model)] = report.verified.as_slice() else {
                panic!("expected one preset");
            };
            assert_eq!((*bank, *slot, model.name()), (2, 1, NAME));
            assert_eq!(report.bank_names, [(2, "Saved Bank".into())]);
            assert_eq!(notices.len(), 2);
        }
        let (_, records) = capture.finish();
        assert!(records.iter().any(|r| r["category"] == "transport"));
    });
}

#[test]
fn scoped_sync_standalone_transcript_and_release_match_on_linux_and_windows() {
    use line6_devices::session::LibrarySyncMode;
    use std::cell::Cell;
    use variax_workbench::variax_device_sync::{Action, Batch, sync_with_playback};

    for route in [
        RouteClass::LinuxVariaxUsbInterface,
        RouteClass::WindowsVariaxUsbInterface,
    ] {
        assert_eq!(
            route.capabilities().library_sync,
            Some(LibrarySyncMode::Scoped)
        );
        for release_fails in [false, true] {
            let mut wire = Wire {
                route: Some(route),
                ..Wire::default()
            };
            wire.reply(
                &line6_devices::identity::REQUEST,
                &variax_workbench::identity_stage::guitar_reply(),
            );
            let models = [target(0), target(1)];
            let stores = [image(1), image(2)];
            wire.wrapped(&[0x2a, 1]);
            wire.wrapped(&[0x4c, 1]);
            wire.store(14, &stores[0], ACK);
            wire.store(13, &stores[1], ACK);
            wire.wrapped(&[0x4c, 0]);
            wire.wrapped(&[0x2a, 0]);

            let released = Cell::new(false);
            let report = run_scoped_sync_session(
                &mut wire,
                &AtomicBool::new(false),
                Action::Sync,
                false,
                Rows::of(&models, &[]),
                |session| {
                    let report = sync_with_playback(
                        session,
                        Batch {
                            models: &models,
                            banks: &[],
                            stores: Some(&stores),
                        },
                        None,
                        || false,
                        |_| {},
                    );
                    assert!(report.error.is_none(), "{route:?}: {:?}", report.error);
                    assert_eq!(report.verified.len(), 2);
                    Ok(report)
                },
                |wire| {
                    assert!(wire.expected.is_empty() && wire.inbox.is_empty());
                    assert_eq!(wire.store_delays, [Duration::from_millis(100); 2]);
                    released.set(true);
                    if release_fails {
                        Err("Fake checked release failed.".into())
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(released.get());
            if release_fails {
                assert_eq!(
                    report.err().as_deref(),
                    Some("Fake checked release failed.")
                );
            } else {
                assert!(report.is_ok());
            }
        }
    }
}

#[test]
fn mac_held_library_writes_match_scoped_ack_only_bytes() {
    use variax_workbench::variax_device_sync::{Batch, sync_connected};

    for (count, final_reply, verified) in [(1, ACK, 1), (2, ACK, 2), (2, &[][..], 1)] {
        let mut wire = Wire::default();
        let targets = [target(0), target(1)];
        let stores = [1, 2].map(image);
        wire.wrapped(&[0x4c, 1]);
        for (slot, candidate) in stores[..count].iter().enumerate() {
            let reply = if slot + 1 == count { final_reply } else { ACK };
            wire.store(14 - slot as u8, candidate, reply);
        }
        wire.wrapped(&[0x4c, 0]);
        let report = wire.with_held(|held| {
            // Exercise the procedure with a fake write policy. The real action
            // switch is checked separately through the production dispatch.
            held.exchange(
                LibraryOnly,
                &Arc::new(AtomicBool::new(false)),
                None,
                move |session, stopping| {
                    Ok(sync_connected(
                        session,
                        Batch {
                            models: &targets[..count],
                            banks: &[],
                            stores: Some(&stores[..count]),
                        },
                        None,
                        stopping,
                        |_| {},
                    ))
                },
            )
            .unwrap()
        });
        if final_reply.is_empty() {
            assert!(report.store_unknown);
            assert!(report.error.unwrap().contains("Slot state is unknown"));
        } else {
            assert!(report.error.is_none(), "{:?}", report.error);
        }
        assert_eq!(report.verified.len(), verified);
        assert_eq!(wire.store_delays, vec![Duration::from_millis(100); count]);
    }
}

#[test]
fn sync_write_reselects_after_stop_but_skips_post_task_playback() {
    use line6_devices::{
        gate::Operation,
        session::{Observation, Outcome, Stage, with_observer},
    };
    use std::{cell::Cell, rc::Rc};
    use variax_workbench::variax_device_sync::{Batch, TaskPlayback, sync_with_playback};

    for route in [
        RouteClass::LinuxVariaxViaPodxtUsb,
        RouteClass::MacVariaxViaPodxtUsb,
    ] {
        for (stop, fail, recalls) in [(true, false, 1), (false, false, 2), (false, true, 0)] {
            let mut wire = Wire {
                route: Some(route),
                ..Wire::default()
            };
            let targets = [target(0), target(1)];
            let images = [image(1), image(2)];
            let playing = &targets[0];
            let playback =
                TaskPlayback::prepare(None, &playing.model, Some(playing.position), true).unwrap();
            wire.enter_block();
            wire.store(14, &images[0], if fail { &[] } else { ACK });
            if !stop && !fail {
                wire.store(13, &images[1], ACK);
            }
            wire.wrapped(&[0x4c, 0]);
            for _ in 0..recalls {
                wire.send(&[0xc0, playing.position.program_number()]);
            }
            wire.wrapped(&[0x2a, 0]);
            wire.send(BRIDGE_OFF);
            let mut quiet = Quiet;
            let mut session = Session::new(&mut wire, &LibraryOnly, &mut quiet);
            let stopped = Rc::new(Cell::new(false));
            let observer = {
                let stopped = Rc::clone(&stopped);
                Rc::new(move |event: Observation| {
                    if stop
                        && event.request == Some(Operation::VariaxStoreRestore)
                        && event.stage == Stage::WaitForReply
                        && event.outcome == Outcome::Reply
                    {
                        stopped.set(true);
                    }
                })
            };
            let report = with_observer(observer, || {
                sync_with_playback(
                    &mut session,
                    Batch {
                        models: &targets,
                        banks: &[],
                        stores: Some(&images),
                    },
                    Some(&playback),
                    || stopped.get(),
                    |_| {},
                )
            });
            assert_eq!(
                report.verified.len(),
                if fail {
                    0
                } else if stop {
                    1
                } else {
                    2
                }
            );
            assert_eq!(report.store_unknown, fail);
            assert_eq!(report.error.is_some(), stop || fail);
            assert!(wire.expected.is_empty() && wire.inbox.is_empty());
        }
    }
}

/// Maps the normal editor's model to synthetic images so requests can be
/// compared byte for byte without requiring a rendering oracle or hardware.
#[derive(Default)]
pub(in crate::editor::variax_panel) struct CheckedWireDevice {
    pub expected_model: Option<&'static str>,
}

impl super::super::live_edit::EditBufferDevice for CheckedWireDevice {
    fn send(
        &self,
        _: &super::super::live_attachment::Attachment,
        model: &PresetFile,
        baseline: Option<&super::super::live_edit::EditBaseline>,
        cancel: &std::sync::Arc<AtomicBool>,
    ) -> Result<Image, String> {
        use super::super::live_edit::EditBaseline;
        if let Some(expected) = self.expected_model {
            assert_eq!(model.name(), expected);
        }
        let previous = baseline.map(|baseline| match baseline {
            EditBaseline::Sent(previous) => previous,
            EditBaseline::Recalled(_) => panic!("fixture never recalls a slot"),
        });
        let mut wire = Wire::for_recording();
        let download = if let Some(previous) = previous {
            assert!(!previous.tuning_transition);
            let next = image(if previous.image[0] == 102 { 103 } else { 102 });
            wire.enter_editor();
            wire.send(HEADER);
            wire.send(&[
                0x3b,
                1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                next[0] & 15,
                next[0] >> 4,
            ]);
            wire.send(&[0xf7]);
            wire.leave_editor();
            next
        } else {
            let first = image(1);
            wire.enter_editor();
            wire.upload(&first);
            wire.leave_editor();
            first
        };
        let result = send_on(
            &mut Session::new(&mut wire, &EditOnly, &mut Quiet),
            NAME,
            &download,
            None,
            previous,
            || cancel.load(Ordering::Relaxed),
        );
        assert!(wire.expected.is_empty() && wire.inbox.is_empty());
        result
    }

    fn tone(
        &self,
        _: &super::super::live_attachment::Attachment,
        _: f32,
        _: &std::sync::Arc<AtomicBool>,
    ) -> Result<(), String> {
        panic!("this fixture only handles pickup position")
    }

    fn program(
        &self,
        _: &super::super::live_attachment::Attachment,
        _: Preset,
        _: &std::sync::Arc<AtomicBool>,
    ) -> Result<super::super::live_edit::ProgramSend, String> {
        panic!("the fixture does not admit Program Change")
    }

    fn get(
        &self,
        _: &super::super::live_attachment::Attachment,
        cancel: &std::sync::Arc<AtomicBool>,
    ) -> Result<PresetFile, String> {
        let mut wire = Wire::for_recording();
        wire.enter_editor();
        wire.metadata(&image(1));
        wire.leave_editor();
        let result = get_on(&mut Session::new(&mut wire, &EditOnly, &mut Quiet), cancel);
        assert!(wire.expected.is_empty() && wire.inbox.is_empty());
        result
    }
}

#[cfg(target_os = "linux")]
pub(in crate::editor::variax_panel) fn checked_sync_wire(
    action: super::super::device_sync::Action,
    batch: variax_workbench::variax_device_sync::Batch<'_>,
    cancel: &AtomicBool,
) -> Report {
    assert!(batch.banks.is_empty());
    let targets = batch.models;
    use super::super::device_sync::Action;
    assert_eq!(targets.len(), 1);
    assert_eq!(
        (targets[0].position.bank(), targets[0].position.slot()),
        (2, 1)
    );
    let backup = image(3);
    let mut wire = Wire::for_recording();
    wire.enter_block();
    let stores = match action {
        Action::ReadUnmodified => {
            wire.send(&[0xc0, 68]);
            wire.metadata(&backup);
            None
        }
        Action::Sync => {
            let candidate = image(1);
            assert_eq!(targets[0].model.name(), NAME);
            wire.store(13, &candidate, ACK);
            Some([candidate])
        }
        _ => panic!("only Sync and Read Unmodified belong to this fixture"),
    };
    wire.leave_block();
    let report = sync_on(
        &mut Session::new(&mut wire, &LibraryOnly, &mut Quiet),
        targets,
        stores.as_ref().map(|images| images.as_slice()),
        || cancel.load(Ordering::Relaxed),
        |_| {},
    );
    assert!(wire.expected.is_empty() && wire.inbox.is_empty());
    assert_eq!(
        wire.store_delays,
        if stores.is_some() {
            vec![Duration::from_millis(100)]
        } else {
            vec![]
        },
    );
    report
}

#[test]
fn get_and_playback_read_two_spans_then_send_one_full_program() {
    let preset = PresetFile::default_legacy_model().unwrap();
    let models = variax_workbench::host::ModelLibrary::built_in().unwrap();
    let captured = variax_workbench::variax_live_buffer::render(&preset, models, false).unwrap();

    let mut wire = Wire::default();
    wire.enter_editor();
    wire.metadata(&captured);
    wire.leave_editor();
    let mut log = Quiet;
    let mut session = Session::new(&mut wire, &EditOnly, &mut log);
    let read = get_on(&mut session, &AtomicBool::new(false)).unwrap();
    let playback = variax_workbench::variax_live_buffer::render(&read, models, false).unwrap();

    wire.enter_editor();
    wire.upload(&playback);
    wire.leave_editor();
    let mut session = Session::new(&mut wire, &EditOnly, &mut log);
    assert_eq!(
        send_on(&mut session, read.name(), &playback, None, None, || false).unwrap(),
        playback
    );
    assert!(wire.expected.is_empty() && wire.inbox.is_empty());
}
