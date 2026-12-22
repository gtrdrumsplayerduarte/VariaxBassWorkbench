//! IOKit registry notifications. The worker owns its run loop and subscriptions.
use super::*;
use std::ffi::c_char;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

type Port = *mut c_void;
type Callback = unsafe extern "C" fn(*mut c_void, u32);

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IONotificationPortCreate(port: u32) -> Port;
    fn IONotificationPortDestroy(port: Port);
    fn IONotificationPortGetRunLoopSource(port: Port) -> CfRef;
    fn IOServiceAddMatchingNotification(
        port: Port,
        name: *const c_char,
        matching: CfRef,
        callback: Callback,
        context: *mut c_void,
        iterator: *mut u32,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: CfRef;
    fn CFRunLoopGetCurrent() -> CfRef;
    fn CFRunLoopAddSource(run_loop: CfRef, source: CfRef, mode: CfRef);
    fn CFRunLoopRunInMode(mode: CfRef, seconds: f64, return_after_source: u8) -> i32;
    // Used by address only. CoreFoundation defines the callback table layouts.
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: CfRef,
        keys: *const CfRef,
        values: *const CfRef,
        count: isize,
        key_callbacks: CfRef,
        value_callbacks: CfRef,
    ) -> CfRef;
    fn CFDictionarySetValue(dictionary: CfRef, key: CfRef, value: CfRef);
    fn CFNumberCreate(allocator: CfRef, number_type: isize, value: *const i32) -> CfRef;
}

pub struct Subscription {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Subscription {
    /// Register for physical attachment events, without publishing startup inventory.
    pub fn spawn(vendor: u16, events: mpsc::Sender<(bool, u64)>) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let (ready, result) = mpsc::sync_channel(0);
        let worker = thread::Builder::new()
            .name("iokit-usb-notifications".into())
            .spawn(move || run(vendor, &events, &stopping, ready))?;
        let subscription = Self {
            stop,
            worker: Some(worker),
        };
        result.recv().map_err(|_| io::ErrorKind::BrokenPipe)??;
        Ok(subscription)
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct NotificationPort(Port);

impl Drop for NotificationPort {
    fn drop(&mut self) {
        // SAFETY: The worker owns this notification port and its run-loop source.
        unsafe { IONotificationPortDestroy(self.0) };
    }
}

struct Context<'a> {
    events: &'a mpsc::Sender<(bool, u64)>,
    added: bool,
}

unsafe extern "C" fn changed(context: *mut c_void, iterator: u32) {
    // SAFETY: The context and iterator live on the run-loop thread until teardown.
    let context = unsafe { &*context.cast::<Context<'_>>() };
    drain(iterator, |id| {
        let _ = context.events.send((context.added, id));
    });
}

fn drain(iterator: u32, mut visit: impl FnMut(u64)) {
    // SAFETY: IOKit hands each service reference to the caller of IOIteratorNext.
    while let Some(service) = IoObject::new(unsafe { IOIteratorNext(iterator) }) {
        if let Some(id) = service.id() {
            visit(id);
        }
    }
}

fn register(
    port: &NotificationPort,
    vendor: u16,
    name: &CStr,
    context: &mut Context<'_>,
) -> io::Result<IoObject> {
    let value = i32::from(vendor);
    let string = |key: &CStr| {
        // SAFETY: CoreFoundation copies the C string and returns an owned value.
        CfObject::new(unsafe { CFStringCreateWithCString(ptr::null(), key.as_ptr(), 0x0800_0100) })
            .ok_or_else(|| io::Error::other("could not allocate IOKit filter key"))
    };
    let vendor_key = string(c"idVendor")?;
    let property_key = string(c"IOPropertyMatch")?;
    // SAFETY: The number type is kCFNumberSInt32Type, matching value's layout.
    let number = CfObject::new(unsafe { CFNumberCreate(ptr::null(), 3, &value) })
        .ok_or_else(|| io::Error::other("could not allocate IOKit vendor number"))?;
    // Match the registry property without depending on USB driver personality
    // rules for which combinations of USB descriptor fields are accepted.
    // SAFETY: Both inputs point to one CF object and the callback tables are
    // CoreFoundation's built-in retain/release tables for CF types.
    let properties = CfObject::new(unsafe {
        CFDictionaryCreate(
            ptr::null(),
            &vendor_key.0,
            &number.0,
            1,
            ptr::addr_of!(kCFTypeDictionaryKeyCallBacks).cast(),
            ptr::addr_of!(kCFTypeDictionaryValueCallBacks).cast(),
        )
    })
    .ok_or_else(|| io::Error::other("could not allocate IOKit vendor filter"))?;
    let matching = unsafe { IOServiceMatching(c"IOUSBHostDevice".as_ptr()) };
    if matching.is_null() {
        return Err(io::Error::other(
            "could not create IOKit USB matching dictionary",
        ));
    }
    let mut iterator = 0;
    // SAFETY: Matching is mutable and consumed by registration. The context is
    // retained by the caller until the run loop and notification port are torn down.
    let status = unsafe {
        CFDictionarySetValue(matching, property_key.0, properties.0);
        IOServiceAddMatchingNotification(
            port.0,
            name.as_ptr(),
            matching,
            changed,
            ptr::from_mut(context).cast(),
            &mut iterator,
        )
    };
    let handle = IoObject::new(iterator);
    if status != 0 {
        return Err(io::Error::other(format!(
            "IOKit USB notification registration: {status:#x}"
        )));
    }
    let iterator = handle.ok_or_else(|| io::Error::other("IOKit returned no iterator"))?;
    // Initial drainage arms the subscription. Startup inventory comes from the poll.
    drain(iterator.0, |_| {});
    Ok(iterator)
}

fn run(
    vendor: u16,
    events: &mpsc::Sender<(bool, u64)>,
    stop: &AtomicBool,
    ready: mpsc::SyncSender<io::Result<()>>,
) {
    let mut removed = Context {
        events,
        added: false,
    };
    let mut added = Context {
        events,
        added: true,
    };
    let mut setup = || {
        // SAFETY: The default IOKit port is selected with zero.
        let raw = unsafe { IONotificationPortCreate(0) };
        if raw.is_null() {
            return Err(io::Error::other("could not create IOKit notification port"));
        }
        let port = NotificationPort(raw);
        // SAFETY: The source is borrowed from the owned port. This is the worker run loop.
        unsafe {
            let source = IONotificationPortGetRunLoopSource(port.0);
            if source.is_null() {
                return Err(io::Error::other("no IOKit notification run-loop source"));
            }
            CFRunLoopAddSource(CFRunLoopGetCurrent(), source, kCFRunLoopDefaultMode);
        }
        let remove_iterator = register(&port, vendor, c"IOServiceTerminate", &mut removed)?;
        let add_iterator = register(&port, vendor, c"IOServiceFirstMatch", &mut added)?;
        Ok((port, remove_iterator, add_iterator))
    };
    let subscriptions = match setup() {
        Ok(subscriptions) => subscriptions,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if ready.send(Ok(())).is_ok() {
        while !stop.load(Ordering::Relaxed) {
            // SAFETY: The default mode and the registered source are still valid.
            unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.1, 0) };
        }
    }
    drop(subscriptions);
}
