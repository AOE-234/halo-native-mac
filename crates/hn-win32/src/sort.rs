//! `qsort`, step for step as Microsoft's C runtime does it: equal elements end up in the same order as on Windows. Also
//! one small function of the same library.
use crate::glue;
use hn_abi::{GuestCtx, HostFunction, host_fn, host_table};

/// Parts of at most this many elements are sorted by picking the largest again and again.
const SHORT: u64 = 8;

struct Sort {
    ctx: *mut GuestCtx,
    width: u64,
    compare: u64,
}

impl Sort {
    fn compare(&self, a: u64, b: u64) -> i32 {
        // SAFETY: the game's own function for two of its own elements.
        unsafe { glue::call(self.ctx, self.compare, &[a, b]) as i32 }
    }
    fn swap(&self, a: u64, b: u64) {
        if a != b {
            // SAFETY: two different elements of the game's array.
            unsafe {
                std::ptr::swap_nonoverlapping(a as *mut u8, b as *mut u8, self.width as usize)
            };
        }
    }
    fn short(&self, low: u64, mut high: u64) {
        while high > low {
            let mut largest = low;
            let mut p = low + self.width;
            while p <= high {
                if self.compare(p, largest) > 0 {
                    largest = p;
                }
                p += self.width;
            }
            self.swap(largest, high);
            high -= self.width;
        }
    }
    /// Splits a longer part in two. Gives the end of the lower one and the start of the upper one.
    fn split(&self, low: u64, high: u64) -> (u64, u64) {
        let width = self.width;
        let count = (high - low) / width + 1;
        let mut middle = low + count / 2 * width;
        for (a, b) in [(low, middle), (low, high), (middle, high)] {
            if self.compare(a, b) > 0 {
                self.swap(a, b);
            }
        }
        let (mut up, mut down) = (low, high);
        loop {
            if middle > up {
                loop {
                    up += width;
                    if up >= middle || self.compare(up, middle) > 0 {
                        break;
                    }
                }
            }
            if middle <= up {
                loop {
                    up += width;
                    if up > high || self.compare(up, middle) > 0 {
                        break;
                    }
                }
            }
            loop {
                down -= width;
                if down <= middle || self.compare(down, middle) <= 0 {
                    break;
                }
            }
            if down < up {
                break;
            }
            self.swap(up, down);
            if middle == down {
                middle = up;
            }
        }
        down += width;
        if middle < down {
            loop {
                down -= width;
                if down <= middle || self.compare(down, middle) != 0 {
                    break;
                }
            }
        }
        if middle >= down {
            loop {
                down -= width;
                if down <= low || self.compare(down, middle) != 0 {
                    break;
                }
            }
        }
        (down, up)
    }
}

host_fn! {
    fn qsort[ctx](base: u64, count: u64, width: u64, compare: u64) {
        if count < 2 || width == 0 {
            return;
        }
        let sort = Sort { ctx, width, compare };
        let mut parts = vec![(base, base + width * (count - 1))];
        while let Some((low, high)) = parts.pop() {
            if (high - low) / width < SHORT {
                sort.short(low, high);
                continue;
            }
            let (down, up) = sort.split(low, high);
            // The smaller part goes first, so that the list stays short.
            let (lower, upper) = ((low, down), (up, high));
            let order = if down - low >= high.saturating_sub(up) { [lower, upper] } else { [upper, lower] };
            parts.extend(order.into_iter().filter(|(from, to)| from < to));
        }
    }
}
host_fn! {
    fn _memccpy(to: u64, from: u64, stop_at: i32, count: u64) -> u64 {
        for i in 0..count {
            // SAFETY: the game's own memory, read and written one byte after the other.
            let byte = unsafe {
                let byte = ((from + i) as *const u8).read();
                ((to + i) as *mut u8).write(byte);
                byte
            };
            if byte == stop_at as u8 {
                return to + i + 1;
            }
        }
        0
    }
}

pub static UTILITY: &[HostFunction] = host_table! { "api-ms-win-crt-utility-l1-1-0.dll": qsort };
pub static STRING: &[HostFunction] = host_table! { "api-ms-win-crt-string-l1-1-0.dll": _memccpy };
