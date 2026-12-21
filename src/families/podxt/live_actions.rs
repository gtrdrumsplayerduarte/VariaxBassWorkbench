//! Admission and tempo calculation shared by the live panel and the CLI.
use crate::hardware_gates::{Gate, PodxtEditorWrite, is_locked, run_if_unlocked};
use line6_devices::gate::{GatePolicy, Operation};
use std::time::Duration;

pub mod linked_variax;
pub mod restore;

/// Keep the latest queued short program change and later controls, as Follow does.
pub fn retain_latest_follow_channel(
    notices: &mut std::collections::VecDeque<(
        std::time::Instant,
        line6_devices::family::podxt::FollowNotice,
    )>,
) {
    use line6_devices::family::podxt::FollowNotice;
    let latest = notices
        .iter()
        .take_while(|(_, notice)| {
            matches!(
                notice,
                FollowNotice::Channel(_) | FollowNotice::Controller(..)
            )
        })
        .enumerate()
        .filter_map(|(index, (_, notice))| {
            matches!(notice, FollowNotice::Channel(_)).then_some(index)
        })
        .last();
    if let Some(index) = latest {
        notices.drain(..index);
    }
}

// Switch path: PODxt Live notification reads including post-save re-read
// Owner decision 2026-11-29 (#438): enable Line 6 Edit notification reads on
// the checked receiver, including the post-save re-read.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub const NOTIFICATION_READS_APPROVED: bool = true;

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn notification_request<L: line6_devices::session::Link>(
    approved: bool,
    session: &mut line6_devices::session::Session<'_, L>,
    request: line6_devices::family::podxt::FollowRead,
    stop: &std::sync::atomic::AtomicBool,
    pending: &std::sync::atomic::AtomicBool,
    mut publish: impl FnMut(line6_devices::family::podxt::FollowNotice),
) -> Result<line6_devices::family::podxt::ReadUpdate, String> {
    use std::sync::atomic::Ordering;
    if !approved {
        return Err("PODxt notification reads await the owner's first rig test.".into());
    }
    let cancelled = || stop.load(Ordering::Acquire);
    run_if_unlocked(Gate::OsDiscovery, || {
        run_if_unlocked(Gate::CurrentSettingsRead, || {
            let mut read = || {
                if pending.load(Ordering::Acquire) {
                    return Err(crate::device_stream::PODXT_PENDING_REPLY.into());
                }
                if cancelled() {
                    return Err("PODxt Live operation cancelled.".into());
                }
                let mut outstanding = false;
                let result = line6_devices::family::podxt::read_follow_notification(
                    session,
                    request,
                    cancelled,
                    &mut outstanding,
                    |notice, _| publish(notice),
                );
                if outstanding {
                    pending.store(true, Ordering::Release);
                }
                result
            };
            if matches!(request, line6_devices::family::podxt::FollowRead::Saved(_)) {
                run_if_unlocked(Gate::FullBackupRead, read)
            } else {
                read()
            }
        })
    })
}

/// Apply a physical PODxt controller notice using the editor's Follow rules.
#[cfg(feature = "usb")]
pub fn apply_follow_controller(
    tone: &mut line6_devices::family::podxt::EditBuffer,
    number: u8,
    value: u8,
) {
    if number > 127 || value > 127 {
        return;
    }
    if number == 1 {
        // The original Tweak handler applies the mapped control directly,
        // preserving NOTE even when the destination is a timing control.
        if let Some((primary, low)) = crate::pod_preset::followed_tweak_ccs(tone) {
            if let Some(low) = low {
                let raw = (16_383.0 * (f32::from(value) / 127.0)) as u16;
                tone.raw[39 + usize::from(primary)] = (raw >> 7) as u8;
                tone.raw[39 + usize::from(low)] = (raw & 127) as u8;
            } else {
                tone.raw[39 + usize::from(primary)] = value;
            }
        }
        return;
    }
    let number = if number == 11 { 12 } else { number };
    if let Some(byte) = tone.raw.get_mut(39 + usize::from(number)) {
        *byte = value;
    }
    match number {
        29 | 61 => tone.raw[39 + 51] = 0,
        30 | 62 => tone.raw[39 + 31] = 0,
        _ => {}
    }
}

// Switch path: PODxt Live diagnostic whole-tone Resend
// Resend is a diagnostics workflow outside Line 6 Edit.
const WHOLE_TONE_SEND_APPROVED: bool = false;
// Switch path: PODxt Live automatic draft replay on channel selection
// #452 and the #450 owner decision. Dirty-slot selection and hardware PC
// use the Line 6 Edit 3.06 path, sending one 03 74 through the held session.
const AUTOMATIC_DRAFT_REPLAY_APPROVED: bool = true;

pub const WHOLE_TONE_LOCK_REASON: &str =
    "Whole-tone resend uses a separate diagnostic sequence and is disabled.";
pub const DRAFT_REPLAY_LOCK_REASON: &str =
    "PODxt session draft replay awaits separate owner approval.";

/// Automatic recall sends the retained 03 74 image through the held
/// editor session. The checked diagnostic resend has its own switch.
pub fn session_draft_admission() -> Result<(), &'static str> {
    if AUTOMATIC_DRAFT_REPLAY_APPROVED {
        Ok(())
    } else {
        Err(DRAFT_REPLAY_LOCK_REASON)
    }
}

pub fn whole_tone_admission(replay: bool) -> Result<(), &'static str> {
    if !WHOLE_TONE_SEND_APPROVED {
        Err(WHOLE_TONE_LOCK_REASON)
    } else if replay && !AUTOMATIC_DRAFT_REPLAY_APPROVED {
        Err(DRAFT_REPLAY_LOCK_REASON)
    } else {
        Ok(())
    }
}

pub fn tapped_bpm(interval: Duration) -> Option<f64> {
    // Line 6 Edit measures whole milliseconds, rejects values at or below
    // 25 BPM, and bounds accepted values to the Tempo definition.
    let seconds = interval.as_millis() as f32 / 1000.0;
    let bpm = 60.0 / seconds;
    (seconds != 0.0 && bpm > 25.0).then(|| f64::from(bpm.clamp(30.0, 240.0)))
}

pub struct WholeToneWrite;

impl WholeToneWrite {
    pub fn run<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        PodxtEditorWrite::run(|| run_if_unlocked(Gate::FullBackupRead, operation))
    }
}

impl GatePolicy for WholeToneWrite {
    fn allows(&self, operation: Operation) -> bool {
        if operation == Operation::PodxtLibraryRead {
            !is_locked(Gate::FullBackupRead)
        } else {
            PodxtEditorWrite.allows(operation)
        }
    }
}

/// Validate a direct gesture against the playing model and project the
/// editor's dependent values into its working copy.
pub mod direct {
    use crate::{
        pod_preset::{PodTone, podxt_tone_from_dump},
        shared::audition::{WorkingBufferEdit, audition},
    };
    use line6_devices::family::podxt::{
        EditorBuffer, Packs, TonePayload, controls::direct_edit, linked_variax,
    };
    use line6_devices::session::{Link, Session};

    pub const EQ_BANDS: [(&str, &str); 4] = [
        ("EQ_FREQ1", "EQ_GAIN1"),
        ("EQ_FREQ2", "EQ_GAIN2"),
        ("EQ_FREQ3", "EQ_GAIN3"),
        ("EQ_FREQ4", "EQ_GAIN4"),
    ];

    pub struct Edit {
        changes: Vec<direct_edit::Change>,
        projected: EditorBuffer,
        reset_payload: Option<TonePayload>,
        linked_control: Option<(linked_variax::ElectricControl, u8)>,
    }

    /// An owned user gesture, prepared only when a current buffer is supplied.
    #[derive(Clone, Debug)]
    pub enum Intent {
        Parameters(Vec<(String, u32)>),
        ResetEq,
        LinkedVariax {
            control: linked_variax::ElectricControl,
            bits: u32,
        },
    }

    impl Intent {
        pub fn prepare(&self, before: &EditorBuffer) -> Result<Edit, String> {
            match self {
                Self::Parameters(changes) => {
                    let borrowed: Vec<_> = changes
                        .iter()
                        .map(|(key, bits)| (key.as_str(), *bits))
                        .collect();
                    Edit::parameters(before, &borrowed)
                }
                Self::ResetEq => Edit::reset_eq(before),
                Self::LinkedVariax { control, bits } => {
                    Edit::linked_variax(before, *control, *bits)
                }
            }
        }
    }

    pub enum Transaction {
        Gesture(Edit),
        Restore(super::restore::Restore),
    }

    impl Transaction {
        pub fn send<L: Link>(
            &self,
            session: &mut Session<L>,
            amp_defaults: bool,
            outstanding: &mut bool,
        ) -> Result<EditorBuffer, String> {
            match self {
                Self::Gesture(edit) => edit.send(session, amp_defaults, outstanding),
                Self::Restore(restore) => restore.send(session, outstanding),
            }
        }
    }

    struct DirectSend<'a> {
        gesture: direct_edit::Gesture<'a>,
        packs: Packs,
        load_amp_defaults: bool,
        outstanding: &'a mut bool,
    }

    impl WorkingBufferEdit for DirectSend<'_> {
        type Output = Option<line6_devices::family::podxt::EditBuffer>;

        fn send<L: Link>(self, session: &mut Session<L>) -> Result<Self::Output, String> {
            direct_edit::send(
                session,
                self.gesture,
                self.packs,
                self.load_amp_defaults,
                self.outstanding,
            )
        }
    }

    impl Edit {
        pub fn parameters(before: &EditorBuffer, changes: &[(&str, u32)]) -> Result<Self, String> {
            let mut tone = working_tone(before)?;
            let packs = before.packs.0;
            let mut projected = before.clone();
            let mut messages = Vec::with_capacity(changes.len());
            for &(key, bits) in changes {
                let row = tone
                    .editor_control(key, packs)
                    .ok_or_else(|| format!("Control {key} is unavailable in the playing model."))?;
                let change = row
                    .direct_change(bits)
                    .ok_or_else(|| format!("Value for {key} is outside its live editor domain."))?;
                let edit = if row.parameter.catalog.is_some() {
                    tone.select_editor_model(key, bits, packs).map(|_| ())
                } else {
                    tone.set_table_parameter(key, bits)
                };
                edit.map_err(|error| error.detail())?;
                if key == "VOL_PEDAL_LEVEL" {
                    projected.tone.raw[39 + 7] = change.value as u8;
                } else {
                    project_parameter(&mut projected, &tone, key);
                }
                match key {
                    "MOD_NOTE" | "DELAY_NOTE" | "TEMPO" => {
                        for (note, rate) in
                            [("MOD_NOTE", "MOD_SPEED"), ("DELAY_NOTE", "DELAY_TIME")]
                        {
                            if tone
                                .editor_control(note, packs)
                                .and_then(|row| row.bits)
                                .is_some_and(|bits| bits > 0)
                            {
                                project_parameter(&mut projected, &tone, rate);
                            }
                        }
                    }
                    "MOD_SPEED" => project_parameter(&mut projected, &tone, "MOD_NOTE"),
                    "DELAY_TIME" => project_parameter(&mut projected, &tone, "DELAY_NOTE"),
                    _ => {}
                }
                messages.push(change);
            }
            Ok(Self {
                changes: messages,
                projected,
                reset_payload: None,
                linked_control: None,
            })
        }

        pub fn linked_variax(
            before: &EditorBuffer,
            control: linked_variax::ElectricControl,
            bits: u32,
        ) -> Result<Self, String> {
            let key = control.key();
            let mut tone = working_tone(before)?;
            tone.set_table_parameter(key, bits)
                .map_err(|error| error.detail())?;
            let value = u8::try_from(bits)
                .map_err(|_| "Value is outside the linked Variax control domain.")?;
            let mut projected = before.clone();
            let fields = tone
                .table_tone_field(key)
                .ok_or_else(|| "The linked value has no PODxt edit-buffer encoding.".to_owned())?;
            for (offset, value) in fields {
                projected.tone.raw[7 + offset] = value;
            }
            Ok(Self {
                changes: Vec::new(),
                projected,
                reset_payload: None,
                linked_control: Some((control, value)),
            })
        }

        pub fn displayed(before: &EditorBuffer, key: &str, value: f64) -> Result<Self, String> {
            let tone = working_tone(before)?;
            let bits = displayed_bits(&tone, before.packs.0, key, value, false)?;
            Self::parameters(before, &[(key, bits)])
        }

        pub fn choice(before: &EditorBuffer, key: &str, bits: u32) -> Result<Self, String> {
            let tone = working_tone(before)?;
            let row = tone
                .editor_control(key, before.packs.0)
                .ok_or_else(|| format!("Control {key} is unavailable in the playing model."))?;
            if !row.choices.iter().any(|(choice, _)| *choice == bits) {
                return Err(format!("Use one of the available choices for {key}."));
            }
            Self::parameters(before, &[(key, bits)])
        }

        pub fn affects_sync(&self) -> bool {
            self.reset_payload.is_some()
                || self.linked_control.is_some()
                || self.changes.iter().any(|change| change.parameter.cc() != 7)
        }

        pub fn eq_band(
            before: &EditorBuffer,
            band: usize,
            frequency: f64,
            gain: f64,
        ) -> Result<Self, String> {
            let tone = working_tone(before)?;
            let &(frequency_key, gain_key) = EQ_BANDS
                .get(band)
                .ok_or_else(|| "The PODxt Live has four EQ bands.".to_owned())?;
            let packs = before.packs.0;
            let frequency = displayed_bits(&tone, packs, frequency_key, frequency, true)?;
            let gain = displayed_bits(&tone, packs, gain_key, gain, true)?;
            Self::parameters(before, &[(frequency_key, frequency), (gain_key, gain)])
        }

        pub fn reset_eq(before: &EditorBuffer) -> Result<Self, String> {
            let mut tone = working_tone(before)?;
            tone.reset_podxt_eq().map_err(|error| error.detail())?;
            let bytes = tone.to_podxt_payload().map_err(|error| error.detail())?;
            let reset_payload = TonePayload::from_bytes(bytes)?;
            let mut projected = before.clone();
            projected.tone.raw[7..167].copy_from_slice(&bytes);
            Ok(Self {
                changes: Vec::new(),
                projected,
                reset_payload: Some(reset_payload),
                linked_control: None,
            })
        }

        pub(super) fn projection(&self) -> &EditorBuffer {
            &self.projected
        }

        pub(super) fn into_projection(self) -> EditorBuffer {
            self.projected
        }

        pub fn send<L: Link>(
            &self,
            session: &mut Session<L>,
            load_amp_defaults: bool,
            outstanding: &mut bool,
        ) -> Result<EditorBuffer, String> {
            if let Some((control, value)) = self.linked_control {
                if *outstanding {
                    return Err("An earlier PODxt edit-buffer reply is still pending.".into());
                }
                linked_variax::send(session, control, value)?;
                return Ok(self.projected.clone());
            }
            let gesture = self.reset_payload.as_ref().map_or(
                direct_edit::Gesture::Parameters(&self.changes),
                direct_edit::Gesture::ResetEq,
            );
            let merged = audition(
                session,
                DirectSend {
                    gesture,
                    packs: self.projected.packs,
                    load_amp_defaults,
                    outstanding,
                },
            )?;
            let mut projected = self.projected.clone();
            if let Some(mut merged) = merged {
                // MergeEditBuffer copies model data and keeps the patch name.
                merged.raw[7..39].copy_from_slice(&projected.tone.raw[7..39]);
                projected.tone = merged;
            }
            Ok(projected)
        }
    }

    pub fn working_tone(before: &EditorBuffer) -> Result<PodTone, String> {
        podxt_tone_from_dump(&before.tone, before.channel.kind()).map_err(|error| error.detail())
    }

    fn displayed_bits(
        tone: &PodTone,
        packs: u8,
        key: &str,
        value: f64,
        clamp: bool,
    ) -> Result<u32, String> {
        let row = tone
            .editor_control(key, packs)
            .ok_or_else(|| format!("Control {key} is unavailable in the playing model."))?;
        let value = if clamp && let Some([min, max]) = row.display_range() {
            value.clamp(min, max)
        } else {
            value
        };
        row.bits_from_display(value)
            .ok_or_else(|| format!("Value for {key} is outside its live editor domain."))
    }

    fn project_parameter(projected: &mut EditorBuffer, tone: &PodTone, key: &str) {
        if let Some(bytes) = tone.table_tone_field(key) {
            for (offset, value) in bytes {
                projected.tone.raw[7 + offset] = value;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use line6_devices::family::podxt::{BankKind, EditBuffer, Location, Packs};

        #[test]
        fn linked_variax_projects_only_the_original_tone_fields() {
            use linked_variax::ElectricControl::{Model, Tone};
            let mut before = playing();
            before.tone.raw[7..12].copy_from_slice(b"Title");
            before.tone.raw[7 + 133] = 2;
            for (control, bits, offset) in [(Model, 15, 152), (Tone, 92, 153)] {
                let edit = Edit::linked_variax(&before, control, bits).unwrap();
                assert!(edit.affects_sync());
                let mut expected = before.clone();
                expected.tone.raw[7 + offset] = bits as u8;
                assert_eq!(edit.projected.tone, expected.tone);
                assert_eq!(edit.projected.channel, expected.channel);
                assert_eq!(edit.projected.packs, expected.packs);
            }
            assert!(Edit::linked_variax(&before, Model, 111).is_err());
            assert!(Edit::linked_variax(&before, Tone, 128).is_err());
        }

        fn playing() -> EditorBuffer {
            let mut raw = vec![0; 168];
            raw[..7].copy_from_slice(&[0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a]);
            raw[7..39].fill(b' ');
            raw[39 + 51] = 6;
            raw[39 + 31] = 6;
            raw[39 + 89] = 9;
            raw[39 + 90] = 48;
            raw[167] = 0xf7;
            EditorBuffer {
                channel: Location::new(BankKind::Tones, 0).unwrap(),
                packs: Packs(15),
                tone: EditBuffer::parse(raw).unwrap(),
            }
        }

        #[test]
        fn owned_intents_prepare_against_latest_snapshot_for_each_editor_gesture() {
            use line6_devices::{
                gate::{GatePolicy, Operation},
                session::{Link, Path, Quiet, Session},
            };
            use std::time::Duration;
            struct Allow;
            impl GatePolicy for Allow {
                fn allows(&self, _: Operation) -> bool {
                    true
                }
            }
            struct Fake {
                writes: Vec<Vec<u8>>,
                reply: Option<Vec<u8>>,
                elapsed: Duration,
            }
            impl Link for Fake {
                fn path(&self) -> Path {
                    Path::PodxtMidi
                }
                fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
                    self.writes.push(bytes.to_vec());
                    Ok(())
                }
                fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
                    self.elapsed += wait;
                    Ok(self.reply.take())
                }
                fn elapsed(&self) -> Duration {
                    self.elapsed
                }
                fn pause(&mut self, duration: Duration) {
                    self.elapsed += duration;
                }
            }
            fn transmit(
                edit: &Edit,
                before: &EditorBuffer,
            ) -> (Result<Vec<u8>, String>, Vec<Vec<u8>>) {
                let mut fake = Fake {
                    writes: Vec::new(),
                    reply: Some(before.tone.raw.clone()),
                    elapsed: Duration::ZERO,
                };
                let result = {
                    let mut quiet = Quiet;
                    let mut session = Session::new(&mut fake, &Allow, &mut quiet);
                    edit.send(&mut session, false, &mut false)
                        .map(|b| b.tone.raw)
                };
                (result, fake.writes)
            }
            fn assert_send<T: Send>() {}
            assert_send::<Intent>();
            let before = playing();
            let latest = Edit::parameters(&before, &[("DRIVE", 0.25_f32.to_bits())])
                .unwrap()
                .projected;
            let tone = working_tone(&latest).unwrap();
            let eq = ["EQ_FREQ1", "EQ_GAIN1"].map(|key| {
                (
                    key,
                    tone.editor_control(key, latest.packs.0)
                        .unwrap()
                        .bits
                        .unwrap(),
                )
            });
            let amp = tone
                .editor_control("AMP_MODEL", latest.packs.0)
                .unwrap()
                .choices[0]
                .0;
            let cases = [
                (
                    Intent::Parameters(vec![("DRIVE".into(), 0.75_f32.to_bits())]),
                    Edit::parameters(&latest, &[("DRIVE", 0.75_f32.to_bits())]).unwrap(),
                ),
                (
                    Intent::Parameters(
                        eq.iter()
                            .map(|(key, bits)| ((*key).to_owned(), *bits))
                            .collect(),
                    ),
                    Edit::parameters(&latest, &eq).unwrap(),
                ),
                (
                    Intent::Parameters(vec![("AMP_MODEL".into(), amp)]),
                    Edit::parameters(&latest, &[("AMP_MODEL", amp)]).unwrap(),
                ),
                (Intent::ResetEq, Edit::reset_eq(&latest).unwrap()),
                (
                    Intent::LinkedVariax {
                        control: linked_variax::ElectricControl::Tone,
                        bits: 92,
                    },
                    Edit::linked_variax(&latest, linked_variax::ElectricControl::Tone, 92).unwrap(),
                ),
            ];
            for (intent, expected) in cases {
                let actual = intent.prepare(&latest).unwrap();
                assert_eq!(actual.projected.tone, expected.projected.tone);
                assert_eq!(actual.projected.channel, expected.projected.channel);
                assert_eq!(actual.affects_sync(), expected.affects_sync());
                assert_eq!(
                    actual
                        .changes
                        .iter()
                        .map(|c| (c.parameter.cc(), c.value))
                        .collect::<Vec<_>>(),
                    expected
                        .changes
                        .iter()
                        .map(|c| (c.parameter.cc(), c.value))
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    actual.reset_payload.as_ref().map(|p| p.as_bytes()),
                    expected.reset_payload.as_ref().map(|p| p.as_bytes())
                );
                assert_eq!(
                    actual.linked_control.map(|(c, v)| (c.key(), v)),
                    expected.linked_control.map(|(c, v)| (c.key(), v))
                );
                let (actual_result, actual_wire) = transmit(&actual, &latest);
                let (expected_result, expected_wire) = transmit(&expected, &latest);
                assert_eq!(actual_result, expected_result);
                assert!(actual_result.is_ok());
                assert_eq!(actual_wire, expected_wire);
                assert!(!actual_wire.is_empty());
            }
            let intent = Intent::LinkedVariax {
                control: linked_variax::ElectricControl::Tone,
                bits: 92,
            };
            assert_ne!(
                intent.prepare(&before).unwrap().projected.tone,
                intent.prepare(&latest).unwrap().projected.tone
            );
            assert!(
                Intent::Parameters(vec![("NOT_A_CONTROL".into(), 1)])
                    .prepare(&latest)
                    .is_err()
            );
        }

        #[test]
        fn tempo_and_note_refresh_local_companions_without_adding_messages() {
            let before = playing();
            let tempo = Edit::displayed(&before, "TEMPO", 100.0).unwrap();
            assert_eq!(tempo.changes.len(), 1);
            assert_eq!(tempo.changes[0].value, 1000);
            let current = working_tone(&tempo.projected).unwrap();
            let displayed = |key| {
                let row = current.editor_control(key, 15).unwrap();
                row.displayed(row.bits.unwrap()).unwrap()
            };
            assert!((displayed("MOD_SPEED") - 100.0 / 60.0).abs() < 0.01);
            assert!((displayed("DELAY_TIME") - 600.0).abs() < 0.2);

            let note = Edit::parameters(&tempo.projected, &[("MOD_NOTE", 4)]).unwrap();
            assert_eq!(note.changes.len(), 1);
            assert_eq!(note.changes[0].parameter.cc(), 51);
            assert_eq!(note.projected.tone.cc(51), 4);
            assert_eq!(note.projected.tone.cc(31), 6);
            assert_eq!(note.projected.tone.cc(30), tempo.projected.tone.cc(30));

            let manual = Edit::displayed(&note.projected, "MOD_SPEED", 3.0).unwrap();
            assert_eq!(manual.changes.len(), 1);
            assert_eq!(manual.changes[0].parameter.cc(), 29);
            assert_eq!(manual.projected.tone.cc(51), 0);
        }

        #[test]
        fn eq_reset_and_live_volume_have_distinct_payload_rules() {
            let before = playing();
            let volume = Edit::displayed(&before, "VOL_PEDAL_LEVEL", 50.0).unwrap();
            assert_eq!(volume.changes.len(), 1);
            assert_eq!(volume.changes[0].parameter.cc(), 7);
            assert_eq!(volume.projected.tone.cc(7), 64);
            let edit = Edit::reset_eq(&volume.projected).unwrap();
            assert!(edit.changes.is_empty());
            assert_eq!(edit.reset_payload.unwrap().as_bytes()[32 + 7], 127);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tap_filters_before_clamping_to_the_tempo_range() {
        let tap = |ms| tapped_bpm(Duration::from_millis(ms));
        assert_eq!(tap(0), None);
        assert_eq!(tap(1), Some(240.0));
        assert_eq!(tap(250), Some(240.0));
        assert_eq!(tap(500), Some(120.0));
        assert_eq!(tap(2399), Some(30.0));
        assert_eq!(tap(2400), None);
        assert_eq!(tap(3000), None);
    }
}
