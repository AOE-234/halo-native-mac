//! Microsoft's C++ text streams for `char` (`MSVCP140.dll`), as far as the sound companions use them: they build texts and
//! read numbers with `std::ostringstream` and `std::istringstream`.
//!
//! The classes are compiled into the companions; only the parts below come from the library. So the objects have the
//! library's layout, and the game reads and writes their fields itself. The language is always "C".
use crate::glue;
use hn_abi::{ArgReader, GuestCtx, GuestFn, HostFunction, ImageLoader, finish, loud_stop};
use hn_image::Loader;
use std::{ffi::CString, sync::OnceLock};

const EOF: i32 = -1;

// Bits of a stream's state.
const AT_END: u32 = 1;
const FAILED: u32 = 2;
const BAD: u32 = 4;
const STATES: u32 = 0x17;

// Bits of its format.
const SKIP_SPACES: u32 = 1;
const SEND_EACH: u32 = 2;
const CAPITALS: u32 = 4;
const SHOW_BASE: u32 = 8;
const SHOW_POINT: u32 = 0x10;
const SHOW_PLUS: u32 = 0x20;
const LEFT: u32 = 0x40;
const INTERNAL: u32 = 0x100;
const ADJUST: u32 = 0x1c0;
const DECIMAL: u32 = 0x200;
const OCTAL: u32 = 0x400;
const HEX: u32 = 0x800;
const BASE: u32 = 0xe00;
const SCIENTIFIC: u32 = 0x1000;
const FIXED: u32 = 0x2000;

/// `std::basic_ios<char>` with its base, `std::ios_base`.
#[repr(C)]
struct Ios {
    methods: u64,
    standard: u64,
    state: u32,
    throws_on: u32,
    format: u32,
    precision: i64,
    width: i64,
    extra: u64,
    listeners: u64,
    locale: u64,
    buffer: *mut Buffer,
    tied: *mut u8,
    fill: u8,
}
const _: () = assert!(size_of::<Ios>() == 0x60 && std::mem::offset_of!(Ios, buffer) == 0x48);

/// `std::basic_streambuf<char>`. The game goes through the addresses in the middle, which normally lead to the fields
/// around them.
#[repr(C)]
struct Buffer {
    methods: *const u64,
    read_first: u64,
    write_first: u64,
    p_read_first: *mut u64,
    p_write_first: *mut u64,
    read_next: u64,
    write_next: u64,
    p_read_next: *mut u64,
    p_write_next: *mut u64,
    read_left: i32,
    write_left: i32,
    p_read_left: *mut i32,
    p_write_left: *mut i32,
    locale: u64,
}
const _: () = assert!(size_of::<Buffer>() == 0x68);

// Places in the table of a buffer's methods. The game's own classes replace some of them.
const OVERFLOW: usize = 3;
const UNDERFLOW: usize = 6;
const UFLOW: usize = 7;
const WRITE: usize = 9;
const SYNC: usize = 13;

/// A stream, `ostream` or `istream`, and the registers of the thread that uses it.
#[derive(Clone, Copy)]
struct Stream {
    ctx: *mut GuestCtx,
    at: *mut u8,
}

// SAFETY of this whole file: every address comes from the game, as an argument of one of the library's functions or a
// field of the object it is called for, and the thread has the turn. No Rust reference to such memory is kept.

/// The shared part, wherever the class puts it: the stream begins with the address of two whole numbers, and the second says
/// where.
unsafe fn shared(at: *mut u8) -> *mut Ios {
    unsafe {
        let places = at.cast::<*const i32>().read();
        at.offset(places.add(1).read() as isize).cast()
    }
}

unsafe fn method(ctx: *mut GuestCtx, b: *mut Buffer, which: usize, args: &[u64]) -> u64 {
    unsafe {
        let function = (*b).methods.add(which).read();
        let mut all = vec![b as u64];
        all.extend(args);
        glue::call(ctx, function, &all)
    }
}

impl Buffer {
    unsafe fn start(b: *mut Self) {
        unsafe {
            (*b).p_read_first = &raw mut (*b).read_first;
            (*b).p_write_first = &raw mut (*b).write_first;
            (*b).p_read_next = &raw mut (*b).read_next;
            (*b).p_write_next = &raw mut (*b).write_next;
            (*b).p_read_left = &raw mut (*b).read_left;
            (*b).p_write_left = &raw mut (*b).write_left;
            (*b).read_first = 0;
            (*b).write_first = 0;
            (*b).read_next = 0;
            (*b).write_next = 0;
            (*b).read_left = 0;
            (*b).write_left = 0;
        }
    }
    unsafe fn can_read(b: *mut Self) -> i64 {
        unsafe {
            match *(*b).p_read_next {
                0 => 0,
                _ => i64::from(*(*b).p_read_left),
            }
        }
    }
    unsafe fn can_write(b: *mut Self) -> i64 {
        unsafe {
            match *(*b).p_write_next {
                0 => 0,
                _ => i64::from(*(*b).p_write_left),
            }
        }
    }
    /// Moves on by `n` and gives the address before.
    unsafe fn took(b: *mut Self, n: i32) -> *mut u8 {
        unsafe {
            *(*b).p_read_left -= n;
            let at = *(*b).p_read_next;
            *(*b).p_read_next = at + n as u64;
            at as *mut u8
        }
    }
    unsafe fn put(b: *mut Self, n: i32) -> *mut u8 {
        unsafe {
            *(*b).p_write_left -= n;
            let at = *(*b).p_write_next;
            *(*b).p_write_next = at + n as u64;
            at as *mut u8
        }
    }
    /// The next character, which stays.
    unsafe fn peek(ctx: *mut GuestCtx, b: *mut Self) -> i32 {
        unsafe {
            if Self::can_read(b) > 0 {
                (*(*b).p_read_next as *const u8).read().into()
            } else {
                method(ctx, b, UNDERFLOW, &[]) as i32
            }
        }
    }
    unsafe fn skip(ctx: *mut GuestCtx, b: *mut Self) -> i32 {
        unsafe {
            if Self::can_read(b) > 0 {
                Self::took(b, 1).read().into()
            } else {
                method(ctx, b, UFLOW, &[]) as i32
            }
        }
    }
    unsafe fn write(ctx: *mut GuestCtx, b: *mut Self, c: u8) -> i32 {
        unsafe {
            if Self::can_write(b) > 0 {
                Self::put(b, 1).write(c);
                c.into()
            } else {
                method(ctx, b, OVERFLOW, &[c.into()]) as i32
            }
        }
    }
}

impl Ios {
    unsafe fn set_state(ios: *mut Self, state: u32) {
        unsafe {
            let state = if (*ios).buffer.is_null() {
                state | BAD
            } else {
                state
            } & STATES;
            (*ios).state = state;
            if state & (*ios).throws_on != 0 {
                loud_stop(
                    "unfinished function MSVCP140.dll!std::ios_base::clear: ios_base::failure",
                );
            }
        }
    }
    unsafe fn add_state(ios: *mut Self, state: u32) {
        unsafe { Self::set_state(ios, (*ios).state | state) }
    }
}

fn is_space(c: i32) -> bool {
    matches!(c, 9..=13 | 32)
}

impl Stream {
    fn ios(self) -> *mut Ios {
        unsafe { shared(self.at) }
    }
    unsafe fn sync(self) {
        unsafe {
            let ios = self.ios();
            if !(*ios).buffer.is_null()
                && (*ios).state == 0
                && method(self.ctx, (*ios).buffer, SYNC, &[]) as i32 == EOF
            {
                Ios::add_state(ios, BAD);
            }
        }
    }
    unsafe fn sync_tied(self) {
        unsafe {
            let at = (*self.ios()).tied;
            if !at.is_null() && at != self.at {
                (Self { at, ..self }).sync();
            }
        }
    }
    /// Around every output: only a good stream writes, and one with that wish sends each piece on at once.
    unsafe fn output(self, write: impl FnOnce(*mut Ios) -> bool) {
        unsafe {
            let ios = self.ios();
            if (*ios).state == 0 {
                self.sync_tied();
            }
            if (*ios).state == 0 && !write(ios) {
                Ios::add_state(ios, BAD);
            }
            self.after();
        }
    }
    unsafe fn after(self) {
        unsafe {
            let ios = self.ios();
            if (*ios).format & SEND_EACH != 0
                && !(*ios).buffer.is_null()
                && method(self.ctx, (*ios).buffer, SYNC, &[]) as i32 == EOF
            {
                Ios::add_state(ios, BAD);
            }
        }
    }
    unsafe fn write(self, text: &str) -> bool {
        unsafe {
            let b = (*self.ios()).buffer;
            text.bytes().all(|c| Buffer::write(self.ctx, b, c) != EOF)
        }
    }
    unsafe fn number(self, text: impl FnOnce(&Look) -> String) {
        unsafe {
            self.output(|ios| {
                let look = Look {
                    format: (*ios).format,
                    precision: (*ios).precision,
                };
                let text = padded(text(&look), (*ios).width, (*ios).fill, look.format);
                (*ios).width = 0;
                self.write(&text)
            });
        }
    }
    /// Before every input: skips spaces if the stream does that. False if there is nothing to read.
    unsafe fn ready(self) -> bool {
        unsafe {
            let ios = self.ios();
            if (*ios).state == 0 {
                self.sync_tied();
                if (*ios).format & SKIP_SPACES != 0 {
                    let mut c = Buffer::peek(self.ctx, (*ios).buffer);
                    while is_space(c) {
                        Buffer::skip(self.ctx, (*ios).buffer);
                        c = Buffer::peek(self.ctx, (*ios).buffer);
                    }
                    if c == EOF {
                        Ios::add_state(ios, AT_END);
                    }
                }
                if (*ios).state == 0 {
                    return true;
                }
            }
            Ios::add_state(ios, FAILED);
            false
        }
    }
    /// Takes characters for as long as they can belong to a number.
    unsafe fn take(self, mut fits: impl FnMut(&str, u8) -> bool) -> (String, u32) {
        unsafe {
            let b = (*self.ios()).buffer;
            let mut text = String::new();
            loop {
                let c = Buffer::peek(self.ctx, b);
                if c == EOF {
                    return (text, AT_END);
                }
                if !fits(&text, c as u8) {
                    return (text, 0);
                }
                text.push(c as u8 as char);
                Buffer::skip(self.ctx, b);
            }
        }
    }
    /// A whole number, or `None` if there is none or it does not fit in `i64`.
    unsafe fn whole(self) -> (Option<i64>, u32) {
        unsafe {
            if (*self.ios()).format & BASE != DECIMAL {
                loud_stop("unfinished function MSVCP140.dll!std::num_get: a base other than ten");
            }
            let (text, end) = self.take(|before, c| {
                c.is_ascii_digit() || before.is_empty() && matches!(c, b'+' | b'-')
            });
            (text.parse().ok(), end)
        }
    }
    unsafe fn read_whole<T: TryFrom<i64>>(self, to: u64) {
        unsafe {
            if self.ready() {
                let (value, mut state) = self.whole();
                match value.map(T::try_from) {
                    Some(Ok(value)) => (to as *mut T).write_unaligned(value),
                    // What is stored then depends on the type and on the library's age.
                    Some(Err(_)) => loud_stop(
                        "unfinished function MSVCP140.dll!std::num_get: a number too large for its type",
                    ),
                    None => state |= FAILED,
                }
                Ios::add_state(self.ios(), state);
            }
        }
    }
    unsafe fn read_float(self) -> Option<f64> {
        unsafe {
            if !self.ready() {
                return None;
            }
            let (text, state) = self.take(|before, c| match c {
                b'0'..=b'9' => true,
                b'+' | b'-' => before.is_empty() || before.ends_with(['e', 'E']),
                b'.' => !before.contains(['.', 'e', 'E']),
                b'e' | b'E' => {
                    before.contains(|c: char| c.is_ascii_digit()) && !before.contains(['e', 'E'])
                }
                _ => false,
            });
            let value = text.parse().ok();
            Ios::add_state(self.ios(), state | if value.is_none() { FAILED } else { 0 });
            value
        }
    }
}

/// How a stream wants its numbers.
struct Look {
    format: u32,
    precision: i64,
}

impl Look {
    fn has(&self, bit: u32) -> bool {
        self.format & bit != 0
    }
    /// `bits` is the number as an unsigned one of its own size.
    fn whole(&self, signed: Option<i64>, bits: u64) -> String {
        let base = self.format & BASE;
        match (base, signed) {
            (OCTAL, _) if self.has(SHOW_BASE) && bits != 0 => format!("0{bits:o}"),
            (OCTAL, _) => format!("{bits:o}"),
            (HEX, _) => {
                let text = match self.has(SHOW_BASE) && bits != 0 {
                    true => format!("0x{bits:x}"),
                    false => format!("{bits:x}"),
                };
                match self.has(CAPITALS) {
                    true => text.to_ascii_uppercase(),
                    false => text,
                }
            }
            (_, Some(n)) if self.has(SHOW_PLUS) => format!("{n:+}"),
            (_, Some(n)) => n.to_string(),
            (_, None) => bits.to_string(),
        }
    }
    fn float(&self, value: f64) -> String {
        let kind = self.format & (FIXED | SCIENTIFIC);
        if !value.is_finite()
            || kind == FIXED | SCIENTIFIC
            || self.precision < 0
            || self.precision == 0 && kind == 0
        {
            loud_stop("unfinished function MSVCP140.dll!std::num_put: a float of an unusual kind");
        }
        let mut how = String::from("%");
        if self.has(SHOW_PLUS) {
            how.push('+');
        }
        if self.has(SHOW_POINT) {
            how.push('#');
        }
        how.push_str(".*");
        how.push(match (kind, self.has(CAPITALS)) {
            (FIXED, _) => 'f',
            (SCIENTIFIC, false) => 'e',
            (SCIENTIFIC, true) => 'E',
            (_, false) => 'g',
            (_, true) => 'G',
        });
        let how = CString::new(how).unwrap_or_default();
        let precision = i32::try_from(self.precision).unwrap_or(i32::MAX);
        let mut room = vec![0u8; 512];
        // SAFETY: the format takes one whole number and one float.
        let print = |room: &mut [u8]| unsafe {
            libc::snprintf(
                room.as_mut_ptr().cast(),
                room.len(),
                how.as_ptr(),
                precision,
                value,
            )
        };
        let length = print(&mut room).max(0) as usize;
        if length >= room.len() {
            room.resize(length + 1, 0);
            print(&mut room);
        }
        room.truncate(length);
        String::from_utf8_lossy(&room).into_owned()
    }
}

/// Fills up to the width, on the side the format says.
fn padded(text: String, width: i64, fill: u8, format: u32) -> String {
    let missing = usize::try_from(width)
        .unwrap_or(0)
        .saturating_sub(text.len());
    let fill = (fill as char).to_string().repeat(missing);
    match format & ADJUST {
        LEFT => text + &fill,
        INTERNAL => {
            let sign = usize::from(text.starts_with(['+', '-']));
            let hex = text[sign..].starts_with("0x") || text[sign..].starts_with("0X");
            let (head, tail) = text.split_at(sign + if hex { 2 } else { 0 });
            [head, &fill, tail].concat()
        }
        _ => fill + &text,
    }
}

/// The library's functions by their full names. The arguments are read by type, as in `host_fn!`.
macro_rules! library {
    ($($name:literal: fn $ident:ident[$ctx:ident]($($arg:ident: $type:ty),*) $(-> $ret:ty)? $body:block)*) => {
        $(unsafe extern "C-unwind" fn $ident($ctx: *mut GuestCtx) {
            unsafe {
                #[allow(unused_mut, unused_variables)]
                let mut args = ArgReader::new($ctx, 0);
                $(let $arg = args.next::<$type>();)*
                let result = $body;
                finish($ctx, result);
            }
        })*
        pub static STREAMS: &[HostFunction] = &[$(HostFunction {
            dll: "MSVCP140.dll",
            name: $name,
            call: $ident,
            finished: true,
        }),*];
    };
}

/// A table of methods for a moment: every class of the game puts its own in its place.
fn table(methods: &[GuestFn]) -> Box<[u64]> {
    let function =
        |call: &GuestFn| match STREAMS.iter().find(|f| std::ptr::fn_addr_eq(f.call, *call)) {
            Some(function) => Loader.address_of(function),
            None => Loader.address_of(&NOT_REPLACED),
        };
    // In front of the table is the class's description, for `dynamic_cast`.
    std::iter::once(0)
        .chain(methods.iter().map(function))
        .collect()
}
static NOT_REPLACED: HostFunction = HostFunction {
    dll: "MSVCP140.dll",
    name: "a method of a stream that no class of the game has replaced",
    call: not_replaced,
    finished: false,
};
unsafe extern "C-unwind" fn not_replaced(_: *mut GuestCtx) {
    loud_stop("unfinished function MSVCP140.dll!a method of a plain stream or buffer")
}
fn ios_methods() -> u64 {
    static TABLE: OnceLock<Box<[u64]>> = OnceLock::new();
    &raw const TABLE.get_or_init(|| table(&[not_replaced]))[1] as u64
}
fn buffer_methods() -> *const u64 {
    static TABLE: OnceLock<Box<[u64]>> = OnceLock::new();
    let methods = || {
        let n = not_replaced as GuestFn;
        table(&[
            n, lock, unlock, n, n, showmanyc, n, uflow, xsgetn, xsputn, n, n, setbuf, sync, imbue,
        ])
    };
    &raw const TABLE.get_or_init(methods)[1]
}

/// What the constructors of `istream` and `ostream` share. `own` is the size of the class without the shared part.
unsafe fn begin(at: *mut u8, own: i32, buffer: *mut Buffer, standard: bool, whole: bool) {
    unsafe {
        if whole || standard {
            loud_stop(
                "unfinished function MSVCP140.dll!a stream that is not part of a class of the game",
            );
        }
        let ios = shared(at);
        (*ios).methods = ios_methods();
        let moved = (ios as i64 - at as i64) as i32 - own;
        ios.cast::<i32>().sub(1).write(moved);
        (*ios).standard = 0;
        (*ios).throws_on = 0;
        (*ios).format = SKIP_SPACES | DECIMAL;
        (*ios).precision = 6;
        (*ios).width = 0;
        (*ios).extra = 0;
        (*ios).listeners = 0;
        (*ios).locale = 0;
        (*ios).buffer = buffer;
        (*ios).tied = std::ptr::null_mut();
        (*ios).fill = b' ';
        Ios::set_state(ios, 0);
    }
}

macro_rules! put_whole {
    ($ctx:ident, $at:ident, $value:expr, $unsigned:ty, signed) => {{
        let value = $value;
        Stream { ctx: $ctx, at: $at }
            .number(|look| look.whole(Some(value.into()), (value as $unsigned).into()));
        $at as u64
    }};
    ($ctx:ident, $at:ident, $value:expr) => {{
        let value = $value;
        Stream { ctx: $ctx, at: $at }.number(|look| look.whole(None, value.into()));
        $at as u64
    }};
}

library! {
    "??0?$basic_ios@DU?$char_traits@D@std@@@std@@IEAA@XZ": fn ios_begin[ctx](ios: *mut Ios) -> u64 {
        (*ios).methods = ios_methods();
        ios as u64
    }
    "??1?$basic_ios@DU?$char_traits@D@std@@@std@@UEAA@XZ": fn ios_end[ctx](ios: *mut Ios) {
        if (*ios).extra != 0 || (*ios).listeners != 0 || (*ios).locale != 0 {
            loud_stop("unfinished function MSVCP140.dll!std::ios_base::_Tidy with something to give back");
        }
    }
    "?clear@?$basic_ios@DU?$char_traits@D@std@@@std@@QEAAXH_N@Z": fn clear[ctx](ios: *mut Ios, state: u32) {
        Ios::set_state(ios, state)
    }
    "?setstate@?$basic_ios@DU?$char_traits@D@std@@@std@@QEAAXH_N@Z": fn setstate[ctx](ios: *mut Ios, state: u32) {
        Ios::add_state(ios, state)
    }
    "?widen@?$basic_ios@DU?$char_traits@D@std@@@std@@QEBADD@Z": fn widen[ctx](_ios: u64, c: u8) -> u8 { c }

    "??0?$basic_streambuf@DU?$char_traits@D@std@@@std@@IEAA@XZ": fn buffer_begin[ctx](b: *mut Buffer) -> u64 {
        (*b).methods = buffer_methods();
        (*b).locale = 0;
        Buffer::start(b);
        b as u64
    }
    "??1?$basic_streambuf@DU?$char_traits@D@std@@@std@@UEAA@XZ": fn buffer_end[ctx](b: *mut Buffer) {
        if (*b).locale != 0 {
            loud_stop("unfinished function MSVCP140.dll!std::basic_streambuf: a locale to give back");
        }
    }
    "?_Init@?$basic_streambuf@DU?$char_traits@D@std@@@std@@IEAAXXZ": fn init[ctx](b: *mut Buffer) { Buffer::start(b) }
    "?_Lock@?$basic_streambuf@DU?$char_traits@D@std@@@std@@UEAAXXZ": fn lock[ctx](_b: u64) {}
    "?_Unlock@?$basic_streambuf@DU?$char_traits@D@std@@@std@@UEAAXXZ": fn unlock[ctx](_b: u64) {}
    "?_Pninc@?$basic_streambuf@DU?$char_traits@D@std@@@std@@IEAAPEADXZ": fn pninc[ctx](b: *mut Buffer) -> u64 {
        Buffer::put(b, 1) as u64
    }
    "?showmanyc@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAA_JXZ": fn showmanyc[ctx](_b: u64) -> u64 { 0 }
    "?uflow@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAAHXZ": fn uflow[ctx](b: *mut Buffer) -> i32 {
        match method(ctx, b, UNDERFLOW, &[]) as i32 {
            EOF => EOF,
            _ => Buffer::took(b, 1).read().into(),
        }
    }
    "?xsgetn@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAA_JPEAD_J@Z":
    fn xsgetn[ctx](b: *mut Buffer, to: *mut u8, count: i64) -> i64 {
        let mut done = 0;
        while done < count {
            let n = Buffer::can_read(b).min(count - done);
            if n > 0 {
                let from = Buffer::took(b, n as i32);
                std::ptr::copy(from, to.offset(done as isize), n as usize);
                done += n;
            } else {
                match method(ctx, b, UFLOW, &[]) as i32 {
                    EOF => break,
                    c => to.offset(done as isize).write(c as u8),
                }
                done += 1;
            }
        }
        done
    }
    "?xsputn@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAA_JPEBD_J@Z":
    fn xsputn[ctx](b: *mut Buffer, from: *const u8, count: i64) -> i64 {
        let mut done = 0;
        while done < count {
            let n = Buffer::can_write(b).min(count - done);
            if n > 0 {
                let to = Buffer::put(b, n as i32);
                std::ptr::copy(from.offset(done as isize), to, n as usize);
                done += n;
            } else {
                let c = from.offset(done as isize).read();
                if method(ctx, b, OVERFLOW, &[c.into()]) as i32 == EOF {
                    break;
                }
                done += 1;
            }
        }
        done
    }
    "?setbuf@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAAPEAV12@PEAD_J@Z": fn setbuf[ctx](b: u64) -> u64 { b }
    "?sync@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAAHXZ": fn sync[ctx](_b: u64) -> i32 { 0 }
    "?imbue@?$basic_streambuf@DU?$char_traits@D@std@@@std@@MEAAXAEBVlocale@2@@Z": fn imbue[ctx](_b: u64) {}
    "?sputc@?$basic_streambuf@DU?$char_traits@D@std@@@std@@QEAAHD@Z": fn sputc[ctx](b: *mut Buffer, c: u8) -> i32 {
        Buffer::write(ctx, b, c)
    }
    "?sputn@?$basic_streambuf@DU?$char_traits@D@std@@@std@@QEAA_JPEBD_J@Z":
    fn sputn[ctx](b: *mut Buffer, from: u64, count: u64) -> u64 { method(ctx, b, WRITE, &[from, count]) }

    "??0?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAA@PEAV?$basic_streambuf@DU?$char_traits@D@std@@@1@_N@Z":
    fn ostream_begin[ctx](at: *mut u8, b: *mut Buffer, standard: u8, whole: u32) -> u64 {
        begin(at, 0x10, b, standard != 0, whole != 0);
        at as u64
    }
    // The shared part is given back by its own function, and there is nothing else.
    "??1?$basic_ostream@DU?$char_traits@D@std@@@std@@UEAA@XZ": fn ostream_end[ctx](_at: u64) {}
    "?_Osfx@?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAXXZ": fn osfx[ctx](at: *mut u8) {
        Stream { ctx, at }.after()
    }
    "?flush@?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV12@XZ": fn flush[ctx](at: *mut u8) -> u64 {
        Stream { ctx, at }.sync();
        at as u64
    }
    "?put@?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV12@D@Z": fn put[ctx](at: *mut u8, c: u8) -> u64 {
        Stream { ctx, at }.output(|ios| Buffer::write(ctx, (*ios).buffer, c) != EOF);
        at as u64
    }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@P6AAEAV01@AEAV01@@Z@Z":
    fn put_change[ctx](at: u64, change: u64) -> u64 { glue::call(ctx, change, &[at]) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@P6AAEAVios_base@1@AEAV21@@Z@Z":
    fn put_ios_change[ctx](at: *mut u8, change: u64) -> u64 {
        glue::call(ctx, change, &[shared(at) as u64]);
        at as u64
    }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@F@Z":
    fn put_i16[ctx](at: *mut u8, v: i16) -> u64 { put_whole!(ctx, at, v, u16, signed) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@H@Z":
    fn put_i32[ctx](at: *mut u8, v: i32) -> u64 { put_whole!(ctx, at, v, u32, signed) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@J@Z":
    fn put_long[ctx](at: *mut u8, v: i32) -> u64 { put_whole!(ctx, at, v, u32, signed) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@G@Z":
    fn put_u16[ctx](at: *mut u8, v: u16) -> u64 { put_whole!(ctx, at, v) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@I@Z":
    fn put_u32[ctx](at: *mut u8, v: u32) -> u64 { put_whole!(ctx, at, v) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@K@Z":
    fn put_ulong[ctx](at: *mut u8, v: u32) -> u64 { put_whole!(ctx, at, v) }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@M@Z": fn put_f32[ctx](at: *mut u8, v: f32) -> u64 {
        Stream { ctx, at }.number(|look| look.float(v.into()));
        at as u64
    }
    "??6?$basic_ostream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@N@Z": fn put_f64[ctx](at: *mut u8, v: f64) -> u64 {
        Stream { ctx, at }.number(|look| look.float(v));
        at as u64
    }

    "??0?$basic_istream@DU?$char_traits@D@std@@@std@@QEAA@PEAV?$basic_streambuf@DU?$char_traits@D@std@@@1@_N@Z":
    fn istream_begin[ctx](at: *mut u8, b: *mut Buffer, standard: u8, whole: u32) -> u64 {
        begin(at, 0x18, b, standard != 0, whole != 0);
        // How many characters the last unformatted read took.
        at.cast::<u64>().add(1).write(0);
        at as u64
    }
    "??1?$basic_istream@DU?$char_traits@D@std@@@std@@UEAA@XZ": fn istream_end[ctx](_at: u64) {}
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAF@Z":
    fn get_i16[ctx](at: *mut u8, to: u64) -> u64 { Stream { ctx, at }.read_whole::<i16>(to); at as u64 }
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAG@Z":
    fn get_u16[ctx](at: *mut u8, to: u64) -> u64 { Stream { ctx, at }.read_whole::<u16>(to); at as u64 }
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAJ@Z":
    fn get_long[ctx](at: *mut u8, to: u64) -> u64 { Stream { ctx, at }.read_whole::<i32>(to); at as u64 }
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAK@Z":
    fn get_ulong[ctx](at: *mut u8, to: u64) -> u64 { Stream { ctx, at }.read_whole::<u32>(to); at as u64 }
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAM@Z": fn get_f32[ctx](at: *mut u8, to: u64) -> u64 {
        if let Some(value) = (Stream { ctx, at }).read_float() {
            (to as *mut f32).write_unaligned(value as f32);
        }
        at as u64
    }
    "??5?$basic_istream@DU?$char_traits@D@std@@@std@@QEAAAEAV01@AEAN@Z": fn get_f64[ctx](at: *mut u8, to: u64) -> u64 {
        if let Some(value) = (Stream { ctx, at }).read_float() {
            (to as *mut f64).write_unaligned(value);
        }
        at as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(format: u32, precision: i64) -> Look {
        Look { format, precision }
    }

    #[test]
    fn numbers_look_as_on_windows() {
        let plain = look(DECIMAL, 6);
        assert_eq!(plain.whole(Some(-5), 0xfffb), "-5");
        assert_eq!(
            look(HEX | SHOW_BASE | CAPITALS, 6).whole(Some(-5), 0xfffb),
            "0XFFFB"
        );
        assert_eq!(look(HEX | SHOW_BASE, 6).whole(None, 0), "0");
        assert_eq!(look(OCTAL | SHOW_BASE, 6).whole(None, 8), "010");
        assert_eq!(plain.float(0.1), "0.1");
        assert_eq!(plain.float(1e10), "1e+10");
        assert_eq!(plain.float(1_234_567.0), "1.23457e+06");
        assert_eq!(look(FIXED, 2).float(-2.345), "-2.35");
        assert_eq!(look(SCIENTIFIC | CAPITALS, 1).float(1234.0), "1.2E+03");
    }

    #[test]
    fn filled_up_on_the_side_asked_for() {
        assert_eq!(padded("-7".into(), 5, b'0', INTERNAL), "-0007");
        assert_eq!(padded("0xa".into(), 6, b'0', INTERNAL), "0x000a");
        assert_eq!(padded("7".into(), 3, b' ', LEFT), "7  ");
        assert_eq!(padded("7".into(), 3, b' ', 0), "  7");
        assert_eq!(padded("1234".into(), 3, b' ', 0), "1234");
    }
}
