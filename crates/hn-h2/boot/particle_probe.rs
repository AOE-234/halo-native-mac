//! Exercise the already archived native kernel, with the analytic test
//! controls from hn-h2/src/gpu.rs. This is not an in-game particle capture.
use hn_h2::particles::{STRIDE, templates, vertices};
use hn_metal::{Device, Res};
use objc2::runtime::ProtocolObject;
use objc2_metal::*;

pub fn verify(
    dev: &Device,
    state: &ProtocolObject<dyn MTLComputePipelineState>,
    domain: u32,
) -> Res<()> {
    let queue = dev.newCommandQueue().ok_or("no particle queue")?;
    let tex = |format| {
        let d = MTLTextureDescriptor::new();
        unsafe {
            d.setWidth(1);
            d.setHeight(1);
        }
        d.setPixelFormat(format);
        d.setUsage(MTLTextureUsage::ShaderRead);
        dev.newTextureWithDescriptor(&d).ok_or("particle texture")
    };
    let mask = tex(MTLPixelFormat::RGBA8Uint)?;
    let atlas = tex(MTLPixelFormat::R32Float)?;
    let smp = dev
        .newSamplerStateWithDescriptor(&MTLSamplerDescriptor::new())
        .ok_or("particle sampler")?;
    let sizes = [
        10 * 3 * 7 * 16,
        10 * STRIDE * 16,
        112,
        32 * 80,
        4096,
        10 * STRIDE * 7 * 16,
        10 * 16,
    ];
    let buffers = sizes
        .into_iter()
        .map(|n| {
            dev.newBufferWithLength_options(n, MTLResourceOptions::StorageModeShared)
                .ok_or("particle buffer")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ptr = |i: usize| buffers[i].contents().as_ptr().cast::<[f32; 4]>();
    let weights = templates();
    // SAFETY: all controls and resources are owned here. The single shadow
    // has no splits. Off-atlas coordinates avoid reading a texel of the mask.
    unsafe {
        ptr(4).write([1., 0., 0., 0.]);
        ptr(4).add(1).write([0.125, 0.25, 0.5, 1.]);
        ptr(1).copy_from_nonoverlapping(weights.as_ptr(), weights.len());
        for n in 0..10 {
            for corner in 0..3 {
                let p = ptr(0).add((3 * n + corner) * 7);
                p.add(2).write([n as f32, 0., 0., 0.]);
                p.add(5).write([0.25, 0.5, 0.75, 0.]);
                let mut w = [2., 2., 2., 1.];
                w[corner] += 1.;
                p.add(6).write(w);
            }
        }
        ptr(2).write([0.25, 0., 0., 0.]);
        for i in 0..4 {
            let mut row = [0.; 4];
            row[i] = 1.;
            ptr(2).add(i + 1).write(row);
        }
        ptr(2).cast::<u32>().add(22).write(domain);
        ptr(2).cast::<u32>().add(23).write(domain);
    }
    let cmd = queue.commandBuffer().ok_or("particle commands")?;
    let enc = cmd.computeCommandEncoder().ok_or("particle encoder")?;
    enc.setComputePipelineState(state);
    // SAFETY: the seven buffers, textures, sampler and grid correspond
    // exactly to particles.metal. The command finishes before they drop.
    unsafe {
        for (i, b) in buffers.iter().enumerate() {
            enc.setBuffer_offset_atIndex(Some(b), 0, i);
        }
        enc.setTexture_atIndex(Some(&mask), 0);
        enc.setTexture_atIndex(Some(&atlas), 1);
        enc.setSamplerState_atIndex(Some(&smp), 0);
    }
    enc.dispatchThreads_threadsPerThreadgroup(
        MTLSize {
            width: STRIDE,
            height: 10,
            depth: 1,
        },
        MTLSize {
            width: 32,
            height: 1,
            depth: 1,
        },
    );
    enc.endEncoding();
    cmd.commit();
    cmd.waitUntilCompleted();
    if cmd.status() != MTLCommandBufferStatus::Completed {
        return Err("particle dispatch failed".into());
    }
    for n in 0..10 {
        let expected = vertices(n);
        let draw = unsafe { ptr(6).cast::<[u32; 4]>().add(n).read() };
        if draw != [expected.len() as u32, 1, (n * STRIDE) as u32, 0] {
            return Err(format!("particle count at {n}"));
        }
        for (i, b) in expected.iter().enumerate() {
            let v = unsafe { ptr(5).add((n * STRIDE + i) * 7) };
            let clip = unsafe { v.read() };
            let light = unsafe { v.add(6).read() };
            let want = if domain == 0 {
                [0.25, 0.5, 0.75, 0.]
            } else {
                [0.375, 0.75, 1.25, 0.]
            };
            let close = |x: f32| x.abs() < 1e-5;
            if !(0..3).all(|k| {
                close(clip[k] - (2. + b[k] - if k == 0 { domain as f32 * 0.25 } else { 0. }))
            }) || !(0..4).all(|k| close(light[k] - want[k]))
            {
                return Err(format!(
                    "particle mismatch mode {domain}, row {n}, vertex {i}"
                ));
            }
        }
    }
    Ok(())
}
