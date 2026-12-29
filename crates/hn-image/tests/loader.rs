//! A small made-up DLL goes through the loader: moving, binding, exports, thread data, calls, and refusals.
use hn_abi::{
    GuestCtx, HostFunction, HostResult, ImageLoader, Win32Host, call_guest, finish,
    hooks::call_guest_at,
    host_fn, host_table,
    image::{ConvertedFunction, ConvertedImage},
    memory::{HOST_FUNCTIONS, LiveAllocation, MemoryRange, Protection, THREADS, image_base},
    services::InFront,
    thread_block,
};
use hn_image::{Loader, page_flags};
use std::path::PathBuf;

const PREFERRED: u64 = 0x1_8000_0000;
const SIZE: u32 = 0x5000;

/// One code page at 0x1000, one data page at 0x2000, relocations at 0x3000, thread data in 0x4000.
fn dll() -> Vec<u8> {
    let mut f = vec![0u8; 0x5000];
    let mut put = |at: usize, bytes: &[u8]| f[at..at + bytes.len()].copy_from_slice(bytes);
    let w = |v: u32| v.to_le_bytes();
    let q = |v: u64| v.to_le_bytes();
    put(0, b"MZ");
    put(0x3c, &w(0x80));
    put(0x80, b"PE\0\0");
    put(0x84, &0x8664u16.to_le_bytes());
    put(0x86, &4u16.to_le_bytes());
    put(0x94, &240u16.to_le_bytes());
    put(0x96, &0x2022u16.to_le_bytes());
    let o = 0x98; // optional header
    put(o, &0x20bu16.to_le_bytes());
    put(o + 16, &w(0x1000)); // entry
    put(o + 24, &q(PREFERRED));
    put(o + 32, &w(0x1000)); // section steps
    put(o + 36, &w(0x1000));
    put(o + 56, &w(SIZE));
    put(o + 60, &w(0x1000)); // headers
    put(o + 108, &w(16));
    for (n, at, size) in [
        (0, 0x2000, 0x100),
        (1, 0x2100, 40),
        (5, 0x3000, 12),
        (9, 0x2200, 40),
    ] {
        put(o + 112 + 8 * n, &w(at));
        put(o + 116 + 8 * n, &w(size));
    }
    let sections: [(&[u8], u32, u32); 4] = [
        (b".text", 0x1000, 0x6000_0020),
        (b".data", 0x2000, 0xC000_0040),
        (b".reloc", 0x3000, 0x4200_0040),
        (b".tls", 0x4000, 0xC000_0040),
    ];
    for (n, (name, rva, kind)) in sections.into_iter().enumerate() {
        let s = o + 240 + 40 * n;
        put(s, name);
        for (at, value) in [(8, 0x1000), (12, rva), (16, 0x1000), (20, rva), (36, kind)] {
            put(s + at, &w(value));
        }
    }
    // Exports: "start" at 0x1000, as number 7.
    put(0x2010, &w(7));
    put(0x2014, &w(1));
    put(0x2018, &w(1));
    put(0x201c, &w(0x2040));
    put(0x2020, &w(0x2044));
    put(0x2024, &w(0x2048));
    put(0x2040, &w(0x1000));
    put(0x2044, &w(0x2050));
    put(0x2050, b"start\0");
    // Imports: TEST.dll!Twice through the slot at 0x2180.
    put(0x2100, &w(0x2160));
    put(0x210c, &w(0x21a0));
    put(0x2110, &w(0x2180));
    put(0x2160, &q(0x21b0));
    put(0x2180, &q(0x21b0));
    put(0x21a0, b"TEST.dll\0");
    put(0x21b2, b"Twice\0");
    // Thread data: 8 bytes, then 8 zeros. The index goes to 0x2300.
    for (at, value) in [(0, 0x4000), (8, 0x4008), (16, 0x2300)] {
        put(0x2200 + at, &q(PREFERRED + value));
    }
    put(0x2220, &w(8));
    put(0x4000, b"halodata");
    // One address to move, at 0x2400. The thread directory has three more.
    put(0x2400, &q(PREFERRED + 0x1000));
    put(0x3000, &w(0x2000));
    put(0x3004, &w(16));
    for (n, at) in [0x400u16, 0x200, 0x208, 0x210].into_iter().enumerate() {
        put(0x3008 + 2 * n, &(0xA000 | at).to_le_bytes());
    }
    put(o + 112 + 44, &w(16));
    f
}

host_fn! { fn Twice(n: u32) -> u32 { 2 * n } }
static TEST: &[HostFunction] = host_table! { "TEST.dll": Twice };

struct Host;
impl Win32Host for Host {
    fn function(&self, dll: &str, name: &str) -> Option<HostFunction> {
        TEST.iter()
            .find(|f| f.dll == dll && f.name == name)
            .copied()
    }
    fn allocate(&self, _: Option<u64>, _: u64, _: Protection) -> HostResult<MemoryRange> {
        unimplemented!()
    }
    fn free(&self, _: u64) -> HostResult<()> {
        unimplemented!()
    }
    fn protect(&self, _: MemoryRange, _: Protection) -> HostResult<()> {
        unimplemented!()
    }
    fn live_allocations(&self, _: &mut dyn FnMut(LiveAllocation)) {}
}

/// Stands in for the converted code at 0x1000: calls what its import slot holds.
unsafe extern "C-unwind" fn start(ctx: *mut GuestCtx) {
    unsafe {
        let slot = image_base(1) + 0x2180;
        let result = call_guest_at(ctx, (slot as *const u64).read(), &[21]);
        finish(ctx, result as u32);
    }
}
static FUNCTIONS: [ConvertedFunction; 1] = [ConvertedFunction {
    rva: 0x1000,
    reserved: 0,
    call: start,
}];

unsafe extern "C" {
    fn CC_SHA256(data: *const u8, len: u32, digest: *mut u8) -> *mut u8;
}
fn converted(file: &[u8], slot: u32) -> &'static ConvertedImage {
    let mut file_sha256 = [0; 32];
    unsafe { CC_SHA256(file.as_ptr(), file.len() as u32, file_sha256.as_mut_ptr()) };
    Box::leak(Box::new(ConvertedImage {
        name: c"test.dll".as_ptr(),
        file_sha256,
        base: image_base(slot),
        preferred_base: PREFERRED,
        size: SIZE,
        entry_rva: 0x1000,
        functions: FUNCTIONS.as_ptr(),
        function_count: 1,
    }))
}
fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("hn-image-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).expect("a temporary file");
    path
}

#[test]
fn a_dll_is_moved_bound_and_called() {
    let bytes = dll();
    let path = file("good", &bytes);
    // A block made before the image is loaded gets the image's data too.
    let stack = MemoryRange {
        address: 0x1000,
        size: 0x1000,
    };
    let early = Loader.create_thread_environment(stack).expect("a block");
    // A rejected thread template must leave neither a mapping nor a registered template.
    let mut oversized = bytes.clone();
    oversized[0x2220..0x2224].copy_from_slice(&0x40000u32.to_le_bytes());
    let rejected = file("oversized", &oversized);
    let error = Loader
        .load(converted(&oversized, 1), &rejected, &Host)
        .unwrap_err();
    std::fs::remove_file(rejected).unwrap();
    assert!(error.0.contains("does not fit"), "{error}");
    let base = image_base(1);
    let range = Loader
        .load(converted(&bytes, 1), &path, &Host)
        .expect("loads");
    std::fs::remove_file(path).expect("removed");
    assert_eq!((range.address, range.size), (base, SIZE.into()));

    let word = |at: u64| unsafe { ((base + at) as *const u64).read() };
    assert_eq!(word(0x2400), base + 0x1000, "moved");
    assert_eq!(word(0x2200), base + 0x4000, "moved");
    assert!(HOST_FUNCTIONS.contains(&word(0x2180)), "bound");
    assert_eq!(
        word(0x2180),
        Loader.address_of(&TEST[0]),
        "always the same address"
    );
    assert_eq!(hn_image::describe(word(0x2180)), "TEST.dll!Twice");
    assert_eq!(hn_image::describe(base + 0x1234), "test.dll+0x1234");
    let image = Loader.image_named("TEST.DLL").expect("by name");
    assert_eq!((image.moved(), image.imports().len()), (4, 1));
    assert_eq!(image.start_code(), [base + 0x1000]);
    assert_eq!(Loader.export(base, "start"), Some(base + 0x1000));
    assert_eq!(Loader.export(base, "#7"), Some(base + 0x1000));
    assert_eq!(Loader.export(base, "stop"), None);

    // Calls, with the stack where it was.
    let mut stack = vec![0u128; 256];
    let mut ctx = GuestCtx {
        rsp: stack.as_mut_ptr_range().end as u64,
        ..Default::default()
    };
    let rsp = ctx.rsp;
    assert_eq!(unsafe { call_guest_at(&mut ctx, base + 0x1000, &[]) }, 42);
    assert_eq!(unsafe { call_guest(&mut ctx, start, &[]) }, 42);
    assert_eq!(ctx.rsp, rsp);
    assert!(Loader.function_at(base + 0x1001).is_none());
    assert!(Loader.function_at(base + 0xfff).is_none());
    assert!(Loader.function_at(HOST_FUNCTIONS.start + 8).is_none());
    assert!(Loader.function_at(HOST_FUNCTIONS.start + 0x8000).is_none());

    // Thread data, for a thread that was there before and for a new one.
    let index = image.thread_index().expect("thread data");
    assert_eq!(word(0x2300), index.into());
    let late = Loader
        .create_thread_environment(stack_range())
        .expect("a block");
    for block in [early, late] {
        assert!(THREADS.contains(&(block.as_ptr() as u64)));
        let data = unsafe { thread_block(block.as_ptr(), index) };
        assert_eq!(
            unsafe { data.cast::<[u8; 16]>().read() },
            *b"halodata\0\0\0\0\0\0\0\0"
        );
        assert_eq!(
            unsafe { block.as_ptr().add(0x30).cast::<u64>().read() },
            block.as_ptr() as u64
        );
    }
    assert_eq!(hn_image::live_environments().len(), 2);
    unsafe { Loader.free_thread_environment(early) };
    assert_eq!(hn_image::live_environments(), [late.as_ptr() as u64]);

    // Protection: code is data to us and can never be executed.
    assert_eq!(
        image.pages_at(base + 0x1000).flags,
        page_flags::EXECUTE_READ
    );
    assert_eq!(image.pages_at(base + 0x2000).flags, page_flags::WRITE_COPY);
    let all = page_flags::EXECUTE_READ_WRITE;
    assert_eq!(
        image.protect(base + 0x1000, 1, all),
        Some(page_flags::EXECUTE_READ)
    );
    assert_eq!(
        image.protect(base + 0x4000, 0x2000, all),
        None,
        "past the end"
    );
    for flags in 0..=0xff {
        assert_eq!(page_flags::host(flags) & libc::PROT_EXEC, 0);
    }

    // The slot is taken, and the end of the file cannot be missing.
    let path = file("again", &bytes);
    assert!(Loader.load(converted(&bytes, 1), &path, &Host).is_err());
    std::fs::remove_file(path).expect("removed");

    // An import from the file that is there now: its own function, unless the host stands in front of that one.
    let ours = TEST[0];
    for (slot, name, door, bound) in [
        (3, b"start", None, base + 0x1000),
        (
            4,
            b"start",
            Some(InFront::Ours(ours)),
            Loader.address_of(&ours),
        ),
        (5, b"other", Some(InFront::Export("start")), base + 0x1000),
    ] {
        let mut bytes = bytes.clone();
        bytes[0x21b2..0x21b7].copy_from_slice(name);
        let path = file("door", &bytes);
        let range = Loader.load(converted(&bytes, slot), &path, &Door(name, door));
        std::fs::remove_file(path).expect("removed");
        let slot = range.expect("loads").address + 0x2180;
        assert_eq!(unsafe { (slot as *const u64).read() }, bound, "{door:?}");
    }
}
/// Stands in front of one function of `test.dll`.
struct Door(&'static [u8; 5], Option<InFront>);
impl Win32Host for Door {
    fn function(&self, _: &str, _: &str) -> Option<HostFunction> {
        None
    }
    fn in_front_of(&self, dll: &str, name: &str) -> Option<InFront> {
        assert_eq!((dll, name.as_bytes()), ("TEST.dll", &self.0[..]));
        self.1
    }
    fn allocate(&self, _: Option<u64>, _: u64, _: Protection) -> HostResult<MemoryRange> {
        unimplemented!()
    }
    fn free(&self, _: u64) -> HostResult<()> {
        unimplemented!()
    }
    fn protect(&self, _: MemoryRange, _: Protection) -> HostResult<()> {
        unimplemented!()
    }
    fn live_allocations(&self, _: &mut dyn FnMut(LiveAllocation)) {}
}
fn stack_range() -> MemoryRange {
    MemoryRange {
        address: 0x3000,
        size: 0x1000,
    }
}

/// Damaged files are refused with a sentence, wherever the damage is, and leave the slot free.
#[test]
fn damaged_files_are_refused() {
    let good = dll();
    let refused = |what: &str, bytes: &[u8], image: &'static ConvertedImage| {
        let path = file(&what.replace(' ', "-"), bytes);
        let result = Loader.load(image, &path, &Host);
        std::fs::remove_file(path).expect("removed");
        let error = result.expect_err(what).0;
        println!("{what}: {error}");
        assert!(Loader.image(image_base(2)).is_none());
    };
    refused(
        "another file",
        &[&good[..], &[0]].concat(),
        converted(&good, 2),
    );
    let changes: [(&str, usize, u32); 8] = [
        ("no MZ", 0, 0),
        ("no PE", 0x80, 0),
        ("header far away", 0x3c, 0xffff_fff0),
        ("another size", 0x98 + 56, 0x6000),
        ("section outside", 0x188 + 12, 0xffff_f000),
        ("import table outside", 0x98 + 112 + 8, 0xffff_0000),
        ("unknown import", 0x21b2, u32::from_le_bytes(*b"Nope")),
        ("address outside the image", 0x2400, 0x7000_0000),
    ];
    for (what, at, value) in changes {
        let mut bad = good.clone();
        bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
        refused(what, &bad, converted(&bad, 2));
    }
    for length in [0, 1, 0x40, 0x100, 0x1000, 0x2fff] {
        refused("cut short", &good[..length], converted(&good[..length], 2));
    }
}
