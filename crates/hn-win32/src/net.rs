//! Windows' sockets on a machine whose network is off. **Nothing here reaches macOS' network functions.**
use hn_abi::{HostFunction, host_fn, host_table};
use std::{
    cell::Cell,
    ffi::{CStr, c_char},
};

const NOT_A_SOCKET: i32 = 10038;
const NETWORK_DOWN: i32 = 10050;
const FAULT: i32 = 10014;
const HOST_NOT_FOUND: i32 = 11001;
const FAILED: i32 = -1;

thread_local! {
    static ERROR: Cell<i32> = const { Cell::new(0) };
}
fn fail(error: i32) -> i32 {
    ERROR.set(error);
    FAILED
}

host_fn! {
    fn WSAStartup(version: u16, data: *mut u8) -> i32 {
        if data.is_null() {
            return FAULT;
        }
        // SAFETY: the game's WSADATA, 408 bytes: the version we use and the highest there is, then empty texts.
        unsafe {
            data.write_bytes(0, 408);
            data.cast::<[u16; 2]>().write([version.min(0x0202), 0x0202]);
        }
        0
    }
}
host_fn! { fn WSACleanup() -> i32 { 0 } }
host_fn! { fn WSAGetLastError() -> i32 { ERROR.get() } }
host_fn! {
    fn socket(_family: i32, _kind: i32, _protocol: i32) -> u64 {
        fail(NETWORK_DOWN);
        u64::MAX
    }
}

/// Everything that needs a socket. There is none.
macro_rules! no_socket {
    ($($name:ident)*) => { $(host_fn! { fn $name() -> i32 { fail(NOT_A_SOCKET) } })* };
}
no_socket! { bind closesocket connect getsockopt ioctlsocket listen recv recvfrom send sendto setsockopt shutdown WSAIoctl }

host_fn! {
    fn accept() -> u64 {
        fail(NOT_A_SOCKET);
        u64::MAX
    }
}
host_fn! {
    /// Fails for a set with a socket in it, since that cannot be one, and for no set at all.
    fn select(_count: i32, read: *const u32, write: *const u32, except: *const u32) -> i32 {
        const INVALID: i32 = 10022;
        // SAFETY: null, or the game's fd_set, which starts with the number of sockets in it.
        let any = [read, write, except].iter().any(|set| !set.is_null() && unsafe { set.read() } != 0);
        fail(if any { NOT_A_SOCKET } else { INVALID })
    }
}
host_fn! {
    fn __WSAFDIsSet(socket: u64, set: *const u32) -> i32 {
        if set.is_null(){return 0;}
        // SAFETY: the game's fd_set: a count, then that many 64-bit sockets.
        unsafe {
            let sockets = set.add(2).cast::<u64>();
            (0..set.read().min(64) as usize).any(|i| sockets.add(i).read() == socket).into()
        }
    }
}
host_fn! { fn getaddrinfo() -> i32 { fail(HOST_NOT_FOUND); HOST_NOT_FOUND } }
host_fn! { fn freeaddrinfo() {} }
host_fn! { fn gethostbyname() -> u64 { fail(HOST_NOT_FOUND); 0 } }
host_fn! {
    fn gethostname(buffer: *mut u8, room: i32) -> i32 {
        const NAME: &[u8] = b"HALO-NATIVE\0";
        if buffer.is_null() || room < NAME.len() as i32 {
            return fail(FAULT);
        }
        // SAFETY: the game's buffer, with room.
        unsafe { std::ptr::copy_nonoverlapping(NAME.as_ptr(), buffer, NAME.len()) };
        0
    }
}
host_fn! { fn htonl(value: u32) -> u32 { value.to_be() } }
host_fn! { fn htons(value: u16) -> u16 { value.to_be() } }
host_fn! { fn ntohl(value: u32) -> u32 { value.to_be() } }
host_fn! { fn ntohs(value: u16) -> u16 { value.to_be() } }

/// One to four parts, each decimal, 0octal or 0xhex. The last one fills all bytes that are left.
fn address(text: &str) -> Option<u32> {
    let parts: Option<Vec<u32>> = text
        .split('.')
        .map(
            |part| match part.strip_prefix("0x").or(part.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None if part.len() > 1 && part.starts_with('0') => {
                    u32::from_str_radix(part, 8).ok()
                }
                None => part.parse().ok(),
            },
        )
        .collect();
    let parts = parts?;
    let (&last, first) = parts.split_last()?;
    let room = 32 - 8 * first.len() as u32;
    if first.len() > 3 || first.iter().any(|&p| p > 255) || u64::from(last) >> room != 0 {
        return None;
    }
    let high = first.iter().fold(0, |all: u32, &p| all << 8 | p);
    Some(u64::from(high).wrapping_shl(room) as u32 | last)
}
host_fn! {
    fn inet_addr(text: *const c_char) -> u32 {
        if text.is_null() {
            return u32::MAX;
        }
        // SAFETY: the game's string.
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
        address(&text).map_or(u32::MAX, u32::to_be)
    }
}

pub static WS2_32: &[HostFunction] = host_table! {
    "WS2_32.dll": WSAStartup, WSACleanup, WSAGetLastError, WSAIoctl, __WSAFDIsSet, accept, bind, closesocket, connect,
        freeaddrinfo, getaddrinfo, gethostbyname, gethostname, getsockopt, htonl, htons, inet_addr, ioctlsocket, listen,
        ntohl, ntohs, recv, recvfrom, select, send, sendto, setsockopt, shutdown, socket
};

/// `ws2_32.dll` is mostly imported by number. The numbers have been fixed since Winsock 1.1.
const NUMBERS: &[(u16, &str)] = &[
    (1, "accept"),
    (2, "bind"),
    (3, "closesocket"),
    (4, "connect"),
    (7, "getsockopt"),
    (8, "htonl"),
    (9, "htons"),
    (10, "ioctlsocket"),
    (11, "inet_addr"),
    (13, "listen"),
    (14, "ntohl"),
    (15, "ntohs"),
    (16, "recv"),
    (17, "recvfrom"),
    (18, "select"),
    (19, "send"),
    (20, "sendto"),
    (21, "setsockopt"),
    (22, "shutdown"),
    (23, "socket"),
    (52, "gethostbyname"),
    (57, "gethostname"),
    (111, "WSAGetLastError"),
    (115, "WSAStartup"),
    (116, "WSACleanup"),
    (151, "__WSAFDIsSet"),
];
pub fn by_number(number: &str) -> Option<&'static str> {
    let number: u16 = number.strip_prefix('#')?.parse().ok()?;
    NUMBERS
        .iter()
        .find(|(n, _)| *n == number)
        .map(|(_, name)| *name)
}

/// UDP sockets of a PC that has Winsock but no network, for a game that wants them before it plays on its own (Halo CE).
/// Opening and naming one works, nothing ever arrives, and nothing can be sent. They are entries of a list in this
/// process: **macOS never hears of them**. Not in the table above; a title's host asks for them with [`idle_socket`].
mod idle {
    use super::{ERROR, NETWORK_DOWN, NOT_A_SOCKET, fail};
    use hn_abi::{HostFunction, host_fn, host_table};
    use std::{collections::BTreeMap, sync::Mutex};

    const NOTHING_YET: i32 = 10035;
    const UNREACHABLE: i32 = 10051;
    const NO_ROOM: i32 = 10014;
    const DATAGRAMS: i32 = 2;
    const INET: i32 = 2;
    const INET6: i32 = 23;

    struct Socket {
        family: i32,
        port: u16,
    }
    /// Windows gives small multiples of 4. These are high, so that a mix-up with another handle is seen.
    static OPEN: Mutex<BTreeMap<u64, Socket>> = Mutex::new(BTreeMap::new());
    static NEXT: Mutex<u64> = Mutex::new(0x7000_0000);

    fn with(socket: u64, f: impl FnOnce(&mut Socket) -> i32) -> i32 {
        let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
        match open.get_mut(&socket) {
            Some(s) => f(s),
            None => fail(NOT_A_SOCKET),
        }
    }
    fn next() -> u64 {
        let mut next = NEXT.lock().unwrap_or_else(|p| p.into_inner());
        *next += 4;
        *next
    }

    fn open(family: i32, kind: i32) -> u64 {
        if !matches!(family, INET | INET6) || kind != DATAGRAMS {
            fail(NETWORK_DOWN);
            return u64::MAX;
        }
        let number = next();
        let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
        open.insert(number, Socket { family, port: 0 });
        number
    }
    host_fn! { fn socket(family: i32, kind: i32, _protocol: i32) -> u64 { open(family, kind) } }
    host_fn! {
        fn WSASocketA(family: i32, kind: i32, _protocol: i32, _info: u64, _group: u32, _flags: u32) -> u64 {
            open(family, kind)
        }
    }
    host_fn! {
        fn closesocket(socket: u64) -> i32 {
            let gone = OPEN.lock().unwrap_or_else(|p| p.into_inner()).remove(&socket);
            if gone.is_some() { 0 } else { fail(NOT_A_SOCKET) }
        }
    }
    host_fn! {
        /// Without a port the game gets one of its own. Two sockets on one port are fine: nothing arrives at either.
        fn bind(socket: u64, address: *const u8, len: i32) -> i32 {
            with(socket, |s| {
                if address.is_null() || len < 16 {
                    return fail(NO_ROOM);
                }
                // SAFETY: the game's sockaddr of at least 16 bytes. The port is the second number, highest byte first.
                let port = u16::from_be_bytes(unsafe { address.add(2).cast::<[u8; 2]>().read() });
                s.port = if port == 0 { 49152 + (socket / 4 % 16384) as u16 } else { port };
                0
            })
        }
    }
    host_fn! {
        fn getsockname(socket: u64, address: *mut u8, len: *mut i32) -> i32 {
            with(socket, |s| {
                let size = if s.family == INET6 { 28 } else { 16 };
                // SAFETY: null, or the game's number and as many bytes as it says.
                unsafe {
                    if address.is_null() || len.is_null() || len.read_unaligned() < size {
                        return fail(NO_ROOM);
                    }
                    address.write_bytes(0, size as usize);
                    address.cast::<u16>().write_unaligned(s.family as u16);
                    address.add(2).cast::<[u8; 2]>().write(s.port.to_be_bytes());
                    len.write_unaligned(size);
                }
                0
            })
        }
    }
    host_fn! { fn setsockopt(socket: u64) -> i32 { with(socket, |_| 0) } }
    host_fn! {
        /// `FIONBIO`, or `FIONREAD`: nothing is there to read.
        fn ioctlsocket(socket: u64, command: u32, value: *mut u32) -> i32 {
            const FIONREAD: u32 = 0x4004_667f;
            with(socket, |_| {
                if command == FIONREAD && !value.is_null() {
                    // SAFETY: the game's number.
                    unsafe { value.write_unaligned(0) };
                }
                0
            })
        }
    }
    host_fn! { fn recvfrom(socket: u64) -> i32 { with(socket, |_| fail(NOTHING_YET)) } }
    host_fn! { fn WSARecvFrom(socket: u64) -> i32 { with(socket, |_| fail(NOTHING_YET)) } }
    host_fn! { fn sendto(socket: u64) -> i32 { with(socket, |_| fail(UNREACHABLE)) } }
    host_fn! { fn WSASendTo(socket: u64) -> i32 { with(socket, |_| fail(UNREACHABLE)) } }
    host_fn! {
        /// None can be read, all can be written to, none has trouble. A set starts with its count.
        fn select(_count: i32, read: *mut u32, write: *mut u32, except: *mut u32) -> i32 {
            let open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
            let known = |set: *mut u32| {
                // SAFETY: the game's fd_set: a count, then at most 64 sockets of 8 bytes.
                set.is_null() || unsafe {
                    let sockets = set.add(2).cast::<u64>();
                    (0..set.read().min(64) as usize).all(|i| open.contains_key(&sockets.add(i).read()))
                }
            };
            if ![read, write, except].into_iter().all(known) {
                return fail(NOT_A_SOCKET);
            }
            // SAFETY: as above.
            unsafe {
                [read, except].into_iter().filter(|s| !s.is_null()).for_each(|s| s.write(0));
                if write.is_null() { 0 } else { write.read() as i32 }
            }
        }
    }
    host_fn! { fn WSAGetLastError() -> i32 { ERROR.get() } }

    pub const FUNCTIONS: &[HostFunction] = host_table! {
        "WS2_32.dll": socket, WSASocketA, closesocket, bind, getsockname, setsockopt, ioctlsocket, recvfrom, WSARecvFrom,
            sendto, WSASendTo, select, WSAGetLastError
    };

    #[test]
    fn a_socket_without_a_network() {
        assert_eq!(open(INET, 1), u64::MAX, "no connections");
        assert_eq!(ERROR.get(), NETWORK_DOWN);
        let s = open(INET6, DATAGRAMS);
        assert_ne!(s, u64::MAX);
        assert_eq!((with(s, |_| 0), with(s + 1, |_| 0)), (0, -1));
        assert_eq!(ERROR.get(), NOT_A_SOCKET);
    }
}

/// The function of that name, or Winsock number, that works on such sockets.
pub fn idle_socket(name: &str) -> Option<HostFunction> {
    let name = match name {
        "#6" => "getsockname",
        _ => by_number(name).unwrap_or(name),
    };
    idle::FUNCTIONS.iter().find(|f| f.name == name).copied()
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_in_text() {
        assert_eq!(super::address("127.0.0.1"), Some(0x7f00_0001));
        assert_eq!(super::address("10.1"), Some(0x0a00_0001));
        assert_eq!(super::address("0x7f000001"), Some(0x7f00_0001));
        for wrong in ["", "256.1.1.1", "1.2.3.4.5", "1.2.3.", "halo"] {
            assert_eq!(super::address(wrong), None, "{wrong}");
        }
    }
}
