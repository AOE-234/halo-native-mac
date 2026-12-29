//! Version 70's classic start sequence (referee/host/src/engine.rs): which methods of the engine are called, and with
//! what. The block, the common host and the callbacks are the business of the shared host (`hn-mcc`).
use hn_abi::{HostError, HostResult, services::GraphicsObjects};

fn graphics(
    g: GraphicsObjects,
    mut send: impl FnMut(u64, &[u64]) -> HostResult<u64>,
) -> HostResult<()> {
    send(1, &[g.device, g.context, g.swap_chain, g.swap_chain])?;
    send(4, &[g.device])?;
    send(5, &[u32::MAX as u64])?;
    Ok(())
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
