//! One HID device: what it says about itself, its reports, and a queue of its own for what is written to it. A write
//! waits for the radio or the bus, and one to a controller that is just dying waits for long.
use super::{
    cf::{self, Owned, cf},
    runner::{Inbox, Msg},
};
use crate::{Transport, proto::Send as Packet};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2_foundation::{NSData, NSObject, NSString, ns_string};
use std::{
    ffi::c_void,
    sync::{Arc, Mutex, PoisonError},
};

/// What the callback gets. It is behind a stable address as long as the device is open.
struct Context {
    link: u64,
    inbox: Arc<Inbox>,
}

pub struct Device {
    object: Owned,
    pub link: u64,
    pub out: Output,
    /// Its buffer and context, while it is open. Both are freed only after the callback has been taken back.
    open: Option<(Box<[u8; 1024]>, Box<Context>)>,
}

impl Device {
    /// # Safety
    /// `device` is a live `IOHIDDeviceRef`.
    pub unsafe fn new(device: cf::CFTypeRef) -> Self {
        // SAFETY: the caller's promise; a plain getter.
        let (object, link) = unsafe {
            (
                Owned::retained(device),
                cf::entry(cf::IOHIDDeviceGetService(device)),
            )
        };
        Self {
            out: Output::new(object.clone()),
            object,
            link,
            open: None,
        }
    }
    fn property(&self, key: &NSString) -> Option<Retained<NSObject>> {
        // SAFETY: a getter. The value belongs to the device, so it is retained.
        unsafe {
            Retained::retain(
                cf::IOHIDDeviceGetProperty(self.object.get(), cf(key))
                    .cast_mut()
                    .cast(),
            )
        }
    }
    pub fn number(&self, key: &NSString) -> i64 {
        self.property(key).and_then(|v| cf::number(&v)).unwrap_or(0)
    }
    pub fn text(&self, key: &NSString) -> Option<String> {
        self.property(key)
            .and_then(|v| cf::text(&v))
            .filter(|s| !s.is_empty())
    }
    pub fn descriptor(&self) -> Vec<u8> {
        let value = self.property(ns_string!("ReportDescriptor"));
        value
            .and_then(|v| v.downcast_ref::<NSData>().map(NSData::to_vec))
            .unwrap_or_default()
    }
    pub fn transport(&self) -> Transport {
        match self.text(ns_string!("Transport")).as_deref() {
            Some("USB") => Transport::Usb,
            Some(t) if t.starts_with("Bluetooth") => Transport::Bluetooth,
            _ => Transport::Unknown,
        }
    }
    pub fn object(&self) -> cf::CFTypeRef {
        self.object.get()
    }

    /// Has its reports sent to the inbox. On the inbox's own thread. False when macOS refuses it.
    pub fn open(&mut self, inbox: &Arc<Inbox>) -> bool {
        if self.open.is_some() {
            return true;
        }
        let device = self.object.get();
        // SAFETY: a live device. The buffer and the context stay where they are until `close`.
        unsafe {
            if cf::IOHIDDeviceOpen(device, 0) != 0 {
                return false;
            }
            let mut buffer = Box::new([0; 1024]);
            let mut context = Box::new(Context {
                link: self.link,
                inbox: inbox.clone(),
            });
            let (data, info) = (
                buffer.as_mut_ptr(),
                std::ptr::from_mut(&mut *context).cast(),
            );
            self.open = Some((buffer, context));
            cf::IOHIDDeviceRegisterInputReportCallback(device, data, 1024, Some(reported), info);
            cf::IOHIDDeviceScheduleWithRunLoop(
                device,
                cf::CFRunLoopGetCurrent(),
                cf::kCFRunLoopDefaultMode,
            );
        }
        true
    }
    pub fn close(&mut self) {
        let Some((mut buffer, mut context)) = self.open.take() else {
            return;
        };
        let device = self.object.get();
        // SAFETY: as in `open`, on the same thread. IOKit finds the callback by its context.
        unsafe {
            let info = std::ptr::from_mut(&mut *context).cast();
            cf::IOHIDDeviceRegisterInputReportCallback(
                device,
                buffer.as_mut_ptr(),
                1024,
                None,
                info,
            );
            cf::IOHIDDeviceUnscheduleFromRunLoop(
                device,
                cf::CFRunLoopGetCurrent(),
                cf::kCFRunLoopDefaultMode,
            );
        }
        // After whatever is still being written.
        let object = self.object.clone();
        self.out.queue.exec_async(move || {
            // SAFETY: opened by us, once.
            unsafe { cf::IOHIDDeviceClose(object.get(), 0) };
        });
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.close();
    }
}

unsafe extern "C" fn reported(
    context: *mut c_void,
    result: cf::IOReturn,
    _: *mut c_void,
    kind: u32,
    _: u32,
    data: *mut u8,
    length: isize,
) {
    if result != 0 || kind != 0 || length <= 0 {
        return;
    }
    // SAFETY: our context, and as many bytes of our buffer as IOKit says it wrote.
    unsafe {
        let context = &*context.cast::<Context>();
        let data = std::slice::from_raw_parts(data, length as usize).to_vec();
        context.inbox.post(Msg::Report(context.link, data));
    }
}

/// Writes to one device, in order.
#[derive(Clone)]
pub struct Output {
    object: Owned,
    queue: DispatchRetained<DispatchQueue>,
    newest: Arc<Mutex<Option<Vec<u8>>>>,
}
impl Output {
    fn new(object: Owned) -> Self {
        Self {
            object,
            queue: super::runner::fast_queue("hn-input.hid-out"),
            newest: Arc::default(),
        }
    }
    pub fn send(&self, packet: Packet) {
        let device = self.object.clone();
        let set = move |kind: u32, data: &[u8]| {
            let Some(&id) = data.first() else { return };
            // A report without a number has none in front. SAFETY: a live, opened device, used for writing on this queue
            // only. A device that has gone answers with an error.
            unsafe {
                let data = if id == 0 { &data[1..] } else { data };
                cf::IOHIDDeviceSetReport(
                    device.get(),
                    kind,
                    isize::from(id),
                    data.as_ptr(),
                    data.len() as isize,
                );
            }
        };
        match packet {
            Packet::Report(data) => self.queue.exec_async(move || set(cf::OUTPUT, &data)),
            Packet::Feature(data) => self.queue.exec_async(move || set(cf::FEATURE, &data)),
            Packet::Newest(data) => {
                let waiting = self.newest.clone();
                let mut slot = waiting.lock().unwrap_or_else(PoisonError::into_inner);
                // One that waits already is replaced.
                if slot.replace(data).is_none() {
                    let newest = self.newest.clone();
                    self.queue.exec_async(move || {
                        let data = newest.lock().unwrap_or_else(PoisonError::into_inner).take();
                        if let Some(data) = data {
                            set(cf::OUTPUT, &data);
                        }
                    });
                }
            }
            Packet::Get { id, len } => {
                let device = self.object.clone();
                self.queue.exec_async(move || {
                    let (mut data, mut length) = (vec![0_u8; len.max(1)], len as isize);
                    // SAFETY: as above, with a buffer of the length it is told.
                    unsafe {
                        cf::IOHIDDeviceGetReport(
                            device.get(),
                            cf::FEATURE,
                            isize::from(id),
                            data.as_mut_ptr(),
                            &mut length,
                        );
                    }
                });
            }
            // Not for this way.
            Packet::Command { .. } | Packet::Listen { .. } => {}
        }
    }
    /// Calls `f` once everything before it is written.
    pub fn then(&self, f: impl FnOnce() + Send + 'static) {
        self.queue.exec_async(f);
    }
}
