//! Direct3D 11.1, which Halo 4 and Groundhog insist on (0x3406e0 in halo4.dll), on top of `hn-d3d11`'s 11.0.
//!
//! Both engines ask the device and its context for their 11.1 interfaces by name and draw nothing without them; Halo 3
//! never asks. The 11.1 interfaces are the 11.0 ones with more methods at the end, so the two objects get a longer
//! method table: `hn-d3d11`'s own methods, then the new ones, which stop by name. No call to a new one is known.
//! Some of the old ones do more: four look for a GPU timer first ([`crate::timers`]), one remembers the textures that
//! block copies need (and, only while [`record_textures_made`] is on, writes down which kinds there are,
//! [`textures_made`]), and one copies into compressed textures ([`crate::block_copies`]).
use crate::{block_copies, depth_views, timers};
use hn_abi::{
    GuestCtx, GuestFn, HostFunction, HostResult, ImageLoader, Win32Host, call_guest, host_fn,
    loud_stop, memory::Protection, services::GraphicsObjects,
};
use std::{
    collections::BTreeSet,
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

/// `{A04BFB29-08EF-43D6-A49C-A9BDBDCBE686}` and `{BB2C6FAA-B5FB-4082-8E6B-388B8CFA90E1}`, as they lie in memory.
pub const ID3D11_DEVICE1: [u8; 16] = [
    0x29, 0xfb, 0x4b, 0xa0, 0xef, 0x08, 0xd6, 0x43, 0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6, 0x86,
];
pub const ID3D11_DEVICE_CONTEXT1: [u8; 16] = [
    0xaa, 0x6f, 0x2c, 0xbb, 0xfb, 0xb5, 0x82, 0x40, 0x8e, 0x6b, 0x38, 0x8b, 0x8c, 0xfa, 0x90, 0xe1,
];

const DLL: &str = "d3d11.dll";
const DEVICE_PLACES: usize = 43;
const CONTEXT_PLACES: usize = 115;

macro_rules! unfinished {
    ($interface:literal: $($name:literal)*) => {
        &[$(HostFunction {
            dll: DLL,
            name: concat!($interface, "::", $name),
            call: {
                unsafe extern "C-unwind" fn stop(_: *mut GuestCtx) {
                    loud_stop(concat!("unfinished method ", $interface, "::", $name))
                }
                stop
            },
            finished: false,
        }),*]
    };
}
static DEVICE1: &[HostFunction] = unfinished! { "ID3D11Device1":
    "GetImmediateContext1" "CreateDeferredContext1" "CreateBlendState1" "CreateRasterizerState1"
    "CreateDeviceContextState" "OpenSharedResource1" "OpenSharedResourceByName"
};
static CONTEXT1: &[HostFunction] = unfinished! { "ID3D11DeviceContext1":
    "CopySubresourceRegion1" "UpdateSubresource1" "DiscardResource" "DiscardView"
    "VSSetConstantBuffers1" "HSSetConstantBuffers1" "DSSetConstantBuffers1" "GSSetConstantBuffers1"
    "PSSetConstantBuffers1" "CSSetConstantBuffers1" "VSGetConstantBuffers1" "HSGetConstantBuffers1"
    "DSGetConstantBuffers1" "GSGetConstantBuffers1" "PSGetConstantBuffers1" "CSGetConstantBuffers1"
    "SwapDeviceContextState" "ClearView" "DiscardView1"
};

/// `hn-d3d11`'s own functions for one of the two objects, by place.
struct Original(Vec<GuestFn>);

/// Finds the function behind a game address.
static IMAGES: OnceLock<&'static dyn ImageLoader> = OnceLock::new();
fn function_at(at: u64) -> GuestFn {
    match IMAGES.get().and_then(|images| images.function_at(at)) {
        Some(function) => function,
        None => loud_stop(&format!("Direct3D 11.1: no function at {at:#x}")),
    }
}

const QUERY_INTERFACE: usize = 0;
const ADD_REF: usize = 1;
/// Of the device.
const CREATE_TEXTURE_2D: usize = 5;
const CREATE_QUERY: usize = 24;
/// Of a resource.
const RELEASE: usize = 2;
const GET_TYPE: usize = 7;
/// Of the context.
const MAP: usize = 14;
const UNMAP: usize = 15;
const COPY_RESOURCE: usize = 47;
const UPDATE_SUBRESOURCE: usize = 48;
const BEGIN: usize = 27;
const END: usize = 28;
const GET_DATA: usize = 29;

fn original(of: &'static OnceLock<Original>, place: usize) -> GuestFn {
    match of.get() {
        Some(original) => original.0[place],
        None => loud_stop("Direct3D 11.1 was asked for before the app installed it"),
    }
}
static DEVICE: OnceLock<Original> = OnceLock::new();
static CONTEXT: OnceLock<Original> = OnceLock::new();

/// # Safety
/// Called by game code as `QueryInterface`, with the turn.
unsafe fn query(
    ctx: *mut GuestCtx,
    of: &'static OnceLock<Original>,
    more: &[u8; 16],
    [this, iid, out]: [u64; 3],
) -> u32 {
    // SAFETY: the caller's promise: an object, a GUID or null, and a place for a pointer or null.
    unsafe {
        if iid != 0 && out != 0 && (iid as *const [u8; 16]).read_unaligned() == *more {
            call_guest(ctx, original(of, ADD_REF), &[this]);
            (out as *mut u64).write_unaligned(this);
            return 0;
        }
        call_guest(ctx, original(of, QUERY_INTERFACE), &[this, iid, out]) as u32
    }
}

host_fn! {
    fn query_device[ctx](this: u64, iid: u64, out: u64) -> u32 {
        // SAFETY: called by game code.
        unsafe { query(ctx, &DEVICE, &ID3D11_DEVICE1, [this, iid, out]) }
    }
}
host_fn! {
    fn query_context[ctx](this: u64, iid: u64, out: u64) -> u32 {
        // SAFETY: called by game code.
        unsafe { query(ctx, &CONTEXT, &ID3D11_DEVICE_CONTEXT1, [this, iid, out]) }
    }
}

/// Width, height, levels, `DXGI_FORMAT` and `D3D11_BIND_FLAG` of a flat texture.
pub type Made = (u32, u32, u32, u32, u32);
static MADE: Mutex<BTreeSet<Made>> = Mutex::new(BTreeSet::new());
static RECORD_MADE: AtomicBool = AtomicBool::new(false);

/// Enables recording flat textures made by the engine for offline warm-up list collection.
pub fn record_textures_made() {
    RECORD_MADE.store(true, Ordering::Relaxed);
}

/// Every kind of flat texture that the engine has made since [`record_textures_made`] was called. Apple's driver has a
/// small program for copies into each size, so the app copies into the known ones once before the menu.
pub fn textures_made() -> BTreeSet<Made> {
    MADE.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

host_fn! {
    fn create_texture_2d[ctx](this: u64, description: u64, data: u64, out: u64) -> u32 {
        // SAFETY: called by game code, with the turn: a `D3D11_TEXTURE2D_DESC` or null.
        unsafe {
            if description != 0 && RECORD_MADE.load(Ordering::Relaxed) {
                let d = (description as *const depth_views::Texture).read_unaligned();
                MADE.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert((d[0], d[1], d[2], d[depth_views::FORMAT], d[depth_views::BIND]));
            }
            let format = (description != 0)
                .then(|| (description as *const depth_views::Texture).read_unaligned()[depth_views::FORMAT]);
            let create = original(&DEVICE, CREATE_TEXTURE_2D);
            let status = call_guest(ctx, create, &[this, description, data, out]) as u32;
            if status == 0 && out != 0 && let Some(format) = format {
                let made = (out as *const u64).read_unaligned();
                // Direct3D's own words: it has filled in how many levels there are.
                let texture = block_copies::may_take_part(format)
                    .then(|| depth_views::description(ctx, function_at, made));
                known().made(made, texture);
            }
            status
        }
    }
}

static KNOWN: Mutex<block_copies::Known> = Mutex::new(block_copies::Known::new());
fn known() -> MutexGuard<'static, block_copies::Known> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

static DEVICE_AT: OnceLock<u64> = OnceLock::new();

/// Copies `parts` parts of plain pixels into the blocks of a compressed texture.
///
/// # Safety
/// `this` is the context, the other two are living flat textures that fit ([`block_copies::parts`]), with the turn.
unsafe fn copy_blocks(
    ctx: *mut GuestCtx,
    [this, to, from]: [u64; 3],
    parts: u32,
    description: &depth_views::Texture,
) {
    const READ: u64 = 1;
    let readable = block_copies::readable(description);
    let Some(&device) = DEVICE_AT.get() else {
        loud_stop("Direct3D 11.1 was asked for before the app installed it")
    };
    let mut between = 0u64;
    // SAFETY: the caller's promise; every description, box and address lives until its call is over.
    unsafe {
        let call = |of, place, args: &[u64]| call_guest(ctx, original(of, place), args) as u32;
        let place = &raw mut between as u64;
        if call(
            &DEVICE,
            CREATE_TEXTURE_2D,
            &[device, readable.as_ptr() as u64, 0, place],
        ) != 0
        {
            loud_stop("CopyResource into a compressed texture: no texture to read from");
        }
        call(&CONTEXT, COPY_RESOURCE, &[this, between, from]);
        for part in 0..u64::from(parts) {
            // `D3D11_MAPPED_SUBRESOURCE`: the address, then the bytes of a row and of a slice.
            let mut mapped = [0u64; 2];
            if call(
                &CONTEXT,
                MAP,
                &[this, between, part, READ, 0, mapped.as_mut_ptr() as u64],
            ) != 0
            {
                loud_stop("CopyResource into a compressed texture: its pixels cannot be read");
            }
            let [at, sizes] = mapped;
            let (row, slice) = (sizes & 0xffff_ffff, sizes >> 32);
            call(
                &CONTEXT,
                UPDATE_SUBRESOURCE,
                &[this, to, part, 0, at, row, slice],
            );
            call(&CONTEXT, UNMAP, &[this, between, part]);
        }
        let methods = *(between as *const u64) as *const u64;
        call_guest(ctx, function_at(*methods.add(RELEASE)), &[between]);
    }
}

host_fn! {
    fn copy_resource[ctx](this: u64, to: u64, from: u64) {
        let maybe = known().parts(to, from).is_some();
        // SAFETY: called by game code, with the turn: the context and two resources.
        unsafe {
            let is_flat = |resource: u64| {
                const TEXTURE2D: u32 = 3;
                let mut kind = 0u32;
                let methods = *(resource as *const u64) as *const u64;
                call_guest(ctx, function_at(*methods.add(GET_TYPE)), &[resource, &raw mut kind as u64]);
                kind == TEXTURE2D
            };
            // Rare: only then the two are asked what they are now.
            if maybe && is_flat(to) && is_flat(from) {
                let texture = |t| depth_views::description(ctx, function_at, t);
                let source = texture(from);
                if let Some(parts) = block_copies::parts(&texture(to), &source) {
                    return copy_blocks(ctx, [this, to, from], parts, &source);
                }
            }
            call_guest(ctx, original(&CONTEXT, COPY_RESOURCE), &[this, to, from]);
        }
    }
}
host_fn! {
    fn create_query[ctx](this: u64, description: u64, out: u64) -> u32 {
        // SAFETY: called by game code, with the turn.
        unsafe {
            timers::create(description, out).unwrap_or_else(|| {
                call_guest(ctx, original(&DEVICE, CREATE_QUERY), &[this, description, out]) as u32
            })
        }
    }
}
host_fn! {
    fn begin[ctx](this: u64, query: u64) {
        // SAFETY: called by game code, with the turn.
        unsafe {
            if !timers::is_timer(query) {
                call_guest(ctx, original(&CONTEXT, BEGIN), &[this, query]);
            }
        }
    }
}
host_fn! {
    fn end[ctx](this: u64, query: u64) {
        // SAFETY: called by game code, with the turn.
        unsafe {
            if !timers::is_timer(query) {
                call_guest(ctx, original(&CONTEXT, END), &[this, query]);
            }
        }
    }
}
host_fn! {
    fn get_data[ctx](this: u64, query: u64, out: u64, length: u32, flags: u32) -> u32 {
        // SAFETY: called by game code, with the turn.
        unsafe {
            timers::data(query, out, length).unwrap_or_else(|| {
                let args = [this, query, out, length.into(), flags.into()];
                call_guest(ctx, original(&CONTEXT, GET_DATA), &args) as u32
            })
        }
    }
}

/// Gives one object a table with `places` methods of its own, then `more`.
///
/// # Safety
/// `object` is a living COM object with that many methods, and nobody calls it meanwhile.
unsafe fn extend(
    images: &dyn ImageLoader,
    windows: &dyn Win32Host,
    object: u64,
    places: usize,
    more: &[HostFunction],
    ours: &[(usize, HostFunction)],
    original: &OnceLock<Original>,
) -> HostResult<()> {
    // SAFETY: the caller's promise; a COM object begins with the address of its methods.
    let mut table = unsafe {
        let table = *(object as *const u64) as *const u64;
        std::slice::from_raw_parts(table, places).to_vec()
    };
    let kept = table.iter().map(|&at| function_at(at)).collect();
    if original.set(Original(kept)).is_err() {
        loud_stop("Direct3D 11.1 is installed already");
    }
    for (place, function) in ours {
        table[*place] = images.address_of(function);
    }
    table.extend(more.iter().map(|f| images.address_of(f)));
    let at = windows.allocate(None, 8 * table.len() as u64, Protection::ReadWrite)?;
    // SAFETY: new memory with room for the table, and the caller's promise about the object.
    unsafe {
        std::ptr::copy_nonoverlapping(table.as_ptr(), at.address as *mut u64, table.len());
        (object as *mut u64).write(at.address);
    }
    Ok(())
}

/// Turns the device and the context that the engine is about to get into 11.1 ones. Once, with the turn.
///
/// # Safety
/// Both are `hn-d3d11`'s, and no game code has them yet.
pub unsafe fn install(
    images: &'static dyn ImageLoader,
    windows: &dyn Win32Host,
    objects: &GraphicsObjects,
) -> HostResult<()> {
    let method = |name, call| HostFunction {
        dll: DLL,
        name,
        call,
        finished: true,
    };
    if IMAGES.set(images).is_err() {
        loud_stop("Direct3D 11.1 is installed already");
    }
    timers::install(images, windows)?;
    if DEVICE_AT.set(objects.device).is_err() {
        loud_stop("Direct3D 11.1 is installed already");
    }
    // SAFETY: the caller's promise; the numbers of methods are Direct3D 11's.
    unsafe {
        extend(
            images,
            windows,
            objects.device,
            DEVICE_PLACES,
            DEVICE1,
            &[
                (
                    QUERY_INTERFACE,
                    method("ID3D11Device1::QueryInterface", query_device),
                ),
                (
                    CREATE_TEXTURE_2D,
                    method("ID3D11Device1::CreateTexture2D", create_texture_2d),
                ),
                (
                    CREATE_QUERY,
                    method("ID3D11Device1::CreateQuery", create_query),
                ),
            ],
            &DEVICE,
        )?;
        extend(
            images,
            windows,
            objects.context,
            CONTEXT_PLACES,
            CONTEXT1,
            &[
                (
                    QUERY_INTERFACE,
                    method("ID3D11DeviceContext1::QueryInterface", query_context),
                ),
                (
                    COPY_RESOURCE,
                    method("ID3D11DeviceContext1::CopyResource", copy_resource),
                ),
                (BEGIN, method("ID3D11DeviceContext1::Begin", begin)),
                (END, method("ID3D11DeviceContext1::End", end)),
                (GET_DATA, method("ID3D11DeviceContext1::GetData", get_data)),
            ],
            &CONTEXT,
        )
    }
}

const _: () = assert!(DEVICE1.len() == 7 && CONTEXT1.len() == 19);

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::{image::ConvertedImage, memory::MemoryRange};
    use std::{path::Path, ptr::NonNull};

    /// The functions are at their own addresses.
    struct Images;
    impl ImageLoader for Images {
        fn load(
            &self,
            _: &'static ConvertedImage,
            _: &Path,
            _: &dyn Win32Host,
        ) -> HostResult<MemoryRange> {
            unreachable!()
        }
        fn function_at(&self, target: u64) -> Option<GuestFn> {
            // SAFETY: the tables below hold nothing but such functions.
            Some(unsafe { std::mem::transmute::<u64, GuestFn>(target) })
        }
        fn address_of(&self, _: &HostFunction) -> u64 {
            unreachable!()
        }
        fn export(&self, _: u64, _: &str) -> Option<u64> {
            unreachable!()
        }
        fn create_thread_environment(&self, _: MemoryRange) -> HostResult<NonNull<u8>> {
            unreachable!()
        }
        unsafe fn free_thread_environment(&self, _: NonNull<u8>) {
            unreachable!()
        }
    }

    /// What was called, in order.
    static CALLED: Mutex<Vec<&str>> = Mutex::new(vec![]);
    fn called(name: &'static str) {
        CALLED.lock().unwrap().push(name);
    }
    fn calls() -> Vec<&'static str> {
        std::mem::take(&mut CALLED.lock().unwrap())
    }

    /// A resource: its methods, then `GetType`'s answer and its description.
    #[repr(C)]
    struct Resource {
        methods: *const [u64; 11],
        kind: u32,
        texture: depth_views::Texture,
    }
    static METHODS: OnceLock<[u64; 11]> = OnceLock::new();
    fn resource(kind: u32, texture: depth_views::Texture) -> u64 {
        let methods = METHODS.get_or_init(|| {
            let mut methods = [nothing as GuestFn as usize as u64; 11];
            methods[RELEASE] = release as GuestFn as usize as u64;
            methods[GET_TYPE] = get_type as GuestFn as usize as u64;
            methods[10] = get_desc as GuestFn as usize as u64;
            methods
        });
        Box::into_raw(Box::new(Resource {
            methods,
            kind,
            texture,
        })) as u64
    }

    host_fn! {
        fn nothing() {
            unreachable!("a method that no test needs")
        }
    }
    host_fn! {
        fn release(_this: u64) -> u32 {
            called("Release");
            0
        }
    }
    host_fn! {
        fn get_type(this: u64, out: *mut u32) {
            called("GetType");
            // SAFETY: a `Resource` and a place for a number.
            unsafe { *out = (*(this as *const Resource)).kind };
        }
    }
    host_fn! {
        fn get_desc(this: u64, out: *mut depth_views::Texture) {
            called("GetDesc");
            // SAFETY: a `Resource` and room for its description.
            unsafe { *out = (*(this as *const Resource)).texture };
        }
    }
    host_fn! {
        fn create(_this: u64, texture: *const depth_views::Texture, _data: u64, out: *mut u64) -> u32 {
            called("CreateTexture2D");
            // SAFETY: a description and a place for a pointer.
            unsafe { *out = resource(3, *texture) };
            0
        }
    }
    host_fn! {
        fn copy(_this: u64, _to: u64, _from: u64) {
            called("CopyResource");
        }
    }
    host_fn! {
        fn map(_this: u64, _of: u64, _part: u32, _how: u32, _flags: u32, _out: u64) -> u32 {
            called("Map");
            0
        }
    }
    host_fn! {
        fn update(_this: u64) {
            called("UpdateSubresource");
        }
    }
    host_fn! {
        fn unmap(_this: u64) {
            called("Unmap");
        }
    }

    #[test]
    fn a_copy_asks_nothing_unless_it_is_into_blocks() {
        let table = |places: usize, own: &[(usize, GuestFn)]| {
            let mut all = vec![nothing as GuestFn; places];
            own.iter().for_each(|&(place, f)| all[place] = f);
            Original(all)
        };
        assert!(IMAGES.set(&Images).is_ok() && DEVICE_AT.set(1).is_ok());
        let device = table(DEVICE_PLACES, &[(CREATE_TEXTURE_2D, create)]);
        let context = [
            (COPY_RESOURCE, copy as GuestFn),
            (MAP, map),
            (UNMAP, unmap),
            (UPDATE_SUBRESOURCE, update),
        ];
        assert!(DEVICE.set(device).is_ok());
        assert!(CONTEXT.set(table(CONTEXT_PLACES, &context)).is_ok());

        let mut stack = vec![0u64; 512];
        let mut ctx = GuestCtx::new();
        ctx.rsp = &raw mut stack[480] as u64;
        let mut call = |function: GuestFn, args: &[u64]| {
            // SAFETY: a stack with room, and the arguments that the function takes.
            unsafe { call_guest(&mut ctx, function, args) }
        };
        let mut make = |w: u32, h: u32, format: u32| {
            let texture: depth_views::Texture = [w, h, 1, 1, format, 1, 0, 0, 0x28, 0, 0];
            let mut out = 0u64;
            let args = [1, texture.as_ptr() as u64, 0, &raw mut out as u64];
            assert_eq!(call(create_texture_2d, &args), 0);
            out
        };
        let colors = [make(64, 64, 28), make(64, 64, 28)];
        let wide = [make(256, 128, 10), make(256, 128, 10)];
        let blocks = [make(1024, 512, 98), make(1024, 512, 98)];
        let plain = make(256, 128, 3);
        let buffer = resource(1, [0; 11]);
        calls();

        // Every kind of copy that a picture has: the copy itself and nothing else.
        for (to, from) in [
            (colors[0], colors[1]),
            (wide[0], wide[1]),
            (blocks[0], blocks[1]),
            (buffer, buffer),
            (0, colors[0]),
        ] {
            call(copy_resource, &[2, to, from]);
            assert_eq!(calls(), ["CopyResource"]);
        }
        // The lighting of a map from the editor.
        call(copy_resource, &[2, blocks[0], plain]);
        let asked = ["GetType", "GetType", "GetDesc", "GetDesc"];
        let copied = [
            "CreateTexture2D",
            "CopyResource",
            "Map",
            "UpdateSubresource",
            "Unmap",
            "Release",
        ];
        assert_eq!(calls(), [&asked[..], &copied[..]].concat());
        // A buffer has taken the address of the plain texture. Direct3D is asked, and it is a copy like any other.
        // SAFETY: made above, and nobody else has it.
        unsafe { (*(plain as *mut Resource)).kind = 1 };
        call(copy_resource, &[2, blocks[0], plain]);
        assert_eq!(calls(), ["GetType", "GetType", "CopyResource"]);

        // `MADE` stays empty unless recording is explicitly enabled.
        assert!(textures_made().is_empty());
        record_textures_made();
        let tracked: depth_views::Texture = [128, 64, 1, 1, 28, 1, 0, 0, 0x28, 0, 0];
        let mut out = 0u64;
        assert_eq!(
            call(
                create_texture_2d,
                &[1, tracked.as_ptr() as u64, 0, &raw mut out as u64]
            ),
            0
        );
        assert!(textures_made().contains(&(128, 64, 1, 28, 0x28)));
    }
}
