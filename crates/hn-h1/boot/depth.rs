//! CE uses D32 and Halo 2 D16 without stencil in addition to the shared D32S8 passes.
//! Partition only the warm-up work. The live archive retains every entry.
use hn_abi::pipeline::PipelineDesc;
use hn_metal::{
    Device, Res,
    archive::Archive,
    gpu::{Gpu, Texture, TextureShape},
    shapes::ShapeList,
    warmup,
};
use hn_shaders::{
    formats,
    package::{Package, Recipe},
};
use objc2::runtime::ProtocolObject;
use objc2_metal::*;
use std::collections::BTreeSet;

/// What a pass draws into: colour formats by slot (0 is an empty one), and the depth format.
type Targets = (Vec<u32>, u32);

/// Whether CE's archives are whole: its first list has nine input signatures, all of them or, where the app has only
/// `played` (bundle.zsh), none. Both have at least 129 draws of depth without stencil.
fn whole(layouts: usize, count: usize) -> bool {
    matches!(layouts, 0 | 9) && count >= 129
}

pub fn run(device: &Device, archive: &Archive, ce: bool) -> Res<usize> {
    let mut common = Vec::new();
    let mut count = 0;
    let mut layouts = 0;
    let mut own = BTreeSet::<Targets>::new();
    for package in archive.packages() {
        let mut entries = vec![];
        for e in &package.entries {
            let (
                PipelineDesc::Render(desc),
                Recipe::Render {
                    fragment,
                    colors,
                    samples,
                    ..
                },
            ) = (&e.desc, &e.recipe)
            else {
                entries.push(e.clone());
                continue;
            };
            // CE's nine input signatures have no pixel stage or attachments.
            // They must load from the archive, but have no pass to encode.
            if ce
                && desc.dsv_format == 0
                && desc.rtv_formats.is_empty()
                && desc.ps.is_none()
                && e.names.len() == 1
                && e.names[0].starts_with("layout-only-")
                && fragment.is_none()
                && colors.is_empty()
            {
                layouts += 1;
                continue;
            }
            let (depth, stencil) = formats::depth_format(desc.dsv_format)?;
            if depth == MTLPixelFormat::Invalid || stencil != MTLPixelFormat::Invalid {
                entries.push(e.clone());
                continue;
            }
            if *samples != 1 {
                return Err(format!("depth alone with {samples} samples: {desc:?}"));
            }
            own.insert((colors.iter().map(|c| c.format).collect(), depth.0 as u32));
            own.insert((vec![], depth.0 as u32));
            count += 1;
        }
        common.push(Package::new(package.functions.clone(), entries)?);
    }
    if ce && !whole(layouts, count) {
        return Err(format!(
            "expected nine or no CE layout probes and at least 129 depth-only entries, saw {layouts} and {count}"
        ));
    }
    let gpu = Gpu::new(device.clone(), ShapeList::for_packages(&common)?)?;
    let mut done = warmup::run(&gpu)?;
    let queue = device.newCommandQueue().ok_or("no warm-up queue")?;
    for (colors, depth) in &own {
        for shape in [
            (64, 64, 0, 0, false, 0.),
            (960, 360, 0, 0, false, 1.),
            (64, 64, 2, 3, false, 0.2),
            (20, 12, 0, 0, true, 0.),
        ] {
            done += passes(device, &queue, colors, *depth, shape)?;
        }
    }
    Ok(done)
}

/// Every way to keep and clear one set of targets.
fn passes(
    device: &Device,
    queue: &ProtocolObject<dyn MTLCommandQueue>,
    colors: &[u32],
    depth: u32,
    (w, h, level, slice, view, clear): (usize, usize, usize, usize, bool, f64),
) -> Res<usize> {
    let make = |format: u32| {
        let format = MTLPixelFormat(format as usize);
        let mut s = TextureShape::plain(format.into(), w << level, h << level).target();
        s.levels = level + 1;
        s.slices = slice + 1;
        if view {
            s.usage |= MTLTextureUsage::PixelFormatView;
        }
        Texture::new(device, s)
    };
    let depth = make(depth)?;
    let used = colors.iter().enumerate().filter(|(_, f)| **f != 0);
    let targets = used
        .map(|(slot, f)| make(*f).map(|t| (slot, t)))
        .collect::<Res<Vec<_>>>()?;
    for mask in 0..2u32 << targets.len() {
        let pass = MTLRenderPassDescriptor::renderPassDescriptor();
        let attach = |a: &MTLRenderPassAttachmentDescriptor, t: &Texture, bit: usize| {
            a.setTexture(Some(&t.raw));
            a.setLevel(level);
            a.setSlice(slice);
            a.setLoadAction(match mask >> bit & 1 {
                0 => MTLLoadAction::Load,
                _ => MTLLoadAction::Clear,
            });
            a.setStoreAction(MTLStoreAction::Store);
        };
        let d = pass.depthAttachment();
        d.setClearDepth(clear);
        attach(&d, &depth, targets.len());
        for (bit, (slot, target)) in targets.iter().enumerate() {
            // SAFETY: a pipeline has at most eight color targets.
            let c = unsafe { pass.colorAttachments().objectAtIndexedSubscript(*slot) };
            c.setClearColor(MTLClearColor {
                red: clear,
                green: clear,
                blue: clear,
                alpha: clear,
            });
            attach(&c, target, bit);
        }
        let cmd = queue.commandBuffer().ok_or("no warm-up command")?;
        cmd.renderCommandEncoderWithDescriptor(&pass)
            .ok_or("no depth-only encoder")?
            .endEncoding();
        cmd.commit();
        cmd.waitUntilCompleted();
        if cmd.status() != MTLCommandBufferStatus::Completed {
            return Err("depth-only warm-up failed".into());
        }
    }
    Ok(2 << targets.len())
}

#[test]
fn halo_ce_starts_with_and_without_its_first_list() {
    // The app of 28 December 2026 refused the smaller package, and with it every match of Halo CE.
    assert!(whole(0, 716) && whole(9, 129));
    assert!(!whole(8, 716) && !whole(0, 128) && !whole(9, 0));
}
