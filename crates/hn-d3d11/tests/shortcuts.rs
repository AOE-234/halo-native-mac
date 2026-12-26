//! The shortcuts must leave the same bytes behind as the long way: Halo 3's own shaders, once so that a shortcut is taken
//! and once with something in between that forbids it.
mod game;

use game::{Game, at, buffer, ctx, dev, dynamic, texture};
use hn_abi::pipeline::ShaderId;
use hn_d3d11::{SPARED, abi::*};
use hn_h3::shortcuts::SHORTCUTS;
use std::sync::atomic::Ordering::Relaxed;

fn code(g: &mut Game, method: usize, id: ShaderId) -> (u64, Vec<u8>) {
    let file = game::archive_dir().join(format!("dxbc/{id}.dxbc"));
    let code = std::fs::read(file).expect("the shader");
    let made = g.create(method, &[at(&code[..]), code.len() as u64, 0]);
    (made, code)
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Where the engine writes its bits: the number the pixel shader divides by, its switch, and the bit.
const STAMPS: [(f32, u32, u8); 6] = [
    (1.0, 1, 1),
    (1.0, 0, 2),
    (2.0, 1, 4),
    (2.0, 0, 8),
    (4.0, 1, 16),
    (8.0, 0, 32),
];

/// What the stencil plane, the depth and the colour hold after the stamps, and how many draws were spared.
fn stamp(g: &mut Game, adds: bool, queried: bool, corner: f32) -> (Vec<u8>, Vec<u8>, u64) {
    const SIZE: (u32, u32) = (96, 40);
    let (vs, vertex) = code(g, dev::VERTEX_SHADER, SHORTCUTS.stamps[0].0);
    let (ps, _) = code(g, dev::PIXEL_SHADER, SHORTCUTS.stamps[0].1);
    let names = [c"POSITION", c"TEXCOORD", c"COLOR"];
    let elements: Vec<ElementDesc> = [(16, 0), (16, 8), (87, 16)]
        .iter()
        .zip(names)
        .map(|(&(format, offset), name)| ElementDesc {
            semantic: at(name.to_bytes()),
            index: 0,
            format,
            slot: 0,
            offset,
            per_instance: 0,
            step_rate: 0,
        })
        .collect();
    let layout = g.create(
        dev::INPUT_LAYOUT,
        &[at(&elements[..]), 3, at(&vertex[..]), vertex.len() as u64],
    );
    let mut blend = BlendDesc::default();
    blend.targets[0].enable = 1;
    if adds {
        (blend.targets[0].dst, blend.targets[0].dst_alpha) = (2, 2);
    } else {
        blend.independent = 1;
        blend.targets[0].write_mask = 0;
    }
    let blend = g.create(dev::BLEND, &[at(&blend)]);
    let raster = RasterizerDesc {
        cull: 1,
        ..RasterizerDesc::default()
    };
    let raster = g.create(dev::RASTERIZER, &[at(&raster)]);
    let color = texture(SIZE.0, SIZE.1, 27, BIND_TARGET);
    let c = g.create(dev::TEXTURE_2D, &[at(&color), 0]);
    let view = RtvDesc {
        format: 29,
        dimension: 4,
        union: [0; 3],
    };
    let cv = g.create(dev::TARGET_VIEW, &[c, at(&view)]);
    let depth = texture(SIZE.0, SIZE.1, 19, BIND_DEPTH);
    let z = g.create(dev::TEXTURE_2D, &[at(&depth), 0]);
    let view = DsvDesc {
        format: 20,
        dimension: 3,
        flags: 0,
        union: [0; 3],
    };
    let zv = g.create(dev::DEPTH_VIEW, &[z, at(&view)]);
    let corners = [
        (-corner, corner),
        (corner, corner),
        (-corner, -corner),
        (corner, -corner),
    ];
    let vertices: Vec<u32> = corners
        .iter()
        .flat_map(|(x, y)| [x.to_bits(), y.to_bits(), 0, 0, u32::MAX])
        .collect();
    let v = g.buffer(dynamic(80, 1), None);
    g.write(v, MAP_WRITE_DISCARD, 0, &bytes(&vertices));
    let b = g.buffer(dynamic(32, BIND_CONSTANT), None);
    let port = Viewport {
        x: 0.0,
        y: 0.0,
        width: SIZE.0 as f32,
        height: SIZE.1 as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    let context = g.context;
    g.context(ctx::CLEAR_TARGET, &[cv, at(&[0.3f32, 0.6, 0.9, 0.5])]);
    let both = (CLEAR_DEPTH | CLEAR_STENCIL).into();
    g.call(
        context,
        ctx::CLEAR_DEPTH,
        &[zv, both, 0, 0x40],
        Some((3, 0.25)),
    );
    let count = QueryDesc { kind: 1, misc: 0 };
    let query = g.create(dev::QUERY, &[at(&count)]);
    if queried {
        g.context(ctx::BEGIN, &[query]);
    }
    g.context(ctx::VS_SHADER, &[vs, 0, 0]);
    g.context(ctx::PS_SHADER, &[ps, 0, 0]);
    g.context(ctx::INPUT_LAYOUT, &[layout]);
    let (stride, offset) = (20u32, 0u32);
    g.context(
        ctx::VERTEX_BUFFERS,
        &[0, 1, at(&v), at(&stride), at(&offset)],
    );
    g.context(ctx::TOPOLOGY, &[5]);
    g.context(ctx::VIEWPORTS, &[1, at(&port)]);
    g.context(ctx::RASTERIZER, &[raster]);
    g.context(ctx::BLEND, &[blend, at(&[1.0f32; 4]), 0xffff_ffff]);
    g.context(ctx::TARGETS, &[1, at(&cv), zv]);
    g.context(ctx::PS_CONSTANTS, &[0, 1, at(&b)]);
    let before = SPARED.stamps.load(Relaxed);
    let mut states = vec![];
    for (size, checkers, bit) in STAMPS {
        let constants = [size.to_bits(), 0, 0, 0, checkers, 0, 0, 0];
        g.write(b, MAP_WRITE_DISCARD, 0, &bytes(&constants));
        let face = FaceDesc {
            fail: 1,
            depth_fail: 1,
            pass: 3,
            func: 8,
        };
        let state = DepthStencilDesc {
            depth_enable: 0,
            stencil_enable: 1,
            write_mask: bit,
            front: face,
            back: face,
            ..DepthStencilDesc::default()
        };
        let state = g.create(dev::DEPTH_STENCIL, &[at(&state)]);
        g.context(ctx::DEPTH_STENCIL, &[state, 0xff]);
        g.context(ctx::DRAW, &[4, 0]);
        states.push(state);
    }
    let spared = SPARED.stamps.load(Relaxed) - before;
    if queried {
        g.context(ctx::END, &[query]);
    }
    let row = 8 * SIZE.0 as usize;
    let depths = g.read_texture(z, depth, 0, row, SIZE.1 as usize);
    let colors = g.read_texture(c, color, 0, row / 2, SIZE.1 as usize);
    g.context(ctx::CLEAR_STATE, &[]);
    states.extend([query, b, v, zv, z, cv, c, raster, blend, layout, ps, vs]);
    for o in states {
        g.release(o);
    }
    (depths, colors, spared)
}

#[test]
fn stamps_in_one_draw_leave_what_six_leave() {
    let mut g = game::shared(|_| [0; 4]);
    g.layer.take_shortcuts(&SHORTCUTS);
    for adds in [false, true] {
        let (depths, colors, spared) = stamp(&mut g, adds, true, 0.5);
        assert_eq!(spared, 0, "the long way");
        let pixels = depths.as_chunks::<8>().0;
        let seen: std::collections::BTreeSet<u8> = pixels.iter().map(|p| p[4]).collect();
        assert!(seen.len() > 16, "a pattern: {seen:?}");
        let quick = stamp(&mut g, adds, false, 0.5);
        assert!(
            quick == (depths, colors, 6),
            "adds: {adds}, spared {}",
            quick.2
        );
        // A quad that leaves an edge free is drawn as the game says.
        let (cut, _, spared) = stamp(&mut g, adds, false, 0.4);
        assert_eq!((spared, cut[4]), (0, 0x40));
    }
}

/// Moves particles in batches, first number and end of each, and gives them back. `apart` puts a copy between them.
fn move_particles(g: &mut Game, batches: &[(u32, u32)], apart: bool) -> (Vec<u8>, u64) {
    const ENTRIES: u32 = 512;
    const STRIDE: u32 = 0x40;
    let mut dice = 7u64;
    let mut roll = || {
        dice = dice
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (dice >> 40) as u32
    };
    let (shader, _) = code(g, dev::COMPUTE_SHADER, SHORTCUTS.particles[0].0);
    let mut made = vec![shader];
    let mut last = 0;
    for (slot, rows) in [119u32, 1, 26, 1].into_iter().enumerate() {
        let floats: Vec<u32> = (0..4 * rows)
            .map(|_| ((roll() % 1024) as f32 / 1024.0).to_bits())
            .collect();
        last = g.buffer(dynamic(16 * rows, BIND_CONSTANT), None);
        g.write(last, MAP_WRITE_DISCARD, 0, &bytes(&floats));
        g.context(ctx::CS_CONSTANTS, &[slot as u64, 1, at(&last)]);
        made.push(last);
    }
    let start: Vec<u32> = (0..ENTRIES * STRIDE / 4)
        .map(|_| ((roll() % 4096) as f32 / 4096.0).to_bits())
        .collect();
    let desc = BufferDesc {
        misc: MISC_STRUCTURED,
        stride: STRIDE,
        ..buffer(ENTRIES * STRIDE, BIND_UNORDERED)
    };
    let particles = g.buffer(desc, Some(&bytes(&start)));
    let view = RtvDesc {
        format: 0,
        dimension: 1,
        union: [0, ENTRIES, 0],
    };
    let writable = g.create(dev::UNORDERED_VIEW, &[particles, at(&view)]);
    let (one, other) = (g.buffer(buffer(16, 1), None), g.buffer(buffer(16, 1), None));
    made.extend([writable, particles, one, other]);
    g.context(ctx::CS_WRITABLE, &[0, 1, at(&writable), 0]);
    g.context(ctx::CS_SHADER, &[shader, 0, 0]);
    let before = SPARED.waits.load(Relaxed);
    for (first, end) in batches {
        g.write(last, MAP_WRITE_DISCARD, 0, &bytes(&[*first, *end, 0, 0]));
        g.context(ctx::DISPATCH, &[1, 1, 1]);
        if apart {
            g.context(ctx::COPY, &[one, other]);
        }
    }
    let spared = SPARED.waits.load(Relaxed) - before;
    let got = g.read_buffer(particles, ENTRIES * STRIDE);
    assert_ne!(got, bytes(&start), "nothing moved");
    g.context(ctx::CLEAR_STATE, &[]);
    for o in made {
        g.release(o);
    }
    (got, spared)
}

#[test]
fn batches_side_by_side_move_particles_as_one_after_the_other() {
    let mut g = game::shared(|_| [0; 4]);
    g.layer.take_shortcuts(&SHORTCUTS);
    let all: Vec<(u32, u32)> = (0..8).map(|n| (64 * n, 500)).collect();
    // The same particle twice in a row: the second time has to wait for the first.
    let shared = [
        (0, 64),
        (64, 128),
        (32, 96),
        (96, 160),
        (0, 0),
        (0, 500),
        (0, 500),
    ];
    for (batches, spares) in [(&all[..], 7), (&shared[..], 3)] {
        let (want, spared) = move_particles(&mut g, batches, true);
        assert_eq!(spared, 0, "the long way");
        for _ in 0..20 {
            let (got, spared) = move_particles(&mut g, batches, false);
            assert_eq!(spared, spares);
            assert!(got == want, "{batches:?}");
        }
    }
}
