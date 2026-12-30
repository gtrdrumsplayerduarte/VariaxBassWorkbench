use super::*;
use crate::gate::{AllClosed, GatePolicy};
use crate::session::Quiet;
use crate::session::testing::AllowAll;
use std::{cell::Cell, collections::VecDeque, path::Path as FilePath, rc::Rc};

const ACK: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0, 0x71, 0xf7];
const DSP_ON: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0, 0x4c, 0, 0xf7];
const SESSION_OFF: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0, 0x2a, 0, 0xf7];
const BRIDGE_OFF: &[u8] = &[0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7];

#[derive(Default)]
struct Recording {
    writes: Vec<Vec<u8>>,
    transcript: Vec<String>,
    reply_read_at: Vec<usize>,
    live_program_chunks: usize,
    elapsed: Duration,
    reply: Option<Vec<u8>>,
    difference_replies: VecDeque<Vec<Vec<u8>>>,
    difference_in_flight: bool,
    notices: VecDeque<(Duration, Vec<u8>)>,
    store_notices: VecDeque<(Duration, Vec<u8>)>,
    cancel_on_store_poll: Option<Rc<Cell<bool>>>,
    fail_at: Vec<usize>,
}

impl Link for Recording {
    fn path(&self) -> Path {
        Path::VariaxViaPodxt
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.first() == Some(&0x3b) {
            self.difference_in_flight = true;
        }
        if bytes == [0xf7] && self.difference_in_flight {
            self.difference_in_flight = false;
            self.notices.extend(
                self.difference_replies
                    .pop_front()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|packet| (Duration::ZERO, packet)),
            );
        }
        if bytes.len() == 2 && bytes[0] == 0x61 {
            self.notices.append(&mut self.store_notices);
        }
        if matches!(bytes, [0x61, _] | [0x6d])
            && let Some(reply) = self.reply.take()
        {
            self.notices.push_back((Duration::ZERO, reply));
        }
        self.writes.push(bytes.to_vec());
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        self.transcript.push(format!("out {hex}"));
        if self.fail_at.contains(&(self.writes.len() - 1)) {
            return Err("simulated write failure".into());
        }
        Ok(())
    }

    fn write_live_program(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.live_program_chunks += 1;
        self.write(bytes)
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, String> {
        if let Some((delay, notice)) = self.notices.pop_front() {
            if notice == ACK
                && let Some(cancel) = &self.cancel_on_store_poll
            {
                cancel.set(true);
            }
            if delay > timeout {
                self.notices.push_front((delay - timeout, notice));
                self.elapsed += timeout;
                return Ok(None);
            }
            self.reply_read_at.push(self.writes.len());
            self.elapsed += delay;
            return Ok(Some(notice));
        }
        self.elapsed += timeout;
        Ok(None)
    }

    fn elapsed(&self) -> Duration {
        self.elapsed
    }

    fn pause(&mut self, duration: Duration) {
        self.transcript
            .push(format!("pause {}", duration.as_millis()));
        self.elapsed += duration;
    }
}

fn packed(name: &str) -> [u8; WORDS * 3] {
    let mut bytes = [0; WORDS * 3];
    bytes[NAME_OFFSET..NAME_OFFSET + NAME_SIZE].copy_from_slice(&name_field(name, b' ').unwrap());
    let mut sum = 0;
    for word in bytes[..1089 * 3].as_chunks::<3>().0 {
        sum += u32::from_be_bytes([0, word[0], word[1], word[2]]);
    }
    bytes[3273..].copy_from_slice(&(sum & 0xff_ffff).to_be_bytes()[1..]);
    bytes
}

fn assert_cleanup(writes: &[Vec<u8>]) {
    let tail = &writes[writes.len() - 7..];
    assert_eq!(tail[..3].concat(), DSP_ON);
    assert_eq!(tail[3..6].concat(), SESSION_OFF);
    assert_eq!(tail[6], BRIDGE_OFF);
}

#[test]
fn store_confirmation_success_timeout_and_unexpected_reply() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let location = Preset::new(8, 2).unwrap();
    for (reply, expected, elapsed_ms) in [
        (Some(ACK.to_vec()), None, 200),
        (None, Some("Timed out"), 15200),
        (Some(sysex(0x70, [])), Some("Unexpected"), 200),
        (
            Some(vec![0xf0, 0, 1, 0x0d, 7, 0, 0x71, 0xf7]),
            Some("Unexpected"),
            200,
        ),
    ] {
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                reply,
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let result = store(&mut session, location, &program, || false);
        match expected {
            Some(expected) => assert!(result.unwrap_err().contains(expected)),
            None => result.unwrap(),
        }
        let writes = &session.link.writes;
        assert_eq!(
            writes[7..33].iter().map(Vec::len).collect::<Vec<_>>(),
            [vec![256; 25], vec![166]].concat()
        );
        assert_eq!(
            writes[33..36].concat(),
            [0xf0, 0, 1, 0x0c, 7, 0, 0x61, 42, 0xf7]
        );
        assert_eq!(session.link.elapsed.as_millis(), elapsed_ms + 2);
        assert_cleanup(writes);
    }
}

#[test]
fn cancellation_during_the_store_poll_reports_unknown_even_with_an_ack() {
    use crate::family::variax::procedures::VerifiedStoreError;

    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let preset = Preset::new(8, 2).unwrap();
    for editor in [false, true] {
        for reply_delay in [POLL, POLL + Duration::from_millis(1)] {
            let cancel = Rc::new(Cell::new(false));
            let mut log = Quiet;
            let mut session = Session::new(
                Recording {
                    store_notices: VecDeque::from([(reply_delay, ACK.to_vec())]),
                    cancel_on_store_poll: Some(Rc::clone(&cancel)),
                    ..Default::default()
                },
                &AllowAll,
                &mut log,
            );
            let error = if editor {
                editor_patch_block(
                    &mut session,
                    true,
                    |session| match store_editor_patch(session, preset, &program, || cancel.get()) {
                        Err(VerifiedStoreError::Unknown(error)) => Err::<(), _>(error),
                        result => panic!("expected an unknown editor store result, got {result:?}"),
                    },
                    |_| panic!("cancelled Sync must not play back"),
                )
                .unwrap_err()
            } else {
                match store_checked(&mut session, preset, &program, || cancel.get()) {
                    Err(StoreError::Other(error)) => error,
                    result => panic!("expected an unknown store result, got {result:?}"),
                }
            };

            assert_eq!(
                error,
                "Cancelled while waiting for the Variax store reply. Slot state is unknown."
            );
            let quiet_checks = Duration::from_millis(if editor { 0 } else { 2 });
            assert_eq!(
                session.link.elapsed,
                SESSION_SETTLE + STORE_SETTLE + quiet_checks + POLL
            );
            assert_eq!(
                session.link.writes[33..36].concat(),
                [0xf0, 0, 1, 0x0c, 7, 0, 0x61, 42, 0xf7]
            );
            assert_eq!(session.link.writes.len(), 43);
            assert_cleanup(&session.link.writes);
        }
    }
}

#[test]
fn store_checked_identifies_silent_timeout_only_after_cleanup_sends_succeed() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let preset = Preset::new(10, 4).unwrap();
    for fail_at in [vec![], vec![36]] {
        let mut log = Quiet;
        let fail_cleanup = !fail_at.is_empty();
        let mut session = Session::new(
            Recording {
                fail_at,
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let error = store_checked(&mut session, preset, &program, || false).unwrap_err();
        if fail_cleanup {
            assert!(matches!(error, StoreError::Other(_)));
            assert!(error.to_string().contains("Timed out"));
            assert!(error.to_string().contains("cleanup failed"));
            assert_eq!(session.link.writes.last().unwrap(), BRIDGE_OFF);
        } else {
            assert_eq!(error, StoreError::NoConfirmation);
            assert_cleanup(&session.link.writes);
        }
    }
}

#[derive(Default)]
struct Notes(Vec<String>);

impl crate::session::Log for Notes {
    fn line(&mut self, text: String) {
        self.0.push(text);
    }
}

#[test]
fn each_store_notice_is_logged_and_skipped_even_with_strict_replies() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    for (command, label) in [
        (0x28, "clip"),
        (0x4d, "DSP overload"),
        (0x74, "MIDI queue overflow"),
    ] {
        let mut log = Notes::default();
        let mut notice = sysex(command, []);
        notice[5] = 4;
        let mut session = Session::new(
            Recording {
                store_notices: [(Duration::ZERO, notice)].into(),
                reply: Some(ACK.to_vec()),
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        session.require_expected_sysex();
        store(&mut session, Preset::new(10, 4).unwrap(), &program, || {
            false
        })
        .unwrap();
        assert_eq!(
            session
                .link
                .writes
                .iter()
                .filter(|chunk| chunk.as_slice() == [0x61, 50])
                .count(),
            1
        );
        assert_cleanup(&session.link.writes);
        assert!(
            log.0
                .iter()
                .any(|line| line.contains(&format!("Skipped Variax {label}")))
        );
    }
}

#[test]
fn store_notices_do_not_restart_the_fifteen_second_deadline() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let mut log = Quiet;
    let mut session = Session::new(
        Recording {
            store_notices: (0..149).map(|_| (POLL, sysex(0x28, []))).collect(),
            ..Default::default()
        },
        &AllowAll,
        &mut log,
    );
    assert!(
        store(&mut session, Preset::new(10, 4).unwrap(), &program, || {
            false
        })
        .unwrap_err()
        .starts_with("Timed out")
    );
    assert_eq!(session.link.elapsed, Duration::from_millis(15202));
    assert_cleanup(&session.link.writes);
}

#[test]
fn store_rejects_other_messages_even_when_confirmation_shares_the_packet() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let mut foreign_notice = sysex(0x28, []);
    foreign_notice[3] = 0x0d;
    for unexpected in [
        vec![0xb0, 79, 0],
        vec![0xc0, 1],
        vec![0xf8],
        vec![0xf6],
        foreign_notice,
        sysex(0x71, [0]),
        vec![0xf7],
    ] {
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                reply: Some([ACK, &unexpected].concat()),
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        assert_eq!(
            store(&mut session, Preset::new(10, 4).unwrap(), &program, || {
                false
            })
            .unwrap_err(),
            "Unexpected Variax store reply. Slot state is unknown."
        );
        assert_cleanup(&session.link.writes);
    }
}

#[test]
fn stop_mid_transfer_terminates_sysex_without_storing() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllowAll, &mut log);
    let mut checks = 0;
    let error = store(&mut session, Preset::new(0, 0).unwrap(), &program, || {
        checks += 1;
        checks == 3
    })
    .unwrap_err();
    assert!(error.contains("stopped"));
    let writes = &session.link.writes;
    assert_eq!(writes.len(), 16);
    assert_eq!(writes[7].len(), 256);
    assert_eq!(writes[8], [0xf7]);
    assert_cleanup(writes);
}

#[test]
fn partial_write_and_failed_cleanup_attempt_every_remaining_command() {
    let bytes = packed("A model");
    let program = Program::new("A model", &bytes).unwrap();
    let mut log = Quiet;
    let link = Recording {
        fail_at: vec![8, 10],
        ..Default::default()
    };
    let mut session = Session::new(link, &AllowAll, &mut log);
    let error = store(&mut session, Preset::new(0, 0).unwrap(), &program, || false).unwrap_err();
    assert!(error.contains("simulated write failure"));
    assert!(error.contains("DspEnabled(true)"));
    let writes = &session.link.writes;
    assert_eq!(writes.len(), 16);
    assert_eq!(writes[9], [0xf7]);
    assert_eq!(writes[10], DSP_ON[..6]);
    assert_eq!(writes[11], [0xf7]);
    assert_eq!(writes[12..15].concat(), SESSION_OFF);
    assert_eq!(writes[15], BRIDGE_OFF);
}

#[test]
fn invalid_names_and_closed_or_incorrect_gates_send_nothing() {
    struct G6Only;
    impl GatePolicy for G6Only {
        fn allows(&self, op: Operation) -> bool {
            op == G6
        }
    }
    struct G7Only;
    impl GatePolicy for G7Only {
        fn allows(&self, op: Operation) -> bool {
            op == G7
        }
    }
    let name = "A model";
    let bytes = packed(name);
    let program = Program::new(name, &bytes).unwrap();
    assert!(Program::new("1234567890123456789", &bytes).is_err());
    assert!(Program::new("Español", &bytes).is_err());
    assert!(Program::new("different", &bytes).is_err());
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllClosed, &mut log);
    assert!(edit(&mut session, &[Edit::Full(&program)], || false).is_err());
    assert!(session.link.writes.is_empty());
    let mut session = Session::new(Recording::default(), &G6Only, &mut log);
    assert!(store(&mut session, Preset::new(0, 0).unwrap(), &program, || false).is_err());
    assert!(rename_bank_with_readback(&mut session, 0, "Custom").is_err());
    assert!(session.link.writes.is_empty());
    let mut session = Session::new(Recording::default(), &G7Only, &mut log);
    let error = rename_bank_with_readback(&mut session, 0, "Custom").unwrap_err();
    assert!(error.contains("VariaxBankNameRead"));
    assert!(session.link.writes.is_empty());
}

#[test]
fn bank_name_store_requires_g7_before_selection() {
    struct ReadOnly;
    impl GatePolicy for ReadOnly {
        fn allows(&self, operation: Operation) -> bool {
            matches!(
                operation,
                Operation::VariaxBankNameRead | Operation::VariaxPresetSwitch
            )
        }
    }

    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &ReadOnly, &mut log);
    assert!(store_editor_bank_name(&mut session, 1, "New bank").is_err());
    assert!(rename_bank(&mut session, 1, "New bank").is_err());
    assert!(session.link.transcript.is_empty());
}

#[test]
fn original_bank_name_send_has_zero_padding_and_no_ack_or_readback() {
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllowAll, &mut log);
    store_editor_bank_name(&mut session, 1, "New bank").unwrap();
    let wire = &session.link;
    assert_eq!(
        wire.transcript,
        [
            "out c040",
            "pause 200",
            "out f000010c0700",
            "out 6c4e65772062616e6b00000000000000000000",
            "out f7",
            "pause 700",
        ]
    );
    assert_eq!(wire.elapsed, Duration::from_millis(900));
}

#[test]
fn bank_name_reply_validation_and_timeout_keep_cleanup_order() {
    fn bank_reply(name: &str) -> Vec<u8> {
        sysex(0x6d, name_field(name, 0).unwrap())
    }

    for (reply, expected_error, elapsed) in [
        (Some(bank_reply("New bank")), None, 1000),
        (Some(bank_reply("Old bank")), Some("differs"), 1000),
        (Some(sysex(0x6d, [0; 17])), Some("Timed out"), 2000),
    ] {
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                reply,
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let result = rename_bank_with_readback(&mut session, 1, "New bank");
        match expected_error {
            Some(error) => assert!(result.unwrap_err().contains(error)),
            None => assert_eq!(result.unwrap(), "New bank"),
        }
        assert_eq!(session.sent[3], [0xc0, 64]);
        assert_eq!(session.sent[5], sysex(0x6d, []));
        assert_eq!(session.link.elapsed, Duration::from_millis(elapsed));
        assert_cleanup(&session.link.writes);
    }
}

#[test]
fn ordinary_differences_keep_original_bytes() {
    let old = packed("");
    let mut new = old;
    set_word(&mut new, 0, 0x123456);
    set_word(&mut new, 10, 0xab);
    set_word(&mut new, 11, 0xcd);
    set_word(
        &mut new,
        CHECKSUM_WORD,
        Program(&old).word(CHECKSUM_WORD) + 0x1235ce,
    );
    let previous = Program::new("", &old).unwrap();
    let next = Program::new("", &new).unwrap();
    assert_eq!(
        difference(&previous, &next).unwrap(),
        [
            0xf0, 0, 1, 0x0c, 7, 0, 0x3b, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 5, 4, 3, 2, 1, 2,
            0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 11, 10, 0, 0, 0, 0, 13, 12, 0, 0, 0, 0, 0xf7,
        ]
    );
    assert!(difference(&previous, &previous).is_none());
}

fn set_word(bytes: &mut [u8; WORDS * 3], index: usize, value: u64) {
    bytes[index * 3..][..3].copy_from_slice(&value.to_be_bytes()[5..]);
}

#[test]
fn tone_cc_uses_original_truncation() {
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllowAll, &mut log);
    edit(&mut session, &[Edit::Tone(0.5)], || false).unwrap();
    assert_eq!(session.link.writes[4], [0xb0, 79, 63]);
    assert_cleanup(&session.link.writes);
}

#[test]
fn program_requires_both_checksums_before_a_write() {
    let mut bytes = packed("");
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllowAll, &mut log);
    for index in [1089, 1090] {
        set_word(&mut bytes, index, 1);
        let result = Program::new("", &bytes)
            .and_then(|program| edit(&mut session, &[Edit::Full(&program)], || false));
        assert!(result.unwrap_err().contains("firmware checksum"));
        set_word(&mut bytes, index, 0);
    }
    set_word(&mut bytes, 1089, 1);
    set_word(&mut bytes, 1090, WORD_MASK);
    assert!(
        Program::new("", &bytes).is_ok(),
        "the two words cancel modulo 24 bits"
    );
    set_word(&mut bytes, 1089, 2);
    set_word(
        &mut bytes,
        CHECKSUM_WORD,
        Program(&packed("")).word(CHECKSUM_WORD) + 1,
    );
    assert!(
        Program::new("", &bytes)
            .err()
            .unwrap()
            .contains("host checksum")
    );
    assert!(session.link.writes.is_empty());
}

#[test]
fn full_is_the_unknown_baseline_path_for_an_edit_or_a_tuning_toggle() {
    let bytes = packed("Final");
    let program = Program::new("Final", &bytes).unwrap();
    let mut log = Quiet;
    let mut session = Session::new(Recording::default(), &AllowAll, &mut log);
    edit(&mut session, &[Edit::Full(&program)], || false).unwrap();
    assert_eq!(session.sent[2], full(&program));
    assert_eq!(session.sent.len(), 6);
    assert!(session.link.reply_read_at.is_empty());
    assert_cleanup(&session.link.writes);
}

#[test]
fn every_difference_reply_is_read_before_the_next_write_and_store_gets_its_own_reply() {
    let old = packed("Old");
    let new = packed("New");
    let previous = Program::new("Old", &old).unwrap();
    let next = Program::new("New", &new).unwrap();
    let mut log = Quiet;
    let mut session = Session::new(
        Recording {
            difference_replies: [
                vec![sysex(0x28, []), ACK[..4].to_vec(), ACK[4..].to_vec()],
                vec![ACK.to_vec()],
            ]
            .into(),
            reply: Some(ACK.to_vec()),
            ..Default::default()
        },
        &AllowAll,
        &mut log,
    );
    edit(
        &mut session,
        &[
            Edit::Difference {
                previous: &previous,
                next: &previous,
            },
            Edit::Difference {
                previous: &previous,
                next: &next,
            },
            Edit::AlternateTuning {
                previous: &next,
                transition: &previous,
                full: &next,
            },
        ],
        || false,
    )
    .unwrap();
    assert_eq!(session.link.reply_read_at, [7, 7, 7, 10]);
    assert_eq!(session.sent[2], difference(&previous, &next).unwrap());
    assert_eq!(session.sent[3], difference(&next, &previous).unwrap());
    assert_eq!(session.sent[4], full(&next));
    store(&mut session, Preset::new(0, 0).unwrap(), &next, || false).unwrap();
    assert_eq!(session.link.reply_read_at, [7, 7, 7, 10, 79]);
}

#[test]
fn missing_or_wrong_difference_reply_stops_before_the_tuning_upload() {
    let old = packed("Old");
    let new = packed("New");
    let previous = Program::new("Old", &old).unwrap();
    let next = Program::new("New", &new).unwrap();
    for (packets, expected) in [
        (vec![], "Timed out"),
        (vec![sysex(0x70, []), ACK.to_vec()], "Unexpected"),
    ] {
        let packet_count = packets.len();
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                difference_replies: [packets].into(),
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let error = edit(
            &mut session,
            &[Edit::AlternateTuning {
                previous: &previous,
                transition: &next,
                full: &next,
            }],
            || false,
        )
        .unwrap_err();
        assert!(error.contains(expected));
        assert_eq!(session.link.reply_read_at, vec![7; packet_count]);
        assert!(session.sent.iter().all(|message| message[6] != 0x43));
        assert_cleanup(&session.link.writes);
    }
}

#[test]
fn interrupted_difference_consumes_any_reply_to_recovery_eox() {
    let old = packed("Old");
    let new = packed("New");
    let previous = Program::new("Old", &old).unwrap();
    let next = Program::new("New", &new).unwrap();
    for (fail_at, expected) in [(vec![], "stopped"), (vec![5], "write failure")] {
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                difference_replies: [vec![ACK.to_vec()]].into(),
                fail_at,
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let mut checks = 0;
        let error = edit(
            &mut session,
            &[Edit::Difference {
                previous: &previous,
                next: &next,
            }],
            || {
                checks += 1;
                checks >= 4
            },
        )
        .unwrap_err();
        assert!(error.contains(expected));
        assert_eq!(session.link.reply_read_at, [7]);
        assert_cleanup(&session.link.writes);
    }
}

#[test]
fn store_refuses_a_queued_or_delayed_unread_reply_on_an_edit_link() {
    let bytes = packed("");
    let program = Program::new("", &bytes).unwrap();
    // A split reply still counts as unread, even before the assembler emits an event.
    for (delay, packet) in [(0, ACK), (0, &ACK[..4]), (2, ACK)] {
        let mut log = Quiet;
        let mut session = Session::new(
            Recording {
                notices: [(Duration::from_millis(delay), packet.to_vec())].into(),
                ..Default::default()
            },
            &AllowAll,
            &mut log,
        );
        let error =
            store(&mut session, Preset::new(0, 0).unwrap(), &program, || false).unwrap_err();
        assert!(error.contains("Unread MIDI data"));
        assert!(session.sent.iter().all(|message| message[6] != 0x61));
        if delay == 0 {
            assert!(session.link.writes.is_empty());
        } else {
            assert_cleanup(&session.link.writes);
        }
    }
}

#[path = "receiver_model.rs"]
mod receiver_model;
use receiver_model::{EditReceiver, Effect, Outcome};

fn legacy_run(start: u64, count: u64, data: impl IntoIterator<Item = u64>) -> Vec<u8> {
    let mut payload = Vec::new();
    for word in [start, count].into_iter().chain(data) {
        push_word(&mut payload, word);
    }
    sysex(0x3b, payload)
}

#[test]
fn receiver_replay_terminal_runs_follow_firmware_count_start_order() {
    let old = packed("");
    let mut new = old;
    // The cancelling pair passes both sums and reaches the terminal word.
    set_word(&mut new, 1089, 3);
    set_word(&mut new, 1090, 0xfffffd);
    let previous = Program::new("", &old).unwrap();
    let next = Program::new("", &new).unwrap();

    let mut legacy = EditReceiver {
        words: std::array::from_fn(|index| previous.word(index)),
        session_enabled: true,
        dsp_bypass: 0,
        selected_bank_name: None,
    };
    let old_frame = legacy_run(1089, 2, [3, 0xfffffd]);
    assert_eq!(legacy.receive(0x3b, &old_frame[7..]), Outcome::Waiting);
    assert_eq!(legacy.words[2..4], [3, 0xfffffd]);
    assert_eq!(legacy.words[1089..1091], [0, 0]);

    legacy.words = std::array::from_fn(|index| previous.word(index));
    assert_eq!(
        legacy.receive(0x3b, &legacy_run(1090, 1, [0x789abc])[7..]),
        Outcome::Waiting
    );
    assert_eq!(legacy.words[1], 0x789abc);
    assert_eq!(legacy.words[1090], 0);

    let mut log = Quiet;
    let mut session = Session::new(
        Recording {
            difference_replies: [vec![ACK.to_vec()]].into(),
            ..Default::default()
        },
        &AllowAll,
        &mut log,
    );
    edit(
        &mut session,
        &[Edit::Difference {
            previous: &previous,
            next: &next,
        }],
        || false,
    )
    .unwrap();
    let mut receiver = EditReceiver {
        words: std::array::from_fn(|index| previous.word(index)),
        session_enabled: true,
        dsp_bypass: 0,
        selected_bank_name: None,
    };
    assert_eq!(
        receiver.receive(session.sent[2][6], &session.sent[2][7..]),
        Outcome::Complete(&[Effect::Reply(0x71), Effect::Reload])
    );
    assert_eq!(
        receiver.words,
        std::array::from_fn(|index| next.word(index))
    );
    assert_eq!(session.link.reply_read_at, [7]);
}

#[test]
fn receiver_replay_unknown_baseline_requires_a_full_upload() {
    let mut bytes = packed("");
    set_word(&mut bytes, 0, 1);
    set_word(&mut bytes, 1, 4);
    set_word(&mut bytes, 2, 17);
    set_word(
        &mut bytes,
        CHECKSUM_WORD,
        Program(&packed("")).word(CHECKSUM_WORD) + 22,
    );
    let next = Program::new("", &bytes).unwrap();
    let mut receiver = EditReceiver {
        words: [0; WORDS],
        session_enabled: true,
        dsp_bypass: 0,
        selected_bank_name: None,
    };
    let legacy = legacy_run(0, 1091, (0..1091).map(|index| next.word(index)));
    assert_eq!(receiver.receive(0x3b, &legacy[7..]), Outcome::Unknown);
    assert_eq!(receiver.words[0], 0);
    assert_eq!(
        receiver.words[4], 17,
        "legacy data is parsed as a second run"
    );
    let mut receiver = EditReceiver {
        words: [0; WORDS],
        session_enabled: true,
        dsp_bypass: 0,
        selected_bank_name: None,
    };
    let message = full(&next);
    assert_eq!(
        receiver.receive(message[6], &message[7..]),
        Outcome::Complete(&[Effect::Reload])
    );
    assert_eq!(
        receiver.words,
        std::array::from_fn(|index| next.word(index))
    );
}

/// The private differential corpus is supplied by verify_variax_write.py.
#[test]
#[ignore = "requires the local original Workbench classes and factory corpus"]
fn original_transcripts() {
    let root = std::env::var_os("VARIAX_WRITE_REFERENCE").expect("run verify_variax_write.py");
    let root = FilePath::new(&root);
    let names = std::fs::read_to_string(root.join("names.txt")).unwrap();
    let names: Vec<_> = names.lines().collect();
    assert_eq!(names.len(), 60);
    let programs: Vec<[u8; WORDS * 3]> = (0..names.len())
        .map(|index| {
            std::fs::read(root.join(format!("rust-{index}-normal.bin")))
                .unwrap()
                .try_into()
                .unwrap()
        })
        .collect();
    let programs: Vec<_> = names
        .iter()
        .zip(&programs)
        .map(|(name, bytes)| Program::new(name, bytes).unwrap())
        .collect();
    let transitions: Vec<[u8; WORDS * 3]> = (0..names.len())
        .map(|index| {
            std::fs::read(root.join(format!("rust-{index}-muted.bin")))
                .unwrap()
                .try_into()
                .unwrap()
        })
        .collect();
    for (index, program) in programs.iter().enumerate() {
        let mut log = Quiet;
        let link = Recording {
            difference_replies: [vec![ACK.to_vec()], vec![ACK.to_vec()]].into(),
            ..Default::default()
        };
        let mut session = Session::new(link, &AllowAll, &mut log);
        let previous = &programs[(index + programs.len() - 1) % programs.len()];
        edit(
            &mut session,
            &[
                Edit::Full(program),
                Edit::Difference {
                    previous: program,
                    next: program,
                },
                Edit::Difference {
                    previous: program,
                    next: previous,
                },
                Edit::AlternateTuning {
                    previous,
                    transition: &Program::new(names[index], &transitions[index]).unwrap(),
                    full: program,
                },
                Edit::Tone(0.5),
            ],
            || false,
        )
        .unwrap();
        assert_reference(root, &session, index, "edit");

        let location = Preset::new((index / 5) as u8, (index % 5) as u8).unwrap();
        let link = Recording {
            reply: Some(ACK.to_vec()),
            ..Default::default()
        };
        let mut session = Session::new(link, &AllowAll, &mut log);
        store(&mut session, location, program, || false).unwrap();
        assert_reference(root, &session, index, "store");

        let bank_name = "Custom bank";
        let link = Recording {
            reply: Some(sysex(0x6d, name_field(bank_name, 0).unwrap())),
            ..Default::default()
        };
        let mut session = Session::new(link, &AllowAll, &mut log);
        rename_bank_with_readback(&mut session, location.bank(), bank_name).unwrap();
        assert_reference(root, &session, index, "bank");
    }
}

fn assert_reference(root: &FilePath, session: &Session<'_, Recording>, index: usize, kind: &str) {
    let reference =
        std::fs::read_to_string(root.join(format!("reference-{index}-{kind}.txt"))).unwrap();
    let actual = &session.link.transcript;
    assert_eq!(
        actual.len(),
        reference.lines().count(),
        "slot {index}, {kind} event count"
    );
    for (event, (actual, expected)) in actual.iter().zip(reference.lines()).enumerate() {
        assert!(
            actual == expected,
            "slot {index}, {kind} event {event} differs"
        );
    }
}

mod editor_library {
    use super::*;
    use crate::family::variax::{
        PRESETS_PER_BANK,
        editor_library::{Playback, PlaybackFailure, Task, download, download_on_connect},
        procedures,
        tests::{bank_reply, encode_reply},
    };
    use crate::session::testing::{Fake, packets};
    use std::cell::Cell;

    type Script = Vec<(Vec<u8>, Vec<Vec<u8>>)>;
    const VARIAX_HEADER: &[u8] = &[0xf0, 0, 1, 0x0c, 7, 0];
    const FIRST_BLOCK: &[u8] = &[
        0xf0, 0, 1, 0x0c, 7, 0, 0x3c, 0, 2, 0, 0, 0, 0, 3, 5, 3, 0, 0, 0, 0xf7,
    ];
    const SECOND_BLOCK: &[u8] = &[
        0xf0, 0, 1, 0x0c, 7, 0, 0x3c, 0, 2, 0, 0, 0, 0, 3, 7, 3, 0, 0, 0, 0xf7,
    ];

    fn append(script: &mut Script, bytes: &[u8]) {
        script.push((bytes.to_vec(), vec![]));
    }

    fn start(refresh: bool) -> Script {
        let mut result = vec![
            (vec![0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7], vec![]),
            (vec![0xf0, 0, 1, 0x0c, 7, 0, 0x2a, 1, 0xf7], vec![]),
        ];
        if refresh {
            dsp(&mut result, true);
        }
        result
    }

    fn dsp(script: &mut Script, bypass: bool) {
        append(script, VARIAX_HEADER);
        append(script, &[0x4c, u8::from(bypass)]);
        append(script, &[0xf7]);
    }

    fn read_preset(script: &mut Script, program: u8) {
        append(script, &[0xc0, program]);
        let mut metadata = [0; 96];
        metadata[..5].copy_from_slice(b"Sound");
        script.push((FIRST_BLOCK.to_vec(), packets(&encode_reply(&metadata))));
        script.push((SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))));
    }

    fn read_bank(script: &mut Script, highest: u8, named: bool) {
        for program in (highest + 1 - PRESETS_PER_BANK..=highest).rev() {
            read_preset(script, program);
        }
        append(script, VARIAX_HEADER);
        append(script, &[0x6d]);
        script.push((
            vec![0xf7],
            if named {
                packets(&bank_reply(b"Bank"))
            } else {
                vec![]
            },
        ));
    }

    fn read_start_bank(script: &mut Script) {
        append(script, VARIAX_HEADER);
        append(script, &[0x6d]);
        script.push((vec![0xf7], packets(&bank_reply(b"Bank"))));
    }

    #[test]
    fn reconnect_identification_reads_only_the_working_buffer_and_current_bank() {
        use crate::family::variax::{
            BankName, PresetMetadata,
            backup::LoadedVariax,
            editor_library::{StartupSelection, identify_reconnected},
        };
        let mut raw = [0; 192];
        raw[..5].copy_from_slice(b"Sound");
        let starting = PresetMetadata::from_bytes(raw).unwrap();
        let position = Preset::new(2, 3).unwrap();
        let library = LoadedVariax {
            original: None,
            presets: vec![(position, starting)],
            bank_names: vec![(
                2,
                BankName {
                    name: "Bank".into(),
                    reply: Vec::new(),
                },
            )],
        };
        let mut first = [0; 96];
        first[..5].copy_from_slice(b"Sound");
        let mut script = vec![
            (FIRST_BLOCK.to_vec(), packets(&encode_reply(&first))),
            (SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))),
        ];
        read_start_bank(&mut script);
        let mut quiet = Quiet;
        let mut session = Session::new(
            Fake::from_bytes(Path::VariaxViaPodxt, script),
            &AllowAll,
            &mut quiet,
        );
        assert_eq!(
            identify_reconnected(&mut session, &library, &|| false).unwrap(),
            StartupSelection::Bank {
                bank: 2,
                matches: 1,
                slot: Some(position)
            }
        );
        session.link.assert_finished();
    }

    fn play_buffer(script: &mut Script, program: &Program<'_>) {
        for chunk in full(program).chunks(BRIDGE_CHUNK) {
            append(script, chunk);
        }
    }

    fn finish(script: &mut Script) {
        append(script, SESSION_OFF);
        append(script, BRIDGE_OFF);
    }

    #[test]
    fn refresh_and_backup_read_the_same_banks_then_play_clean_or_dirty() {
        let bytes = packed("Sound");
        let working = Program::new("Sound", &bytes).unwrap();
        let current = Preset::new(1, 2).unwrap();
        for (refresh, dirty) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut script = start(refresh);
            for highest in [4, 64, 69, 74, 79, 84, 89, 94, 99, 104, 109, 59] {
                read_bank(&mut script, highest, highest != 64);
            }
            if refresh {
                dsp(&mut script, false);
                play_buffer(&mut script, &working);
            }
            if dirty {
                play_buffer(&mut script, &working);
            } else {
                append(&mut script, &[0xc0, 62]);
            }
            finish(&mut script);
            let task = if refresh {
                Task::Refresh {
                    name: "Sound",
                    working: &working,
                }
            } else {
                Task::SaveBackupBundle
            };
            let playback = if dirty {
                Playback::Working(&working)
            } else {
                Playback::Stored(current)
            };
            let mut quiet = Quiet;
            let mut session = Session::new(
                Fake::from_bytes(Path::VariaxViaPodxt, script),
                &AllowAll,
                &mut quiet,
            );
            let mut progress = Vec::new();
            let (result, cleanup_failed) = download(
                &mut session,
                task,
                playback,
                || false,
                |preset| progress.push(preset),
                |library| {
                    assert_eq!(library.presets.len(), 60);
                    assert_eq!(library.bank_names.len(), 11);
                    assert_eq!(library.bank_names[1].0, 2);
                    Ok(())
                },
            );
            result.unwrap();
            assert!(!cleanup_failed);
            assert!(progress.into_iter().eq(Preset::all()));
            session.link.assert_finished();
        }
    }

    #[test]
    fn variax_500_uses_the_shared_editor_transcript_on_every_supported_route() {
        use crate::identity::{REQUEST, tests::VARIAX_600};
        use crate::session::RouteClass;

        let mut identity = VARIAX_600;
        identity[10] = 0;
        identity[12..16].copy_from_slice(b"0310");
        let before = packed("Previous");
        let after = packed("Next");
        let previous = Program::new("Previous", &before).unwrap();
        let next = Program::new("Next", &after).unwrap();
        let delta = difference(&previous, &next).unwrap();

        for route in [
            RouteClass::LinuxVariaxUsbInterface,
            RouteClass::MacVariaxUsbInterface,
            RouteClass::WindowsVariaxUsbInterface,
            RouteClass::LinuxVariaxViaPodxtUsb,
            RouteClass::MacVariaxViaPodxtUsb,
        ] {
            for (member, revision, admitted) in [
                (0, *b"0310", true),
                (0, *b"0305", false),
                (4, *b"0310", false),
            ] {
                identity[10] = member;
                identity[12..16].copy_from_slice(&revision);
                let mut script = vec![(REQUEST.into(), packets(&identity))];
                if admitted {
                    let standalone = route.is_variax_usb_interface();
                    script.extend(start(false).into_iter().skip(usize::from(standalone)));
                    // Setup emits no working-buffer upload. The first full program
                    // comes from the explicit editor action in the callback below.
                    play_buffer(&mut script, &previous);
                    append(&mut script, &[0xb0, 79, 63]);
                    for packet in [
                        &delta[..HEADER.len() + 1],
                        &delta[HEADER.len() + 1..delta.len() - 1],
                        &[0xf7],
                    ] {
                        for chunk in packet.chunks(BRIDGE_CHUNK) {
                            append(&mut script, chunk);
                        }
                    }
                    append(&mut script, SESSION_OFF);
                    if !standalone {
                        append(&mut script, BRIDGE_OFF);
                    }
                }
                let mut link = Fake::from_bytes(Path::VariaxViaPodxt, script);
                link.route = route;
                let mut quiet = Quiet;
                let mut session = Session::new(link, &AllowAll, &mut quiet);
                let result = crate::family::variax::with_editor_connection_for(
                    &mut session,
                    || false,
                    || panic!("cleanup"),
                    |_| panic!("identity missing"),
                    true,
                    |session| {
                        edit_editor_connected(session, Edit::Full(&previous), || false)?;
                        edit_editor_connected(session, Edit::Tone(0.5), || false)?;
                        edit_editor_connected(
                            session,
                            Edit::Difference {
                                previous: &previous,
                                next: &next,
                            },
                            || false,
                        )
                    },
                );
                assert_eq!(result.is_ok(), admitted, "{route:?}: {result:?}");
                session.link.assert_finished();
            }
        }
    }

    #[test]
    fn connection_refresh_uses_the_approved_playback_count_without_reselecting() {
        use crate::identity::{REQUEST, tests::VARIAX_600};

        let mut identity = VARIAX_600;
        identity[12..16].copy_from_slice(b"0310");
        let bytes = packed("Edited");
        let working = Program::new("Edited", &bytes).unwrap();
        for (variax_500, fail_post_task) in [(false, false), (false, true), (true, false)] {
            identity[10] = if variax_500 { 0 } else { 4 };
            // Successful preflight after reopening the Mac relay. The fake
            // checks that the two identity packets require only one request.
            let mut script = vec![(REQUEST.into(), packets(&identity))];
            script.extend(start(false));
            let mut metadata = [0; 96];
            metadata[..6].copy_from_slice(b"Edited");
            script.push((FIRST_BLOCK.to_vec(), packets(&encode_reply(&metadata))));
            script.push((SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))));
            read_start_bank(&mut script);
            dsp(&mut script, true);
            for highest in [4, 64, 69, 74, 79, 84, 89, 94, 99, 104, 109, 59] {
                read_bank(&mut script, highest, true);
            }
            dsp(&mut script, false);
            play_buffer(&mut script, &working);
            let after_upload = script.len();
            let post_task = script.len();
            if !variax_500 {
                play_buffer(&mut script, &working);
            }
            if fail_post_task {
                script.truncate(post_task + 1);
                append(&mut script, &[0xf7]);
            }
            finish(&mut script);

            let mut quiet = Quiet;
            let mut fake = Fake::from_bytes(Path::VariaxViaPodxt, script);
            if fail_post_task {
                fake.fail_at = vec![post_task];
            }
            let mut session = Session::new(fake, &AllowAll, &mut quiet);
            let verified = crate::family::variax::backup::identify_for_refresh_checked(
                &mut session,
                &|| false,
                |identity| {
                    if variax_500 {
                        assert!(procedures::is_variax_500_read_only_identity(identity));
                        Ok(())
                    } else {
                        procedures::check_identity(identity)
                    }
                },
            )
            .unwrap();
            assert_eq!(verified.requests, 1);
            let (result, cleanup_failed) =
                crate::family::variax::editor_library::download_on_connect_with_playback(
                    &mut session,
                    Some(|metadata: crate::family::variax::PresetMetadata| {
                        assert_eq!(metadata.name, "Edited");
                        Ok(bytes)
                    }),
                    !variax_500,
                    || false,
                    |_| {},
                );
            let completed = result.unwrap().unwrap();
            assert!(!cleanup_failed);
            assert_eq!(completed.library.presets.len(), 60);
            assert_eq!(completed.library.bank_names.len(), 12);
            assert_eq!(
                matches!(
                    completed.playback_failure,
                    Some(PlaybackFailure::PostTask(_))
                ),
                fail_post_task
            );
            assert_eq!(
                session.link.write_times[after_upload] - session.link.write_times[after_upload - 1],
                if variax_500 {
                    VARIAX_500_UPLOAD_QUIET
                } else {
                    Duration::ZERO
                }
            );
            session.link.assert_finished();
        }
    }

    #[test]
    fn read_only_connection_refresh_restores_dsp_before_recall_or_release() {
        for (cancel, read_fails) in [(false, false), (true, false), (false, true)] {
            let mut script = start(false);
            let mut metadata = [0; 96];
            metadata[..5].copy_from_slice(b"Sound");
            script.push((FIRST_BLOCK.to_vec(), packets(&encode_reply(&metadata))));
            script.push((SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))));
            read_start_bank(&mut script);
            dsp(&mut script, true);
            if cancel {
                read_preset(&mut script, 4);
                read_preset(&mut script, 3);
            } else if read_fails {
                append(&mut script, &[0xc0, 4]);
                append(&mut script, FIRST_BLOCK);
            } else {
                for highest in [4, 64, 69, 74, 79, 84, 89, 94, 99, 104, 109, 59] {
                    read_bank(&mut script, highest, true);
                }
            }
            dsp(&mut script, false);
            finish(&mut script);

            let mut quiet = Quiet;
            let mut session = Session::new(
                Fake::from_bytes(Path::VariaxViaPodxt, script),
                &AllowAll,
                &mut quiet,
            );
            let read = Cell::new(0);
            let (result, cleanup_failed) = download_on_connect(
                &mut session,
                None::<fn(_) -> Result<procedures::Image, String>>,
                || cancel && read.get() > 0,
                |_| read.set(read.get() + 1),
            );
            assert!(!cleanup_failed);
            if read_fails {
                assert!(matches!(result, Err(error) if error.contains("Timed out")));
            } else if cancel {
                assert!(result.unwrap().is_none());
            } else {
                let completed = result.unwrap().unwrap();
                assert_eq!(completed.library.presets.len(), 60);
            }
            session.link.assert_finished();
        }
    }

    #[test]
    fn refresh_mid_bank_stop_discards_partial_bank_and_restores_dsp_at_release() {
        let mut script = start(true);
        read_preset(&mut script, 4);
        read_preset(&mut script, 3);
        dsp(&mut script, false);
        finish(&mut script);

        let checks = Cell::new(0);
        let result = stopped_or_failed_refresh(script, vec![], || {
            let checked = checks.get();
            checks.set(checked + 1);
            checked > 0
        });
        assert_eq!(checks.get(), 2);
        assert_eq!(result, (Ok(None), false));
    }

    #[test]
    fn refresh_failures_restore_dsp_at_release() {
        for (failure, expected) in [
            ("timeout", "Timed out"),
            ("invalid metadata", "preset name contains non-ASCII bytes"),
            ("transport", "simulated write failure"),
            ("DSP cleanup", "Variax DSP restore failed"),
        ] {
            let mut script = start(true);
            let mut fail_at = Vec::new();
            match failure {
                "invalid metadata" => {
                    let mut invalid = [0; 96];
                    invalid[0] = 0xff;
                    append(&mut script, &[0xc0, 4]);
                    script.push((FIRST_BLOCK.to_vec(), packets(&encode_reply(&invalid))));
                    script.push((SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))));
                }
                _ => {
                    if failure == "transport" {
                        fail_at.push(script.len());
                    }
                    append(&mut script, &[0xc0, 4]);
                    if failure != "transport" {
                        append(&mut script, FIRST_BLOCK);
                    }
                }
            }
            if failure == "DSP cleanup" {
                fail_at.push(script.len() + 1);
            }
            dsp(&mut script, false);
            finish(&mut script);

            let (result, cleanup_failed) = stopped_or_failed_refresh(script, fail_at, || false);
            let error = result.unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert_eq!(cleanup_failed, failure == "DSP cleanup");
            if cleanup_failed {
                assert!(error.starts_with("Timed out"), "{error}");
            }
        }
    }

    fn stopped_or_failed_refresh(
        script: Script,
        fail_at: Vec<usize>,
        stopping: impl Fn() -> bool,
    ) -> (Result<Option<()>, String>, bool) {
        let bytes = packed("Sound");
        let working = Program::new("Sound", &bytes).unwrap();
        let mut quiet = Quiet;
        let mut fake = Fake::from_bytes(Path::VariaxViaPodxt, script);
        fake.fail_at = fail_at;
        let mut session = Session::new(fake, &AllowAll, &mut quiet);
        let result = download(
            &mut session,
            Task::Refresh {
                name: "Sound",
                working: &working,
            },
            Playback::Stored(Preset::new(0, 0).unwrap()),
            stopping,
            |preset| assert_eq!(preset.slot(), 0),
            |_| panic!("stopped or failed Refresh must not publish"),
        );
        session.link.assert_finished();
        result
    }

    #[test]
    fn refresh_cancel_after_bank_reselects_then_uploads_without_post_task() {
        let bytes = packed("Sound");
        let working = Program::new("Sound", &bytes).unwrap();
        for (name, expected_pc) in [("Sound", 0), ("Other", 55)] {
            let mut script = start(true);
            read_bank(&mut script, 4, true);
            append(&mut script, &[0xc0, expected_pc]);
            play_buffer(&mut script, &working);
            dsp(&mut script, false);
            finish(&mut script);
            let mut quiet = Quiet;
            let mut session = Session::new(
                Fake::from_bytes(Path::VariaxViaPodxt, script),
                &AllowAll,
                &mut quiet,
            );
            let checks = Cell::new(0);
            let (result, cleanup_failed) = download(
                &mut session,
                Task::Refresh {
                    name,
                    working: &working,
                },
                Playback::Stored(Preset::new(0, 0).unwrap()),
                || {
                    let checked = checks.get();
                    checks.set(checked + 1);
                    checked >= 5
                },
                |_| {},
                |_| -> Result<(), String> { panic!("cancelled refresh must not publish") },
            );
            assert_eq!(result, Ok(None));
            assert!(!cleanup_failed);
            session.link.assert_finished();
        }
    }

    fn start_patch_block() -> Script {
        let mut script = vec![(vec![0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7], vec![])];
        append(&mut script, VARIAX_HEADER);
        append(&mut script, &[0x2a, 1]);
        append(&mut script, &[0xf7]);
        dsp(&mut script, true);
        script
    }

    fn finish_patch_block(script: &mut Script) {
        append(script, VARIAX_HEADER);
        append(script, &[0x2a, 0]);
        append(script, &[0xf7]);
        append(script, BRIDGE_OFF);
    }

    #[test]
    fn sync_post_task_is_between_dsp_enable_and_link_release() {
        for writing in [false, true] {
            let mut script = start_patch_block();
            dsp(&mut script, false);
            for _ in 0..=usize::from(writing) {
                append(&mut script, &[0xc0, 64]);
            }
            finish_patch_block(&mut script);
            let mut quiet = Quiet;
            let mut session = Session::new(
                Fake::from_bytes(Path::VariaxViaPodxt, script),
                &AllowAll,
                &mut quiet,
            );
            let selected = Playback::Stored(Preset::new(1, 0).unwrap());
            editor_patch_block(
                &mut session,
                writing,
                |_| Ok(()),
                |session| {
                    if writing {
                        selected.send(session)?;
                    }
                    selected.send(session)
                },
            )
            .unwrap();
            session.link.assert_finished();
        }
    }

    #[test]
    fn variax_500_live_upload_waits_before_held_commands_and_cancel_cleanup() {
        use crate::identity::{REQUEST, tests::VARIAX_600};
        use crate::session::RouteClass;
        let bytes = packed("Edited");
        let program = Program::new("Edited", &bytes).unwrap();
        for route in [
            RouteClass::LinuxVariaxUsbInterface,
            RouteClass::MacVariaxUsbInterface,
            RouteClass::WindowsVariaxUsbInterface,
            RouteClass::LinuxVariaxViaPodxtUsb,
            RouteClass::MacVariaxViaPodxtUsb,
            RouteClass::WindowsVariaxViaPodxtUsb,
        ] {
            for (variax_500, cancel) in [(false, false), (true, false), (true, true)] {
                let standalone = route.is_variax_usb_interface();
                let mut identity = VARIAX_600;
                identity[10] = if variax_500 { 0 } else { 4 };
                identity[12..16].copy_from_slice(b"0310");
                let mut script = vec![(REQUEST.to_vec(), packets(&identity))];
                script.extend(start(false).into_iter().skip(usize::from(standalone)));
                play_buffer(&mut script, &program);
                let after_upload = script.len();
                if !cancel {
                    append(&mut script, &[0xb0, 79, 63]);
                }
                append(&mut script, SESSION_OFF);
                if !standalone {
                    append(&mut script, BRIDGE_OFF);
                }

                let mut link = Fake::from_bytes(Path::VariaxViaPodxt, script);
                link.route = route;
                let cancelled = Rc::new(Cell::new(false));
                if cancel {
                    let cancelled = Rc::clone(&cancelled);
                    link.on_pause = Some(Box::new(move |duration| {
                        if duration == VARIAX_500_UPLOAD_QUIET {
                            cancelled.set(true);
                        }
                    }));
                }
                let mut quiet = Quiet;
                let mut session = Session::new(link, &AllowAll, &mut quiet);
                crate::family::variax::with_editor_connection_for(
                    &mut session,
                    || cancelled.get(),
                    || panic!("cleanup"),
                    |_| panic!("identity"),
                    variax_500,
                    |session| {
                        session.exchange(&AllowAll, &mut Quiet, |session| {
                            edit_editor_connected(session, Edit::Full(&program), || cancelled.get())
                        })?;
                        if !cancelled.get() {
                            edit_editor_connected(session, Edit::Tone(0.5), || false)?;
                        }
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(cancelled.get(), cancel);
                assert_eq!(
                    session.link.write_times[after_upload]
                        - session.link.write_times[after_upload - 1],
                    if variax_500 {
                        VARIAX_500_UPLOAD_QUIET
                    } else {
                        Duration::ZERO
                    },
                    "{route:?}, cancel {cancel}"
                );
                session.link.assert_finished();
            }
        }
    }

    #[test]
    fn ambiguous_final_upload_chunk_waits_before_termination_and_release() {
        use crate::identity::{REQUEST, tests::VARIAX_600};
        use crate::session::RouteClass;

        let image = packed("Draft");
        let program = Program::new("Draft", &image).unwrap();
        for (variax_500, terminator_fails) in [(true, false), (true, true), (false, false)] {
            let mut identity = VARIAX_600;
            identity[10] = if variax_500 { 0 } else { 4 };
            identity[12..16].copy_from_slice(b"0310");
            let mut script = vec![(REQUEST.to_vec(), packets(&identity))];
            script.extend(start(false).into_iter().skip(1));
            let first_chunk = script.len();
            play_buffer(&mut script, &program);
            let last_chunk = script.len() - 1;
            append(&mut script, &[0xf7]);
            append(&mut script, SESSION_OFF);
            let mut link = Fake::from_bytes(Path::VariaxViaPodxt, script);
            link.route = RouteClass::WindowsVariaxUsbInterface;
            // Fake records bytes reaching the device before reporting failure.
            link.fail_at.push(last_chunk);
            if terminator_fails {
                link.fail_at.push(last_chunk + 1);
            }
            let mut quiet = Quiet;
            let mut session = Session::new(link, &AllowAll, &mut quiet);
            let error = crate::family::variax::with_editor_connection_for(
                &mut session,
                || false,
                || panic!("cleanup"),
                |_| panic!("identity"),
                variax_500,
                |session| edit_editor_connected(session, Edit::Full(&program), || false),
            )
            .unwrap_err();
            assert!(error.contains("simulated write failure"));
            assert_eq!(error.contains("termination also failed"), terminator_fails);
            let link = session.link;
            assert_eq!(
                link.writes[first_chunk..=last_chunk].concat(),
                full(&program)
            );
            let quiet_time = if variax_500 {
                VARIAX_500_UPLOAD_QUIET
            } else {
                Duration::ZERO
            };
            assert_eq!(
                link.write_times[last_chunk + 1] - link.write_times[last_chunk],
                quiet_time
            );
            assert_eq!(
                link.write_times[last_chunk + 2] - link.write_times[last_chunk + 1],
                quiet_time
            );
            assert!(link.elapsed() >= link.write_times[last_chunk + 2]);
            link.assert_finished();
        }
    }

    #[test]
    fn variax_500_bank_task_playback_waits_before_session_off() {
        use crate::identity::{REQUEST, tests::VARIAX_600};

        let mut identity = VARIAX_600;
        identity[10] = 0;
        identity[12..16].copy_from_slice(b"0310");
        let bytes = packed("Draft");
        let program = Program::new("Draft", &bytes).unwrap();
        let mut script = vec![(REQUEST.to_vec(), packets(&identity))];
        script.extend(start_patch_block());
        append(
            &mut script,
            &[0xc0, Preset::new(1, 0).unwrap().program_number()],
        );
        append(&mut script, VARIAX_HEADER);
        let mut field = [0; 19];
        field[0] = 0x6c;
        field[1..5].copy_from_slice(b"Bank");
        append(&mut script, &field);
        append(&mut script, &[0xf7]);
        dsp(&mut script, false);
        play_buffer(&mut script, &program);
        let release_start = script.len();
        finish_patch_block(&mut script);

        let mut quiet = Quiet;
        let link = Fake::from_bytes(Path::VariaxViaPodxt, script);
        let mut session = Session::new(link, &AllowAll, &mut quiet);
        procedures::identify_checked(&mut session, procedures::check_read_identity).unwrap();
        editor_patch_block(
            &mut session,
            true,
            |session| store_editor_bank_name(session, 1, "Bank"),
            |session| Playback::Working(&program).send(session),
        )
        .unwrap();
        assert_eq!(
            session.link.write_times[release_start] - session.link.write_times[release_start - 1],
            VARIAX_500_UPLOAD_QUIET
        );
        session.link.assert_finished();
    }

    #[test]
    fn variax_500_single_store_uses_one_upload_and_never_retries() {
        use crate::identity::{REQUEST, tests::VARIAX_600};
        use crate::session::RouteClass;

        let mut identity = VARIAX_600;
        identity[10] = 0;
        identity[12..16].copy_from_slice(b"0310");
        let bytes = packed("Sound");
        let program = Program::new("Sound", &bytes).unwrap();
        for route in [
            RouteClass::LinuxVariaxUsbInterface,
            RouteClass::MacVariaxUsbInterface,
            RouteClass::WindowsVariaxUsbInterface,
            RouteClass::LinuxVariaxViaPodxtUsb,
            RouteClass::MacVariaxViaPodxtUsb,
        ] {
            for ack in [false, true] {
                let mut script = vec![(REQUEST.to_vec(), packets(&identity))];
                dsp(&mut script, true);
                play_buffer(&mut script, &program);
                let store_start = script.len();
                append(&mut script, VARIAX_HEADER);
                append(&mut script, &[0x61, 4]);
                script.push((vec![0xf7], if ack { packets(ACK) } else { Vec::new() }));
                dsp(&mut script, false);

                let mut link = Fake::from_bytes(Path::VariaxViaPodxt, script);
                link.route = route;
                let mut quiet = Quiet;
                let mut session = Session::new(link, &AllowAll, &mut quiet);
                procedures::identify_checked(&mut session, |identity| {
                    assert!(procedures::is_variax_500_read_only_identity(identity));
                    Ok(())
                })
                .unwrap();
                let result = editor_patch_block_connected(
                    &mut session,
                    true,
                    |session| {
                        store_editor_patch_with_cancellable_ack(
                            session,
                            Preset::new(0, 0).unwrap(),
                            &program,
                            || false,
                        )
                        .map_err(|error| error.to_string())
                    },
                    |_| Ok(()),
                );
                if ack {
                    result.unwrap();
                } else {
                    assert!(result.unwrap_err().contains("Timed out waiting"));
                }
                assert_eq!(
                    session.link.write_times[store_start]
                        - session.link.write_times[store_start - 1],
                    VARIAX_500_UPLOAD_QUIET + Duration::from_millis(1),
                    "one poll for a 0x74 notice before the store"
                );
                session.link.assert_finished();
            }
        }
    }

    #[test]
    fn sync_store_failures_restore_dsp_at_release_without_post_task() {
        let bytes = packed("Sound");
        let program = Program::new("Sound", &bytes).unwrap();
        let position = Preset::new(0, 0).unwrap();
        for (fail_store, reply, expected) in [
            (true, None, "simulated write failure"),
            (false, Some(0x74), "Unexpected Variax store acknowledgement"),
            (false, None, "Timed out waiting for the Variax store reply"),
        ] {
            let mut script = start_patch_block();
            play_buffer(&mut script, &program);
            append(&mut script, VARIAX_HEADER);
            append(&mut script, &[0x61, 4]);
            let store_end = script.len();
            script.push((
                vec![0xf7],
                reply.map_or_else(Vec::new, |command| {
                    vec![vec![0xf0, 0, 1, 0x0c, 7, 4, command, 0xf7]]
                }),
            ));
            if fail_store {
                // A failed final write still gets a SysEx terminator.
                append(&mut script, &[0xf7]);
            }
            dsp(&mut script, false);
            finish_patch_block(&mut script);

            let mut quiet = Quiet;
            let mut fake = Fake::from_bytes(Path::VariaxViaPodxt, script);
            if fail_store {
                fake.fail_at.push(store_end);
            }
            let mut session = Session::new(fake, &AllowAll, &mut quiet);
            let error = editor_patch_block(
                &mut session,
                true,
                |session| {
                    store_editor_patch(session, position, &program, || false)
                        .map_err(|error| error.to_string())
                },
                |_| panic!("failed Sync must not play back"),
            )
            .unwrap_err();
            assert!(error.contains(expected), "{error}");
            session.link.assert_finished();
        }
    }

    #[test]
    fn sync_read_invalid_metadata_restores_dsp_at_release_without_post_task() {
        let mut script = start_patch_block();
        append(&mut script, &[0xc0, 4]);
        let mut invalid = [0; 96];
        invalid[0] = 0xff;
        script.push((FIRST_BLOCK.to_vec(), packets(&encode_reply(&invalid))));
        script.push((SECOND_BLOCK.to_vec(), packets(&encode_reply(&[0; 96]))));
        dsp(&mut script, false);
        finish_patch_block(&mut script);

        let mut quiet = Quiet;
        let mut session = Session::new(
            Fake::from_bytes(Path::VariaxViaPodxt, script),
            &AllowAll,
            &mut quiet,
        );
        let error = editor_patch_block(
            &mut session,
            false,
            |session| procedures::read_editor_patch(session, Preset::new(0, 0), || false),
            |_| panic!("failed Sync must not play back"),
        )
        .unwrap_err();
        assert_eq!(error, "preset name contains non-ASCII bytes");
        session.link.assert_finished();
    }

    #[test]
    fn backup_cancellation_retains_completed_banks_and_skips_playback() {
        let mut script = start(false);
        read_bank(&mut script, 4, true);
        for program in [64, 69, 74, 79, 84, 89, 94, 99, 104, 109, 59] {
            read_preset(&mut script, program);
        }
        finish(&mut script);
        let mut quiet = Quiet;
        let mut session = Session::new(
            Fake::from_bytes(Path::VariaxViaPodxt, script),
            &AllowAll,
            &mut quiet,
        );
        let checks = Cell::new(0);
        let (result, _) = download(
            &mut session,
            Task::SaveBackupBundle,
            Playback::Stored(Preset::new(0, 0).unwrap()),
            || {
                let checked = checks.get();
                checks.set(checked + 1);
                checked >= 5
            },
            |_| {},
            |library| {
                assert_eq!(library.presets.len(), 5);
                assert_eq!(library.bank_names.len(), 1);
                Ok(())
            },
        );
        assert_eq!(result, Ok(Some(())));
        session.link.assert_finished();
    }
}

#[test]
fn connected_live_programs_stream_with_native_pacing_and_no_reply_wait() {
    let before = packed("Previous");
    let after = packed("Next");
    let previous = Program::new("Previous", &before).unwrap();
    let next = Program::new("Next", &after).unwrap();
    let delta = difference(&previous, &next).unwrap();
    let upload = full(&next);
    let expected: Vec<_> = [
        &delta[..HEADER.len() + 1],
        &delta[HEADER.len() + 1..delta.len() - 1],
        &[0xf7],
        &upload,
    ]
    .into_iter()
    .flat_map(|bytes| bytes.chunks(BRIDGE_CHUNK))
    .collect();

    let mut link = Recording::default();
    let mut quiet = Quiet;
    let mut session = Session::new(&mut link as &mut dyn Link, &AllowAll, &mut quiet);
    edit_editor_connected(
        &mut session,
        Edit::AlternateTuning {
            previous: &previous,
            transition: &next,
            full: &next,
        },
        || false,
    )
    .unwrap();
    assert_eq!(link.writes, expected);
    assert_eq!(link.live_program_chunks, expected.len());
    assert_eq!(link.elapsed, Duration::ZERO);
}
