//! Synthetic 500/700 reads from Luca's #549 USB Interface report.
//! The fake models the observed bare messages, not an admitted native route.

use super::*;
use crate::{
    family::variax::{
        electric_read::{self, ReadResult as Captured, Source},
        procedures,
    },
    identity::Identity,
    session::testing::AllowAll,
};

const FACTORY_WORDS: usize = 873;

fn program_number(preset: Preset, factory: bool) -> u8 {
    let editable = preset.program_number();
    if factory && (1..=10).contains(&preset.bank()) {
        editable - 55
    } else {
        editable
    }
}

fn capture(
    session: Session<Fake>,
    reply: &Identity,
    preset: Preset,
    factory: bool,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Captured, String> {
    let source = if factory {
        Source::Factory
    } else {
        Source::Editable
    };
    electric_read::read(session, reply, preset, source, |link| {
        link.assert_finished();
        release()
    })
}

fn identity(member: u8) -> Identity {
    let mut reply = VARIAX_600;
    reply[10] = member;
    Identity::parse(&reply).unwrap()
}

fn script(preset: Preset, factory: bool, words: &[u32; 1092]) -> Script {
    let mut script = vec![
        (SESSION_ON.to_vec(), vec![]),
        (vec![0xc0, program_number(preset, factory)], vec![]),
    ];
    script.extend(
        words
            .chunks(32)
            .enumerate()
            .map(|(index, chunk)| program_exchange((index * 32) as u16, chunk.iter().copied())),
    );
    script.push((SESSION_OFF.to_vec(), vec![]));
    script
}

fn fixture_words() -> [u32; 1092] {
    let mut words = std::array::from_fn(|i| (i as u32 * 17 + 3) & 0x00ff_ffff);
    let mut bytes = procedures::pack(&words);
    procedures::set_firmware_checksum(&mut bytes);
    words[1091] = u32::from_be_bytes([0, bytes[3273], bytes[3274], bytes[3275]]);
    words
}

#[test]
fn electric_500_factory_and_editable_pc_boundaries() {
    for (bank, slot, factory, editable) in [
        (0, 0, 4, 4),
        (0, 4, 0, 0),
        (1, 0, 9, 64),
        (1, 4, 5, 60),
        (10, 0, 54, 109),
        (10, 4, 50, 105),
        (11, 0, 59, 59),
        (11, 4, 55, 55),
    ] {
        let preset = Preset::new(bank, slot).unwrap();
        assert_eq!(program_number(preset, true), factory);
        assert_eq!(program_number(preset, false), editable);
    }
}

#[test]
fn electric_500_fake_read_keeps_factory_tail_out_and_validates_complete_editable() {
    let preset = Preset::new(1, 0).unwrap();
    let original = fixture_words();
    let mut stale = original;
    for (i, word) in stale[FACTORY_WORDS..].iter_mut().enumerate() {
        *word = (i as u32 + 42) & 0x00ff_ffff;
    }
    assert!(check_program_checksum(&procedures::pack(&stale)).is_err());
    let first = program_exchange(0, stale[..32].iter().copied());
    assert_eq!(first.0.len(), 20);
    assert_eq!(first.1.concat().len(), 200);

    let mut quiet = Quiet;
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, script(preset, true, &stale));
    let session = Session::new(fake, &AllowAll, &mut quiet);
    let result = capture(session, &identity(0), preset, true, || Ok(())).unwrap();
    assert_eq!(
        result,
        Captured::Factory(original[..FACTORY_WORDS].to_vec())
    );

    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, script(preset, false, &original));
    let session = Session::new(fake, &AllowAll, &mut quiet);
    let result = capture(session, &identity(0), preset, false, || Ok(())).unwrap();
    assert_eq!(
        result,
        Captured::Editable(Box::new(procedures::pack(&original)))
    );

    let host_sum = original[..1089]
        .iter()
        .copied()
        .fold(0u32, u32::wrapping_add)
        & 0xff_ffff;
    assert_ne!(host_sum, original[1091]);
    assert_ne!(original[1089], 0);
    assert_ne!(original[1090], 0);
}

#[test]
fn electric_500_fake_read_refuses_wrong_family_and_failed_read_or_release() {
    let preset = Preset::new(1, 0).unwrap();
    let words = fixture_words();
    let mut quiet = Quiet;
    for member in [1, 2, 4, 5] {
        let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, vec![]);
        let session = Session::new(fake, &AllowAll, &mut quiet);
        assert!(capture(session, &identity(member), preset, false, || Ok(())).is_err());
    }

    let mut failed = script(preset, false, &words);
    failed.truncate(3);
    failed[2].1.clear();
    failed.push((SESSION_OFF.to_vec(), vec![]));
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, failed);
    let session = Session::new(fake, &AllowAll, &mut quiet);
    let closed = Cell::new(false);
    assert!(
        capture(session, &identity(0), preset, false, || {
            closed.set(true);
            Ok(())
        })
        .is_err()
    );
    assert!(closed.get());

    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, script(preset, false, &words));
    let session = Session::new(fake, &AllowAll, &mut quiet);
    assert_eq!(
        capture(session, &identity(0), preset, false, || Err(
            "checked release failed".into()
        ))
        .unwrap_err(),
        "checked release failed"
    );
}

#[test]
fn electric_500_denied_gate_sends_nothing_and_releases() {
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, vec![]);
    let mut quiet = Quiet;
    let session = Session::new(fake, &crate::gate::AllClosed, &mut quiet);
    let released = Cell::new(false);
    let result = electric_read::read(
        session,
        &identity(0),
        Preset::new(1, 0).unwrap(),
        Source::Editable,
        |link| {
            link.assert_finished();
            released.set(true);
            Ok(())
        },
    );
    assert!(result.is_err());
    assert!(released.get());
}

fn library_script(programs: &[(Preset, [u32; 1092])]) -> Script {
    let mut script = vec![(SESSION_ON.to_vec(), vec![])];
    for (preset, words) in programs {
        script.push((vec![0xc0, program_number(*preset, false)], vec![]));
        script.extend(
            words
                .chunks(32)
                .enumerate()
                .map(|(index, chunk)| program_exchange((index * 32) as u16, chunk.iter().copied())),
        );
    }
    script.push((SESSION_OFF.to_vec(), vec![]));
    script
}

fn distinct_program(index: usize) -> [u32; 1092] {
    let mut words = fixture_words();
    words[0] = index as u32;
    let mut bytes = procedures::pack(&words);
    procedures::set_firmware_checksum(&mut bytes);
    words[1091] = u32::from_be_bytes([0, bytes[3273], bytes[3274], bytes[3275]]);
    words
}

#[test]
fn electric_500_library_reads_all_editable_programs_in_one_session() {
    let programs: Vec<_> = Preset::all()
        .enumerate()
        .map(|(index, preset)| (preset, distinct_program(index)))
        .collect();
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, library_script(&programs));
    let mut quiet = Quiet;
    let mut session = Session::new(fake, &AllowAll, &mut quiet);
    let mut seen = Vec::new();
    let library =
        electric_read::read_editable_library(&mut session, &identity(0), || false, |preset| {
            seen.push(preset)
        })
        .unwrap();
    session.link.assert_finished();
    assert!(library.complete());
    assert_eq!(seen.len(), 60);
    for ((preset, program), (expected_preset, words)) in library.programs.iter().zip(&programs) {
        assert_eq!(preset, expected_preset);
        assert_eq!(**program, procedures::pack(words));
    }
}

#[test]
fn electric_500_library_sends_only_session_program_change_and_span_reads() {
    let programs: Vec<_> = Preset::all()
        .take(2)
        .enumerate()
        .map(|(index, preset)| (preset, distinct_program(index)))
        .collect();
    // Stop after two presets: the third program change is never sent.
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, library_script(&programs));
    let mut quiet = Quiet;
    let mut session = Session::new(fake, &AllowAll, &mut quiet);
    let count = Cell::new(0);
    let library = electric_read::read_editable_library(
        &mut session,
        &identity(0),
        || count.get() >= 2,
        |_| count.set(count.get() + 1),
    )
    .unwrap();
    session.link.assert_finished();
    assert_eq!(library.programs.len(), 2);
    assert!(!library.complete());
    for sent in &session.sent {
        let message = sent.as_slice();
        assert!(
            message == SESSION_ON
                || message == SESSION_OFF
                || message.first() == Some(&0xc0)
                || message.get(6) == Some(&0x3c),
            "unexpected message {message:02x?}"
        );
    }
}

#[test]
fn electric_500_library_keeps_read_programs_when_a_checksum_fails() {
    let mut programs: Vec<_> = Preset::all()
        .take(3)
        .enumerate()
        .map(|(index, preset)| (preset, distinct_program(index)))
        .collect();
    programs[2].1[5] ^= 1;
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, library_script(&programs));
    let mut quiet = Quiet;
    let mut session = Session::new(fake, &AllowAll, &mut quiet);
    let library =
        electric_read::read_editable_library(&mut session, &identity(0), || false, |_| {})
            .unwrap();
    session.link.assert_finished();
    assert_eq!(library.programs.len(), 2);
    let stopped = library.stopped.unwrap();
    assert!(stopped.contains("checksum"), "{stopped}");
}

#[test]
fn electric_500_library_refuses_other_members_and_closed_gates_sending_nothing() {
    let mut quiet = Quiet;
    for member in [1, 4, 6] {
        let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, vec![]);
        let mut session = Session::new(fake, &AllowAll, &mut quiet);
        assert!(
            electric_read::read_editable_library(&mut session, &identity(member), || false, |_| {})
                .is_err()
        );
        assert!(session.sent.is_empty());
    }
    let fake = Fake::from_bytes(DevicePath::VariaxViaPodxt, vec![]);
    let mut session = Session::new(fake, &crate::gate::AllClosed, &mut quiet);
    assert!(
        electric_read::read_editable_library(&mut session, &identity(0), || false, |_| {})
            .is_err()
    );
    assert!(session.sent.is_empty());
}
