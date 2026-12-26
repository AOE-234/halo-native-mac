//! `qsort_s` and `bsearch`. The sorting is `hn-win32`'s `qsort` (step for step Microsoft's, so equal elements end up
//! as on Windows) with the context added; the two should become one in `hn-win32`.
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, ImageLoader, call_guest, host_fn, host_table, loud_stop,
};

/// Resolves the game's compare function once per `qsort_s` or `bsearch` call.
fn resolve_compare(target: u64) -> GuestFn {
    let Some(function) = hn_image::Loader.function_at(target) else {
        loud_stop(&format!("a compare function that is nowhere: {target:#x}"));
    };
    function
}

/// Parts of at most this many elements are sorted by picking the largest again and again.
const SHORT: u64 = 8;

struct Sort {
    ctx: *mut GuestCtx,
    width: u64,
    compare: GuestFn,
    /// `qsort_s` passes this first.
    context: u64,
}

impl Sort {
    fn compare(&self, a: u64, b: u64) -> i32 {
        // SAFETY: the game's own function for two of its own elements, on the calling thread.
        unsafe { call_guest(self.ctx, self.compare, &[self.context, a, b]) as i32 }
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
    fn qsort_s[ctx](base: u64, count: u64, width: u64, compare: u64, context: u64) {
        if count < 2 || width == 0 {
            return;
        }
        let sort = Sort {
            ctx,
            width,
            compare: resolve_compare(compare),
            context,
        };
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
    /// Matches Microsoft UCRT `bsearch` exact halving so duplicate keys select the same element as on Windows.
    fn bsearch[ctx](key: u64, base: u64, count: u64, width: u64, compare: u64) -> u64 {
        if count == 0 || width == 0 {
            return 0;
        }
        let compare = resolve_compare(compare);
        let mut lo = 0u64;
        let mut num = count;
        while num != 0 {
            let half = num / 2;
            if half != 0 {
                let offset = if num & 1 != 0 { half } else { half - 1 };
                let mid = lo + offset;
                let at = base + mid * width;
                // SAFETY: the game's compare function for its key and array element, on the calling thread.
                let result = unsafe { call_guest(ctx, compare, &[key, at]) as i32 };
                if result == 0 {
                    return at;
                } else if result < 0 {
                    num = offset;
                } else {
                    lo = mid + 1;
                    num = half;
                }
            } else {
                let at = base + lo * width;
                // SAFETY: as above.
                let result = unsafe { call_guest(ctx, compare, &[key, at]) as i32 };
                return if result == 0 { at } else { 0 };
            }
        }
        0
    }
}

pub static UTILITY: &[HostFunction] =
    host_table! { "api-ms-win-crt-utility-l1-1-0.dll": bsearch, qsort_s };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shims::test_game::Game;

    host_fn! { fn up(context: u64, a: *const u32, b: *const u32) -> i32 {
        // SAFETY: two elements of the test's array.
        unsafe { (a.read().cmp(&b.read()) as i32) * context as i32 }
    } }

    #[test]
    fn sorts_with_its_context() {
        let mut game = Game::new();
        let target = up as hn_abi::GuestFn;
        let place = hn_image::Loader.address_of(&HostFunction {
            dll: "test",
            name: "up",
            call: target,
            finished: true,
        });
        let mut numbers: Vec<u32> = (0..200u32).map(|n| (n * 7919) % 211).collect();
        let mut wanted = numbers.clone();
        wanted.sort_unstable_by(|a, b| b.cmp(a));
        let at = numbers.as_mut_ptr() as u64;
        game.call(qsort_s, &[at, 200, 4, place, u64::MAX]); // context -1: downwards
        assert_eq!(numbers, wanted);
    }

    host_fn! { fn cmp_u32(a: *const u32, b: *const u32) -> i32 {
        // SAFETY: two u32 values from the test's key and sorted array.
        unsafe { a.read().cmp(&b.read()) as i32 }
    } }

    #[test]
    fn bsearch_matches_ucrt_halving_on_duplicate_keys() {
        let mut game = Game::new();
        let place = hn_image::Loader.address_of(&HostFunction {
            dll: "test",
            name: "cmp_u32",
            call: cmp_u32 as hn_abi::GuestFn,
            finished: true,
        });
        let find = |game: &mut Game, items: &[u32], key: u32| -> Option<usize> {
            let base = items.as_ptr() as u64;
            let got = game.call(
                bsearch,
                &[&raw const key as u64, base, items.len() as u64, 4, place],
            );
            (got != 0).then(|| ((got - base) / 4) as usize)
        };

        // Even length: UCRT probes index `half - 1` first, not `half`.
        assert_eq!(find(&mut game, &[10, 10, 10, 10], 10), Some(1));
        assert_eq!(find(&mut game, &[1, 2, 2, 2, 2, 9], 2), Some(2));
        assert_eq!(find(&mut game, &[1, 2, 2, 9], 2), Some(1));
        assert_eq!(find(&mut game, &[1, 2, 3, 3], 3), Some(2));
        // Odd length: UCRT probes index `half` first.
        assert_eq!(find(&mut game, &[10, 10, 10, 10, 10], 10), Some(2));
        assert_eq!(find(&mut game, &[1, 5, 5, 5, 9], 5), Some(2));
        // Edge cases: 2 elements (including `num = 2`, key < arr[0]), 1 element, empty, missing.
        assert_eq!(find(&mut game, &[5, 10], 1), None);
        assert_eq!(find(&mut game, &[5, 10], 5), Some(0));
        assert_eq!(find(&mut game, &[5, 10], 7), None);
        assert_eq!(find(&mut game, &[5, 10], 10), Some(1));
        assert_eq!(find(&mut game, &[5, 10], 15), None);
        assert_eq!(find(&mut game, &[5], 5), Some(0));
        assert_eq!(find(&mut game, &[5], 6), None);
        assert_eq!(find(&mut game, &[], 5), None);
    }
}
