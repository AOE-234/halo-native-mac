//! Forward the legacy entry points to the host's existing D3D device and
//! DXGI factory. The app installs these services before calling hn_h2::load.
use crate::imports::call;
use hn_abi::{GuestCtx, HostFunction, ImageLoader, call_guest, host_fn, host_table, loud_stop};
host_fn! {
    fn CreateDXGIFactory[ctx](iid: u64, out: u64) -> u32 {
        call!(ctx, "dxgi.dll", "CreateDXGIFactory1", &[iid, out]) as u32
    }
}
pub(crate) fn method(ctx: *mut GuestCtx, object: u64, index: usize, args: &[u64]) -> u32 {
    if object == 0 {
        loud_stop("Halo 2: null DXGI interface")
    }
    // Only addresses returned by the installed layer. Resolve the guest
    // method through the image loader, never cast it to native code.
    let table = unsafe { (object as *const *const u64).read_unaligned() };
    if table.is_null() {
        loud_stop("Halo 2: null DXGI vtable")
    }
    let addr = unsafe { table.add(index).read_unaligned() };
    let f = hn_image::Loader
        .function_at(addr)
        .unwrap_or_else(|| loud_stop("Halo 2: unresolved DXGI method"));
    let mut a = vec![object];
    a.extend_from_slice(args);
    unsafe { call_guest(ctx, f, &a) as u32 }
}
host_fn! {
    fn D3D11CreateDeviceAndSwapChain[ctx](
        adapter: u64,
        driver: u32,
        software: u64,
        flags: u32,
        levels: u64,
        n: u32,
        version: u32,
        desc: u64,
        swap: *mut u64,
        device: *mut u64,
        level: u64,
        context: *mut u64,
    ) -> u32 {
        if !swap.is_null() && desc == 0 {
            return 0x80070057;
        }
        let mut d = 0u64;
        let mut c = 0u64;
        let result = call!(
            ctx,
            "d3d11.dll",
            "D3D11CreateDevice",
            &[
                adapter,
                driver.into(),
                software,
                flags.into(),
                levels,
                n.into(),
                version.into(),
                &raw mut d as u64,
                level,
                &raw mut c as u64,
            ],
        ) as u32;
        if result != 0 {
            return result;
        }
        let mut status = 0;
        if !swap.is_null() {
            let iid = [0x7b7166ecu32, 0x44ae21c7, 0xaec91ab2, 0x69e31a32];
            let mut factory = 0u64;
            status = call!(
                ctx,
                "dxgi.dll",
                "CreateDXGIFactory1",
                &[iid.as_ptr() as u64, &raw mut factory as u64],
            ) as u32;
            if status == 0 {
                status = method(ctx, factory, 10, &[d, desc, swap as u64]);
                method(ctx, factory, 2, &[]);
            }
        }
        for (ptr, handle) in [(context, c), (device, d)] {
            if ptr.is_null() || status != 0 {
                method(ctx, handle, 2, &[]);
            } else {
                unsafe { ptr.write_unaligned(handle) }
            }
        }
        status
    }
}
// Type 5, segment zero at 10dc64. Apple silicon has one unified pool.
// The engine reads only the process's CommittedBytes at offset 24.
host_fn! {
    fn D3DKMTQueryStatistics(p: *mut u8) -> u32 {
        use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};
        if p.is_null() {
            return 0xc000000d;
        }
        unsafe {
            if p.cast::<u32>().read_unaligned() != 5
                || p.add(16).cast::<u64>().read_unaligned() != u64::MAX
                || p.add(0x320).cast::<u32>().read_unaligned() != 0
            {
                return 0xc00000bb;
            }
            let Some(dev) = MTLCreateSystemDefaultDevice() else {
                return 0xc0000001;
            };
            p.add(24)
                .cast::<usize>()
                .write_unaligned(dev.currentAllocatedSize());
        }
        0
    }
}
pub const DXGI: &[HostFunction] = host_table! {"dxgi.dll":CreateDXGIFactory};
pub const D3D: &[HostFunction] = host_table! {"d3d11.dll":D3D11CreateDeviceAndSwapChain};
pub const GDI: &[HostFunction] = host_table! {"gdi32.dll":D3DKMTQueryStatistics};
