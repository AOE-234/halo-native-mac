//! Direct engine and FMOD imports see the CE base, not the unused slot zero.
use super::kernel as k;
use hn_abi::{
    HostFunction, HostResult, Win32Host, host_fn, host_table,
    memory::{LiveAllocation, MemoryRange, Protection},
    services::InFront,
};
const ENGINE_BASE: u64 = crate::IMAGES[0].base;
include!("../default_module.rs");
// The two static diagnostic imports are named refusals. They do not
// constitute a dynamically loadable copy of Microsoft's debug library.
// CE's symbol reader at d69870 checks for an absent DLL before use.
host_fn! {
    fn LoadLibraryA[ctx](name:*const std::ffi::c_char)->u64 {
        if !name.is_null() && unsafe {std::ffi::CStr::from_ptr(name)}.to_bytes().eq_ignore_ascii_case(b"dbghelp.dll") {
            k!(ctx,"SetLastError",&[126]);
            return 0;
        }
        k!(ctx,"LoadLibraryA",&[name as u64])
    }
}
const LIBRARY: &[HostFunction] = host_table! {"kernel32.dll":LoadLibraryA};
pub struct Host<'a>(pub &'a dyn Win32Host);
impl Host<'_> {
    /// The answers of a machine without a network, which hn-win32 has under `ws2_32.dll` only. The old
    /// `wsock32.dll` has the same functions under the same numbers. Its sockets carry nothing.
    fn offline_network(&self, dll: &str, name: &str) -> Option<HostFunction> {
        let old = dll.eq_ignore_ascii_case("wsock32.dll");
        if !old && !dll.eq_ignore_ascii_case("ws2_32.dll") {
            return None;
        }
        // The engine sends its own packets to itself without a socket, but only once it has one.
        hn_win32::idle_socket(name).or_else(|| {
            old.then(|| self.0.function("ws2_32.dll", name).filter(|f| f.finished))
                .flatten()
        })
    }
}
impl Win32Host for Host<'_> {
    /// For its films the engine tells Bink to play through DirectSound (4c1c34), which is not here. Bink can also open
    /// XAudio2 for itself, and that function takes the same word: 0 for "make your own".
    fn in_front_of(&self, dll: &str, name: &str) -> Option<InFront> {
        (dll.eq_ignore_ascii_case("bink2w64.dll") && name == "BinkOpenDirectSound")
            .then_some(InFront::Export("BinkOpenXAudio28"))
    }
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction> {
        MODULE
            .iter()
            .chain(LIBRARY)
            .find(|f| f.dll.eq_ignore_ascii_case(dll) && f.name == name)
            .copied()
            .or_else(|| self.offline_network(dll, name))
            .or_else(|| self.0.function(dll, name))
    }
    fn allocate(
        &self,
        at: Option<u64>,
        size: u64,
        protection: Protection,
    ) -> HostResult<MemoryRange> {
        self.0.allocate(at, size, protection)
    }
    fn free(&self, address: u64) -> HostResult<()> {
        self.0.free(address)
    }
    fn protect(&self, r: MemoryRange, p: Protection) -> HostResult<()> {
        self.0.protect(r, p)
    }
    fn live_allocations(&self, see: &mut dyn FnMut(LiveAllocation)) {
        self.0.live_allocations(see)
    }
}

#[test]
fn films_play_through_xaudio2() {
    let host = Host(&hn_win32::Windows);
    let door = host.in_front_of("bink2w64.dll", "BinkOpenDirectSound");
    assert!(matches!(door, Some(InFront::Export("BinkOpenXAudio28"))));
    assert!(host.in_front_of("bink2w64.dll", "BinkOpen").is_none());
}
#[test]
fn a_network_question_is_answered_offline() {
    let host = Host(&hn_win32::Windows);
    for (dll, name) in [
        ("wsock32.dll", "gethostname"),
        ("wsock32.dll", "#57"),
        ("ws2_32.dll", "WSASocketA"),
        ("ws2_32.dll", "#6"),
        ("wsock32.dll", "#23"),
    ] {
        assert!(
            host.function(dll, name).is_some_and(|f| f.finished),
            "{dll}!{name}"
        );
    }
    assert!(
        !host
            .function("wsock32.dll", "WSAAsyncSelect")
            .is_some_and(|f| f.finished)
    );
}
