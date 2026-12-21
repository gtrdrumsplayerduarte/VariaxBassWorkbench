use super::*;
use crate::gate::AllClosed;
use std::cell::Cell;
use std::collections::VecDeque;

const UNIVERSAL: [u8; 17] = [
    0x00, 0x7e, 0x00, 0x06, 0x02, 0x00, 0x01, 0x0c, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

fn detail_reply(mode: Option<&[u8]>) -> Vec<u8> {
    let mut frame = vec![
        0, 0, 1, 0x0c, 0x22, 0, 0, 0, 6, 2, b'X', b'X', b'X', b'X', b'X', b'X', 0,
    ];
    if let Some(mode) = mode {
        frame.resize(22, 0);
        frame.extend_from_slice(mode);
    }
    frame
}

enum Input {
    Reply(Vec<u8>),
    Empty,
    Late,
    Disconnect,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Send(Vec<u8>),
    Wait(u64),
    Poll(usize),
    Release,
}

#[derive(Default)]
struct Trace {
    now: Cell<Duration>,
    steps: Vec<Step>,
}

struct FakeLink<'a> {
    trace: &'a mut Trace,
    input: VecDeque<Input>,
    usb_id: (u16, u16),
    send_error: bool,
    release_error: bool,
}

impl Link for FakeLink<'_> {
    fn path(&self) -> Path {
        IDENTITY_PATH
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.trace.steps.push(Step::Send(bytes.to_vec()));
        if self.send_error {
            return Err("send failed".into());
        }
        Ok(())
    }

    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
        panic!("identity uses bounded buffered reads")
    }

    fn elapsed(&self) -> Duration {
        self.trace.now.get()
    }

    fn pause(&mut self, duration: Duration) {
        self.trace.now.set(self.elapsed() + duration);
        self.trace
            .steps
            .push(Step::Wait(duration.as_millis() as u64));
    }
}

impl IdentityLink for FakeLink<'_> {
    fn usb_id(&self) -> (u16, u16) {
        self.usb_id
    }

    fn read_buffered(&mut self, buffer: &mut [u8]) -> Result<BufferedReply, ReadError> {
        self.trace.steps.push(Step::Poll(buffer.len()));
        match self.input.pop_front().unwrap_or(Input::Empty) {
            Input::Reply(bytes) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(BufferedReply::Received(bytes.len()))
            }
            Input::Empty => Ok(BufferedReply::Empty),
            Input::Late => Ok(BufferedReply::Late),
            Input::Disconnect => Err(ReadError::Disconnected),
        }
    }

    fn release_checked(&mut self) -> Result<(), String> {
        self.trace.steps.push(Step::Release);
        self.input.clear();
        if self.release_error {
            return Err("release failed".into());
        }
        Ok(())
    }
}

struct AllowIdentity;

impl GatePolicy for AllowIdentity {
    fn allows(&self, operation: Operation) -> bool {
        operation == Operation::SpiderV30Identity
    }
}

fn fake(trace: &mut Trace, input: impl IntoIterator<Item = Input>) -> FakeLink<'_> {
    FakeLink {
        trace,
        input: input.into_iter().collect(),
        usb_id: USB_ID,
        send_error: false,
        release_error: false,
    }
}

fn run(trace: &mut Trace, input: impl IntoIterator<Item = Input>) -> IdentityReport {
    identify(
        fake(trace, input),
        &AllowIdentity,
        &mut crate::session::Quiet,
        || false,
    )
}

fn first() -> Input {
    Input::Reply(UNIVERSAL.to_vec())
}

fn inquiry() -> Step {
    Step::Send(vec![0xf0, 0x7e, 0x7f, 6, 1, 0xf7])
}

#[test]
fn one_inquiry_with_original_windows_and_no_extra_reads() {
    let mut trace = Trace::default();
    let report = run(
        &mut trace,
        [
            Input::Reply(detail_reply(None)),
            first(),
            Input::Empty,
            Input::Reply(detail_reply(Some(b"main\0v1.23\0\xf7"))),
            Input::Late,
        ],
    );
    assert!(report.is_identified());
    let IdentityResult::Normal {
        firmware: Some(firmware),
    } = report.result
    else {
        panic!("expected an unvalidated version");
    };
    assert_eq!(firmware.as_str(), "v1.23");
    assert_eq!(
        trace.steps,
        [
            inquiry(),
            Step::Wait(200),
            Step::Poll(20),
            Step::Wait(200),
            Step::Poll(20),
            Step::Wait(100),
            Step::Poll(128),
            Step::Wait(100),
            Step::Poll(128),
            Step::Release,
        ]
    );
}

#[test]
fn exhaustion_stops_at_each_window_limit_and_ignores_late_input() {
    for (input, first_reads, detail_reads) in [
        (vec![Input::Empty, Input::Empty, first()], 2, 0),
        (vec![first()], 1, 10),
    ] {
        let mut trace = Trace::default();
        let report = run(&mut trace, input);
        assert_eq!(report.result, IdentityResult::Timeout);
        assert_eq!(report.release, Ok(()));
        let expected: Vec<_> = std::iter::once(inquiry())
            .chain((0..first_reads).flat_map(|_| [Step::Wait(200), Step::Poll(20)]))
            .chain((0..detail_reads).flat_map(|_| [Step::Wait(100), Step::Poll(128)]))
            .chain([Step::Release])
            .collect();
        assert_eq!(trace.steps, expected);
    }
}

#[test]
fn refuses_v60_attachment_before_send() {
    let mut trace = Trace::default();
    let mut link = fake(&mut trace, [first()]);
    link.usb_id = (0x0e41, 0x5069);
    let report = identify(link, &AllowIdentity, &mut crate::session::Quiet, || false);
    assert_eq!(
        report.result,
        IdentityResult::WrongUsbId {
            vendor: 0x0e41,
            product: 0x5069
        }
    );
    assert_eq!(trace.steps, [Step::Release]);
}

#[test]
fn refuses_wrong_family_and_subtype() {
    for (position, byte, expected) in [
        (4, 0x23, IdentityResult::WrongFamily { family: 0x23 }),
        (5, 1, IdentityResult::WrongSubtype { subtype: 1 }),
        (5, 5, IdentityResult::WrongSubtype { subtype: 5 }),
    ] {
        let mut frame = detail_reply(Some(b"main\0"));
        frame[position] = byte;
        let mut trace = Trace::default();
        let report = run(&mut trace, [first(), Input::Reply(frame)]);
        assert_eq!(report.result, expected);
        assert_eq!(report.release, Ok(()));
    }
}

#[test]
fn family_mismatch_consumes_a_detail_read() {
    let mut other = detail_reply(None);
    other[4] = 0x23;
    let mut trace = Trace::default();
    let report = run(
        &mut trace,
        [
            first(),
            Input::Reply(other),
            Input::Reply(detail_reply(Some(b"main\0"))),
        ],
    );
    assert!(report.is_identified());
    assert_eq!(
        trace
            .steps
            .iter()
            .filter(|step| **step == Step::Poll(128))
            .count(),
        2
    );
}

#[test]
fn mode_results_distinguish_normal_updater_unknown_and_incomplete_text() {
    for (text, expected) in [
        (
            Some(&b"main\0"[..]),
            IdentityResult::Normal { firmware: None },
        ),
        (Some(&b"updater\0"[..]), IdentityResult::UpdaterMode),
        (Some(&b"mainly\0"[..]), IdentityResult::UnknownMode),
        (Some(&b"main"[..]), IdentityResult::IncompleteMode),
        (None, IdentityResult::IncompleteMode),
    ] {
        let report = run(
            &mut Trace::default(),
            [first(), Input::Reply(detail_reply(text))],
        );
        assert_eq!(report.result, expected);
        assert_eq!(
            report.is_identified(),
            matches!(expected, IdentityResult::Normal { .. })
        );
    }
}

#[test]
fn wrong_manufacturer_ends_either_window() {
    let mut universal = UNIVERSAL;
    universal[7] = 0x0d;
    let mut detail = detail_reply(None);
    detail[3] = 0x0d;
    for (input, steps) in [
        (vec![Input::Reply(universal.to_vec())], 4),
        (vec![first(), Input::Reply(detail)], 6),
    ] {
        let mut trace = Trace::default();
        let report = run(&mut trace, input);
        assert_eq!(report.result, IdentityResult::WrongManufacturer);
        assert_eq!(report.release, Ok(()));
        assert_eq!(trace.steps.len(), steps);
    }
}

#[test]
fn stale_input_and_disconnect_end_the_exchange_and_release() {
    for (input, result) in [
        (Input::Late, IdentityResult::LateReply),
        (Input::Disconnect, IdentityResult::Disconnected),
    ] {
        let mut trace = Trace::default();
        let report = run(
            &mut trace,
            [first(), input, Input::Reply(detail_reply(Some(b"main\0")))],
        );
        assert_eq!(report.result, result);
        assert_eq!(report.release, Ok(()));
        assert_eq!(
            trace.steps,
            [
                inquiry(),
                Step::Wait(200),
                Step::Poll(20),
                Step::Wait(100),
                Step::Poll(128),
                Step::Release,
            ]
        );
    }
}

#[test]
fn cancellation_before_send_or_during_a_wait_checks_release() {
    let mut trace = Trace::default();
    let report = identify(
        fake(&mut trace, [first()]),
        &AllowIdentity,
        &mut crate::session::Quiet,
        || true,
    );
    assert_eq!(report.result, IdentityResult::Stopped);
    assert_eq!(trace.steps, [Step::Release]);

    let mut trace = Trace::default();
    let calls = Cell::new(0);
    let report = identify(
        fake(&mut trace, [first()]),
        &AllowIdentity,
        &mut crate::session::Quiet,
        || {
            calls.set(calls.get() + 1);
            calls.get() == 3
        },
    );
    assert_eq!(report.result, IdentityResult::Stopped);
    assert_eq!(trace.steps, [inquiry(), Step::Wait(200), Step::Release]);
}

#[test]
fn deny_policy_and_send_failure_never_read_and_always_release() {
    let mut trace = Trace::default();
    let report = identify(
        fake(&mut trace, []),
        &AllClosed,
        &mut crate::session::Quiet,
        || false,
    );
    assert!(matches!(report.result, IdentityResult::Transport(_)));
    assert_eq!(trace.steps, [Step::Release]);

    let mut trace = Trace::default();
    let mut link = fake(&mut trace, []);
    link.send_error = true;
    let report = identify(link, &AllowIdentity, &mut crate::session::Quiet, || false);
    assert_eq!(
        report.result,
        IdentityResult::Transport("send failed".into())
    );
    assert_eq!(report.release, Ok(()));
    assert_eq!(trace.steps, [inquiry(), Step::Release]);
}

#[test]
fn release_failure_survives_an_accepted_reply() {
    let mut trace = Trace::default();
    let mut link = fake(
        &mut trace,
        [first(), Input::Reply(detail_reply(Some(b"main\0")))],
    );
    link.release_error = true;
    let report = identify(link, &AllowIdentity, &mut crate::session::Quiet, || false);
    assert_eq!(report.result, IdentityResult::Normal { firmware: None });
    assert_eq!(report.release, Err("release failed".into()));
    assert!(!report.is_identified());
}

#[test]
fn structured_transcript_reports_send_rejection_reply_and_checked_release() {
    use crate::session::{Observation, RequestKind, with_observer};
    use std::cell::RefCell;
    use std::rc::Rc;

    let mut trace = Trace::default();
    let observations = Rc::new(RefCell::new(Vec::<Observation>::new()));
    let captured = Rc::clone(&observations);
    let report = with_observer(
        Rc::new(move |event| captured.borrow_mut().push(event)),
        || {
            run(
                &mut trace,
                [
                    Input::Reply(detail_reply(None)),
                    first(),
                    Input::Reply(detail_reply(Some(b"main\0private-version\0"))),
                ],
            )
        },
    );
    assert!(report.is_identified());
    assert!(!format!("{report:?}").contains("private-version"));
    let events = observations.borrow();
    assert!(events.iter().any(|event| event.stage == Stage::Send
        && event.outcome == Outcome::Sent
        && event.request == Some(Operation::SpiderV30Identity)
        && event.request_kind == Some(RequestKind::Identity)));
    assert!(
        events
            .iter()
            .any(|event| event.stage == Stage::Reply && event.outcome == Outcome::Rejected)
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.stage == Stage::Reply && event.outcome == Outcome::Reply)
            .count(),
        2
    );
    assert!(
        events
            .iter()
            .any(|event| event.stage == Stage::Release && event.outcome == Outcome::Succeeded)
    );
}

#[test]
fn verified_member_bindings_require_matching_usb_id_family_and_subtype() {
    let known = [
        (Member::V30, 0x5068, 0x220000, 0),
        (Member::V60, 0x5069, 0x220001, 1),
        (Member::V120, 0x506a, 0x220002, 2),
        (Member::V240, 0x506b, 0x220003, 3),
        (Member::V240HC, 0x506c, 0x220004, 4),
        (Member::V20, 0x506f, 0x220005, 5),
    ];
    struct AllowSelected(Member);
    impl GatePolicy for AllowSelected {
        fn allows(&self, operation: Operation) -> bool {
            operation == self.0.operation()
        }
    }
    assert_eq!(Member::ALL, known.map(|(member, _, _, _)| member));

    for (member, pid, product, subtype) in known {
        assert_eq!(member.usb_id(), (0x0e41, pid));
        assert_eq!(member.product(), product);
        assert_eq!(member.subtype(), subtype);
        let mut trace = Trace::default();
        let policy = AllowSelected(member);
        let mut reply = detail_reply(Some(b"main\0"));
        reply[5] = subtype;
        let mut link = fake(&mut trace, [first(), Input::Reply(reply.clone())]);
        link.usb_id = (0x0e41, pid);
        let report = identify_member(member, link, &policy, &mut crate::session::Quiet, || false);
        assert!(report.is_identified(), "{member:?}: {report:?}");
        assert_eq!(
            trace.steps,
            [
                inquiry(),
                Step::Wait(200),
                Step::Poll(20),
                Step::Wait(100),
                Step::Poll(128),
                Step::Release
            ]
        );

        let wrong = if member == Member::V30 {
            Member::V60
        } else {
            Member::V30
        };
        let mut trace = Trace::default();
        let mut link = fake(&mut trace, [first(), Input::Reply(reply.clone())]);
        link.usb_id = wrong.usb_id();
        let report = identify_member(member, link, &policy, &mut crate::session::Quiet, || false);
        assert_eq!(
            report.result,
            IdentityResult::WrongUsbId {
                vendor: 0x0e41,
                product: wrong.usb_id().1
            }
        );
        assert_eq!(trace.steps, [Step::Release]);

        let mut trace = Trace::default();
        reply[5] = wrong.subtype();
        let mut link = fake(&mut trace, [first(), Input::Reply(reply)]);
        link.usb_id = member.usb_id();
        let report = identify_member(member, link, &policy, &mut crate::session::Quiet, || false);
        assert_eq!(
            report.result,
            IdentityResult::WrongSubtype {
                subtype: wrong.subtype()
            }
        );
        assert_eq!(report.release, Ok(()));
    }
}
