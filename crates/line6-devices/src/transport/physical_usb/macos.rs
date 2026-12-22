use super::*;
use macos_usb_inventory::notifications::Subscription;

struct Source<S> {
    _subscription: Subscription,
    queue: S,
}

impl<S: EventSource> EventSource for Source<S> {
    fn next_event(&mut self) -> io::Result<Option<PhysicalUsbEvent>> {
        self.queue.next_event()
    }
}

pub(super) fn subscribe() -> io::Result<Monitor> {
    let (events, queue) = native_queue(mac_event);
    let subscription = Subscription::spawn(0x0e41, events)?;
    Ok(Monitor {
        source: Box::new(Source {
            _subscription: subscription,
            queue,
        }),
    })
}
