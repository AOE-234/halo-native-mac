//! `dynamic_cast` (`__RTDynamicCast`), from the class descriptions Microsoft's compiler leaves in each image. Their
//! offsets count from the start of the image.
use hn_abi::{HostFunction, host_fn, host_table, loud_stop};

/// Lies in front of every table of methods.
#[repr(C)]
#[derive(Clone, Copy)]
struct Locator {
    signature: u32,
    /// Where in the whole object the table's address is.
    offset: u32,
    /// Where to find how far a constructor has moved it, if not 0.
    moved: u32,
    class: i32,
    hierarchy: i32,
    me: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Hierarchy {
    signature: u32,
    kind: u32,
    count: u32,
    bases: i32,
}

/// A class or one of its bases. The list goes depth first, and each entry says how many of its own bases follow it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Base {
    class: i32,
    contained: u32,
    /// Where it lies: a fixed distance, or by a table for a virtual base (`table` >= 0).
    at: i32,
    table: i32,
    in_table: i32,
    flags: u32,
    hierarchy: i32,
}
/// Not reachable from outside the whole object: private, protected or in it twice.
const HIDDEN: u32 = 1 | 2 | 8;
/// A private or protected base of the class whose list this is.
const PRIVATE: u32 = 4;
/// [`Base::hierarchy`] is there.
const HAS_HIERARCHY: u32 = 0x40;

struct Object {
    image: u64,
    whole: u64,
    bases: Vec<Base>,
}

impl Object {
    /// # Safety
    /// `at` is where a live object of the game has the address of a table of methods.
    unsafe fn new(at: u64) -> Self {
        // SAFETY: the caller's promise: compiler-made tables.
        unsafe {
            let locator = *((*(at as *const u64) - 8) as *const *const Locator);
            let l = *locator;
            if l.signature != 1 {
                loud_stop("dynamic_cast: the object's class has no description we know");
            }
            let image = (locator as u64).wrapping_sub(u64::from(l.me as u32));
            let mut whole = at - u64::from(l.offset);
            if l.moved != 0 {
                let moved = ((at - u64::from(l.moved)) as *const i32).read_unaligned();
                whole = whole.wrapping_add_signed(-i64::from(moved));
            }
            Self {
                image,
                whole,
                bases: Self::list(image, l.hierarchy),
            }
        }
    }
    unsafe fn list(image: u64, hierarchy: i32) -> Vec<Base> {
        // SAFETY: as in `new`.
        unsafe {
            let h = *((image + u64::from(hierarchy as u32)) as *const Hierarchy);
            let places = (image + u64::from(h.bases as u32)) as *const i32;
            (0..h.count as usize)
                .map(|n| *((image + u64::from(places.add(n).read() as u32)) as *const Base))
                .collect()
        }
    }
    unsafe fn is(&self, base: &Base, class: u64) -> bool {
        // SAFETY: as in `new`. A class description is two addresses and then the name. Two images may each have one.
        unsafe {
            let mine = self.image + u64::from(base.class as u32);
            let name = |at: u64| std::ffi::CStr::from_ptr((at + 16) as *const _);
            mine == class || name(mine) == name(class)
        }
    }
    unsafe fn place(&self, base: &Base) -> u64 {
        let mut at = self.whole.wrapping_add_signed(base.at.into());
        if base.table >= 0 {
            // SAFETY: as in `new`; the object has a table of its virtual bases there.
            unsafe {
                let holder = self.whole.wrapping_add_signed(i64::from(base.table));
                let table = *(holder as *const u64);
                let far = ((table.wrapping_add_signed(i64::from(base.in_table))) as *const i32)
                    .read_unaligned();
                at = at
                    .wrapping_add(base.table as u64)
                    .wrapping_add_signed(far.into());
            }
        }
        at
    }
    /// Where the part of class `to` is, seen from the part of class `from` at `at`.
    unsafe fn cast(&self, at: u64, from: u64, to: u64) -> Option<u64> {
        // SAFETY: as in `new`.
        unsafe {
            // Down: a `to` that has this very part as a public base.
            for (n, target) in self.bases.iter().enumerate() {
                if !self.is(target, to) {
                    continue;
                }
                let own = if target.flags & HAS_HIERARCHY != 0 {
                    Self::list(self.image, target.hierarchy)
                } else {
                    vec![]
                };
                for inside in 1..=target.contained as usize {
                    let part = &self.bases[n + inside];
                    let hidden = own
                        .get(inside)
                        .map_or(part.flags & PRIVATE, |b| b.flags & (HIDDEN & !2 | PRIVATE));
                    if self.is(part, from) && self.place(part) == at && hidden == 0 {
                        return Some(self.place(target));
                    }
                }
            }
            // Across: both are public parts of the whole object, and there is one `to`.
            let seen = self
                .bases
                .iter()
                .any(|b| b.flags & HIDDEN & !2 == 0 && self.is(b, from) && self.place(b) == at);
            let target = self
                .bases
                .iter()
                .find(|b| b.flags & HIDDEN == 0 && self.is(b, to))?;
            seen.then(|| self.place(target))
        }
    }
}

host_fn! {
    fn __RTDynamicCast(at: u64, table_at: i32, from: u64, to: u64, by_reference: i32) -> u64 {
        if at == 0 {
            return 0;
        }
        // SAFETY: the compiler calls this for live objects of classes with methods.
        let found = unsafe {
            // `table_at` is where the class keeps the address of its methods.
            Object::new(at).cast(at.wrapping_add_signed(-i64::from(table_at)), from, to)
        };
        match found {
            Some(at) => at,
            None if by_reference != 0 => {
                loud_stop("unfinished function VCRUNTIME140.dll!__RTDynamicCast: std::bad_cast")
            }
            None => 0,
        }
    }
}

pub static CAST: &[HostFunction] = host_table! { "VCRUNTIME140.dll": __RTDynamicCast };

#[cfg(test)]
mod tests {
    use super::*;

    /// `struct A {virtual}; struct B {virtual}; struct D : A, B {}; struct X {virtual}`, as the compiler describes D.
    struct Image {
        bytes: Box<[u64; 128]>,
    }
    const NAMES: [(u64, &[u8; 8]); 4] = [
        (0x40, b".?AUA@@\0"),
        (0x60, b".?AUB@@\0"),
        (0x80, b".?AUD@@\0"),
        (0xa0, b".?AUX@@\0"),
    ];

    impl Image {
        fn new() -> Self {
            let mut image = Self {
                bytes: Box::new([0; 128]),
            };
            for (at, name) in NAMES {
                image.bytes[(at as usize + 16) / 8] = u64::from_le_bytes(*name);
            }
            for (n, at) in [(0, 0), (1, 8)] {
                image.write(
                    0x100 + 0x20 * n,
                    &[1, at, 0, 0x80, 0x180, 0x100 + 0x20 * n as i32],
                );
                // The table of methods: its description in front.
                image.bytes[(0x140 + 0x10 * n) / 8] = image.at(0x100 + 0x20 * n as u64);
            }
            image.write(0x180, &[0, 1, 3, 0x190]);
            image.write(0x190, &[0x200, 0x220, 0x240]);
            image.write(0x1a0, &[0, 0, 1, 0x1b0]);
            image.write(0x200, &[0x80, 2, 0, -1, 0, 0x40, 0x180]);
            image.write(0x220, &[0x40, 0, 0, -1, 0, 0x40, 0x1a0]);
            image.write(0x240, &[0x60, 0, 8, -1, 0, 0x40, 0x1a0]);
            image
        }
        fn at(&self, offset: u64) -> u64 {
            self.bytes.as_ptr() as u64 + offset
        }
        fn write(&mut self, at: usize, words: &[i32]) {
            for (n, word) in words.iter().enumerate() {
                let bytes = &mut self.bytes[(at + 4 * n) / 8];
                let shift = 32 * ((at / 4 + n) % 2);
                *bytes = *bytes & !(0xffff_ffff << shift) | u64::from(*word as u32) << shift;
            }
        }
    }

    #[test]
    fn down_across_and_not_at_all() {
        let image = Image::new();
        let d = [image.at(0x148), image.at(0x158)];
        let (whole, b) = (&raw const d[0] as u64, &raw const d[1] as u64);
        let [ta, tb, td, tx] = NAMES.map(|(at, _)| image.at(at));
        // SAFETY: the object and the image above.
        unsafe {
            assert_eq!(Object::new(b).cast(b, tb, td), Some(whole));
            assert_eq!(Object::new(whole).cast(whole, ta, td), Some(whole));
            assert_eq!(Object::new(whole).cast(whole, ta, tb), Some(b));
            assert_eq!(Object::new(b).cast(b, tb, ta), Some(whole));
            assert_eq!(Object::new(b).cast(b, tb, tx), None);
        }
    }
}

#[test]
fn virtual_base_can_use_a_negative_table_displacement() {
    let offsets = [16i32, 0];
    let pointer = offsets[1..].as_ptr() as u64;
    let whole = &raw const pointer as u64;
    let object = Object {
        whole,
        image: 0,
        bases: Vec::new(),
    };
    let base = Base {
        class: 0,
        contained: 0,
        at: 0,
        table: 0,
        in_table: -4,
        flags: 0,
        hierarchy: 0,
    };
    assert_eq!(unsafe { object.place(&base) }, whole + 16);
}
