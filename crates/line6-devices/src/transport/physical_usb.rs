//! Ordered physical USB notifications, independent of passive inventory.

use std::io;

#[cfg(any(test, all(target_os = "linux", not(feature = "test-support"))))]
mod linux;
#[cfg(all(
    target_os = "macos",
    feature = "usb",
    not(feature = "test-support"),
    not(test)
))]
mod macos;
#[cfg(any(test, all(windows, not(feature = "test-support"))))]
mod windows;

#[cfg(any(test, all(target_os = "linux", not(feature = "test-support"))))]
const LINE6_VENDOR: u16 = 0x0e41;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Added,
    Removed,
}

/// Native attachment identifier. A re-enumeration can receive a new identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Attachment {
    LinuxDevice { path: String, address: Option<u8> },
    MacRegistryId(u64),
    WindowsInstance(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhysicalUsbEvent {
    pub change: Change,
    pub attachment: Attachment,
}

/// A native notification subscription. Startup inventory remains a separate scan.
pub struct Monitor {
    source: Box<dyn EventSource>,
}

trait EventSource {
    fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>>;
}

impl Monitor {
    /// Subscribes to metadata notifications without opening any device.
    pub fn subscribe() -> io::Result<Self> {
        #[cfg(all(target_os = "linux", not(feature = "test-support"), not(test)))]
        return linux::subscribe();
        #[cfg(all(
            target_os = "macos",
            feature = "usb",
            not(feature = "test-support"),
            not(test)
        ))]
        return macos::subscribe();
        #[cfg(all(windows, not(feature = "test-support"), not(test)))]
        return windows::subscribe();
        #[cfg(not(any(
            all(target_os = "linux", not(feature = "test-support"), not(test)),
            all(
                target_os = "macos",
                feature = "usb",
                not(feature = "test-support"),
                not(test)
            ),
            all(windows, not(feature = "test-support"), not(test)),
        )))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "USB notifications unavailable",
        ))
    }

    #[cfg(feature = "test-support")]
    pub fn fixture(events: impl IntoIterator<Item = io::Result<PhysicalUsbEvent>>) -> Self {
        struct Fixture(std::vec::IntoIter<io::Result<PhysicalUsbEvent>>);
        impl EventSource for Fixture {
            fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
                self.0.next().transpose()
            }
        }
        Self {
            source: Box::new(Fixture(events.into_iter().collect::<Vec<_>>().into_iter())),
        }
    }

    /// Returns the oldest pending event, or None when the queue is empty.
    pub fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
        self.source.next_event()
    }
}

#[cfg(any(
    test,
    all(target_os = "macos", feature = "usb", not(feature = "test-support")),
    all(windows, not(feature = "test-support"))
))]
fn native_queue<T>(
    map: impl Fn(T) -> PhysicalUsbEvent + 'static,
) -> (std::sync::mpsc::Sender<T>, impl EventSource) {
    struct Queue<T, F>(std::sync::mpsc::Receiver<T>, F);
    impl<T, F: Fn(T) -> PhysicalUsbEvent> EventSource for Queue<T, F> {
        fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
            use std::sync::mpsc::TryRecvError;
            match self.0.try_recv() {
                Ok(event) => Ok(Some((self.1)(event))),
                Err(TryRecvError::Empty) => Ok(None),
                Err(TryRecvError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
            }
        }
    }
    let (send, receive) = std::sync::mpsc::channel();
    (send, Queue(receive, map))
}

#[cfg(any(
    test,
    all(target_os = "macos", feature = "usb", not(feature = "test-support"))
))]
fn mac_event((added, id): (bool, u64)) -> PhysicalUsbEvent {
    PhysicalUsbEvent {
        change: if added {
            Change::Added
        } else {
            Change::Removed
        },
        attachment: Attachment::MacRegistryId(id),
    }
}

#[cfg(test)]
mod tests;
