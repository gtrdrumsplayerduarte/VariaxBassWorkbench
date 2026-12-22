use super::*;
use std::time::Duration;

const BURST: [Duration; 2] = [Duration::from_millis(2), Duration::from_millis(29)];

fn assert_burst(source: impl EventSource + 'static, removed: Attachment, added: Attachment) {
    let mut monitor = Monitor {
        source: Box::new(source),
    };
    assert_eq!(
        monitor.next_event().unwrap(),
        Some(PhysicalUsbEvent {
            change: Change::Removed,
            attachment: removed
        })
    );
    assert_eq!(
        monitor.next_event().unwrap(),
        Some(PhysicalUsbEvent {
            change: Change::Added,
            attachment: added
        })
    );
    assert_eq!(monitor.next_event().unwrap(), None);
}

#[test]
fn linux_keeps_both_usb_uevents_between_polls() {
    let mut packets = [
        b"remove@/devices/pod\0SUBSYSTEM=usb\0DEVTYPE=usb_device\0PRODUCT=e41/4650/1\0".as_slice(),
        b"add@/devices/other\0SUBSYSTEM=usb\0DEVTYPE=usb_interface\0PRODUCT=e41/4650/1\0",
        b"add@/devices/pod\0SUBSYSTEM=usb\0DEVTYPE=usb_device\0PRODUCT=e41/4650/1\0",
    ]
    .into_iter()
    .zip([BURST[0], Duration::from_millis(10), BURST[1]]);
    let poll_at = Duration::from_millis(50);
    let source = linux::Source(move |output: &mut [u8]| {
        Ok(packets
            .next()
            .filter(|(_, at)| *at < poll_at)
            .map(|(packet, _)| {
                output[..packet.len()].copy_from_slice(packet);
                packet.len()
            }))
    });
    let pod = Attachment::LinuxDevpath("/devices/pod".into());
    assert_burst(source, pod.clone(), pod);
}

#[test]
fn macos_keeps_both_iokit_callbacks_between_polls() {
    let (sender, source) = native_queue(mac_event);
    for ((added, id), at) in [(false, 41), (true, 42)].into_iter().zip(BURST) {
        assert!(at < Duration::from_millis(50));
        sender.send((added, id)).unwrap();
    }
    assert_burst(
        source,
        Attachment::MacRegistryId(41),
        Attachment::MacRegistryId(42),
    );
}

#[test]
fn windows_keeps_both_interface_callbacks_between_polls() {
    let link = r"\\?\USB#VID_0E41&PID_4650#podxt#{guid}";
    let wide: Vec<_> = link.encode_utf16().chain([0]).collect();
    let (sender, source) = native_queue(|event| event);
    for (change, at) in [Change::Removed, Change::Added].into_iter().zip(BURST) {
        assert!(at < Duration::from_millis(50));
        sender
            .send(windows::interface_event(change, &wide).unwrap())
            .unwrap();
    }
    let pod = Attachment::WindowsInterface(link.to_ascii_lowercase());
    assert_burst(source, pod.clone(), pod);
}

#[test]
fn windows_rejects_unrelated_and_incomplete_interface_ids() {
    for link in [
        r"\\?\USB#VID_1234&PID_4650#other",
        r"\\?\USB#VID_0E41&PID_4650&MI_00#child",
        r"\\?\USB#VID_0E41&PID_#truncated",
    ] {
        let wide: Vec<_> = link.encode_utf16().chain([0]).collect();
        assert_eq!(windows::interface_event(Change::Added, &wide), None);
    }
}
