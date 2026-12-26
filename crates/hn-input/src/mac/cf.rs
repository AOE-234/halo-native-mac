//! The few functions of CoreFoundation, IOKit and Launch Services that are needed, from their public headers.
use objc2::rc::Retained;
use objc2_foundation::{NSObject, NSString, ns_string};
use std::ffi::{CStr, c_char, c_int, c_void};

pub type CFTypeRef = *const c_void;
pub type IOReturn = c_int;
pub type IoObject = u32;
pub type HidCallback = unsafe extern "C" fn(*mut c_void, IOReturn, *mut c_void, CFTypeRef);
pub type HidReport =
    unsafe extern "C" fn(*mut c_void, IOReturn, *mut c_void, u32, u32, *mut u8, isize);
pub type Matched = unsafe extern "C" fn(*mut c_void, IoObject);

pub const NO_DEVICE: IOReturn = 0xe000_02c0_u32 as i32;
pub const NOT_ATTACHED: IOReturn = 0xe000_02d9_u32 as i32;
pub const ABORTED: IOReturn = 0xe000_02eb_u32 as i32;
/// Devices of the manager's own, which nobody else opens or closes.
pub const INDEPENDENT_DEVICES: u32 = 8;
pub const OUTPUT: u32 = 1;
pub const FEATURE: u32 = 2;

/// A run loop source that does something when it is signalled.
#[repr(C)]
pub struct SourceContext {
    pub version: isize,
    pub info: *mut c_void,
    pub unused: [*const c_void; 7],
    pub perform: unsafe extern "C" fn(*mut c_void),
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFRunLoopDefaultMode: CFTypeRef;
    pub fn CFRetain(object: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(object: CFTypeRef);
    pub fn CFRunLoopGetCurrent() -> CFTypeRef;
    pub fn CFRunLoopRunInMode(mode: CFTypeRef, seconds: f64, after_one: u8) -> i32;
    pub fn CFRunLoopWakeUp(run_loop: CFTypeRef);
    pub fn CFRunLoopSourceCreate(
        allocator: CFTypeRef,
        order: isize,
        context: *const SourceContext,
    ) -> CFTypeRef;
    pub fn CFRunLoopAddSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFTypeRef);
    pub fn CFRunLoopRemoveSource(run_loop: CFTypeRef, source: CFTypeRef, mode: CFTypeRef);
    pub fn CFRunLoopSourceSignal(source: CFTypeRef);
    fn CFURLCreateWithString(allocator: CFTypeRef, string: CFTypeRef, base: CFTypeRef)
    -> CFTypeRef;
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSOpenCFURLRef(url: CFTypeRef, launched: *mut CFTypeRef) -> i32;
}
#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    pub fn IOHIDManagerCreate(allocator: CFTypeRef, options: u32) -> CFTypeRef;
    pub fn IOHIDManagerSetDeviceMatchingMultiple(manager: CFTypeRef, all: CFTypeRef);
    pub fn IOHIDManagerRegisterDeviceMatchingCallback(
        manager: CFTypeRef,
        f: Option<HidCallback>,
        context: *mut c_void,
    );
    pub fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: CFTypeRef,
        f: Option<HidCallback>,
        context: *mut c_void,
    );
    pub fn IOHIDManagerScheduleWithRunLoop(
        manager: CFTypeRef,
        run_loop: CFTypeRef,
        mode: CFTypeRef,
    );
    pub fn IOHIDManagerUnscheduleFromRunLoop(
        manager: CFTypeRef,
        run_loop: CFTypeRef,
        mode: CFTypeRef,
    );
    pub fn IOHIDDeviceGetService(device: CFTypeRef) -> IoObject;
    pub fn IOHIDDeviceGetProperty(device: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    pub fn IOHIDDeviceOpen(device: CFTypeRef, options: u32) -> IOReturn;
    pub fn IOHIDDeviceClose(device: CFTypeRef, options: u32) -> IOReturn;
    pub fn IOHIDDeviceScheduleWithRunLoop(device: CFTypeRef, run_loop: CFTypeRef, mode: CFTypeRef);
    pub fn IOHIDDeviceUnscheduleFromRunLoop(
        device: CFTypeRef,
        run_loop: CFTypeRef,
        mode: CFTypeRef,
    );
    pub fn IOHIDDeviceRegisterInputReportCallback(
        device: CFTypeRef,
        buffer: *mut u8,
        length: isize,
        f: Option<HidReport>,
        context: *mut c_void,
    );
    pub fn IOHIDDeviceSetReport(
        device: CFTypeRef,
        kind: u32,
        id: isize,
        data: *const u8,
        length: isize,
    ) -> IOReturn;
    pub fn IOHIDDeviceGetReport(
        device: CFTypeRef,
        kind: u32,
        id: isize,
        data: *mut u8,
        length: *mut isize,
    ) -> IOReturn;

    pub fn IOObjectRelease(object: IoObject) -> c_int;
    pub fn IOObjectConformsTo(object: IoObject, class: *const c_char) -> u32;
    pub fn IOIteratorNext(iterator: IoObject) -> IoObject;
    pub fn IORegistryEntryGetRegistryEntryID(entry: IoObject, id: *mut u64) -> c_int;
    pub fn IORegistryEntryIDMatching(id: u64) -> CFTypeRef;
    pub fn IORegistryEntryGetChildIterator(
        entry: IoObject,
        plane: *const c_char,
        children: *mut IoObject,
    ) -> c_int;
    pub fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: CFTypeRef,
        allocator: CFTypeRef,
        options: u32,
    ) -> CFTypeRef;
    pub fn IOServiceGetMatchingService(port: u32, matching: CFTypeRef) -> IoObject;
    pub fn IONotificationPortCreate(port: u32) -> *mut c_void;
    pub fn IONotificationPortDestroy(port: *mut c_void);
    pub fn IONotificationPortGetRunLoopSource(port: *mut c_void) -> CFTypeRef;
    pub fn IOServiceAddMatchingNotification(
        port: *mut c_void,
        kind: *const c_char,
        matching: CFTypeRef,
        f: Matched,
        context: *mut c_void,
        found: *mut IoObject,
    ) -> c_int;
}

/// A CoreFoundation object of ours.
pub struct Owned(CFTypeRef);
// SAFETY: retain and release may be called from any thread. Whoever calls more than that says why it is allowed.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Owned {
    /// # Safety
    /// `object` is null or one the caller has to release.
    pub unsafe fn created(object: CFTypeRef) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
    /// # Safety
    /// `object` is a live object.
    pub unsafe fn retained(object: CFTypeRef) -> Self {
        // SAFETY: the caller's promise.
        Self(unsafe { CFRetain(object) })
    }
    pub fn get(&self) -> CFTypeRef {
        self.0
    }
}
impl Clone for Owned {
    fn clone(&self) -> Self {
        // SAFETY: it is alive as long as we are.
        unsafe { Self::retained(self.0) }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: ours to release, once.
        unsafe { CFRelease(self.0) }
    }
}

/// An IOKit object of ours.
pub struct Service(IoObject);
impl Service {
    pub fn new(object: IoObject) -> Option<Self> {
        (object != 0).then_some(Self(object))
    }
    pub fn by_entry(id: u64) -> Option<Self> {
        // SAFETY: the matching dictionary is consumed by the call.
        Self::new(unsafe { IOServiceGetMatchingService(0, IORegistryEntryIDMatching(id)) })
    }
    pub fn raw(&self) -> IoObject {
        self.0
    }
    pub fn entry(&self) -> u64 {
        entry(self.0)
    }
    pub fn is(&self, class: &CStr) -> bool {
        // SAFETY: a live object and a C string.
        unsafe { IOObjectConformsTo(self.0, class.as_ptr()) != 0 }
    }
    pub fn children(&self) -> Vec<Self> {
        let mut all = 0;
        // SAFETY: `all` is written only on success, and the iterator is ours.
        unsafe {
            if IORegistryEntryGetChildIterator(self.0, c"IOService".as_ptr(), &mut all) != 0 {
                return vec![];
            }
        }
        let all = Service(all);
        std::iter::from_fn(|| all.next()).collect()
    }
    /// For iterators.
    pub fn next(&self) -> Option<Self> {
        // SAFETY: what it returns is ours to release.
        Self::new(unsafe { IOIteratorNext(self.0) })
    }
    fn property(&self, key: &NSString) -> Option<Retained<NSObject>> {
        // SAFETY: property values are toll-free bridged objects, and this one is ours.
        unsafe {
            let value = IORegistryEntryCreateCFProperty(self.0, cf(key), std::ptr::null(), 0);
            Retained::from_raw(value.cast_mut().cast())
        }
    }
    pub fn number(&self, key: &NSString) -> Option<i64> {
        number(&*self.property(key)?)
    }
    pub fn text(&self, key: &NSString) -> Option<String> {
        text(&*self.property(key)?)
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: ours to release, once.
        unsafe { IOObjectRelease(self.0) };
    }
}
pub fn entry(service: IoObject) -> u64 {
    let mut id = 0;
    // SAFETY: fails for a dead object and then leaves 0.
    unsafe { IORegistryEntryGetRegistryEntryID(service, &mut id) };
    id
}

/// Foundation's strings, numbers, arrays and dictionaries are CoreFoundation's.
pub fn cf<T: ?Sized>(object: &T) -> CFTypeRef {
    std::ptr::from_ref(object).cast()
}
pub fn number(object: &NSObject) -> Option<i64> {
    object
        .downcast_ref::<objc2_foundation::NSNumber>()
        .map(|n| n.as_i64())
}
pub fn text(object: &NSObject) -> Option<String> {
    object.downcast_ref::<NSString>().map(|s| s.to_string())
}

/// Opens System Settings at Bluetooth.
pub fn open_bluetooth_settings() -> bool {
    let address = ns_string!("x-apple.systempreferences:com.apple.BluetoothSettings");
    // SAFETY: documented calls. The URL is ours.
    unsafe {
        let url = Owned::created(CFURLCreateWithString(
            std::ptr::null(),
            cf(address),
            std::ptr::null(),
        ));
        url.is_some_and(|url| LSOpenCFURLRef(url.get(), std::ptr::null_mut()) == 0)
    }
}

unsafe extern "C" {
    pub fn arc4random_buf(buffer: *mut c_void, length: usize);
    pub fn atexit(f: extern "C" fn()) -> c_int;
    pub fn pthread_set_qos_class_self_np(class: u32, priority: c_int) -> c_int;
}
/// For what a person feels at once.
pub const USER_INTERACTIVE: u32 = 0x21;
