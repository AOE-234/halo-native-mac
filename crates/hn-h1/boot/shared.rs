//! What Halo CE and Halo 2 want from Direct3D and Windows beyond the other games. For the app (`hn-app/src/classic.rs`) and
//! for the boot runner beside this file.
use super::{deferred, output};
use hn_abi::{HostError, HostFunction, HostResult, Win32Host, loud_stop};
use hn_win32::Windows;

/// The method of a Direct3D object as the classic games get it: some that `hn-d3d11` leaves unfinished are here.
pub fn method(function: &HostFunction) -> HostFunction {
    if function.finished {
        return *function;
    }
    let ours = match function.name {
        "ID3D11DeviceContext::ExecuteCommandList" => Some(deferred::execute as hn_abi::GuestFn),
        "ID3D11Device::CreateDeferredContext" => Some(deferred::create as _),
        "ID3D11Device::CheckFeatureSupport" => Some(check_feature as _),
        "IDXGIAdapter1::EnumOutputs" => Some(output::enumerate as _),
        name => hn_d3d11::PATCH_SHADERS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, call)| *call),
    };
    ours.map_or(*function, |call| HostFunction {
        call,
        finished: true,
        ..*function
    })
}

/// Halo 2 asks for network cards and sockets in ways of its own. It gets none.
pub fn offline() -> HostResult<()> {
    hn_win32::provide(hn_abi::host_table! {"iphlpapi.dll":GetAdaptersAddresses});
    // Both extended forms fail in the same way as the existing offline socket entry (INVALID_SOCKET, WSAENETDOWN).
    let offline = Windows
        .function("ws2_32.dll", "socket")
        .filter(|f| f.finished)
        .ok_or_else(|| HostError("missing offline Winsock service".into()))?;
    hn_win32::provide(&["WSASocketW", "WSASocketA"].map(|name| HostFunction { name, ..offline }));
    Ok(())
}

hn_abi::host_fn! {
    fn check_feature(_this:u64,kind:u32,data:*mut u32,bytes:u32)->u32{
        const INVALID:u32=0x80070057;
        if data.is_null(){return INVALID;}
        // This is a single serialized D3D11.0 immediate context. No
        // concurrent resource creation, command lists or shader doubles.
        match (kind,bytes) {
            (0,8)|(1,4)=>unsafe{data.write_bytes(0,(bytes/4) as usize)},
            (2,8)=>{
                let flags=hn_d3d11::formats::support(unsafe{data.read_unaligned()});
                unsafe {data.add(1).write_unaligned(flags);}
                if flags==0{return 0x80004005;}
            }
            // No optional D3D11.1 capabilities on this 11.0 interface.
            (5,56)=>unsafe{data.write_bytes(0,14)},
            (0|1|2|5,_)=>return INVALID,
            _=>loud_stop(&format!("unsupported CheckFeatureSupport {kind} ({bytes} bytes)")),
        }
        0
    }
}

// The launcher's offline machine has no IP adapters. Return the Windows
// no-data error, never enumerate the Mac or synthesize a connected device.
hn_abi::host_fn! {
    fn GetAdaptersAddresses(family:u32,_flags:u32,reserved:u64,_addresses:u64,room:*mut u32)->u32 {
        if room.is_null() || reserved!=0 || !matches!(family,0|2|23) {return 87;}
        // SAFETY: this is the caller's byte count. No adapter list was written.
        unsafe {room.write_unaligned(0)};
        232 // ERROR_NO_DATA
    }
}
