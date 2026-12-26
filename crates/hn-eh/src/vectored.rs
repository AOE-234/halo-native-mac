//! Handlers that are asked before all others: `AddVectoredExceptionHandler`.
use hn_abi::host_fn;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Handle and function, in the order they are asked.
static HANDLERS: Mutex<(u64, Vec<(u64, u64)>)> = Mutex::new((0, Vec::new()));

fn handlers() -> MutexGuard<'static, (u64, Vec<(u64, u64)>)> {
    HANDLERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// True as soon as one says that the program goes on where it was.
pub fn ask(mut goes_on: impl FnMut(u64) -> bool) -> bool {
    let now = handlers().1.clone(); // a handler may take itself off the list
    now.into_iter().any(|(_, handler)| goes_on(handler))
}

host_fn! {
    pub fn AddVectoredExceptionHandler(first: u32, handler: u64) -> u64 {
        let (last, list) = &mut *handlers();
        *last += 16;
        let place = if first == 0 { list.len() } else { 0 };
        list.insert(place, (*last, handler));
        *last
    }
}
host_fn! {
    pub fn RemoveVectoredExceptionHandler(handle: u64) -> u32 {
        let list = &mut handlers().1;
        let before = list.len();
        list.retain(|(h, _)| *h != handle);
        (list.len() < before).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::GuestCtx;

    fn call(function: hn_abi::GuestFn, a: u64, b: u64) -> u64 {
        let stack = [0u64; 8];
        let mut c = GuestCtx::new();
        (c.rcx, c.rdx, c.rsp) = (a, b, stack.as_ptr() as u64);
        // SAFETY: registers with a stack.
        unsafe { function(&raw mut c) };
        c.rax
    }

    #[test]
    fn handlers_are_asked_in_order_until_one_says_go_on() {
        let order = |until: u64| {
            let mut seen = Vec::new();
            let goes_on = ask(|h| {
                seen.push(h);
                h == until
            });
            (goes_on, seen)
        };
        let one = call(AddVectoredExceptionHandler, 0, 0x100);
        call(AddVectoredExceptionHandler, 0, 0x200);
        call(AddVectoredExceptionHandler, 1, 0x300);
        assert_eq!(order(0), (false, vec![0x300, 0x100, 0x200]));
        assert_eq!(order(0x100), (true, vec![0x300, 0x100]));
        assert_eq!(
            [0, 0].map(|_| call(RemoveVectoredExceptionHandler, one, 0)),
            [1, 0]
        );
        assert_eq!(order(0), (false, vec![0x300, 0x200]));
    }
}
