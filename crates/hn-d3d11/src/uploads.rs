//! Which copies from memory into a texture a game makes. Apple's driver has a small program per kind of texture, size and
//! level, and compiles it the first time (work/reports/15). So a recording run writes the kinds down, and the app does
//! each of them once before the menu, with this same layer's encoder.
use crate::{
    Res,
    gpu::{self, *},
};
use objc2::runtime::ProtocolObject as Obj;
use objc2_metal::*;
use std::{
    collections::BTreeSet,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

/// The texture's type, format, usage, width, height, depth, levels and slices, the level, the size copied, the plane, and the bytes in a
/// row of memory.
pub type Upload = [u32; 14];

/// Off, except in a recording run.
pub static RECORD: AtomicBool = AtomicBool::new(false);
static SEEN: Mutex<BTreeSet<Upload>> = Mutex::new(BTreeSet::new());

/// All kinds since the start, sorted.
pub fn seen() -> Vec<Upload> {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.iter().copied().collect()
}

pub(crate) fn note(
    t: &MetalTexture,
    level: usize,
    size: MTLSize,
    plane: MTLBlitOption,
    row: usize,
) {
    if !RECORD.load(Relaxed) {
        return;
    }
    let one = [
        t.textureType().0,
        t.pixelFormat().0,
        t.usage().0,
        t.width(),
        t.height(),
        t.depth(),
        t.mipmapLevelCount(),
        t.arrayLength(),
        level,
        size.width,
        size.height,
        size.depth,
        plane.0,
        row,
    ];
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.insert(one.map(|n| n as u32));
}

/// Does each of them once. For before the game starts: it has a queue of its own. Returns how many that were.
pub fn replay(device: &Device, all: &[Upload]) -> Res<usize> {
    const BATCH: usize = 16;
    let mut gpu = Gpu::new(device.clone())?;
    let mut i = 0;
    while i < all.len() {
        let mut pending = 0usize;
        let err = objc2::rc::autoreleasepool(|_| {
            while i < all.len() && pending < BATCH && !gpu.is_heavy() {
                let one = &all[i];
                if let Err(e) = copy(&mut gpu, one) {
                    return Err(format!("warm-up of a copy into {one:?}: {e}"));
                }
                pending += 1;
                i += 1;
            }
            Ok(())
        });
        if pending > 0 {
            let serial = gpu.submit()?;
            gpu::wait(&gpu.event, serial)?;
            gpu.tidy();
        }
        err?;
    }
    Ok(all.len())
}

fn copy(gpu: &mut Gpu, one: &Upload) -> Res<()> {
    let n = one.map(|n| n as usize);
    let d = MTLTextureDescriptor::new();
    // SAFETY: numbers that a texture of the game had. Metal answers with nothing if it does not like them.
    unsafe {
        d.setTextureType(MTLTextureType(n[0]));
        d.setPixelFormat(MTLPixelFormat(n[1]));
        d.setUsage(MTLTextureUsage(n[2]));
        d.setWidth(n[3]);
        d.setHeight(n[4]);
        d.setDepth(n[5]);
        d.setMipmapLevelCount(n[6]);
        d.setArrayLength(n[7]);
    }
    d.setStorageMode(MTLStorageMode::Private);
    let t = gpu
        .device
        .newTextureWithDescriptor(&d)
        .ok_or("no texture")?;
    gpu.keep(Obj::from_ref(&*t));
    let size = MTLSize {
        width: n[9],
        height: n[10],
        depth: n[11],
    };
    // Metal's block-compressed formats have rows of four lines.
    let blocks = (130..=153).contains(&n[1]);
    let image = n[13]
        * if blocks {
            size.height.div_ceil(4)
        } else {
            size.height
        };
    let from = gpu.slice(image * size.depth)?;
    let e = gpu.compute()?;
    let origin = MTLOrigin { x: 0, y: 0, z: 0 };
    // SAFETY: the slice is as large as the copy at least, and the level was there in the game's texture.
    unsafe {
        e.copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin_options(
            &from.buffer, from.offset, n[13], image, size, &t, 0, n[8], origin, MTLBlitOption(n[12]),
        );
    }
    gpu.retire.push(Trash::Texture(t));
    Ok(())
}

#[test]
fn copies_of_every_sort_are_done_again() {
    let device = MTLCreateSystemDefaultDevice().unwrap();
    let kind = |t: MTLTextureType, f: MTLPixelFormat, plane: MTLBlitOption, row: u32, size: u32| {
        let read = MTLTextureUsage::ShaderRead.0 as u32;
        let (t, f) = (t.0 as u32, f.0 as u32);
        [
            t,
            f,
            read,
            16,
            16,
            1,
            3,
            1,
            1,
            size,
            size,
            1,
            plane.0 as u32,
            row,
        ]
    };
    let (flat, none) = (MTLTextureType::Type2D, MTLBlitOption::None);
    let all = [
        kind(flat, MTLPixelFormat::RGBA8Unorm, none, 32, 8),
        kind(flat, MTLPixelFormat::ABGR4Unorm, none, 16, 8),
        kind(flat, MTLPixelFormat::BC1_RGBA, none, 16, 8),
        kind(flat, MTLPixelFormat::BC1_RGBA, none, 8, 2),
    ];
    assert_eq!(replay(&device, &all).unwrap(), 4);
    assert!(seen().is_empty(), "nothing is written down unless asked");
    // More than one batch of 16 uploads exercises chunk boundaries and residency tidy.
    let many: Vec<Upload> = (0..20).map(|i| all[i % all.len()]).collect();
    assert_eq!(replay(&device, &many).unwrap(), 20);
}
