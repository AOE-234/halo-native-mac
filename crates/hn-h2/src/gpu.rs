//! Headless test of the exact metallib just made by H2.zsh. No game or display.
use crate::particles::{STRIDE, templates, vertices};
use objc2::AnyThread;
use objc2_foundation::{NSString, NSURL};
use objc2_metal::*;

#[test]
#[ignore = "needs HN_PARTICLES and HN_PARTICLES_SHA, the metallib made by H2.zsh"]
fn expand_both_domains() {
    let file = std::env::var_os("HN_PARTICLES").expect("HN_PARTICLES");
    let path = std::path::Path::new(&file);
    let digest =
        hn_shaders::sha256::Digest::parse(&std::env::var("HN_PARTICLES_SHA").unwrap()).unwrap();
    hn_shaders::sha256::confirm_file(path, digest).unwrap();
    let dev = MTLCreateSystemDefaultDevice().unwrap();
    let url =
        NSURL::initFileURLWithPath(NSURL::alloc(), &NSString::from_str(path.to_str().unwrap()));
    let lib = dev.newLibraryWithURL_error(&url).unwrap();
    let kernel = lib
        .newFunctionWithName(&NSString::from_str("h2_particles"))
        .unwrap();
    let state = dev
        .newComputePipelineStateWithFunction_error(&kernel)
        .unwrap();
    let queue = dev.newCommandQueue().unwrap();
    let buf = |n| {
        dev.newBufferWithLength_options(n, MTLResourceOptions::StorageModeShared)
            .unwrap()
    };
    let tex = |format| {
        let d = MTLTextureDescriptor::new();
        unsafe {
            d.setWidth(1);
            d.setHeight(1);
        }
        d.setPixelFormat(format);
        d.setUsage(MTLTextureUsage::ShaderRead);
        dev.newTextureWithDescriptor(&d).unwrap()
    };
    let mask = tex(MTLPixelFormat::RGBA8Uint);
    let atlas = tex(MTLPixelFormat::R32Float);
    let smp = dev
        .newSamplerStateWithDescriptor(&MTLSamplerDescriptor::new())
        .unwrap();
    let buffers = [
        buf(10 * 3 * 7 * 16),
        buf(10 * STRIDE * 16),
        buf(112),
        buf(32 * 80),
        buf(4096),
        buf(10 * STRIDE * 7 * 16),
        buf(10 * 16),
    ];
    let ptr = |i: usize| buffers[i].contents().as_ptr().cast::<[f32; 4]>();
    let weights = templates();
    // SAFETY: all buffers are newly allocated shared storage. Three controls
    // per patch, seven float4 attributes per control. No encoder is active.
    unsafe {
        // Test one directional light with unit attenuation and no shadow splits.
        ptr(4).write([1., 0., 0., 0.]);
        ptr(4).add(1).write([0.125, 0.25, 0.5, 1.]);
        ptr(1).copy_from_nonoverlapping(weights.as_ptr(), weights.len());
        for n in 0..10 {
            for corner in 0..3 {
                let point = ptr(0).add((3 * n + corner) * 7);
                point.write([0.25, 0.5, 1., 1.]);
                point.add(2).write([n as f32, 0., 0., 0.]);
                point.add(5).write([0.25, 0.5, 0.75, 0.]);
                // Beyond the index texture, so the dynamic mask is empty.
                let mut w = [2., 2., 2., 1.];
                w[corner] += 1.;
                point.add(6).write(w);
            }
        }
        for i in 0..4 {
            let mut row = [0.; 4];
            row[i] = 1.;
            ptr(2).add(i + 1).write(row);
        }
    }
    for domain in [0u32, 1] {
        unsafe {
            ptr(2).cast::<u32>().add(22).write(domain);
            ptr(2).cast::<u32>().add(23).write(domain);
            ptr(2).write([0.25, 0., 0., 0.]);
        }
        let cmd = queue.commandBuffer().unwrap();
        let enc = cmd.computeCommandEncoder().unwrap();
        enc.setComputePipelineState(&state);
        // SAFETY: indices, resource types, sizes and dispatch match particles.metal.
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
        assert_eq!(cmd.status(), MTLCommandBufferStatus::Completed);
        for n in 0..10 {
            let expected = vertices(n);
            // SAFETY: the command completed, and all reads are within the two output buffers.
            let draw = unsafe { ptr(6).cast::<[u32; 4]>().add(n).read() };
            assert_eq!(draw, [expected.len() as u32, 1, (n * STRIDE) as u32, 0]);
            for (i, b) in expected.iter().enumerate() {
                let v = unsafe { ptr(5).add((n * STRIDE + i) * 7) };
                let clip = unsafe { v.read() };
                for k in 0..3 {
                    let offset = if k == 0 { domain as f32 * 0.25 } else { 0. };
                    assert!((clip[k] - (2. + b[k] - offset)).abs() < 1e-5);
                }
                let light = unsafe { v.add(6).read() };
                for (got, want) in light.into_iter().zip(if domain == 0 {
                    [0.25, 0.5, 0.75, 0.]
                } else {
                    [0.375, 0.75, 1.25, 0.]
                }) {
                    assert!((got - want).abs() < 1e-5);
                }
            }
        }
    }
}
