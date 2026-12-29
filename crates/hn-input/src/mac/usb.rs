//! USB interfaces that no driver has: wired Xbox controllers, and the command side of a Switch 2 controller. Through
//! IOUSBHost, which is an Objective-C framework without Rust bindings; the few methods used are declared here.
use super::{
    cf::{self, Service},
    runner::{Inbox, Msg, fast_queue},
};
use crate::proto::{gip, xusb};
use block2::{Block, RcBlock};
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::{
    ClassType, extern_class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyObject, NSObject, Sel},
    sel,
};
use objc2_foundation::{NSError, NSMutableData, NSString, ns_string};
use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr::NonNull,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::*},
    },
};

#[link(name = "IOUSBHost", kind = "framework")]
unsafe extern "C" {}

extern_class!(
    #[unsafe(super(NSObject))]
    struct IOUSBHostObject;
);
extern_class!(
    #[unsafe(super(IOUSBHostObject, NSObject))]
    struct IOUSBHostDevice;
);
extern_class!(
    #[unsafe(super(IOUSBHostObject, NSObject))]
    struct IOUSBHostInterface;
);
extern_class!(
    #[unsafe(super(NSObject))]
    struct IOUSBHostPipe;
);
type Done = dyn Fn(cf::IOReturn, usize);
type Interest = dyn Fn(*mut NSObject, u32, *mut c_void);
type Outcome<T> = Result<T, Retained<NSError>>;

/// USB's numbers for what a descriptor describes.
const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// Interrupt endpoints: a gamepad's reports.
    Interrupt,
    /// Bulk endpoints: commands and answers.
    Bulk,
}
/// Finds an interface's first endpoint in each direction: address and packet size. `data` is a whole configuration.
fn endpoints(data: &[u8], number: u8, setting: u8, wire: Wire) -> [Option<(u8, usize)>; 2] {
    let kind = if wire == Wire::Interrupt { 3 } else { 2 };
    let (mut found, mut inside, mut at) = ([None; 2], false, 0);
    while let Some(&[length, what]) = data.get(at..at + 2).and_then(|d| d.first_chunk()) {
        let Some(d) = data
            .get(at..at + usize::from(length))
            .filter(|d| d.len() >= 2)
        else {
            break;
        };
        if what == INTERFACE && d.len() >= 9 {
            inside = d[2..4] == [number, setting];
        } else if what == ENDPOINT && d.len() >= 7 && inside && d[3] & 3 == kind {
            let direction = usize::from(d[2] & 0x80 == 0);
            let size = usize::from(u16::from_le_bytes([d[4], d[5]]) & 0x7ff);
            found[direction].get_or_insert((d[2], size));
        }
        at += usize::from(length);
    }
    found
}
/// The first interface of a configuration that is a gamepad's: does it have one?
fn has_gamepad(data: &[u8]) -> bool {
    let mut at = 0;
    while let Some(d) = data.get(at..).filter(|d| d.len() >= 2 && d[0] >= 2) {
        if d[1] == INTERFACE
            && d.get(5..8)
                .is_some_and(|c| c == gip::INTERFACE || c == xusb::INTERFACE)
        {
            return true;
        }
        at += usize::from(d[0]);
    }
    false
}

/// A descriptor as bytes. The method's type names a C structure that would have to be repeated here, so it is called
/// directly.
///
/// # Safety
/// `method` is a getter of `object` without arguments that returns a USB descriptor or null.
unsafe fn descriptor(object: &AnyObject, method: Sel, whole: bool) -> Vec<u8> {
    // SAFETY: the caller's promise is this function's type. The descriptor lives as long as the object.
    unsafe {
        let call: unsafe extern "C" fn(*const AnyObject, Sel) -> *const u8 =
            std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
        bytes(call(object, method), whole)
    }
}
/// # Safety
/// `data` is null or a USB descriptor; a whole configuration if `whole`.
unsafe fn bytes(data: *const u8, whole: bool) -> Vec<u8> {
    if data.is_null() {
        return vec![];
    }
    // SAFETY: a descriptor begins with its length, and a configuration says the length of all of it next.
    unsafe {
        let length = if whole {
            usize::from(u16::from_le_bytes([*data.add(2), *data.add(3)]))
        } else {
            usize::from(*data)
        };
        std::slice::from_raw_parts(data, length).to_vec()
    }
}

/// # Safety
/// `T` is one of the two classes that have this initialiser.
unsafe fn open<T: ClassType + objc2::Message>(
    service: &Service,
    queue: &DispatchQueue,
) -> Option<Retained<T>> {
    // SAFETY: the header's signature. No capture and no seizing: a device that somebody has is left alone.
    unsafe {
        let this: Allocated<T> = msg_send![T::class(), alloc];
        let interest: Option<&Block<Interest>> = None;
        msg_send![
            this,
            initWithIOService: service.raw(),
            options: 0_usize,
            queue: queue,
            error: std::ptr::null_mut::<*mut NSError>(),
            interestHandler: interest,
        ]
    }
}

struct Pipe(Retained<IOUSBHostPipe>);
// SAFETY: IOUSBHost's objects may be used from any thread; they lock themselves.
unsafe impl Send for Pipe {}
unsafe impl Sync for Pipe {}
impl Pipe {
    fn enqueue(&self, data: &NSMutableData, done: &Block<Done>) -> bool {
        // SAFETY: the header's signature. The framework keeps the data and the block until it is done.
        unsafe {
            msg_send![
                &*self.0,
                enqueueIORequestWithData: data,
                completionTimeout: 0_f64,
                error: std::ptr::null_mut::<*mut NSError>(),
                completionHandler: done,
            ]
        }
    }
    fn clear(&self) -> bool {
        // SAFETY: the header's signature.
        let cleared: Outcome<()> = unsafe { msg_send![&*self.0, clearStallWithError: _] };
        cleared.is_ok()
    }
}
fn is_gone(status: cf::IOReturn) -> bool {
    matches!(status, cf::ABORTED | cf::NO_DEVICE | cf::NOT_ATTACHED)
}

#[derive(Default)]
struct Line {
    flying: bool,
    waiting: VecDeque<Vec<u8>>,
    newest: Option<Vec<u8>>,
}
struct Writer {
    pipe: Pipe,
    line: Mutex<Line>,
    closed: Arc<AtomicBool>,
}
impl Writer {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn go_on(self: &Arc<Self>) {
        let mut line = self.line();
        if line.flying || self.closed.load(Acquire) {
            return;
        }
        let Some(packet) = line.waiting.pop_front().or_else(|| line.newest.take()) else {
            return;
        };
        line.flying = true;
        drop(line);
        let this = self.clone();
        let done = RcBlock::new(move |status: cf::IOReturn, _: usize| {
            if status != 0 && !is_gone(status) {
                this.pipe.clear();
            }
            this.line().flying = false;
            if !is_gone(status) {
                this.go_on();
            }
        });
        if !self.pipe.enqueue(&NSMutableData::from_vec(packet), &done) {
            self.line().flying = false;
        }
    }
}

/// What a reader does after a read has ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Read,
    /// The pipe has to be cleared first.
    Clear,
    End,
}
/// What went wrong since the last good read.
#[derive(Default)]
struct Trouble {
    errors: u8,
    aborts: u8,
}
impl Trouble {
    /// Clearing a pipe ends every other read that waits on it with "aborted". The controller is still there then.
    fn after(&mut self, status: cf::IOReturn) -> After {
        match status {
            0 => {
                *self = Self::default();
                After::Read
            }
            cf::NO_DEVICE | cf::NOT_ATTACHED => After::End,
            cf::ABORTED if self.aborts < 20 => {
                self.aborts += 1;
                After::Read
            }
            cf::ABORTED => After::End,
            _ if self.errors < 5 => {
                self.errors += 1;
                After::Clear
            }
            _ => After::End,
        }
    }
}

struct Reader {
    pipe: Pipe,
    link: u64,
    inbox: Arc<Inbox>,
    closed: Arc<AtomicBool>,
    trouble: Mutex<Trouble>,
}
struct Buffer(Retained<NSMutableData>);
// SAFETY: only one read uses it at a time, and it is looked at only between two reads.
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}
impl Buffer {
    /// A copy of what a read of `length` bytes brought, and of no more.
    fn start(&self, length: usize) -> Vec<u8> {
        let mut data = vec![0; length.min(self.0.length())];
        if let Some(to) = NonNull::new(data.as_mut_ptr()) {
            // SAFETY: `data` has room for as many bytes as are asked for, and the buffer has them.
            unsafe { self.0.getBytes_length(to.cast(), data.len()) };
        }
        data
    }
}
impl Reader {
    fn listen(self: &Arc<Self>, buffer: Arc<Buffer>) {
        let (this, own) = (self.clone(), buffer.clone());
        let done = RcBlock::new(move |status: cf::IOReturn, length: usize| {
            if this.closed.load(Acquire) {
                return;
            }
            if status == 0 {
                let data = own.start(length);
                this.inbox.post(Msg::Usb(this.link, Some(data)));
            }
            let mut trouble = this.trouble.lock().unwrap_or_else(PoisonError::into_inner);
            let after = trouble.after(status);
            drop(trouble);
            if after == After::End || after == After::Clear && !this.pipe.clear() {
                this.inbox.post(Msg::Usb(this.link, None));
                return;
            }
            this.listen(own.clone());
        });
        if !self.pipe.enqueue(&buffer.0, &done) && !self.closed.load(Acquire) {
            self.inbox.post(Msg::Usb(self.link, None));
        }
    }
}

/// An interface that is ours, as long as this lives.
pub struct Conn {
    interface: Retained<IOUSBHostInterface>,
    writer: Option<Arc<Writer>>,
    closed: Arc<AtomicBool>,
}
impl Conn {
    /// Opens an interface and starts to read. Reports arrive as [`Msg::Usb`] with `link`.
    fn new(service: &Service, wire: Wire, link: u64, inbox: &Arc<Inbox>) -> Option<Self> {
        let queue: DispatchRetained<DispatchQueue> = fast_queue("hn-input.usb");
        // SAFETY: the header's signatures. The buffers come from the framework, as it wants.
        unsafe {
            let interface: Retained<IOUSBHostInterface> = open(service, &queue)?;
            let closed = Arc::new(AtomicBool::new(false));
            let mut this = Self {
                interface,
                writer: None,
                closed: closed.clone(),
            };
            let own = descriptor(&this.interface, sel!(interfaceDescriptor), false);
            let all = descriptor(&this.interface, sel!(configurationDescriptor), true);
            if own.len() < 9 {
                return None;
            }
            let [input, output] = endpoints(&all, own[2], own[3], wire);
            let pipe = |address: u8| -> Option<Pipe> {
                let pipe: Outcome<Retained<IOUSBHostPipe>> =
                    msg_send![&this.interface, copyPipeWithAddress: usize::from(address), error: _];
                pipe.ok().map(Pipe)
            };
            let (address, size) = input?;
            let reader = Arc::new(Reader {
                pipe: pipe(address)?,
                link,
                inbox: inbox.clone(),
                closed: closed.clone(),
                trouble: Mutex::default(),
            });
            this.writer = output.and_then(|(address, _)| pipe(address)).map(|pipe| {
                Arc::new(Writer {
                    pipe,
                    line: Mutex::default(),
                    closed,
                })
            });
            // A read for a gamepad's next report is always there, however late the last one is dealt with.
            let (count, size) = if wire == Wire::Interrupt {
                (3, size.max(64))
            } else {
                (1, 512)
            };
            for _ in 0..count {
                let buffer: Outcome<Retained<NSMutableData>> =
                    msg_send![&this.interface, ioDataWithCapacity: size, error: _];
                reader.listen(Arc::new(Buffer(buffer.ok()?)));
            }
            Some(this)
        }
    }
    pub fn can_write(&self) -> bool {
        self.writer.is_some()
    }
    /// `newest`: a packet of the same kind that still waits is dropped for it.
    pub fn write(&self, packet: Vec<u8>, newest: bool) {
        let Some(writer) = &self.writer else { return };
        let mut line = writer.line();
        if newest {
            line.newest = Some(packet);
        } else {
            line.waiting.push_back(packet);
        }
        drop(line);
        writer.go_on();
    }
    /// Nothing is on its way any more.
    pub fn is_quiet(&self) -> bool {
        self.writer.as_ref().is_none_or(|w| {
            let line = w.line();
            !line.flying && line.waiting.is_empty()
        })
    }
}
impl Drop for Conn {
    fn drop(&mut self) {
        self.closed.store(true, Release);
        // SAFETY: the header's signature. Reads that wait end with "aborted".
        unsafe {
            let _: () = msg_send![&self.interface, destroy];
        }
    }
}

/// What came of looking at a USB device.
pub enum Look {
    /// It is not for us: gone, somebody has it, or no gamepad.
    No,
    /// Its interfaces are not there yet.
    Later {
        configured: bool,
    },
    Gip(Conn),
    Xusb(Conn),
}
pub struct About {
    pub vendor: u16,
    pub product: u16,
    pub name: Option<String>,
}
pub fn about(service: &Service) -> About {
    let number = |key: &NSString| service.number(key).unwrap_or(0);
    About {
        vendor: number(ns_string!("idVendor")) as u16,
        product: number(ns_string!("idProduct")) as u16,
        name: service.text(ns_string!("USB Product Name")),
    }
}

/// Whether a driver has the device, or one of its interfaces. macOS's own Xbox driver sits on both. A program that only
/// has it open does not count.
fn has_driver(service: &Service, below: bool) -> bool {
    service.children().iter().any(|child| {
        if child.is(c"IOUserClient") {
            false
        } else if !below && child.is(c"IOUSBHostInterface") {
            has_driver(child, true)
        } else {
            true
        }
    })
}

/// Opens a wired Xbox controller that no driver wants. `configured`: we have switched it on already.
pub fn look(service: &Service, configured: bool, inbox: &Arc<Inbox>) -> Look {
    if has_driver(service, false) {
        return Look::No;
    }
    let link = service.entry();
    let interfaces: Vec<_> = service
        .children()
        .into_iter()
        .filter(|c| c.is(c"IOUSBHostInterface"))
        .collect();
    if !interfaces.is_empty() {
        for i in &interfaces {
            let class = [
                ns_string!("bInterfaceClass"),
                ns_string!("bInterfaceSubClass"),
                ns_string!("bInterfaceProtocol"),
            ]
            .map(|key| i.number(key).unwrap_or(-1) as u8);
            if class == gip::INTERFACE {
                match Conn::new(i, Wire::Interrupt, link, inbox) {
                    // It has to be told to start.
                    Some(conn) if conn.can_write() => return Look::Gip(conn),
                    _ => return Look::No,
                }
            }
            if class == xusb::INTERFACE {
                return Conn::new(i, Wire::Interrupt, link, inbox).map_or(Look::No, Look::Xusb);
            }
        }
        return Look::No;
    }
    if configured {
        return Look::Later { configured };
    }
    // Without a driver nobody has switched it on. Only for a device that is a gamepad: this is somebody's hardware.
    let queue = fast_queue("hn-input.usb");
    // SAFETY: the header's signatures. A configuration belongs to the device, which lives until the end of this function.
    unsafe {
        let Some(device) = open::<IOUSBHostDevice>(service, &queue) else {
            return Look::No;
        };
        let call: unsafe extern "C" fn(
            *const AnyObject,
            Sel,
            usize,
            *mut *mut NSError,
        ) -> *const u8 =
            std::mem::transmute(objc2::ffi::objc_msgSend as unsafe extern "C-unwind" fn());
        let first = call(
            Retained::as_ptr(&device).cast(),
            sel!(configurationDescriptorWithIndex:error:),
            0,
            std::ptr::null_mut(),
        );
        let all = bytes(first, true);
        let fits = all.len() > 5 && has_gamepad(&all);
        let done: Outcome<()> = if fits {
            msg_send![&device, configureWithValue: usize::from(all[5]), matchInterfaces: false, error: _]
        } else {
            Ok(())
        };
        let _: () = msg_send![&device, destroy];
        if fits && done.is_ok() {
            Look::Later { configured: true }
        } else {
            Look::No
        }
    }
}

/// The command side of a Switch 2 controller, on the same socket as its HID side.
pub fn commands(device: &Service, link: u64, inbox: &Arc<Inbox>) -> Option<Conn> {
    let interfaces = device.children().into_iter();
    let one = interfaces
        .filter(|c| c.is(c"IOUSBHostInterface"))
        .find(|c| c.number(ns_string!("bInterfaceNumber")) == Some(1))?;
    Conn::new(&one, Wire::Bulk, link, inbox).filter(Conn::can_write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::runtime::AnyClass;

    /// An Xbox 360 controller's configuration, shortened: gamepad, headset, and a third interface.
    const XBOX: &[u8] = &[
        9, 2, 71, 0, 3, 1, 0, 0xa0, 250, //
        9, 4, 0, 0, 2, 0xff, 0x5d, 1, 0, //
        17, 0x21, 0, 1, 1, 0x25, 0x81, 0x14, 0, 0, 0, 0, 0x13, 1, 8, 0, 0, //
        7, 5, 0x81, 3, 32, 0, 4, 7, 5, 1, 3, 32, 0, 8, //
        9, 4, 1, 0, 2, 0xff, 0x5d, 3, 0, //
        7, 5, 0x82, 3, 64, 0, 2, 7, 5, 2, 2, 0, 2, 4,
    ];

    #[test]
    fn endpoints_are_found_in_their_own_interface() {
        assert_eq!(
            endpoints(XBOX, 0, 0, Wire::Interrupt),
            [Some((0x81, 32)), Some((1, 32))]
        );
        assert_eq!(
            endpoints(XBOX, 1, 0, Wire::Interrupt),
            [Some((0x82, 64)), None]
        );
        assert_eq!(endpoints(XBOX, 1, 0, Wire::Bulk), [None, Some((2, 512))]);
        assert_eq!(endpoints(XBOX, 2, 0, Wire::Bulk), [None, None]);
        assert!(has_gamepad(XBOX) && !has_gamepad(&XBOX[..9]));
        for cut in 0..XBOX.len() {
            endpoints(&XBOX[..cut], 0, 0, Wire::Interrupt);
            has_gamepad(&XBOX[..cut]);
            let mut odd = XBOX.to_vec();
            odd[cut] = 0;
            endpoints(&odd, 0, 0, Wire::Interrupt);
            has_gamepad(&odd);
        }
    }

    /// Three reads wait on a gamepad's pipe. One that fails has the pipe cleared, and that ends the other two.
    #[test]
    fn one_error_does_not_end_a_controller() {
        const STALLED: cf::IOReturn = 0xe000_404f_u32 as i32;
        let mut trouble = Trouble::default();
        for _ in 0..5 {
            assert_eq!(trouble.after(STALLED), After::Clear);
            assert_eq!(trouble.after(cf::ABORTED), After::Read);
            assert_eq!(trouble.after(cf::ABORTED), After::Read);
        }
        // Reports come again, and all is forgotten.
        assert_eq!(trouble.after(0), After::Read);
        assert_eq!([0; 5].map(|_| trouble.after(STALLED)), [After::Clear; 5]);
        assert_eq!(trouble.after(STALLED), After::End);
        // One that does nothing but abort is not asked for ever.
        let mut trouble = Trouble::default();
        assert!((0..20).all(|_| trouble.after(cf::ABORTED) == After::Read));
        assert_eq!(trouble.after(cf::ABORTED), After::End);
        for unplugged in [cf::NO_DEVICE, cf::NOT_ATTACHED] {
            assert_eq!(Trouble::default().after(unplugged), After::End);
        }
    }

    /// No device is needed to learn that macOS has every method we call, with the arguments we give.
    #[test]
    fn macos_has_every_method_we_call() {
        let types = |class: &AnyClass, selector: Sel| {
            let method = class.instance_method(selector);
            let method = method.unwrap_or_else(|| panic!("{class} has no {selector}"));
            (
                method.arguments_count(),
                method.return_type().to_string_lossy().into_owned(),
            )
        };
        let init = sel!(initWithIOService:options:queue:error:interestHandler:);
        for (class, selector, arguments, returns) in [
            (IOUSBHostDevice::class(), init, 7, "@"),
            (IOUSBHostInterface::class(), init, 7, "@"),
            (IOUSBHostDevice::class(), sel!(destroy), 2, "v"),
            (IOUSBHostInterface::class(), sel!(destroy), 2, "v"),
            (
                IOUSBHostDevice::class(),
                sel!(configureWithValue:matchInterfaces:error:),
                5,
                "B",
            ),
            (
                IOUSBHostInterface::class(),
                sel!(copyPipeWithAddress:error:),
                4,
                "@",
            ),
            (
                IOUSBHostInterface::class(),
                sel!(ioDataWithCapacity:error:),
                4,
                "@",
            ),
            (
                IOUSBHostPipe::class(),
                sel!(enqueueIORequestWithData:completionTimeout:error:completionHandler:),
                6,
                "B",
            ),
            (IOUSBHostPipe::class(), sel!(clearStallWithError:), 3, "B"),
        ] {
            assert_eq!(
                types(class, selector),
                (arguments, returns.to_owned()),
                "{selector}"
            );
        }
        for (class, selector) in [
            (IOUSBHostInterface::class(), sel!(interfaceDescriptor)),
            (IOUSBHostInterface::class(), sel!(configurationDescriptor)),
            (
                IOUSBHostDevice::class(),
                sel!(configurationDescriptorWithIndex:error:),
            ),
        ] {
            assert!(
                types(class, selector).1.contains("Descriptor"),
                "{selector}"
            );
        }
    }
}
