//! Local MCC v70 interface. Handles always belong to the current game image.
//! All raw calls are limited to the version and file hashes verified at launch.
use crate::{
    LOCAL, MCH, Ptr, game,
    options::{Settings, read_asset},
};
use std::{
    ffi::{CStr, c_void},
    fs::{self, File},
    io::{BufWriter, Write},
    ptr::{null, null_mut},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE},
        System::{LibraryLoader::GetProcAddress, SystemInformation::GetTickCount64},
    },
    core::{Interface, PCSTR},
};

#[derive(Copy, Clone)]
pub struct Object(pub Ptr);
impl Object {
    // SAFETY: Each call site specifies the exact ABI for an entry in this
    // release's interface table. Never dispatch through a missing object.
    unsafe fn entry(self, index: usize) -> Ptr {
        if self.0.is_null() {
            fail!(35, "Missing engine object for entry {index}")
        }
        unsafe { *(*self.0.cast::<*const Ptr>()).add(index) }
    }
}
macro_rules! call {
    ($obj:expr, $idx:expr, ( $( $ty:ty ),* ) -> $result:ty $(, $value:expr)* $(,)?) => {{
        let obj=$obj;
        let entry: unsafe extern "system" fn(Ptr,$($ty),*)->$result =
            unsafe{std::mem::transmute::<Ptr,_>(obj.entry($idx))};
        unsafe{entry(obj.0,$($value),*)}
    }}
}
fn api(module: HMODULE, name: &CStr) -> Ptr {
    unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }
        .unwrap_or_else(|| fail!(34, "Missing game function {name:?}")) as *const () as Ptr
}
fn construct(module: HMODULE, name: &CStr, kind: &str) -> Object {
    let create: unsafe extern "system" fn(*mut Ptr) -> i32 =
        unsafe { std::mem::transmute(api(module, name)) };
    let mut obj = null_mut();
    let version = unsafe { create(&mut obj) };
    note!("{kind} version {version}");
    if version != 70 || obj.is_null() {
        fail!(35, "Expected interface version 70")
    }
    Object(obj)
}
pub fn data_access(module: HMODULE) -> Object {
    let configure: unsafe extern "system" fn(*const [u16; 85]) =
        unsafe { std::mem::transmute(api(module, c"SetLibrarySettings")) };
    let mut fields = [[0u16; 85]; 3];
    for row in &mut fields {
        for (slot, ch) in row.iter_mut().zip("en-US".encode_utf16()) {
            *slot = ch;
        }
    }
    unsafe { configure(fields.as_ptr()) };
    construct(module, c"CreateDataAccess", "Data")
}
#[repr(C)]
#[derive(Clone, Copy)]
struct MapId {
    index: i32,
    part: u16,
    flags: u16,
    extra: u64,
}
impl MapId {
    fn level(index: i32) -> Self {
        Self {
            index,
            part: 0,
            flags: 0x8888,
            extra: 0,
        }
    }
    const CAMPAIGN: Self = Self {
        index: 1,
        part: 1,
        flags: 0x1111,
        extra: 0,
    };
}
const _: () = assert!(size_of::<MapId>() == 16);
#[repr(C, align(64))]
pub struct Buffer<const N: usize>([u8; N]);
impl<const N: usize> Buffer<N> {
    fn zeroed() -> Box<Self> {
        Box::new(Self([0; N]))
    }
    pub fn set<T: Copy>(&mut self, at: usize, value: T) {
        assert!(at + size_of::<T>() <= N);
        unsafe {
            self.0
                .as_mut_ptr()
                .add(at)
                .cast::<T>()
                .write_unaligned(value)
        }
    }
    fn word(&self, at: usize) -> i32 {
        i32::from_le_bytes(self.0[at..at + 4].try_into().unwrap())
    }
    fn ptr(&mut self) -> Ptr {
        self.0.as_mut_ptr().cast()
    }
}
type Setup = Buffer<0x2bf30>;
pub fn profiles(s: &Settings) -> [usize; 4] {
    std::array::from_fn(|i| {
        let mut p = Buffer::<0xc00>::zeroed();
        let colors = [1i32, 4, 8, 12];
        let a = colors[i];
        let b = colors[(i + 1) % 4];
        p.set(0x14, s.fov);
        p.set(0x18, s.fov);
        p.set(0x2c, a);
        p.set(0x30, b);
        p.set(0x34, a);
        if s.title == "haloreach" {
            p.set(0x98, 0xca + a);
            p.set(0x9c, 0xca + b);
        }
        p.set(0x1b5, 4u8);
        p.set(0x1b6, 4u8);
        p.set(0x1d8, 1u8);
        p.set(0x1b8, 0.10f32);
        p.set(0x1bc, 0.12f32);
        p.set(0x1c0, 1.0f32);
        p.set(0x1c4, 1.0f32);
        p.set(
            0xa5c,
            if s.muted {
                0.0
            } else {
                f32::from(s.volume) * 0.01
            },
        );
        p.set(0xa60, if s.muted { 0.0f32 } else { 0.65 });
        p.set(0xa64, if s.muted { 0.0f32 } else { 1.0 });
        // Game threads keep these addresses for the lifetime of the process.
        Box::into_raw(p) as usize
    })
}
fn build(s: &Settings, access: Object) -> (Box<Setup>, bool) {
    let mut opt = Setup::zeroed();
    let id = MapId::level(s.map);
    opt.set(0, 0x0308u16);
    opt.set(2, 0x18u8);
    opt.set(3, 16u8);
    opt.set(4, 3u8);
    opt.set(10, 60u8);
    opt.set(0xc, s.mode);
    opt.set(0x10, id.index);
    opt.set(0x14, id);
    if (s.mode == 1 && s.title != "halo2") || (s.mode == 2 && s.title == "halo4") {
        opt.set(0x24, MapId::CAMPAIGN);
    }
    opt.set(0x34, s.difficulty);
    opt.set(0x3c, s.insertion);
    opt.set(0x44, s.mission as u16);
    opt.set(
        0x50,
        if s.seed != 0 {
            s.seed
        } else {
            (unsafe { GetTickCount64() }) | 1u64
        },
    );
    opt.set(0x58, MCH);
    opt.set(0x60, MCH);
    opt.set(0xe8, 1i32);
    opt.set(0x2f0, s.seats as u32);
    for i in 0..16 {
        let at = 0xf0 + 0x20 * i;
        if i < s.seats {
            opt.set(at, LOCAL + i as u64);
            opt.set(at + 8, MCH);
        }
        opt.set(at + 16, s.team(i));
        opt.set(at + 20, if i < s.seats { s.seats as i32 } else { 0 });
        opt.set(at + 24, if i < s.seats { 0i32 } else { -1 });
        opt.set(at + 28, -1i32);
    }
    if !s.variant.is_empty() {
        let src = read_asset(&format!("{}/{}", s.title, s.variant));
        let obj = access.parse(&src, false);
        if obj.0.is_null() {
            fail!(36, "Rejected game variant {}", s.variant)
        }
        call!(obj,7,(Ptr)->(),opt.ptr());
        note!("Game variant {}, type {}", s.variant, opt.word(0x300));
    }
    if s.classic() {
        note!(
            "Legacy header game={} map={} index={} slots={}/{}",
            opt.word(0xc),
            opt.word(0x10),
            opt.word(0x14),
            opt.word(0xe8),
            opt.word(0x2f0)
        );
        opt.set(0xc, s.mode);
        opt.set(0x10, id.index);
        opt.set(0x14, id);
    }
    let mut editor = false;
    if s.mode == 3 && !s.classic() {
        let personal = s.layout.starts_with("Creations/");
        let src;
        let obj = if s.layout.is_empty() {
            Object(call!(access,2,(*const MapId)->Ptr,&id))
        } else {
            let path = if personal {
                if !s.valid_creation(&s.layout) {
                    fail!(37, "Invalid saved layout name")
                }
                format!(r"C:\Couch\{}", s.layout)
            } else {
                format!("{}/{}", s.title, s.layout)
            };
            src = read_asset(&path);
            access.parse(&src, true)
        };
        if obj.0.is_null() {
            fail!(37, "Rejected map {}", id.index)
        }
        if personal && obj.map() != Some(s.map) {
            fail!(37, "Saved layout is for another level")
        }
        editor = opt.word(0x300) == if s.title == "halo3" { 5 } else { 1 };
        call!(obj,7,(Ptr)->(),opt.ptr());
        note!(
            "Map variant {}, layout {}",
            id.index,
            if s.layout.is_empty() {
                "default"
            } else {
                &s.layout
            }
        );
    }
    (opt, editor)
}
impl Object {
    fn parse(self, data: &[u8], map: bool) -> Self {
        Self(call!(self,if map{1}else{4},(*const u8,u32)->Ptr,data.as_ptr(),data.len() as u32))
    }
    pub fn map(self) -> Option<i32> {
        let p = call!(self,13,()->*const MapId);
        if p.is_null() {
            return None;
        }
        Some(unsafe { (*p).index })
    }
    pub fn serialized(self) -> Option<Vec<u8>> {
        let mut ptr = null();
        let mut length = 0;
        let written = call!(self,8,(*mut *const u8,*mut u32)->u8,&mut ptr,&mut length);
        if written == 0 || ptr.is_null() || !(64..=(4 << 20)).contains(&length) {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(ptr, length as usize) }.to_vec())
    }
    pub fn send(self, verb: i32) {
        call!(self,3,(i32,Ptr)->(),verb,null_mut());
    }
}

pub fn start(module: HMODULE, host: Ptr) -> (Object, HANDLE) {
    let g = game();
    let s = &g.s;
    let display = &g.screen;
    let (opts, editor) = build(s, data_access(module));
    g.editor.store(editor, std::sync::atomic::Ordering::Release);
    let engine = construct(module, c"CreateGameEngine", "Engine");
    let (dev, ctx, chain) = (
        display.dev.as_raw(),
        display.ctx.as_raw(),
        display.chain.as_raw(),
    );
    call!(engine,1,(Ptr,Ptr,Ptr,Ptr)->(),dev,ctx,chain,if s.classic(){chain}else{null_mut()});
    note!("Graphics bound");
    if s.classic() {
        call!(engine,4,(Ptr)->(),dev);
        note!("Common resources requested");
        call!(engine,5,(i32)->(),-1);
        note!("Level prepared");
    }
    let options = Box::into_raw(opts).cast::<c_void>();
    let thread = HANDLE(call!(engine,2,(Ptr,Ptr)->Ptr,host,options));
    if thread.is_invalid() {
        fail!(6, "Starting the engine")
    }
    note!("Engine thread started");
    (engine, thread)
}

fn field(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let mut n = 0;
    while n < 1024 && unsafe { *text.add(n) } != 0 {
        n += 1
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, n) })
        .chars()
        .map(|v| if v < ' ' { ' ' } else { v })
        .collect()
}
pub fn catalog(module: HMODULE, s: &Settings) -> std::io::Result<()> {
    let data = data_access(module);
    let mut out = BufWriter::new(File::create(format!(r"C:\Couch\catalog-{}.tsv", s.title))?);
    let (mut accepted, mut rejected) = (0, 0);
    for group in [
        "game_variants",
        "hopper_game_variants",
        "spops_variants",
        "map_variants",
        "hopper_map_variants",
    ] {
        let map = group.contains("map_variants");
        let Ok(files) = fs::read_dir(format!("{}/{group}", s.title)) else {
            continue;
        };
        let mut files = files.collect::<Result<Vec<_>, _>>()?;
        files.sort_by_key(|e| e.file_name().to_ascii_lowercase());
        for f in files {
            let name = f.file_name().to_string_lossy().into_owned();
            if !f.file_type()?.is_file()
                || !name
                    .to_ascii_lowercase()
                    .ends_with(if map { ".mvar" } else { ".bin" })
            {
                continue;
            }
            let bytes = read_asset(&format!("{}/{group}/{name}", s.title));
            let obj = data.parse(&bytes, map);
            if obj.0.is_null() {
                rejected += 1;
                note!("Rejected {group}/{name}");
                continue;
            }
            let mut buf = Setup::zeroed();
            call!(obj,7,(Ptr)->(),buf.ptr());
            let title = field(call!(obj,1,()->*const u16));
            let desc = field(call!(obj,3,()->*const u16));
            let kind = if map {
                obj.map().unwrap_or(-1)
            } else {
                buf.word(0x300)
            };
            write!(out, "{group}/{name}\t{kind}\t{title}\t{desc}\t")?;
            for byte in &buf.0[0x300..0x330] {
                write!(out, "{byte:02x}")?;
            }
            writeln!(out)?;
            out.flush()?;
            call!(obj,0,()->());
            accepted += 1;
        }
    }
    note!("Indexed {accepted} files, {rejected} rejected");
    Ok(())
}
