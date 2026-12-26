//! What each method promises, called as the game calls it.
mod game;

use game::{
    ADD_REF, Game, SEEN, archive_dir, at, buffer, ctx, dev, dynamic, open_archive, room, shared,
    texture,
};
use hn_abi::{D3D11Backend, pipeline::PipelineDesc, services::Frame};
use hn_d3d11::{abi::*, com::LIVE};
use objc2::{msg_send, runtime::AnyObject};
use objc2_metal::*;
use std::sync::{MutexGuard, atomic::Ordering::Relaxed};

static PIXEL_FORMAT_VIEWS: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(vec![]);

/// What a presenter does: takes the picture and reads it with a queue of its own. The first pixel.
fn look(f: &Frame) -> [u8; 4] {
    // SAFETY: the frame holds a live texture for as long as the presenter runs, and the copy stays inside it.
    unsafe {
        let t = f
            .texture
            .cast::<objc2::runtime::ProtocolObject<dyn MTLTexture>>()
            .as_ref();
        assert!(
            t.usage().contains(MTLTextureUsage::ShaderRead),
            "a presenter reads it in a shader"
        );
        PIXEL_FORMAT_VIEWS
            .lock()
            .expect("no panic")
            .push(t.usage().contains(MTLTextureUsage::PixelFormatView));
        assert_eq!(
            (t.width(), t.height()),
            (f.width as usize, f.height as usize)
        );
        let device = t.device();
        let queue = device.newCommandQueue().expect("a queue");
        // The older kind of queue wants to know what it uses; the picture belongs to another one's residency set.
        let to = device
            .newBufferWithLength_options(4, MTLResourceOptions::StorageModeShared)
            .expect("4 bytes");
        let c = queue.commandBuffer().expect("commands");
        let e = c.blitCommandEncoder().expect("an encoder");
        let one = MTLSize {
            width: 1,
            height: 1,
            depth: 1,
        };
        e.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
            t, 0, 0, MTLOrigin { x: 0, y: 0, z: 0 }, one, &to, 0, 256, 256,
        );
        e.endEncoding();
        c.commit();
        c.waitUntilCompleted();
        let error: *mut AnyObject = msg_send![&*c, error];
        assert!(error.is_null());
        to.contents().cast::<[u8; 4]>().read()
    }
}
fn start() -> MutexGuard<'static, Game> {
    shared(look)
}

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 37 % 251) as u8).collect()
}

/// `GetDesc` of a buffer or texture is method 10, of a view 8, of a state or query 7.
fn desc<T: Default>(g: &mut Game, object: u64, method: usize) -> T {
    let mut d = T::default();
    g.call(object, method, &[room(&mut d)], None);
    d
}
/// Room for any description.
#[repr(C, align(8))]
struct Any([u8; 320]);
impl Default for Any {
    fn default() -> Self {
        Self([0xee; 320])
    }
}
impl Any {
    fn is<T: Plain + PartialEq + std::fmt::Debug>(&self, want: T) {
        // SAFETY: descriptions are plain numbers and shorter than this.
        assert_eq!(
            unsafe { self.0.as_ptr().cast::<T>().read_unaligned() },
            want
        );
        assert!(
            self.0[size_of::<T>()..].iter().all(|b| *b == 0xee),
            "more than the description was written"
        );
    }
}

#[test]
fn mapping() {
    let mut g = start();
    let all = bytes(100);
    // A new dynamic buffer keeps what NO_OVERWRITE leaves alone.
    let b = g.buffer(dynamic(100, 1), Some(&all));
    g.write(b, MAP_WRITE_NO_OVERWRITE, 10, &[1, 2, 3]);
    let mut want = all.clone();
    want[10..13].copy_from_slice(&[1, 2, 3]);
    assert_eq!(g.read_buffer(b, 100), want);
    g.write(b, MAP_WRITE, 12, &[17]);
    want[12] = 17;
    assert_eq!(g.read_buffer(b, 100), want);
    // Discarding and writing again before the GPU has run: each copy sees its own contents.
    let copies: Vec<u64> = (0..5u8)
        .map(|n| {
            g.write(b, MAP_WRITE_DISCARD, 0, &[n + 1; 100]);
            let to = g.buffer(buffer(100, 1), None);
            g.context(ctx::COPY, &[to, b]);
            to
        })
        .collect();
    for (n, c) in copies.into_iter().enumerate() {
        assert_eq!(g.read_buffer(c, 100), [n as u8 + 1; 100]);
        g.release(c);
    }
    // A staging buffer both ways: read, change a part, use it.
    let s = g.buffer(
        BufferDesc {
            usage: STAGING,
            cpu: 0x30000,
            ..buffer(100, 0)
        },
        Some(&all),
    );
    let m = g.map(s, 0, MAP_READ_WRITE);
    // SAFETY: 100 mapped bytes.
    unsafe {
        assert_eq!((m.data as *const [u8; 100]).read()[..], all[..]);
        (m.data as *mut u8).add(99).write(7);
    }
    g.context(ctx::UNMAP, &[s, 0]);
    let mut want = all.clone();
    want[99] = 7;
    assert_eq!(g.read_buffer(s, 100), want);
    // "Do not wait" says so while the GPU has the buffer, and works once it has not.
    g.context(ctx::COPY, &[s, b]);
    let mut out = Mapped {
        data: 1,
        row: 1,
        slice: 1,
    };
    let args = [
        s,
        0,
        MAP_READ.into(),
        MAP_FLAG_DO_NOT_WAIT.into(),
        room(&mut out),
    ];
    assert_eq!(
        g.context(ctx::MAP, &args) as u32,
        DXGI_ERROR_WAS_STILL_DRAWING
    );
    while g.context(ctx::MAP, &args) as u32 == DXGI_ERROR_WAS_STILL_DRAWING {
        std::thread::yield_now();
    }
    // SAFETY: 100 mapped bytes.
    assert_eq!(unsafe { (out.data as *const [u8; 100]).read() }, [5; 100]);
    g.context(ctx::UNMAP, &[s, 0]);
    g.write(b, MAP_WRITE_NO_OVERWRITE, 10, &[7, 8]);
    let mut preserved = [5; 100];
    preserved[10..12].copy_from_slice(&[7, 8]);
    assert_eq!(g.read_buffer(b, 100), preserved);
    // A dynamic texture, row by row.
    let d = Texture2DDesc {
        usage: DYNAMIC,
        cpu: 0x10000,
        ..texture(5, 3, 28, BIND_SHADER)
    };
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    let m = g.map(t, 0, MAP_WRITE_DISCARD);
    assert!(m.row >= 20);
    let want = bytes(60);
    for y in 0..3 {
        // SAFETY: three mapped rows.
        unsafe {
            ((m.data as usize + y * m.row as usize) as *mut u8)
                .copy_from_nonoverlapping(want[20 * y..].as_ptr(), 20)
        };
    }
    g.context(ctx::UNMAP, &[t, 0]);
    assert_eq!(g.read_texture(t, d, 0, 20, 3), want);
    for o in [b, s, t] {
        assert_eq!(g.release(o), 0);
    }
}

#[test]
fn repeated_staging_reads_follow_copies_writes_and_each_slice() {
    let mut g = start();
    let desc = Texture2DDesc {
        array: 2,
        ..texture(64, 2, 28, BIND_SHADER)
    };
    let staged = Texture2DDesc {
        usage: STAGING,
        bind: 0,
        cpu: 0x30000,
        ..desc
    };
    let data = [[11u8; 512], [22; 512]];
    let initial = data.each_ref().map(|bytes| SubresourceData {
        data: at(bytes),
        row: 256,
        slice: 512,
    });
    let source = g.create(dev::TEXTURE_2D, &[at(&desc), at(&initial)]);
    let tex = g.create(dev::TEXTURE_2D, &[at(&staged), 0]);
    let buf = g.buffer(
        BufferDesc {
            usage: STAGING,
            cpu: 0x30000,
            ..buffer(512, 0)
        },
        None,
    );
    let other = g.buffer(buffer(512, 1), Some(&data[0]));
    let read = |g: &mut Game, resource, part, expected: &[u8; 512]| {
        for _ in 0..3 {
            let mapped = g.map(resource, part, MAP_READ);
            assert_eq!(mapped.slice, 512);
            // SAFETY: 512 mapped bytes, 256 per texture row.
            assert_eq!(
                unsafe { (mapped.data as *const [u8; 512]).read() },
                *expected
            );
            g.context(ctx::UNMAP, &[resource, part.into()]);
        }
    };
    g.context(ctx::COPY, &[tex, source]);
    read(&mut g, tex, 0, &data[0]);
    read(&mut g, tex, 1, &data[1]);
    g.context(ctx::COPY_REGION, &[tex, 0, 0, 0, 0, source, 1, 0]);
    read(&mut g, tex, 0, &data[1]);
    // A pending write to part 1 must not flush the open submission for part 0.
    g.context(ctx::COPY_REGION, &[tex, 1, 0, 0, 0, source, 1, 0]);
    let mut out = Mapped {
        data: 0,
        row: 0,
        slice: 0,
    };
    let flags = u64::from(MAP_FLAG_DO_NOT_WAIT);
    assert_eq!(
        g.context(ctx::MAP, &[tex, 0, MAP_READ.into(), flags, room(&mut out)]) as u32,
        S_OK
    );
    g.context(ctx::UNMAP, &[tex, 0]);
    assert_eq!(
        g.context(ctx::MAP, &[tex, 1, MAP_READ.into(), flags, room(&mut out)]) as u32,
        DXGI_ERROR_WAS_STILL_DRAWING
    );
    read(&mut g, tex, 1, &data[1]);
    // A partial write must preserve the GPU copy even without an intervening read.
    g.context(ctx::COPY_REGION, &[tex, 0, 0, 0, 0, source, 0, 0]);
    g.write(tex, MAP_WRITE, 17, &[55]);
    let mut partial = data[0];
    partial[17] = 55;
    read(&mut g, tex, 0, &partial);
    let first = g.map(tex, 0, MAP_READ);
    let second = g.map(tex, 1, MAP_READ);
    assert_eq!(first.data % 16384, 0);
    assert_eq!(second.data, first.data + 512);
    g.context(ctx::UNMAP, &[tex, 1]);
    g.context(ctx::UNMAP, &[tex, 0]);
    g.write(tex, MAP_WRITE, 0, &data[0]);
    read(&mut g, tex, 0, &data[0]);
    read(&mut g, tex, 1, &data[1]);
    g.write(buf, MAP_WRITE, 0, &data[1]);
    read(&mut g, buf, 0, &data[1]);
    g.context(ctx::COPY, &[buf, other]);
    read(&mut g, buf, 0, &data[0]);
    g.context(ctx::COPY, &[buf, other]);
    g.write(buf, MAP_WRITE, 17, &[55]);
    read(&mut g, buf, 0, &partial);
    g.write(buf, MAP_READ_WRITE, 0, &data[1]);
    read(&mut g, buf, 0, &data[1]);
    for o in [other, buf, tex, source] {
        assert_eq!(g.release(o), 0);
    }
}

#[test]
fn geometry_readback_is_immediate_only_when_safe() {
    let mut g = start();
    let original = bytes(97);
    let vertex = g.buffer(buffer(97, 1), Some(&original));
    let index = g.buffer(buffer(97, 2), Some(&[19; 97]));
    let staging = g.buffer(
        BufferDesc {
            usage: STAGING,
            cpu: 0x20000,
            ..buffer(97, 0)
        },
        Some(&[11; 97]),
    );
    let part = Bounds {
        left: 3,
        right: 94,
        top: 0,
        bottom: 1,
        front: 0,
        back: 1,
    };
    g.context(
        ctx::COPY_REGION,
        &[staging, 0, 5, 0, 0, vertex, 0, at(&part)],
    );
    let mut out = Mapped {
        data: 0,
        row: 0,
        slice: 0,
    };
    assert_eq!(
        g.context(
            ctx::MAP,
            &[
                staging,
                0,
                MAP_READ.into(),
                MAP_FLAG_DO_NOT_WAIT.into(),
                room(&mut out)
            ]
        ) as u32,
        S_OK
    );
    let mut want = [11; 97];
    want[5..96].copy_from_slice(&original[3..94]);
    // SAFETY: the successful map covers all 97 bytes through Unmap.
    assert_eq!(unsafe { (out.data as *const [u8; 97]).read() }, want);
    g.context(ctx::UNMAP, &[staging, 0]);

    // The pending GPU read of staging must see the old bytes even as the
    // next copy replaces them. The GPU update must also precede readback.
    let saved = g.buffer(buffer(97, 1), None);
    g.context(ctx::COPY, &[saved, staging]);
    g.context(ctx::COPY, &[staging, index]);
    assert_eq!(g.read_buffer(saved, 97), want);
    let mapped = g.map(staging, 0, MAP_READ);
    // SAFETY: the staging allocation is 97 bytes and remains mapped.
    assert_eq!(unsafe { (mapped.data as *const [u8; 97]).read() }, [19; 97]);
    g.context(ctx::UNMAP, &[staging, 0]);
    g.context(ctx::UPDATE, &[index, 0, 0, at(&original[..]), 0, 0]);
    assert_eq!(g.read_buffer(index, 97), original);
    for resource in [vertex, index, staging, saved] {
        assert_eq!(g.release(resource), 0);
    }
}

#[test]
fn partial_updates_and_copies_of_buffers() {
    let mut g = start();
    let all = bytes(100);
    let a = g.buffer(buffer(100, 1), Some(&all));
    let b = g.buffer(buffer(103, 1), None);
    let mut want = vec![0; 103];
    // Odd places and lengths too: index buffers have odd counts, and Metal must not round.
    for (to, from, len) in [
        (0usize, 0usize, 4usize),
        (9, 3, 5),
        (50, 61, 39),
        (101, 1, 2),
        (102, 99, 1),
    ] {
        let part = Bounds {
            left: from as u32,
            top: 0,
            front: 0,
            right: (from + len) as u32,
            bottom: 1,
            back: 1,
        };
        g.context(ctx::COPY_REGION, &[b, 0, to as u64, 0, 0, a, 0, at(&part)]);
        want[to..to + len].copy_from_slice(&all[from..from + len]);
    }
    let new = [0xaa, 0xbb, 0xcc];
    let part = Bounds {
        left: 21,
        top: 0,
        front: 0,
        right: 24,
        bottom: 1,
        back: 1,
    };
    g.context(ctx::UPDATE, &[b, 0, at(&part), at(&new), 0, 0]);
    want[21..24].copy_from_slice(&new);
    assert_eq!(g.read_buffer(b, 103), want);
    g.context(ctx::UPDATE, &[a, 0, 0, at(&want[..]), 0, 0]);
    assert_eq!(g.read_buffer(a, 100), want[..100]);
    for o in [a, b] {
        assert_eq!(g.release(o), 0);
    }
}

#[test]
fn region_copies_of_textures() {
    let mut g = start();
    // Two levels, two slices, 4 bytes a pixel.
    let d = Texture2DDesc {
        mips: 2,
        array: 2,
        ..texture(8, 4, 28, BIND_SHADER | BIND_TARGET)
    };
    let data: Vec<Vec<u8>> = [128usize, 32, 128, 32]
        .iter()
        .enumerate()
        .map(|(n, len)| bytes(len + n)[n..].to_vec())
        .collect();
    let entry = |(n, v): (usize, &Vec<u8>)| SubresourceData {
        data: v.as_ptr() as u64,
        row: [32, 16][n % 2],
        slice: 0,
    };
    let initial: Vec<_> = data.iter().enumerate().map(entry).collect();
    let a = g.create(dev::TEXTURE_2D, &[at(&d), at(&initial[..])]);
    for (part, want) in data.iter().enumerate() {
        assert_eq!(
            &g.read_texture(a, d, part as u32, [32, 16][part % 2], [4, 2][part % 2]),
            want,
            "part {part}"
        );
    }
    // A box from slice 1 into slice 0 of another.
    let b = g.create(dev::TEXTURE_2D, &[at(&d), at(&initial[..])]);
    let part = Bounds {
        left: 1,
        top: 2,
        front: 0,
        right: 4,
        bottom: 4,
        back: 1,
    };
    g.context(ctx::COPY_REGION, &[b, 0, 5, 1, 0, a, 2, at(&part)]);
    let mut want = data[0].clone();
    for y in 0..2 {
        want[(1 + y) * 32 + 20..][..12].copy_from_slice(&data[2][(2 + y) * 32 + 4..][..12]);
    }
    assert_eq!(g.read_texture(b, d, 0, 32, 4), want);
    // And new pixels into a box of level 1.
    let new = bytes(24);
    let part = Bounds {
        left: 2,
        top: 0,
        front: 0,
        right: 4,
        bottom: 2,
        back: 1,
    };
    g.context(ctx::UPDATE, &[b, 1, at(&part), at(&new[..]), 12, 0]);
    let mut want = data[1].clone();
    want[8..16].copy_from_slice(&new[..8]);
    want[24..32].copy_from_slice(&new[12..20]);
    assert_eq!(g.read_texture(b, d, 1, 16, 2), want);
    // Compressed: 4 by 4 pixels are 8 bytes.
    let d = texture(16, 8, 71, BIND_SHADER);
    let blocks = bytes(64);
    let c = g.create(
        dev::TEXTURE_2D,
        &[
            at(&d),
            at(&SubresourceData {
                data: blocks.as_ptr() as u64,
                row: 32,
                slice: 0,
            }),
        ],
    );
    let part = Bounds {
        left: 4,
        top: 4,
        front: 0,
        right: 12,
        bottom: 8,
        back: 1,
    };
    g.context(ctx::UPDATE, &[c, 0, at(&part), at(&new[..]), 16, 0]);
    let mut want = blocks.clone();
    want[40..56].copy_from_slice(&new[..16]);
    assert_eq!(g.read_texture(c, d, 0, 32, 2), want);
    for o in [a, b, c] {
        assert_eq!(g.release(o), 0);
    }
}

/// What `apart.rs` in hn-app rests on: it asks for a dynamic buffer's own memory once and gives the game that address from
/// then on. `Map` that throws away answers with another place each time.
#[test]
fn a_dynamic_buffer_has_one_memory_of_its_own() {
    let mut g = start();
    let b = g.buffer(dynamic(64, 1), Some(&[0; 64]));
    let own = |g: &mut Game| {
        let place = g.map(b, 0, MAP_WRITE_NO_OVERWRITE).data;
        g.context(ctx::UNMAP, &[b, 0]);
        place
    };
    let first = own(&mut g);
    let mut want = [0; 64];
    for n in 1..=40u8 {
        // Others get and give back pieces of the same pages in between.
        let other = g.buffer(dynamic(64, 1), None);
        g.write(other, MAP_WRITE_DISCARD, 0, &[0xee; 64]);
        if n % 4 == 1 {
            g.write(b, MAP_WRITE_DISCARD, 0, &[n; 64]);
            want = [n; 64];
        }
        assert_eq!(own(&mut g), first, "{n}");
        // The game writes straight into it, and only afterwards is hn-d3d11 told.
        // SAFETY: byte 3 of 64, which nobody reads now.
        unsafe { (first as *mut u8).add(3).write(n + 100) };
        want[3] = n + 100;
        assert_eq!(own(&mut g), first, "{n}");
        assert_eq!(g.read_buffer(b, 64), want, "{n}");
        g.release(other);
    }
    // The queued producer rotates among exactly these three, never a direct page.
    // SAFETY: b stays live throughout. No read overlaps a write to the same block.
    let blocks = unsafe { hn_d3d11::dynamic_blocks(b) };
    assert_eq!(blocks[0], first);
    assert!(blocks[0] != blocks[1] && blocks[1] != blocks[2] && blocks[0] != blocks[2]);
    for n in 1..=12 {
        let next = blocks[n % 3];
        // SAFETY: the old snapshot is consumed before reusing its block.
        unsafe {
            (next as *mut u8).write_bytes(n as u8, 64);
            hn_d3d11::swap_dynamic(b, next);
            hn_d3d11::touch_dynamic(b);
        }
        assert_eq!(own(&mut g), next);
        assert_eq!(g.read_buffer(b, 64), [n as u8; 64]);
    }
    g.release(b);
}

#[test]
fn queued_discards_preserve_bytes_when_switching_to_the_permanent_address() {
    let mut g = start();
    let b = g.buffer(dynamic(64, 1), None);
    let mut first = None;
    for tag in 1..=64u8 {
        let mut bytes = [tag; 64];
        // SAFETY: this living dynamic buffer and the distinct input both hold 64 bytes.
        objc2::rc::autoreleasepool(|_| unsafe {
            hn_d3d11::write_discard(b, bytes.as_ptr(), bytes.len())
        });
        let at = g.map(b, 0, MAP_WRITE_NO_OVERWRITE).data;
        assert_eq!(at, *first.get_or_insert(at));
        // SAFETY: the mapped buffer has 64 bytes and no concurrent user.
        unsafe { (at as *mut u8).add(17).write(255) };
        g.context(ctx::UNMAP, &[b, 0]);
        bytes[17] = 255;
        assert_eq!(g.read_buffer(b, 64), bytes);
    }
    assert_eq!(g.release(b), 0);
}

#[test]
fn existing_views_follow_a_typeless_texture_when_it_needs_integers() {
    let mut g = start();
    let d = texture(8, 8, 27, BIND_SHADER | BIND_TARGET);
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    let target = RtvDesc {
        format: 28,
        dimension: 4,
        union: [0; 3],
    };
    let v = g.create(dev::TARGET_VIEW, &[t, at(&target)]);
    let srv = |format| SrvDesc {
        format,
        dimension: 4,
        union: [0, 1, 0, 0],
    };
    g.context(ctx::CLEAR_TARGET, &[v, at(&[1f32, 0., 0., 1.])]);
    g.context(ctx::FLUSH, &[]);
    let srgb = g.create(dev::SHADER_VIEW, &[t, at(&srv(29))]);
    let uint = g.create(dev::SHADER_VIEW, &[t, at(&srv(30))]);
    let again = g.create(dev::SHADER_VIEW, &[t, at(&srv(30))]);
    assert_eq!(g.read_texture(t, d, 0, 32, 8), [255, 0, 0, 255].repeat(64));
    g.context(ctx::CLEAR_TARGET, &[v, at(&[0f32, 0., 1., 1.])]);
    assert_eq!(g.read_texture(t, d, 0, 32, 8), [0, 0, 255, 255].repeat(64));
    for o in [again, uint, srgb, v, t] {
        g.release(o);
    }
}

#[test]
fn clears() {
    let mut g = start();
    let d = texture(6, 4, 28, BIND_TARGET);
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    let v = g.create(dev::TARGET_VIEW, &[t, 0]);
    // The second replaces the first, though neither has run yet.
    g.context(ctx::CLEAR_TARGET, &[v, at(&[0f32, 0.0, 0.0, 0.0])]);
    g.context(ctx::CLEAR_TARGET, &[v, at(&[1f32, 0.0, 0.2, 2.0])]);
    assert_eq!(g.read_texture(t, d, 0, 24, 4), [255, 0, 51, 255].repeat(24));
    // Depth and stencil, together and one at a time. 45 is D24 with 8 bits of stencil in the top byte.
    let dd = texture(6, 4, 44, BIND_DEPTH);
    let z = g.create(dev::TEXTURE_2D, &[at(&dd), 0]);
    let view = DsvDesc {
        format: 45,
        dimension: 3,
        flags: 0,
        union: [0; 3],
    };
    let zv = g.create(dev::DEPTH_VIEW, &[z, at(&view)]);
    for (flags, depth, stencil, want) in [
        (CLEAR_DEPTH | CLEAR_STENCIL, 1.0f32, 0x5a, 0x5aff_ffffu32),
        (CLEAR_DEPTH, 0.0, 0x11, 0x5a00_0000),
        (CLEAR_STENCIL, 0.7, 0x33, 0x3300_0000),
        (CLEAR_DEPTH, 0.5, 0, 0x3380_0000),
    ] {
        let context = g.context;
        g.call(
            context,
            ctx::CLEAR_DEPTH,
            &[zv, flags.into(), 0, stencil],
            Some((3, depth)),
        );
        let got = g.read_texture(z, dd, 0, 24, 4);
        for p in got.as_chunks::<4>().0 {
            let p = u32::from_le_bytes(*p);
            assert_eq!(p >> 24, want >> 24);
            // Half of 2^24 - 1 lies between two steps.
            assert!(
                (p & 0xff_ffff).abs_diff(want & 0xff_ffff) <= u32::from(depth == 0.5),
                "{p:08x} {want:08x}"
            );
        }
    }
    for o in [v, t, zv, z] {
        assert_eq!(g.release(o), 0);
    }
}

#[test]
fn references_and_descriptions() {
    let mut g = start();
    let before = LIVE.load(Relaxed);
    let bd = BufferDesc {
        misc: MISC_STRUCTURED,
        stride: 16,
        ..buffer(160, BIND_SHADER)
    };
    let b = g.buffer(bd, None);
    assert_eq!((g.call(b, ADD_REF, &[], None) as u32, g.release(b)), (2, 1));
    let vd = SrvDesc {
        format: 0,
        dimension: 1,
        union: [2, 5, 0, 0],
    };
    let v = g.create(dev::SHADER_VIEW, &[b, at(&vd)]);
    // The view, and then the context, keep things alive after the game has let go.
    assert_eq!(g.release(b), 0);
    desc::<Any>(&mut g, v, 8).is(vd);
    let mut of = 0u64;
    g.call(v, 7, &[room(&mut of)], None);
    assert_eq!(of, b);
    desc::<Any>(&mut g, b, 10).is(bd);
    assert_eq!(g.release(b), 0);
    g.context(ctx::PS_VIEWS, &[3, 1, at(&v)]);
    assert_eq!(g.release(v), 0);
    assert_eq!(LIVE.load(Relaxed), before + 2);
    g.context(ctx::PS_VIEWS, &[3, 1, at(&0u64)]);
    assert_eq!(LIVE.load(Relaxed), before, "nothing holds them any more");

    // 0 levels means all of them, and the description says how many.
    let d = Texture2DDesc {
        mips: 0,
        ..texture(20, 9, 28, BIND_SHADER | BIND_TARGET)
    };
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    desc::<Any>(&mut g, t, 10).is(Texture2DDesc { mips: 5, ..d });
    let d3 = Texture3DDesc {
        width: 4,
        height: 4,
        depth: 4,
        mips: 1,
        format: 28,
        usage: DEFAULT,
        bind: BIND_SHADER,
        cpu: 0,
        misc: 0,
    };
    let t3 = g.create(dev::TEXTURE_3D, &[at(&d3), 0]);
    desc::<Any>(&mut g, t3, 10).is(d3);
    let rd = RtvDesc {
        format: 28,
        dimension: 4,
        union: [2, 0, 0],
    };
    let r = g.create(dev::TARGET_VIEW, &[t, at(&rd)]);
    // SAFETY: only the fields that count for this dimension are looked at.
    let got = unsafe {
        desc::<Any>(&mut g, r, 8)
            .0
            .as_ptr()
            .cast::<RtvDesc>()
            .read_unaligned()
    };
    assert_eq!((got.format, got.dimension, got.union[0]), (28, 4, 2));
    let blend = BlendDesc::default();
    let depth = DepthStencilDesc::default();
    let raster = RasterizerDesc::default();
    let states = [
        g.create(dev::BLEND, &[at(&blend)]),
        g.create(dev::DEPTH_STENCIL, &[at(&depth)]),
        g.create(dev::RASTERIZER, &[at(&raster)]),
    ];
    desc::<Any>(&mut g, states[0], 7).is(blend);
    desc::<Any>(&mut g, states[1], 7).is(depth);
    desc::<Any>(&mut g, states[2], 7).is(raster);
    for o in [r, t, t3].into_iter().chain(states) {
        assert_eq!(g.release(o), 0);
    }
    assert_eq!(LIVE.load(Relaxed), before);

    let (device, context) = (g.device, g.context);
    let mut got = 0u64;
    g.call(device, dev::IMMEDIATE_CONTEXT, &[room(&mut got)], None);
    assert_eq!(got, context);
    g.release(got);
    assert_eq!(
        g.call(device, dev::FEATURE_LEVEL, &[], None) as u32,
        FEATURE_LEVEL_11_0
    );
}

/// The classic games save what is bound and put it back. Every object comes with a reference of its own.
#[test]
fn what_is_bound_can_be_asked() {
    let mut g = start();
    let blend = g.create(dev::BLEND, &[at(&BlendDesc::default())]);
    let depth = g.create(dev::DEPTH_STENCIL, &[at(&DepthStencilDesc::default())]);
    let raster = g.create(dev::RASTERIZER, &[at(&RasterizerDesc::default())]);
    let b = g.buffer(buffer(64, 1), None);
    let factor = [0.5f32, 0.25, 0.125, 1.0];
    g.context(ctx::BLEND, &[blend, at(&factor), 7]);
    g.context(ctx::DEPTH_STENCIL, &[depth, 3]);
    g.context(43, &[raster]);
    let ports = [[1.0f32, 2.0, 3.0, 4.0, 0.0, 1.0], [5.0; 6]];
    g.context(ctx::VIEWPORTS, &[2, at(&ports)]);
    g.context(18, &[1, 1, at(&b), at(&16u32), at(&4u32)]);

    let (mut o, mut o2, mut o3, mut o4) = (1u64, 1u64, 1u64, 1u64);
    let (mut f, mut mask, mut stencil) = ([0f32; 4], 0u32, 0u32);
    g.context(91, &[room(&mut o), room(&mut f), room(&mut mask)]);
    assert_eq!((o, f, mask), (blend, factor, 7));
    g.context(92, &[room(&mut o2), room(&mut stencil)]);
    assert_eq!((o2, stencil), (depth, 3));
    g.context(94, &[room(&mut o3)]);
    assert_eq!(o3, raster);
    let (mut count, mut got) = (3u32, [[9f32; 6]; 3]);
    g.context(95, &[room(&mut count), room(&mut got)]);
    assert_eq!((count, got), (2, [ports[0], ports[1], [0.0; 6]]));
    let (mut stride, mut offset) = (0u32, 0u32);
    let args = [1, 1, room(&mut o4), room(&mut stride), room(&mut offset)];
    g.context(79, &args);
    assert_eq!((o4, stride, offset), (b, 16, 4));
    for o in [blend, depth, raster, b] {
        assert_eq!((g.release(o), g.release(o)), (1, 0), "one of its own");
    }
    // Nothing bound is answered with nothing, and the defaults.
    g.context(ctx::CLEAR_STATE, &[]);
    g.context(91, &[room(&mut o), room(&mut f), room(&mut mask)]);
    assert_eq!((o, f, mask), (0, [1.0; 4], u32::MAX));
    g.context(73, &[0, 1, room(&mut o)]);
    assert_eq!(o, 0);
}

#[test]
fn least_level_of_a_texture() {
    let mut g = start();
    let d = Texture2DDesc {
        mips: 3,
        misc: MISC_CLAMP,
        ..texture(8, 8, 28, BIND_SHADER)
    };
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    let context = g.context;
    g.call(context, ctx::MIN_LOD, &[t, 0], Some((2, 1.5)));
    g.call(context, ctx::GET_MIN_LOD, &[t], None);
    assert_eq!(g.float(), 1.5);
    assert_eq!(g.release(t), 0);
}

/// Halo 2 leaves draws out when a count of visible pixels came to nothing. That is an order, not a hint.
#[test]
fn a_predicate_switches_off_what_writes() {
    let mut g = start();
    let d = texture(2, 2, 28, BIND_TARGET);
    let t = g.create(dev::TEXTURE_2D, &[at(&d), 0]);
    let v = g.create(dev::TARGET_VIEW, &[t, 0]);
    let kind = 5; // D3D11_QUERY_OCCLUSION_PREDICATE
    let p = g.create(dev::PREDICATE, &[at(&QueryDesc { kind, misc: 0 })]);
    g.context(ctx::CLEAR_TARGET, &[v, at(&[0f32; 4])]);
    g.context(ctx::BEGIN, &[p]);
    g.context(ctx::END, &[p]);
    // Nothing was visible, so the answer is false.
    for (predicate, value, red) in [(p, 0, 0), (p, 1, 255), (0, 0, 255)] {
        g.context(ctx::PREDICATION, &[0, 0]);
        g.context(ctx::CLEAR_TARGET, &[v, at(&[0f32; 4])]);
        g.context(ctx::PREDICATION, &[predicate, value]);
        g.context(ctx::CLEAR_TARGET, &[v, at(&[1f32, 0.0, 0.0, 0.0])]);
        g.context(ctx::PREDICATION, &[0, 0]);
        let got = g.read_texture(t, d, 0, 8, 2);
        assert_eq!(got, [red, 0, 0, 0].repeat(4), "{predicate:#x} {value}");
    }
    for o in [v, t, p] {
        assert_eq!(g.release(o), 0);
    }
}

#[test]
fn events_and_empty_counts() {
    let mut g = start();
    // No hull shader is a fine thing to set.
    g.context(ctx::HS_SHADER, &[0, 0, 0]);
    for (kind, begins) in [(QUERY_EVENT, false), (QUERY_OCCLUSION, true)] {
        let q = g.create(dev::QUERY, &[at(&QueryDesc { kind, misc: 0 })]);
        if begins {
            g.context(ctx::BEGIN, &[q]);
        }
        let b = g.buffer(buffer(16, 1), Some(&[0; 16]));
        g.context(ctx::COPY, &[b, b]);
        g.context(ctx::END, &[q]);
        let mut got = u64::MAX;
        let len = if begins { 8 } else { 4 };
        // "Not yet" at most once: whoever asks again and draws nothing meanwhile is made to wait for the GPU instead of
        // going round (Halo CE does that at the start of every picture).
        let answers =
            [(); 2].map(|()| g.context(ctx::GET_DATA, &[q, room(&mut got), len, 0]) as u32);
        assert!([S_OK, S_FALSE].contains(&answers[0]));
        assert_eq!(answers[1], S_OK);
        assert_eq!(got, if begins { 0 } else { 0xffff_ffff_0000_0001 });
        g.release(q);
        g.release(b);
    }
}

/// With `D3D11_ASYNC_GETDATA_DONOTFLUSH` the game wants an answer at once, however often it asks.
#[test]
fn who_does_not_flush_never_waits() {
    let mut g = start();
    let q = g.create(
        dev::QUERY,
        &[at(&QueryDesc {
            kind: QUERY_EVENT,
            misc: 0,
        })],
    );
    let b = g.buffer(buffer(16, 1), Some(&[0; 16]));
    g.context(ctx::COPY, &[b, b]);
    g.context(ctx::END, &[q]);
    let mut got = 0u32;
    let mut ask = |g: &mut Game, flags: u32| {
        g.context(ctx::GET_DATA, &[q, room(&mut got), 4, flags.into()]) as u32
    };
    // Nothing was handed over yet, so there is no answer, and asking must not hang either.
    for _ in 0..3 {
        assert_eq!(ask(&mut g, GETDATA_DONOTFLUSH), S_FALSE);
    }
    g.context(ctx::FLUSH, &[]);
    while ask(&mut g, GETDATA_DONOTFLUSH) == S_FALSE {}
    g.release(q);
    g.release(b);
}

#[test]
fn pictures_reach_the_presenter() {
    let mut g = start();
    const TEXTURE2D: Guid = Guid {
        a: 0x6f15_aaf2,
        b: 0xd208,
        c: 0x4e89,
        d: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
    };
    let (chain, mut size) = (g.chain, (64, 32));
    let first = SEEN.lock().expect("no panic").len();
    for n in 0..8u8 {
        if n == 5 {
            // Refused while the game holds the old buffer, fine afterwards.
            let mut held = 0u64;
            g.call(chain, 9, &[0, at(&TEXTURE2D), room(&mut held)], None);
            let args = [2, 100, 50, 0, 0];
            assert_eq!(
                g.call(chain, 13, &args, None) as u32,
                DXGI_ERROR_INVALID_CALL
            );
            g.release(held);
            assert_eq!(g.call(chain, 13, &args, None) as u32, S_OK);
            size = (100, 50);
        }
        g.layer.begin_game_step(100 + u64::from(n) / 2);
        let mut back = 0u64;
        assert_eq!(
            g.call(chain, 9, &[0, at(&TEXTURE2D), room(&mut back)], None) as u32,
            S_OK
        );
        let v = g.create(dev::TARGET_VIEW, &[back, 0]);
        g.context(
            ctx::CLEAR_TARGET,
            &[v, at(&[f32::from(n) / 255.0, 1.0, 0.0, 1.0])],
        );
        g.release(v);
        g.release(back);
        assert_eq!(g.call(chain, 8, &[1, 0], None) as u32, S_OK);
    }
    // SAFETY: a description of a swap chain starts with its size.
    let got = unsafe {
        desc::<Any>(&mut g, chain, 12)
            .0
            .as_ptr()
            .cast::<SwapChainDesc>()
            .read_unaligned()
    };
    assert_eq!(
        (
            got.mode.width,
            got.mode.height,
            got.mode.format,
            got.samples
        ),
        (size.0, size.1, 28, 1)
    );
    g.layer.finish();
    let seen = SEEN.lock().expect("no panic");
    assert_eq!(seen.len(), first + 8);
    let ring: Vec<_> = seen[first..first + 5]
        .iter()
        .map(|s| s.allocation)
        .collect();
    assert_eq!(
        ring.iter().collect::<std::collections::BTreeSet<_>>().len(),
        3
    );
    assert_eq!(&ring[..2], &ring[3..]);
    for (n, s) in seen[first..].iter().enumerate() {
        assert_eq!(
            s.pixel,
            [n as u8, 255, 0, 255],
            "picture {n}: each has its own contents, in order"
        );
        assert_eq!(s.step, 100 + n as u64 / 2);
        assert_eq!(s.number, seen[first].number + n as u64);
        assert_eq!(s.size, if n < 5 { (64, 32) } else { (100, 50) });
    }
}

/// Everything that is refused goes the same way: the name on standard error, exit code 70, no crash. One program per
/// kind of refusal, not per method.
#[test]
fn refusals_are_loud() {
    const WHICH: &str = "HN_REFUSE";
    if let Ok(which) = std::env::var(WHICH) {
        let mut archive = open_archive(&archive_dir()).expect("the archive");
        if which == "pipeline" {
            let compute = |d: &hn_abi::pipeline::PipelineDesc| {
                matches!(d, hn_abi::pipeline::PipelineDesc::Compute(_))
            };
            let all: Vec<_> = archive
                .descriptions()
                .filter(|d| compute(d))
                .cloned()
                .collect();
            assert_eq!(all.len(), 5);
            all.iter().for_each(|d| assert!(archive.forget(d)));
        }
        let mut g = Game::start(archive, (16, 16), |_| [0; 4]).expect("Direct3D");
        let dir = archive_dir().join("dxbc");
        let file = std::fs::read_dir(dir)
            .expect("shaders")
            .map(|e| e.expect("a file").path());
        let code = file
            .filter(|p| p.to_string_lossy().contains("/01f7e1ff"))
            .map(|p| std::fs::read(p).expect("a shader"));
        let code = code.last().expect("the shader");
        let device = g.device;
        let mut out = 0u64;
        let args = [at(&code[..]), code.len() as u64, 0, room(&mut out)];
        match which.as_str() {
            "method" => g.call(device, dev::HULL_SHADER, &args, None),
            "request" => {
                let desc = Texture2DDesc {
                    samples: 4,
                    ..texture(8, 8, 28, BIND_TARGET)
                };
                g.call(
                    device,
                    dev::TEXTURE_2D,
                    &[at(&desc), 0, room(&mut out)],
                    None,
                )
            }
            _ => {
                let shader = g.create(dev::COMPUTE_SHADER, &args[..3]);
                g.context(ctx::CS_SHADER, &[shader, 0, 0]);
                g.context(ctx::DISPATCH, &[1, 1, 1])
            }
        };
        std::process::exit(0); // not refused: the parent sees the 0
    }
    for (which, code, says) in [
        ("method", 70, "ID3D11Device::CreateHullShader"),
        ("request", 70, "CreateTexture2D"),
        ("pipeline", 71, "01f7e1ff"),
    ] {
        let me = std::env::current_exe().expect("this program");
        let run = std::process::Command::new(me)
            .args(["--exact", "refusals_are_loud", "--nocapture"])
            .env(WHICH, which)
            .output()
            .expect("it starts");
        let text = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(code), "{which}: {text}");
        assert!(
            text.contains(&format!("stop {code}: ")) && text.contains(says),
            "{which}: {text}"
        );
    }
    // The tables say themselves which methods are unfinished. Making hull, domain and geometry shaders is.
    let tables = hn_d3d11::com::tables();
    for name in ["HullShader", "DomainShader", "GeometryShader"] {
        let create = format!("ID3D11Device::Create{name}");
        assert!(
            tables
                .iter()
                .flatten()
                .any(|m| *m == (create.as_str(), false)),
            "{create}"
        );
    }
    // And no method Halo 3 calls is, by the numbers read from halo3.dll.
    let context = [
        2, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 24, 25, 26, 27, 28, 29, 30, 33, 35,
        36, 41, 43, 44, 45, 46, 47, 48, 50, 53, 55, 67, 68, 69, 70, 71, 110, 111,
    ];
    let device = [
        3, 5, 6, 7, 8, 9, 10, 11, 12, 15, 18, 20, 21, 22, 23, 24, 25, 29, 40,
    ];
    for (name, called) in [
        ("ID3D11Device", &device[..]),
        ("ID3D11DeviceContext", &context),
        ("IDXGISwapChain", &[2, 8, 9, 13]),
        ("IDXGIFactory1", &[2, 10]),
    ] {
        let table = tables
            .iter()
            .find(|t| t[0].0 == format!("{name}::QueryInterface"))
            .expect("a table");
        called
            .iter()
            .for_each(|n| assert!(table[*n].1, "{}", table[*n].0));
    }
}

/// Halo 3 asks for one HUD layout whose names do not fit its shader, ignores the answer and draws with the layout bound
/// before. The answer is Direct3D's, `E_INVALIDARG`, and the bound layout still serves the next draw.
#[test]
fn a_layout_that_does_not_fit_is_refused_and_the_bound_one_stays() {
    let mut g = start();
    // A depth-only pipeline of Step 0's list: the least that has to be bound for a draw.
    let archive = open_archive(&archive_dir()).expect("Step 0's archive");
    let desc = archive
        .descriptions()
        .find_map(|d| match d {
            PipelineDesc::Render(r)
                if r.ps.is_none()
                    && r.rtv_formats.is_empty()
                    && r.dsv_format == 20
                    && r.topology == 4
                    && !r.input_layout.is_empty()
                    && r.input_layout.iter().all(|e| !e.per_instance) =>
            {
                Some(r.clone())
            }
            _ => None,
        })
        .expect("a depth-only pipeline");
    let code = std::fs::read(archive_dir().join(format!("dxbc/{}.dxbc", desc.vs))).expect("shader");
    let names: Vec<_> = desc
        .input_layout
        .iter()
        .map(|e| std::ffi::CString::new(e.semantic.as_str()).expect("a name"))
        .collect();
    let mut elements: Vec<ElementDesc> = desc
        .input_layout
        .iter()
        .zip(&names)
        .map(|(e, name)| ElementDesc {
            semantic: at(name.as_bytes()),
            index: e.index,
            format: e.format,
            slot: e.slot,
            offset: e.offset,
            per_instance: 0,
            step_rate: 0,
        })
        .collect();
    let count = elements.len() as u64;
    let device = g.device;
    let shader = [at(&code[..]), code.len() as u64];
    let vs = g.create(dev::VERTEX_SHADER, &[shader[0], shader[1], 0]);
    let layout = g.create(
        dev::INPUT_LAYOUT,
        &[at(&elements[..]), count, shader[0], shader[1]],
    );
    // 20 is D32 with stencil, over the typeless 19.
    let depth = texture(16, 16, 19, BIND_DEPTH);
    let z = g.create(dev::TEXTURE_2D, &[at(&depth), 0]);
    let view = DsvDesc {
        format: 20,
        dimension: 3,
        flags: 0,
        union: [0; 3],
    };
    let zv = g.create(dev::DEPTH_VIEW, &[z, at(&view)]);
    let zeros = bytes(4096).iter().map(|_| 0).collect::<Vec<u8>>();
    let vertices = g.buffer(buffer(4096, 1), Some(&zeros));
    let port = Viewport {
        x: 0.0,
        y: 0.0,
        width: 16.0,
        height: 16.0,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    g.context(ctx::VS_SHADER, &[vs, 0, 0]);
    g.context(ctx::PS_SHADER, &[0, 0, 0]);
    g.context(ctx::INPUT_LAYOUT, &[layout]);
    for slot in desc.input_layout.iter().map(|e| e.slot) {
        let (of, stride, offset) = (vertices, 256u32, 0u32);
        g.context(
            ctx::VERTEX_BUFFERS,
            &[slot.into(), 1, at(&of), at(&stride), at(&offset)],
        );
    }
    g.context(ctx::TOPOLOGY, &[4]);
    g.context(ctx::VIEWPORTS, &[1, at(&port)]);
    g.context(ctx::TARGETS, &[0, 0, zv]);

    // The same elements, one under a name the shader does not ask for.
    let other = std::ffi::CString::new("NOT_THERE").expect("a name");
    elements[0].semantic = at(other.as_bytes());
    let mut out = u64::MAX;
    let args = [
        at(&elements[..]),
        count,
        shader[0],
        shader[1],
        room(&mut out),
    ];
    let answer = g.call(device, dev::INPUT_LAYOUT, &args, None) as u32;
    assert_eq!((answer, out), (E_INVALIDARG, 0));
    // Without the first layout this draw would end the program.
    g.context(ctx::DRAW, &[3, 0]);
    g.layer.finish();

    g.context(ctx::CLEAR_STATE, &[]);
    for o in [layout, vs, zv, z, vertices] {
        g.release(o);
    }
}

#[test]
fn objects_attached_to_objects() {
    const GET_PRIVATE: usize = 4;
    const SET_INTERFACE: usize = 6;
    let mut g = start();
    let owner = g.buffer(buffer(16, 1), None);
    let guest = g.buffer(buffer(16, 1), None);
    let name = [7u8; 16];
    assert_eq!(g.call(owner, SET_INTERFACE, &[at(&name), guest], None), 0);
    // The owner holds one of its own, and whoever asks gets another.
    let (mut len, mut found) = (8u32, 0u64);
    let args = [at(&name), room(&mut len), room(&mut found)];
    assert_eq!(g.call(owner, GET_PRIVATE, &args, None), 0);
    assert_eq!((len, found), (8, guest));
    assert_eq!(g.release(guest), 2);
    assert_eq!(g.release(guest), 1);
    // The last one goes with the owner.
    let before = LIVE.load(Relaxed);
    assert_eq!(g.release(owner), 0);
    assert_eq!(LIVE.load(Relaxed), before - 2);
}

#[test]
fn swap_chain_ring_promotes_all_slots_together() {
    let mut g = start();
    const TEXTURE2D: Guid = Guid {
        a: 0x6f15_aaf2,
        b: 0xd208,
        c: 0x4e89,
        d: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
    };
    let chain = g.chain;
    // Fresh 3-slot back-buffer ring so none of the slots start promoted.
    assert_eq!(g.call(chain, 13, &[2, 64, 32, 0, 0], None) as u32, S_OK);
    let mut back = 0u64;
    assert_eq!(
        g.call(chain, 9, &[0, at(&TEXTURE2D), room(&mut back)], None) as u32,
        S_OK
    );
    // An alternate-format SRV on slot 0 (DXGI_FORMAT_R8G8B8A8_UINT = 30 on UNORM = 28)
    // must promote every slot in the ring at once.
    let uint_srv = SrvDesc {
        format: 30,
        dimension: 4,
        union: [0, 1, 0, 0],
    };
    let srv = g.create(dev::SHADER_VIEW, &[back, at(&uint_srv)]);
    g.release(srv);
    let rtv = g.create(dev::TARGET_VIEW, &[back, 0]);
    let first = SEEN.lock().expect("no panic").len();
    for n in 0..3u8 {
        g.context(
            ctx::CLEAR_TARGET,
            &[rtv, at(&[f32::from(n + 10) / 255.0, 1.0, 0.0, 1.0])],
        );
        assert_eq!(g.call(chain, 8, &[1, 0], None) as u32, S_OK);
    }
    g.release(rtv);
    g.release(back);
    g.layer.finish();
    let seen = SEEN.lock().expect("no panic");
    let promoted = PIXEL_FORMAT_VIEWS.lock().expect("no panic");
    assert_eq!(seen.len(), first + 3);
    let allocations: std::collections::BTreeSet<_> =
        seen[first..].iter().map(|s| s.allocation).collect();
    assert_eq!(allocations.len(), 3);
    for n in 0..3 {
        assert!(
            promoted[first + n],
            "swap-chain ring slot {n} was not promoted with slot 0"
        );
        assert_eq!(seen[first + n].pixel, [n as u8 + 10, 255, 0, 255]);
    }
}
