//! Version 70 transport shared by the two classic titles. Keep the common
//! MCC host (including its private words after the table) at its original
//! address so its events, fonts, input and session callbacks retain their owner.
use hn_abi::{
    GuestCtx, HostError, HostResult, ImageLoader, InputHost, call_guest,
    services::{GraphicsObjects, MatchOptions, PadState},
};
use hn_mcc::{BLOCK_SIZE, Engine, Table, options};
use std::sync::atomic::{AtomicBool, Ordering};

use super::{BASE, detach, install, launch};

/// The engine-visible prefix of the common host. The events object returned
/// by slot 10 is unchanged (its GUID is slot 147).
#[repr(C)]
pub struct Interface {
    pub table: u64,
    pub methods: [u64; 256],
}
const _: () = assert!(size_of::<Interface>() == 257 * 8);

/// Allocate once in game memory for the match. Alignment padding after the
/// payload is outside the 0x2bf30 bytes read by the engine.
#[repr(C, align(64))]
pub struct StartOptions {
    pub bytes: [u8; BLOCK_SIZE],
}

pub struct LaunchSpec<'a> {
    pub(crate) options: &'a MatchOptions,
    pub(crate) header: [u8; 0x300],
}

/// Use the resolved clock seed when the match does not specify one.
pub fn launch_spec<'a>(
    o: &'a MatchOptions,
    table: &Table,
    clock_seed: u64,
) -> HostResult<LaunchSpec<'a>> {
    options::check(&crate::RULES, o, table)?;
    if o.layout.is_some() {
        return Err(HostError("neither classic game takes layouts".into()));
    }
    let seed = o.seed.unwrap_or(clock_seed | 1);
    Ok(LaunchSpec {
        options: o,
        header: options::header(&crate::RULES, o, table, seed),
    })
}

/// Pass this as Parts.input when the app offers a separate graphics button.
/// The normal controller's View/Back already goes through slots 36 and 37.
/// Let the game detect the edge and choose the renderer. Never send a second
/// engine command, or turn a multiplayer scoreboard press into a toggle.
pub struct ViewInput {
    input: &'static dyn InputHost,
    held: AtomicBool,
}
impl ViewInput {
    pub fn set_view_held(&self, held: bool) {
        self.held.store(held, Ordering::Release);
    }
}
impl InputHost for ViewInput {
    fn pad(&self, player: usize) -> Option<PadState> {
        let mut pad = self.input.pad(player);
        if player == 0 && self.held.load(Ordering::Acquire) {
            pad.get_or_insert_default().buttons |= 0x0020;
        }
        pad
    }
    fn rumble(&self, player: usize, low: u16, high: u16) {
        self.input.rumble(player, low, high);
    }
}

/// All addresses belong to this match. The engine keeps the host and block.
pub struct Bindings<'a> {
    pub graphics: GraphicsObjects,
    pub host: *mut Interface,
    pub block: *mut StartOptions,
    pub variant: Option<&'a [u8]>,
    /// Four stable 66-byte controller maps for Halo 2 only.
    pub maps: *mut [[u8; 66]; 4],
    /// Last changes to the start options, after the rule file has written its own.
    pub extra: &'a dyn Fn(*mut u8) -> HostResult<()>,
}
pub struct Started {
    pub engine: u64,
    pub first_thread: u64,
    host: u64,
    separate_renderer: bool,
}
impl Started {
    /// Halo 2 campaign's first worker may only have started the second renderer.
    pub fn ended(&self, first_thread_done: bool, exit_reason: Option<i32>) -> bool {
        first_thread_done && (!self.separate_renderer || exit_reason.is_some_and(|n| n >= 0))
    }
    pub fn roster(&self) -> Option<i32> {
        super::roster_count(self.host)
    }
    /// # Safety
    /// Every engine thread has stopped using this host, including the second renderer.
    pub unsafe fn detach(self) {
        detach(self.host);
    }
}

/// Starts a match for [`hn_mcc::Mcc::with_classic`].
pub fn launcher(s: hn_mcc::ClassicStart<'_>) -> HostResult<hn_mcc::ClassicMatch> {
    let spec = launch_spec(s.options, s.table, s.seed)?;
    let b = Bindings {
        graphics: s.graphics,
        host: s.host as *mut _,
        block: s.block.cast(),
        variant: s.variant,
        maps: s.maps as *mut _,
        extra: s.extra,
    };
    // SAFETY: hn-mcc's own thread, host and block, all made for this match and kept as long as the program runs.
    let started = unsafe { spec.start(s.ctx, s.images, b) }?;
    Ok(hn_mcc::ClassicMatch {
        engine: started.engine,
        first_thread: started.first_thread,
        tick: super::TICK,
        ends_by_word: started.separate_renderer,
    })
}

impl LaunchSpec<'_> {
    pub fn view_input(&self, input: &'static dyn InputHost) -> Option<ViewInput> {
        (self.options.mode == 1).then(|| ViewInput {
            input,
            held: AtomicBool::new(false),
        })
    }

    /// # Safety
    /// Hold the game turn on the initialized engine thread with a valid guest
    /// stack. Supply a fresh, exclusively owned common hn-mcc host and writable
    /// storage in game memory. Keep them alive until all workers have finished.
    pub unsafe fn start(
        &self,
        ctx: *mut GuestCtx,
        images: &dyn ImageLoader,
        b: Bindings<'_>,
    ) -> HostResult<Started> {
        let host = b.host as u64;
        if b.host.is_null() || !b.host.is_aligned() || b.block.is_null() || !b.block.is_aligned() {
            return Err(HostError(
                "missing or misaligned classic host or start options".into(),
            ));
        }
        // Only borrow the table here and during installation, never during an engine call.
        unsafe {
            if (*b.host).table != std::ptr::addr_of!((*b.host).methods) as u64
                || (*b.host).methods.contains(&0)
            {
                return Err(HostError("incomplete version-70 host".into()));
            }
        }
        let block = b.block.cast::<u8>();
        let game = unsafe { self.prepare(ctx, images, b.graphics, host, block, b.variant)? };
        (b.extra)(block)?;
        // All fallible resource setup precedes dispatch to slot 2.
        unsafe {
            install(
                host,
                &mut (*b.host).methods,
                b.maps,
                self.options.players as usize,
                images,
            )?
        };
        let first_thread =
            unsafe { game.run(b.graphics, host, block as u64) }.inspect_err(|_| detach(host))?;
        Ok(Started {
            engine: game.address,
            first_thread,
            host,
            separate_renderer: super::SEPARATE_CAMPAIGN && self.options.mode == 1,
        })
    }

    /// # Safety
    /// Same as start. The caller supplies a 64-byte aligned, writable BLOCK_SIZE buffer.
    pub(crate) unsafe fn prepare(
        &self,
        ctx: *mut GuestCtx,
        images: &dyn ImageLoader,
        g: GraphicsObjects,
        host: u64,
        block: *mut u8,
        variant: Option<&[u8]>,
    ) -> HostResult<Prepared> {
        if ctx.is_null()
            || [g.device, g.context, g.swap_chain, host, block as u64].contains(&0)
            || !(block as usize).is_multiple_of(64)
            || variant.is_some() != self.options.variant.is_some()
            || variant.is_some_and(|bytes| !(1..=4 << 20).contains(&bytes.len()))
        {
            return Err(HostError(
                "incomplete classic launch or invalid rule file".into(),
            ));
        }
        // SAFETY: loaded, verified engine and the thread's own registers.
        let engine = unsafe { Engine::new(ctx, images, BASE) };
        let resolve = |obj: u64, slot: usize| -> HostResult<hn_abi::GuestFn> {
            let table = unsafe { (obj as *const *const u64).read_unaligned() };
            if table.is_null() {
                return Err(HostError("null classic method table".into()));
            }
            let address = unsafe { table.add(slot).read_unaligned() };
            images
                .function_at(address)
                .ok_or_else(|| HostError(format!("unknown classic method {slot} at {address:#x}")))
        };
        // SetLibrarySettings (three en-US rows) then CreateDataAccess, even without a rule.
        let access = engine.data_access()?;
        unsafe {
            block.write_bytes(0, BLOCK_SIZE);
            block.copy_from_nonoverlapping(self.header.as_ptr(), self.header.len());
        }
        if let Some(bytes) = variant {
            let parse = resolve(access.address, 4)?;
            let rule = unsafe {
                call_guest(
                    ctx,
                    parse,
                    &[access.address, bytes.as_ptr() as u64, bytes.len() as u64],
                )
            };
            if rule == 0 {
                return Err(HostError("classic engine rejected its rule file".into()));
            }
            let write = resolve(rule, 7)?;
            unsafe {
                call_guest(ctx, write, &[rule, block as u64]);
            }
            // Preserve every other byte the game's rule writer supplied.
            unsafe {
                block
                    .add(12)
                    .copy_from_nonoverlapping(self.header[12..36].as_ptr(), 24)
            };
        }
        let game = engine.game_engine()?.address;
        // Resolve the CE post-start message before any worker can retain the host.
        let mut methods = [None; 6];
        for slot in [1, 2, 4, 5] {
            methods[slot] = Some(resolve(game, slot)?);
        }
        if super::CE_MESSAGE {
            methods[3] = Some(resolve(game, 3)?);
        }
        Ok(Prepared {
            address: game,
            ctx,
            methods,
        })
    }
}

pub(crate) struct Prepared {
    pub(crate) address: u64,
    ctx: *mut GuestCtx,
    methods: [Option<hn_abi::GuestFn>; 6],
}
impl Prepared {
    /// # Safety
    /// The same game turn and storage as prepare, with all callbacks installed.
    pub(crate) unsafe fn run(&self, g: GraphicsObjects, host: u64, block: u64) -> HostResult<u64> {
        launch(g, host, block, |slot, args| {
            let call = self.methods[slot as usize]
                .ok_or_else(|| HostError(format!("unbound engine slot {slot}")))?;
            let mut params = [0; 5];
            params[0] = self.address;
            params[1..=args.len()].copy_from_slice(args);
            Ok(unsafe { call_guest(self.ctx, call, &params[..=args.len()]) })
        })
    }
}
