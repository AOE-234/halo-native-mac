//! Version 70's classic start sequence (referee/host/src/engine.rs).
//! The owner of the match must supply the common host, install callbacks::install
//! and keep the block alive even after the first worker returns. In campaign
//! that worker may have started only the movie renderer.
use hn_abi::{
    GuestCtx, HostError, HostResult, ImageLoader,
    services::{GraphicsObjects, MatchOptions},
};
use hn_mcc::{BLOCK_SIZE, Table};

pub struct Start<'a> {
    pub options: &'a MatchOptions,
    pub settings: &'a Table,
    pub seed: u64,
    pub variant: Option<&'a [u8]>,
    pub graphics: GraphicsObjects,
    pub host: u64,
    pub block: *mut [u8; BLOCK_SIZE],
}
pub struct Started {
    pub engine: u64,
    pub first_thread: u64,
}

fn graphics(
    g: GraphicsObjects,
    mut send: impl FnMut(u64, &[u64]) -> HostResult<u64>,
) -> HostResult<()> {
    send(1, &[g.device, g.context, g.swap_chain, g.swap_chain])?;
    send(4, &[g.device])?;
    send(5, &[u32::MAX as u64])?;
    Ok(())
}
/// # Safety
/// The caller holds the turn on an initialized game thread. The engine is
/// loaded at slot ten. All addresses belong to this match and the options
/// block is writable, 64-byte aligned and exclusively held until start.
pub unsafe fn start(
    ctx: *mut GuestCtx,
    images: &dyn ImageLoader,
    s: Start<'_>,
) -> HostResult<Started> {
    let spec = crate::mcc_host::LaunchSpec {
        options: s.options,
        header: crate::header(s.options, s.settings, s.seed)?,
    };
    let game = unsafe { spec.prepare(ctx, images, s.graphics, s.host, s.block.cast(), s.variant)? };
    let first_thread = unsafe { game.run(s.graphics, s.host, s.block as u64)? };
    Ok(Started {
        engine: game.address,
        first_thread,
    })
}

pub(crate) fn launch(
    g: GraphicsObjects,
    host: u64,
    block: u64,
    mut method: impl FnMut(u64, &[u64]) -> HostResult<u64>,
) -> HostResult<u64> {
    graphics(g, &mut method)?;
    let thread = method(2, &[host, block])?;
    if matches!(thread, 0 | u64::MAX) {
        return Err(HostError("Halo 2 could not start".into()));
    }
    Ok(thread)
}
#[test]
fn both_renderers() {
    let mut seen = Vec::new();
    graphics(
        GraphicsObjects {
            device: 10,
            context: 20,
            swap_chain: 30,
        },
        |i, args| {
            seen.push((i, args.to_vec()));
            Ok(0)
        },
    )
    .unwrap();
    assert_eq!(
        seen,
        [
            (1, vec![10, 20, 30, 30]),
            (4, vec![10]),
            (5, vec![u32::MAX as u64])
        ]
    );
}
