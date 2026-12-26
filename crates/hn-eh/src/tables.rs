//! The tables Microsoft's compiler writes for `__CxxFrameHandler3`, `__C_specific_handler` and `throw`. All offsets count
//! from the start of an image. The loader has checked the file's checksum and convert/eh.py has read every table, so what
//! they name is there.
use crate::frame::{Function, read};
use hn_abi::loud_stop;
use std::ffi::{CStr, c_char};

/// `FuncInfo`: the states of one C++ function.
#[derive(Clone, Copy)]
pub struct States {
    base: u64,
    states: i32,
    unwinds: u64,
    tries: u32,
    blocks: u64,
    places: u32,
    map: u64,
    flags: u32,
}

/// One `try` block. It covers the states `low..=high`, and its catch code `high+1..=catch_high`.
#[derive(Clone, Copy)]
pub struct Try {
    pub low: i32,
    pub high: i32,
    handlers: u32,
    first: u64,
}

/// One `catch`.
#[derive(Clone, Copy)]
pub struct Handler {
    adjectives: u32,
    /// Address of the type's description, 0 for `catch (...)`.
    kind: u64,
    /// Where the caught object goes, counted from the frame. 0: nowhere.
    object: i32,
    pub code: u64,
}

const REFERENCE: u32 = 8;
/// `catch (...)` that takes C++ exceptions only.
const CXX_ONLY: u32 = 0x40;

impl States {
    pub fn of(function: &Function) -> Self {
        let base = function.base;
        // SAFETY: see the top of this file.
        let w: [u32; 10] = unsafe { read(base + u64::from(function.info)) };
        Self {
            base,
            states: w[1] as i32,
            unwinds: base + u64::from(w[2]),
            tries: w[3],
            blocks: base + u64::from(w[4]),
            places: w[5],
            map: base + u64::from(w[6]),
            flags: if w[0] & 0x1FFF_FFFF >= 0x1993_0522 {
                w[9]
            } else {
                0
            },
        }
    }
    /// Compiled for C++ exceptions only: Windows' own pass by without any clean-up.
    pub fn cxx_only(&self) -> bool {
        self.flags & 1 != 0
    }
    pub fn throws_nothing(&self) -> bool {
        self.flags & 4 != 0
    }
    /// The state at an address in the function or its catch code.
    pub fn at(&self, place: u64) -> i32 {
        let mut state = -1;
        for k in 0..u64::from(self.places) {
            // SAFETY: see the top of this file.
            let (from, now): (u32, i32) =
                unsafe { (read(self.map + 8 * k), read(self.map + 8 * k + 4)) };
            if place < self.base + u64::from(from) {
                break;
            }
            state = now;
        }
        state
    }
    /// The state one step further out, and the clean-up code on the way there, if any.
    pub fn out_of(&self, state: i32) -> (i32, Option<u64>) {
        if !(0..self.states).contains(&state) {
            loud_stop(&format!(
                "exceptions: state {state} of {} in the image at {:#x}",
                self.states, self.base
            ));
        }
        let at = self.unwinds + 8 * state as u64;
        // SAFETY: see the top of this file.
        let (to, code): (i32, u32) = unsafe { (read(at), read(at + 4)) };
        (to, (code != 0).then(|| self.base + u64::from(code)))
    }
    /// The `try` blocks, inner ones first, as the compiler lists them.
    pub fn tries(&self) -> impl Iterator<Item = Try> + use<> {
        let (base, blocks) = (self.base, self.blocks);
        (0..u64::from(self.tries)).map(move |k| {
            // SAFETY: see the top of this file.
            let w: [u32; 5] = unsafe { read(blocks + 20 * k) };
            Try {
                low: w[0] as i32,
                high: w[1] as i32,
                handlers: w[3],
                first: base + u64::from(w[4]),
            }
        })
    }
    pub fn handlers(&self, block: Try) -> impl Iterator<Item = Handler> + use<> {
        let base = self.base;
        let place = move |rva: u32| if rva == 0 { 0 } else { base + u64::from(rva) };
        (0..u64::from(block.handlers)).map(move |k| {
            // SAFETY: see the top of this file.
            let w: [u32; 5] = unsafe { read(block.first + 20 * k) };
            Handler {
                adjectives: w[0],
                kind: place(w[1]),
                object: w[2] as i32,
                code: place(w[3]),
            }
        })
    }
    /// The `try` block that a function is the catch code of.
    pub fn caught_by(&self, function: &Function) -> Option<Try> {
        let code = function.base + u64::from(function.start);
        self.tries()
            .find(|&t| self.handlers(t).any(|h| h.code == code))
    }
}

/// One line of the table of `__C_specific_handler`.
#[derive(Clone, Copy)]
pub struct Scope {
    pub begin: u64,
    pub end: u64,
    /// The filter or the `__finally` code; `None` for `__except (1)`.
    pub code: Option<u64>,
    /// Where `__except` goes on; `None` for `__finally`.
    pub onward: Option<u64>,
}

pub fn scopes(function: &Function) -> impl Iterator<Item = Scope> + use<> {
    let base = function.base;
    let table = base + u64::from(function.info);
    // SAFETY: see the top of this file.
    let count: u32 = unsafe { read(table) };
    (0..u64::from(count)).map(move |k| {
        // SAFETY: see the top of this file.
        let w: [u32; 4] = unsafe { read(table + 4 + 16 * k) };
        Scope {
            begin: base + u64::from(w[0]),
            end: base + u64::from(w[1]),
            code: (w[2] > 1).then(|| base + u64::from(w[2])),
            onward: (w[3] != 0).then(|| base + u64::from(w[3])),
        }
    })
}

/// A thrown C++ object with the `ThrowInfo` that describes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Object {
    pub at: u64,
    pub info: u64,
    pub base: u64,
}

/// One type an object can be caught as.
struct Kind {
    properties: u32,
    name: u64,
    /// `PMD`: where that part of the object lies.
    part: [i32; 3],
    size: u32,
    copy: Option<u64>,
}

impl Object {
    /// The object's destructor.
    pub fn destructor(&self) -> Option<u64> {
        // SAFETY: the game's own ThrowInfo.
        let code: u32 = unsafe { read(self.info + 4) };
        (code != 0).then(|| self.base + u64::from(code))
    }
    fn kinds(&self) -> impl Iterator<Item = Kind> + use<> {
        let base = self.base;
        // SAFETY: the game's own ThrowInfo and what it names.
        let (list, count): (u64, u32) = unsafe {
            let list = base + u64::from(read::<u32>(self.info + 12));
            (list, read(list))
        };
        (0..u64::from(count)).map(move |k| {
            // SAFETY: as above.
            let w: [u32; 7] = unsafe { read(base + u64::from(read::<u32>(list + 4 + 4 * k))) };
            Kind {
                properties: w[0],
                name: base + u64::from(w[1]) + 16,
                part: [w[2] as i32, w[3] as i32, w[4] as i32],
                size: w[5],
                copy: (w[6] != 0).then(|| base + u64::from(w[6])),
            }
        })
    }
    /// The type, in Microsoft's spelling.
    pub fn type_name(&self) -> String {
        self.kinds()
            .next()
            .map_or_else(String::new, |k| text(k.name).to_string_lossy().into_owned())
    }
}

fn text(at: u64) -> &'static CStr {
    // SAFETY: the name in a type's description.
    unsafe { CStr::from_ptr(at as *const c_char) }
}

/// What has to be written into the frame of the function that catches.
pub enum Delivery {
    Nothing,
    /// A pointer or a reference.
    Pointer {
        to: u64,
        value: u64,
    },
    Bytes {
        to: u64,
        from: u64,
        size: u32,
    },
    /// Through a copy constructor. The last word says that the type has virtual bases.
    Copy {
        to: u64,
        from: u64,
        constructor: u64,
        whole: bool,
    },
}

impl Handler {
    /// Takes an exception that is not from C++.
    pub fn takes_anything(&self) -> bool {
        self.is_ellipsis() && self.adjectives & CXX_ONLY == 0
    }
    fn is_ellipsis(&self) -> bool {
        // SAFETY: the type's description.
        self.kind == 0 || unsafe { read::<u8>(self.kind + 16) } == 0
    }
    /// How to hand over the object, if this `catch` takes it. `frame` is the frame of the function with the `try`.
    pub fn takes(&self, object: &Object, frame: u64) -> Option<Delivery> {
        if self.is_ellipsis() {
            return Some(Delivery::Nothing);
        }
        // SAFETY: the game's own ThrowInfo. const 1, volatile 2, unaligned 4: the same bits on both sides.
        let thrown: u32 = unsafe { read(object.info) };
        let kind = object.kinds().find(|k| {
            text(k.name) == text(self.kind + 16)
                && (k.properties & 2 == 0 || self.adjectives & REFERENCE != 0)
                && thrown & 7 & !self.adjectives == 0
        })?;
        Some(if self.object == 0 {
            Delivery::Nothing
        } else {
            self.deliver(&kind, object, frame.wrapping_add_signed(self.object.into()))
        })
    }
    fn deliver(&self, kind: &Kind, object: &Object, to: u64) -> Delivery {
        let part = |at: u64| {
            let [member, base_table, entry] = kind.part;
            let mut out = at.wrapping_add_signed(member.into());
            if base_table >= 0 {
                // SAFETY: an object with a virtual base holds the address of the table that says where that base is.
                unsafe {
                    let table: u64 = read(at + base_table as u64);
                    let distance: i32 = read(table.wrapping_add_signed(entry.into()));
                    out = out.wrapping_add_signed(i64::from(base_table) + i64::from(distance));
                }
            }
            out
        };
        if self.adjectives & REFERENCE != 0 {
            return Delivery::Pointer {
                to,
                value: part(object.at),
            };
        }
        if kind.properties & 1 != 0 {
            if kind.size == 8 {
                // SAFETY: a thrown pointer or 8-byte number.
                let value: u64 = unsafe { read(object.at) };
                return Delivery::Pointer {
                    to,
                    value: if value == 0 { 0 } else { part(value) },
                };
            }
            return Delivery::Bytes {
                to,
                from: object.at,
                size: kind.size,
            };
        }
        let from = part(object.at);
        match kind.copy {
            None => Delivery::Bytes {
                to,
                from,
                size: kind.size,
            },
            Some(constructor) => Delivery::Copy {
                to,
                from,
                constructor,
                whole: kind.properties & 4 != 0,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small image: a function with the states 0 to 4, `try` around 1 and 2, its catch code at 3, and one clean-up.
    fn image() -> Vec<u32> {
        let mut m = vec![0u32; 256];
        let mut put = |at: usize, words: &[u32]| m[at / 4..][..words.len()].copy_from_slice(words);
        put(0x40, &[0x1993_0522, 5, 0x80, 1, 0xB0, 4, 0xE0, 0, 0, 5]);
        let out = u32::MAX; // -1
        put(0x80, &[out, 0, 0, 0, 1, 0x700, 0, 0, 0, 0]);
        put(0xB0, &[1, 2, 3, 2, 0xC4]);
        put(0xC4, &[REFERENCE | 1, 0x100, 0x20, 0x500, 0x38]);
        put(0xD8, &[CXX_ONLY, 0]); // the rest of it is what follows: never read, there is no state map entry before 0xE0
        put(0xE0, &[0x400, out, 0x410, 0, 0x420, 2, 0x500, 3]);
        put(
            0x100,
            &[
                0,
                0,
                0,
                0,
                u32::from_le_bytes(*b".PEA"),
                u32::from_le_bytes(*b"X\0\0\0"),
            ],
        );
        m
    }
    fn function(image: &[u32], start: u32) -> Function {
        let mut out = Function {
            base: image.as_ptr() as u64,
            start,
            info: 0x40,
            kind: 1,
            funclet: 0,
        };
        out.funclet = u8::from(start == 0x500);
        out
    }

    #[test]
    fn states_and_clean_up() {
        let m = image();
        let f = function(&m, 0x400);
        let s = States::of(&f);
        assert!(s.cxx_only() && s.throws_nothing());
        let at = |rva: u64| s.at(f.base + rva);
        assert_eq!(
            [0x3FF, 0x400, 0x40F, 0x410, 0x41F, 0x420, 0x500].map(at),
            [-1, -1, -1, 0, 0, 2, 3]
        );
        assert_eq!(s.out_of(2), (1, Some(f.base + 0x700)));
        assert_eq!(s.out_of(0), (-1, None));
        assert!(s.caught_by(&f).is_none());
        let own = s.caught_by(&function(&m, 0x500)).map(|t| (t.low, t.high));
        assert_eq!(own, Some((1, 2)));
    }

    /// `throw` of a pointer to X, const or not, against `catch (X *const &)` and stricter ones.
    #[test]
    fn what_a_catch_takes() {
        let m = image();
        let s = States::of(&function(&m, 0x400));
        let block = s.tries().next().unwrap();
        let mut handler = s.handlers(block).next().unwrap();
        // ThrowInfo at 0x140, its list at 0x150, the type at 0x160: simple, 8 bytes.
        let mut thrown = image();
        thrown[0x50..0x54].copy_from_slice(&[0, 0x600, 0, 0x150]);
        thrown[0x54..0x56].copy_from_slice(&[1, 0x160]);
        thrown[0x58..0x5F].copy_from_slice(&[1, 0x100, 0, u32::MAX, 0, 8, 0]);
        let object = |m: &[u32]| {
            let base = m.as_ptr() as u64;
            Object {
                at: base + 0x200,
                info: base + 0x140,
                base,
            }
        };
        let o = object(&thrown);
        assert_eq!(
            (o.type_name().as_str(), o.destructor()),
            (".PEAX", Some(o.base + 0x600))
        );
        assert!(
            matches!(handler.takes(&o, 0x9000), Some(Delivery::Pointer { to: 0x9020, value }) if value == o.at)
        );
        thrown[0x50] = 1; // a pointer to const X: this catch says const, the next does not
        assert!(handler.takes(&object(&thrown), 0x9000).is_some());
        handler.adjectives = REFERENCE;
        assert!(handler.takes(&object(&thrown), 0x9000).is_none());
        thrown[0x50] = 0;
        thrown[0x58] = 1 | 2; // only by reference
        assert!(handler.takes(&object(&thrown), 0x9000).is_some());
        handler.adjectives = 0;
        assert!(handler.takes(&object(&thrown), 0x9000).is_none());
        assert!(!handler.takes_anything());
        (handler.kind, handler.adjectives) = (0, 0);
        assert!(handler.takes_anything());
        handler.adjectives = CXX_ONLY;
        assert!(!handler.takes_anything() && handler.takes(&object(&thrown), 0).is_some());
    }

    #[test]
    fn lines_of_a_try_table() {
        let m: Vec<u32> = [
            &[0u32; 16][..],
            &[2, 0x10, 0x20, 0x700, 0, 0x10, 0x30, 1, 0x40],
        ]
        .concat();
        let f = Function {
            base: m.as_ptr() as u64,
            start: 0,
            info: 0x40,
            kind: 2,
            funclet: 0,
        };
        let got: Vec<_> = scopes(&f)
            .map(|s| {
                (
                    s.end - f.base,
                    s.code.map(|c| c - f.base),
                    s.onward.map(|c| c - f.base),
                )
            })
            .collect();
        assert_eq!(got, [(0x20, Some(0x700), None), (0x30, None, Some(0x40))]);
    }
}
