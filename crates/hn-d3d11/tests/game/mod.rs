//! Stands in for the game: calls every method through the object's table, with arguments in Intel registers and on a game
//! stack, as converted code does. Method numbers are written down from the Windows headers, not taken from our tables.
#![allow(dead_code)]
use hn_abi::{D3D11Backend, GuestCtx, GuestFn, ShaderArchive, call_guest, services::Frame};
use hn_d3d11::{
    Direct3D, PresentWith,
    abi::*,
    archive::{Bindings, Prebuilt},
    com::GameSide,
};
use std::{
    path::PathBuf,
    ptr::NonNull,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

/// `ID3D11Device`
pub mod dev {
    pub const BUFFER: usize = 3;
    pub const TEXTURE_2D: usize = 5;
    pub const TEXTURE_3D: usize = 6;
    pub const SHADER_VIEW: usize = 7;
    pub const UNORDERED_VIEW: usize = 8;
    pub const TARGET_VIEW: usize = 9;
    pub const DEPTH_VIEW: usize = 10;
    pub const INPUT_LAYOUT: usize = 11;
    pub const VERTEX_SHADER: usize = 12;
    pub const PIXEL_SHADER: usize = 15;
    pub const HULL_SHADER: usize = 16;
    pub const COMPUTE_SHADER: usize = 18;
    pub const BLEND: usize = 20;
    pub const DEPTH_STENCIL: usize = 21;
    pub const RASTERIZER: usize = 22;
    pub const SAMPLER: usize = 23;
    pub const QUERY: usize = 24;
    pub const PREDICATE: usize = 25;
    pub const CHECK_FORMAT: usize = 29;
    pub const FEATURE_LEVEL: usize = 37;
    pub const IMMEDIATE_CONTEXT: usize = 40;
}
/// `ID3D11DeviceContext`
pub mod ctx {
    pub const VS_CONSTANTS: usize = 7;
    pub const PS_VIEWS: usize = 8;
    pub const PS_SHADER: usize = 9;
    pub const PS_SAMPLERS: usize = 10;
    pub const VS_SHADER: usize = 11;
    pub const DRAW_INDEXED: usize = 12;
    pub const DRAW: usize = 13;
    pub const MAP: usize = 14;
    pub const UNMAP: usize = 15;
    pub const PS_CONSTANTS: usize = 16;
    pub const INPUT_LAYOUT: usize = 17;
    pub const VERTEX_BUFFERS: usize = 18;
    pub const INDEX_BUFFER: usize = 19;
    pub const DRAW_INDEXED_INSTANCED: usize = 20;
    pub const DRAW_INSTANCED: usize = 21;
    pub const TOPOLOGY: usize = 24;
    pub const VS_VIEWS: usize = 25;
    pub const VS_SAMPLERS: usize = 26;
    pub const BEGIN: usize = 27;
    pub const END: usize = 28;
    pub const GET_DATA: usize = 29;
    pub const PREDICATION: usize = 30;
    pub const TARGETS: usize = 33;
    pub const BLEND: usize = 35;
    pub const DEPTH_STENCIL: usize = 36;
    pub const DISPATCH: usize = 41;
    pub const RASTERIZER: usize = 43;
    pub const VIEWPORTS: usize = 44;
    pub const SCISSORS: usize = 45;
    pub const COPY_REGION: usize = 46;
    pub const COPY: usize = 47;
    pub const UPDATE: usize = 48;
    pub const CLEAR_TARGET: usize = 50;
    pub const CLEAR_DEPTH: usize = 53;
    pub const MIN_LOD: usize = 55;
    pub const GET_MIN_LOD: usize = 56;
    pub const HS_SHADER: usize = 60;
    pub const DS_SHADER: usize = 64;
    pub const CS_VIEWS: usize = 67;
    pub const CS_WRITABLE: usize = 68;
    pub const CS_SHADER: usize = 69;
    pub const CS_SAMPLERS: usize = 70;
    pub const CS_CONSTANTS: usize = 71;
    pub const CLEAR_STATE: usize = 110;
    pub const FLUSH: usize = 111;
}
pub const ADD_REF: usize = 1;
pub const RELEASE: usize = 2;

pub struct Game {
    registers: Box<GuestCtx>,
    stack: Vec<u64>,
    pub layer: Direct3D,
    pub device: u64,
    pub context: u64,
    pub chain: u64,
}
// SAFETY: one thread at a time uses it, as the turn makes sure in the app.
unsafe impl Send for Game {}

/// The part of `hn-image` and `hn-win32` this needs: a method's address is that of its function, and memory is macOS's.
pub fn game_side() -> GameSide {
    GameSide {
        address_of: Box::new(|f| f.call as usize as u64),
        allocate: Box::new(|len| {
            // SAFETY: new memory, wherever macOS likes.
            let at = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANON,
                    -1,
                    0,
                )
            };
            if at == libc::MAP_FAILED {
                return Err(hn_abi::HostError(format!("no {len} bytes")));
            }
            Ok(NonNull::new(at.cast()).expect("not null"))
        }),
        free: Box::new(|at, len| {
            // SAFETY: it came from `allocate` with this length.
            unsafe { libc::munmap(at.as_ptr().cast(), len) };
        }),
        blocking: Box::new(|f| f()),
        call: Box::new(|ctx, function, args| {
            // SAFETY: here every address is that of a function.
            unsafe { call_guest(ctx, std::mem::transmute::<u64, GuestFn>(function), args) }
        }),
    }
}

/// Where Step 0's archive lies: `HN_ARCHIVE_DIR`, or this Mac's build folder.
pub fn archive_dir() -> PathBuf {
    let usual = concat!(
        env!("HOME"),
        "/Desktop/Projects/halo-native/build/step0-shaders-2b"
    );
    std::env::var_os("HN_ARCHIVE_DIR").map_or(usual.into(), PathBuf::from)
}

pub fn open_archive(dir: &std::path::Path) -> Result<Prebuilt, String> {
    Prebuilt::open(
        &dir.join("pipelines.json"),
        &dir.join("out/real/resolved.json"),
        &dir.join("out/real/all/pipelines.mtl4archive"),
    )
}

/// Every picture that was presented.
pub static SEEN: Mutex<Vec<Seen>> = Mutex::new(vec![]);
pub struct Seen {
    pub allocation: usize,
    pub number: u64,
    pub step: u64,
    pub size: (u32, u32),
    pub pixel: [u8; 4],
}

impl Game {
    pub fn start<A: ShaderArchive + Bindings + 'static>(
        archive: A,
        size: (u32, u32),
        look: fn(&Frame) -> [u8; 4],
    ) -> Result<Self, String> {
        let archive: &'static A = Box::leak(Box::new(archive));
        let layer = Direct3D::new(game_side(), archive).map_err(|e| e.0)?;
        let presenter = Box::leak(Box::new(PresentWith(move |f: Frame| {
            let seen = Seen {
                allocation: f.texture.as_ptr() as usize,
                number: f.number,
                step: f.game_step,
                size: (f.width, f.height),
                pixel: look(&f),
            };
            SEEN.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(seen);
            Ok(())
        })));
        let o = layer
            .create(size.0, size.1, archive, presenter)
            .map_err(|e| e.0)?;
        Ok(Self {
            registers: Box::default(),
            stack: vec![0; 1 << 17],
            layer,
            device: o.device,
            context: o.context,
            chain: o.swap_chain,
        })
    }

    /// Method number `n` of an object. `float` goes in the register that belongs to its place, counted with `this`.
    pub fn call(
        &mut self,
        object: u64,
        n: usize,
        args: &[u64],
        float: Option<(usize, f32)>,
    ) -> u64 {
        let mut all = vec![object];
        all.extend(args);
        // SAFETY: the object starts with the address of its table, whose entries are functions; the stack is ours.
        unsafe {
            let table = *(object as *const *const u64);
            let function: GuestFn = std::mem::transmute(*table.add(n));
            if let Some((place, v)) = float {
                assert!((1..4).contains(&place));
                all[place] = u64::MAX; // the ordinary register holds anything
                self.registers.xmm[place] = hn_abi::Xmm::from_f32(v);
            }
            self.registers.rsp = self.stack.as_ptr_range().end as u64 - 4096;
            call_guest(&raw mut *self.registers, function, &all)
        }
    }
    /// A function that no table of the shared layer has.
    pub fn call_function(&mut self, function: GuestFn, args: &[u64]) -> u64 {
        self.registers.rsp = self.stack.as_ptr_range().end as u64 - 4096;
        // SAFETY: a host function, with the stack ours.
        unsafe { call_guest(&raw mut *self.registers, function, args) }
    }
    /// What the last method gave back, if that was a float.
    pub fn float(&self) -> f32 {
        f32::from_bits(self.registers.xmm[0].0[0] as u32)
    }
    pub fn context(&mut self, n: usize, args: &[u64]) -> u64 {
        self.call(self.context, n, args, None)
    }
    /// A `Create` method: its description, whatever comes between, and the new object.
    pub fn create(&mut self, n: usize, args: &[u64]) -> u64 {
        let mut out = 0u64;
        let mut all = args.to_vec();
        all.push(room(&mut out));
        assert_eq!(
            self.call(self.device, n, &all, None) as u32,
            S_OK,
            "device method {n}"
        );
        assert_ne!(out, 0);
        out
    }
    pub fn release(&mut self, object: u64) -> u32 {
        self.call(object, RELEASE, &[], None) as u32
    }

    pub fn buffer(&mut self, desc: BufferDesc, data: Option<&[u8]>) -> u64 {
        let d = data.map(|d| {
            assert_eq!(d.len(), desc.bytes as usize);
            SubresourceData {
                data: d.as_ptr() as u64,
                row: 0,
                slice: 0,
            }
        });
        self.create(dev::BUFFER, &[at(&desc), d.as_ref().map_or(0, at)])
    }
    /// A buffer the processor can read, with what another one holds.
    pub fn read_buffer(&mut self, from: u64, len: u32) -> Vec<u8> {
        let to = self.buffer(
            BufferDesc {
                usage: STAGING,
                cpu: 0x20000,
                ..buffer(len, 0)
            },
            None,
        );
        self.context(ctx::COPY, &[to, from]);
        let m = self.map(to, 0, MAP_READ);
        // SAFETY: mapped memory as long as the buffer.
        let bytes =
            unsafe { std::slice::from_raw_parts(m.data as *const u8, len as usize) }.to_vec();
        self.context(ctx::UNMAP, &[to, 0]);
        self.release(to);
        bytes
    }
    pub fn map(&mut self, resource: u64, part: u32, mode: u32) -> Mapped {
        let mut m = Mapped {
            data: 0,
            row: 0,
            slice: 0,
        };
        let hr = self.context(
            ctx::MAP,
            &[resource, part.into(), mode.into(), 0, room(&mut m)],
        );
        assert_eq!((hr as u32, m.data % 16), (S_OK, 0));
        m
    }
    /// Map, write, unmap.
    pub fn write(&mut self, buffer: u64, mode: u32, offset: usize, data: &[u8]) {
        let m = self.map(buffer, 0, mode);
        // SAFETY: the caller stays inside the buffer.
        unsafe {
            (m.data as *mut u8)
                .add(offset)
                .copy_from_nonoverlapping(data.as_ptr(), data.len())
        };
        self.context(ctx::UNMAP, &[buffer, 0]);
    }
    /// One part of a texture as the game sees it, rows packed: `lines` rows of `row` bytes.
    pub fn read_texture(
        &mut self,
        from: u64,
        desc: Texture2DDesc,
        part: u32,
        row: usize,
        lines: usize,
    ) -> Vec<u8> {
        let staging = Texture2DDesc {
            usage: STAGING,
            bind: 0,
            cpu: 0x20000,
            misc: 0,
            ..desc
        };
        let to = self.create(dev::TEXTURE_2D, &[at(&staging), 0]);
        self.context(ctx::COPY, &[to, from]);
        let m = self.map(to, part, MAP_READ);
        let line = |n: usize| {
            // SAFETY: mapped memory with rows of at least `row` bytes.
            unsafe {
                std::slice::from_raw_parts((m.data as *const u8).add(n * m.row as usize), row)
            }
        };
        let bytes = (0..lines).flat_map(line).copied().collect();
        self.context(ctx::UNMAP, &[to, part.into()]);
        self.release(to);
        bytes
    }
}

pub fn at<T: ?Sized>(v: &T) -> u64 {
    std::ptr::from_ref(v).cast::<()>().expose_provenance() as u64
}
/// Where the method writes an answer.
pub fn room<T>(v: &mut T) -> u64 {
    std::ptr::from_mut(v).expose_provenance() as u64
}
pub fn buffer(bytes: u32, bind: u32) -> BufferDesc {
    BufferDesc {
        bytes,
        usage: DEFAULT,
        bind,
        cpu: 0,
        misc: 0,
        stride: 0,
    }
}
pub fn dynamic(bytes: u32, bind: u32) -> BufferDesc {
    BufferDesc {
        usage: DYNAMIC,
        cpu: 0x10000,
        ..buffer(bytes, bind)
    }
}
pub fn texture(width: u32, height: u32, format: u32, bind: u32) -> Texture2DDesc {
    Texture2DDesc {
        width,
        height,
        mips: 1,
        array: 1,
        format,
        samples: 1,
        quality: 0,
        usage: DEFAULT,
        bind,
        cpu: 0,
        misc: 0,
    }
}

/// The one game of a test program: tests take turns with it.
pub fn shared(look: fn(&Frame) -> [u8; 4]) -> MutexGuard<'static, Game> {
    static GAME: OnceLock<Mutex<Game>> = OnceLock::new();
    let start = || {
        let archive = open_archive(&archive_dir()).expect("Step 0's archive");
        assert!(archive.missing.is_empty(), "{:?}", archive.missing);
        Mutex::new(Game::start(archive, (64, 32), look).expect("Direct3D"))
    };
    GAME.get_or_init(start)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}
