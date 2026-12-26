//! The errors that Microsoft's C++ library throws for the game: `std::length_error` and its relatives.
//!
//! Game code recognises them by the tables of their type, and those hold offsets from one image. So they lie in a small
//! image place of our own, the last of 32, from where the addresses of host functions are in reach as well.
use crate::{
    frame::write,
    raise::{Flight, raise, return_address},
    tables::Object,
};
use hn_abi::{
    GuestCtx, HostFunction, ImageLoader, finish, host_fn, host_table, loud_stop, memory::image_base,
};
use hn_image::{HOST_PAGE, Loader};
use libc::{MAP_ANON, MAP_FAILED, MAP_PRIVATE, PROT_READ, PROT_WRITE};
use std::sync::OnceLock;

const BASE: u64 = image_base(31);
/// `std::exception`: the method table, the words, and whether the words are its own.
const SIZE: u32 = 24;

struct Error {
    /// Itself first, then its base classes, as Microsoft spells them.
    types: &'static [&'static str],
    words: &'static str,
}
const LENGTH: Error = Error {
    types: &[
        ".?AVlength_error@std@@",
        ".?AVlogic_error@std@@",
        ".?AVexception@std@@",
    ],
    words: "length error",
};
const RANGE: Error = Error {
    types: &[
        ".?AVout_of_range@std@@",
        ".?AVlogic_error@std@@",
        ".?AVexception@std@@",
    ],
    words: "out of range",
};
const FUNCTION: Error = Error {
    types: &[".?AVbad_function_call@std@@", ".?AVexception@std@@"],
    words: "bad function call",
};
const MEMORY: Error = Error {
    types: &[".?AVbad_alloc@std@@", ".?AVexception@std@@"],
    words: "bad allocation",
};

host_fn! {
    /// What the end of a catch calls. Our objects own nothing.
    fn std_exception_end(_this: u64) {}
}
host_fn! {
    /// The one in the method table. Our objects lie on the game's stack, so nobody may delete one.
    fn std_exception_destructor(this: u64, delete: u32) -> u64 {
        if delete & 1 != 0 {
            loud_stop("an error of the C++ library is deleted, but it was never on the heap");
        }
        this
    }
}
host_fn! {
    fn std_exception_what(this: u64) -> u64 {
        // SAFETY: one of our objects or a copy of one.
        unsafe { crate::frame::read(this + 8) }
    }
}
host_fn! {
    fn std_exception_copy(to: u64, from: u64) -> u64 {
        // SAFETY: as above. The words are a constant, so both may point at them.
        unsafe { write(to, crate::frame::read::<[u64; 3]>(from)) };
        to
    }
}
static METHODS: &[HostFunction] = host_table! {
    "MSVCP140.dll": std_exception_destructor, std_exception_what, std_exception_copy, std_exception_end
};

/// Writes one thing after the other into the page.
struct Page(u64);
impl Page {
    fn put(&mut self, words: &[u32]) -> u32 {
        let at = self.0;
        for &w in words {
            // SAFETY: the page is ours and has room for four errors (about 1 KB).
            unsafe { write(self.0, w) };
            self.0 += 4;
        }
        (at - BASE) as u32
    }
    fn text(&mut self, text: &str) -> u32 {
        let bytes: Vec<u8> = text.bytes().chain([0; 8]).collect();
        let (words, _) = bytes.as_chunks::<4>();
        self.0 = self.0.next_multiple_of(8);
        self.put(
            &words
                .iter()
                .map(|w| u32::from_le_bytes(*w))
                .collect::<Vec<_>>(),
        )
    }
    fn error(&mut self, error: &Error, methods: [u64; 4]) -> Made {
        let far = |address: u64| (address - BASE) as u32;
        let kinds: Vec<u32> = error
            .types
            .iter()
            .map(|name| {
                self.0 = self.0.next_multiple_of(8);
                let kind = self.put(&[0; 4]);
                let _name = self.text(name);
                self.put(&[0, kind, 0, u32::MAX, 0, SIZE, far(methods[2])])
            })
            .collect();
        let list = self.put(&[&[kinds.len() as u32], &kinds[..]].concat());
        let info = self.put(&[0, far(methods[3]), 0, list]);
        let words = BASE + u64::from(self.text(error.words));
        self.0 = self.0.next_multiple_of(8);
        let table = methods[..2]
            .iter()
            .flat_map(|m| [*m as u32, (*m >> 32) as u32]);
        let table = BASE + u64::from(self.put(&table.collect::<Vec<_>>()));
        Made {
            info: BASE + u64::from(info),
            table,
            words,
        }
    }
}

#[derive(Clone, Copy)]
struct Made {
    info: u64,
    table: u64,
    words: u64,
}

fn made() -> &'static [Made; 4] {
    static MADE: OnceLock<[Made; 4]> = OnceLock::new();
    MADE.get_or_init(|| {
        let size = HOST_PAGE as usize;
        // SAFETY: only takes memory that is free.
        let got = unsafe {
            libc::mmap(
                BASE as *mut _,
                size,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANON,
                -1,
                0,
            )
        };
        if got == MAP_FAILED || got as u64 != BASE {
            loud_stop("exceptions: the last image place is taken");
        }
        let methods = [0, 1, 2, 3].map(|k| Loader.address_of(&METHODS[k]));
        let mut page = Page(BASE + 16);
        let made = [LENGTH, RANGE, FUNCTION, MEMORY].map(|e| page.error(&e, methods));
        // SAFETY: the page just made. Nothing writes to it any more.
        if unsafe { libc::mprotect(got, size, PROT_READ) } != 0 {
            loud_stop("exceptions: macOS would not protect a page");
        }
        made
    })
}

/// Throws one of them from a host function. `words`: the game's constant text, or 0.
unsafe fn throw_error(ctx: *mut GuestCtx, which: usize, words: u64) {
    let made = made()[which];
    // SAFETY: called by game code; its stack is free below the return address.
    unsafe {
        let at = ((*ctx).rsp & !15) - 32;
        write(
            at,
            [made.table, if words == 0 { made.words } else { words }, 0],
        );
        let object = Object {
            at,
            info: made.info,
            base: BASE,
        };
        raise(ctx, Flight::cxx(object, return_address(ctx)), at);
    }
}

macro_rules! throws {
    ($($name:literal: $call:ident = $which:literal, $words:expr;)*) => {
        $(unsafe extern "C-unwind" fn $call(ctx: *mut GuestCtx) {
            // SAFETY: called by game code, which passes the words in rcx if there are any.
            unsafe {
                let words: fn(&GuestCtx) -> u64 = $words;
                throw_error(ctx, $which, words(&*ctx));
                finish(ctx, ())
            }
        })*
        pub static THROWS: &[HostFunction] = &[$(HostFunction { dll: "MSVCP140.dll", name: $name, call: $call, finished: true }),*];
    };
}
throws! {
    "?_Xlength_error@std@@YAXPEBD@Z": length_error = 0, |c| c.rcx;
    "?_Xout_of_range@std@@YAXPEBD@Z": out_of_range = 1, |c| c.rcx;
    "?_Xbad_function_call@std@@YAXXZ": bad_function_call = 2, |_| 0;
    "?_Xbad_alloc@std@@YAXXZ": bad_alloc = 3, |_| 0;
}
