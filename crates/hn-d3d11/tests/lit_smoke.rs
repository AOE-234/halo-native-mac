//! Halo 2's lit smoke, step 2: our kernel on the GPU against the game's own two domain shaders on the processor, with
//! made-up smoke, lights and shadows. Needs `HN_LIT_DIR`, a folder with `draw.package` and with both domain shaders as
//! `ID.dxbc` (`checks/BOOT-H1-H2.zsh` makes the first); without it nothing is tested. No game, nothing shown.
#[allow(dead_code)]
#[path = "../../../offline/hn-h2-pipelines/src/cache.rs"]
mod cache;
#[path = "game/dxbc.rs"]
mod dxbc;

use dxbc::{Patch, Program, World, from_half, to_half};
use hn_shaders::{
    lit_particles::{self as lit, CORNERS, EXPAND, MOST, POINTS, PROJECTED, SHAPE, WORLD},
    package::Package,
};
use objc2::{rc::Retained, runtime::ProtocolObject as Obj};
use objc2_foundation::NSString;
use objc2_metal::*;
use std::collections::BTreeSet;

type Row = [f32; 4];

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u32 {
        let v = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d);
        self.0 = v.wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as u32
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.next() % 65536) as f32 / 65536.0
    }
    fn row(&mut self, low: f32, high: f32) -> Row {
        [0; 4].map(|_| self.between(low, high))
    }
}

const SIDE: usize = 16;
/// Which lights reach a cell of the screen; the four bytes are not in the order of the bits.
fn mask(x: usize, y: usize) -> [u8; 4] {
    let n = (x * 7 + y * 13) as u8;
    [n & 5, n >> 5 & 1, (n & 3 == 1).into(), n >> 2 & 0x12]
}
/// The depth of the shadow map there. Steps of a whole quarter, so that last bits decide nothing.
fn depth(x: usize, y: usize) -> f32 {
    ((x * 5 + y * 3) % 4) as f32 * 0.25 + 0.1
}
fn texture(slot: u32, at: [u32; 4]) -> [u32; 4] {
    if slot == 126 {
        return match at {
            [x, y, ..] if (x as usize) < SIDE && (y as usize) < SIDE => {
                mask(x as usize, y as usize).map(u32::from)
            }
            _ => [0; 4],
        };
    }
    // The nearest texel, and the last one beyond the edge.
    let place = |v: u32| ((f32::from_bits(v) * SIDE as f32).floor()).clamp(0.0, SIDE as f32 - 1.0);
    [depth(place(at[0]) as usize, place(at[1]) as usize).to_bits(); 4]
}

fn lights(dice: &mut Dice) -> Vec<Row> {
    let mut c: Vec<Row> = (0..705).map(|_| dice.row(-1.0, 1.0)).collect();
    let shadowed = dice.next() % 5;
    c[344][0] = shadowed as f32;
    for row in &mut c[..8] {
        // Up to six maps, as a lamp that shines all around has.
        row[0] = (dice.next() % 7) as f32;
    }
    for row in &mut c[200..248] {
        let low = dice.between(0.0, 0.4);
        *row = [low, 1.0 - low, 0.0, 0.0];
    }
    let all = (0..8)
        .map(|i| 345 + 5 * i)
        .chain((0..64).map(|i| 385 + 5 * i));
    for at in all {
        // Lamps with a place, and now and then a sun.
        c[at][3] = if dice.next().is_multiple_of(5) {
            0.0
        } else {
            1.0
        };
        c[at + 1] = dice.row(0.0, 1.0);
        c[at + 2][3] = dice.between(0.0, 2.0);
        c[at + 4][0] = dice.between(0.0, 0.05);
    }
    c
}

fn bits(rows: &[Row]) -> Vec<[u32; 4]> {
    rows.iter().map(|r| r.map(f32::to_bits)).collect()
}

#[test]
fn the_kernel_does_what_the_domain_shaders_say() {
    // The other test program uses these; here they are only checked to fit each other.
    assert_eq!(from_half(to_half(0.5)), 0.5);
    let Some(dir) = std::env::var_os("HN_LIT_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let read =
        |name: String| std::fs::read(dir.join(&name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let package = Package::read(&read("draw.package".into())).expect("a package");
    let ours = package.functions.iter().find(|f| f.name == EXPAND);
    let library = &ours.expect("our kernel").library;
    let gpu = Gpu::new(library);
    let mut originals = std::collections::BTreeMap::new();
    if let Some(sdc) = std::env::var_os("HN_LIT_SDC") {
        cache::sdc(&std::fs::read(sdc).unwrap(), |_, b| {
            for id in [WORLD, PROJECTED] {
                if b.starts_with(b"DXBC") && b.get(4..20) == Some(&id.0) {
                    originals.insert(id, b.to_vec());
                }
            }
            Ok(())
        })
        .unwrap();
    }
    println!("indirect smoke draw arguments: {}", gpu.indirect);
    let cuts = lit::cuts();
    for (shader, projects) in [(PROJECTED, false), (WORLD, true)] {
        let code = originals
            .remove(&shader)
            .unwrap_or_else(|| read(format!("{shader}.dxbc")));
        let program = Program::read(&code);
        let (mut used, mut words, mut shaky, mut off) = (BTreeSet::new(), 0, 0, 0);
        for seed in 0..12u64 {
            let mut dice = Dice(seed * 977 + u64::from(projects));
            let mut view: Vec<Row> = (0..6).map(|_| dice.row(-1.0, 1.0)).collect();
            view[0][..2].copy_from_slice(&[SIDE as f32; 2]);
            view[5] = [0.1, 0.1, 0.1, 3.0]; // in front of the eye
            let constants = lights(&mut dice);
            // One copy, whose four triangles are cut in different ways.
            let mut shape: Vec<Vec<Row>> = (0..SHAPE)
                .map(|_| (0..7).map(|_| dice.row(-1.0, 1.0)).collect())
                .collect();
            let triangles = [[0u32, 1, 2], [2, 3, 4], [5, 6, 7], [7, 0, 3]];
            let asked = |seed: u64, n: usize| match (seed, n) {
                (0, 0) => f32::NAN,
                (0, 1) => 0.0,
                (0, 2) => -1.0,
                (0, _) => 40.0,
                _ => (seed as usize * 4 + n) as f32 * 0.37 % 9.0 + 0.01,
            };
            for (n, t) in triangles.iter().enumerate() {
                shape[t[0] as usize][2][0] = asked(seed, n);
            }
            let (points, parts) = gpu.run(&view, &constants, &shape, &triangles, projects, &cuts);
            for (n, t) in triangles.iter().enumerate() {
                let asked = shape[t[0] as usize][2][0];
                let cut = match asked {
                    v if v.is_nan() => MOST,
                    v if v <= 0.0 => 0,
                    v => v.min(MOST as f32).ceil() as usize,
                };
                assert_eq!(parts[n] as usize, cut, "{asked}");
                let row = &cuts.corners[cut * CORNERS..][..CORNERS];
                let there = row.iter().filter(|c| **c != u16::MAX).max();
                for point in 0..there.map_or(0, |c| usize::from(*c) + 1) {
                    let mut run = |nudge: u32| {
                        let mut w = World {
                            constants: vec![bits(&view), bits(&constants)],
                            resources: vec![],
                            unordered: (4, vec![]),
                            texel: [0.0; 4],
                            nudge,
                            patch: Patch {
                                corners: t.map(|c| bits(&shape[c as usize])).to_vec(),
                                at: cuts.points[cut * POINTS + point].map(f32::to_bits),
                                output: [[0; 4]; 8],
                                texture: Some(texture),
                            },
                        };
                        program.run(&mut w, 1, &mut used).expect("it ends");
                        w.patch.output.map(|r| r.map(f32::from_bits))
                    };
                    let (want, other, third) = (run(0), run(0x1234_5671), run(0x7654_3211));
                    let got = &points[n * POINTS + point];
                    // The kernel has the place last; the other way round it is o0, then o1 to o6.
                    for (o, width) in [(0, 4), (1, 4), (2, 4), (3, 4), (4, 3), (5, 3), (6, 3)] {
                        let row = got[(o + 6) % 7];
                        for c in 0..width {
                            let near = |a: f32, b: f32, part: f32| {
                                (a - b).abs() <= part * a.abs().max(1.0)
                            };
                            let w = want[o][c];
                            words += 1;
                            if !near(w, other[o][c], 2e-4) || !near(w, third[o][c], 2e-4) {
                                shaky += 1;
                            } else if !near(w, row[c], 1e-3) {
                                off += 1;
                                if off < 9 {
                                    println!(
                                        "seed {seed} triangle {n} point {point} o{o}.{c}: {w} and {}",
                                        row[c]
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        println!(
            "{shader}: {words} numbers, {shaky} shaky, {off} off, {} of {} instructions",
            used.len(),
            program.len()
        );
        assert_eq!(off, 0);
        assert!(shaky * 20 < words && used.len() * 100 > program.len() * 95);
    }
}

/// The kernel alone, bound as `h2_particles.rs` binds it.
struct Gpu {
    indirect: bool,
    device: Retained<Obj<dyn MTLDevice>>,
    queue: Retained<Obj<dyn MTLCommandQueue>>,
    state: Retained<Obj<dyn MTLComputePipelineState>>,
    textures: [Retained<Obj<dyn MTLTexture>>; 2],
    sampler: Retained<Obj<dyn MTLSamplerState>>,
}
type Memory = Retained<Obj<dyn MTLBuffer>>;

impl Gpu {
    fn new(library: &[u8]) -> Self {
        let library_bytes = library;
        let device = MTLCreateSystemDefaultDevice().expect("a GPU");
        let file = std::env::temp_dir().join(format!("hn-lit-{}.metallib", std::process::id()));
        std::fs::write(&file, library).expect("room for the library");
        let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(
            &file.display().to_string(),
        ));
        let library = device.newLibraryWithURL_error(&url);
        std::fs::remove_file(&file).expect("our own file");
        let kernel = library
            .expect("a library")
            .newFunctionWithName(&NSString::from_str(EXPAND))
            .expect("the kernel");
        let texture = |format, bytes: &[u8]| {
            let d = MTLTextureDescriptor::new();
            // SAFETY: a small texture, filled with as many bytes as it has.
            unsafe {
                d.setWidth(SIDE);
                d.setHeight(SIDE);
                d.setPixelFormat(format);
                d.setUsage(MTLTextureUsage::ShaderRead);
                let t = device.newTextureWithDescriptor(&d).expect("a texture");
                let whole = MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width: SIDE,
                        height: SIDE,
                        depth: 1,
                    },
                };
                assert_eq!(bytes.len(), 4 * SIDE * SIDE);
                let at = std::ptr::NonNull::new(bytes.as_ptr().cast_mut().cast()).expect("bytes");
                t.replaceRegion_mipmapLevel_withBytes_bytesPerRow(whole, 0, at, 4 * SIDE);
                t
            }
        };
        let all = || (0..SIDE * SIDE).map(|n| (n % SIDE, n / SIDE));
        let masks: Vec<u8> = all().flat_map(|(x, y)| mask(x, y)).collect();
        let depths: Vec<u8> = all().flat_map(|(x, y)| depth(x, y).to_le_bytes()).collect();
        let d = MTLSamplerDescriptor::new();
        d.setSupportArgumentBuffers(true);
        Self {
            indirect: hn_d3d11::archive::counts_corners(library_bytes),
            queue: device.newCommandQueue().expect("a queue"),
            state: device
                .newComputePipelineStateWithFunction_error(&kernel)
                .expect("a pipeline"),
            textures: [
                texture(MTLPixelFormat::RGBA8Uint, &masks),
                texture(MTLPixelFormat::R32Float, &depths),
            ],
            sampler: device.newSamplerStateWithDescriptor(&d).expect("a sampler"),
            device,
        }
    }

    fn memory<T: Copy>(&self, what: &[T]) -> Memory {
        let (len, options) = (size_of_val(what), MTLResourceOptions::StorageModeShared);
        let b = self.device.newBufferWithLength_options(len, options);
        let b = b.expect("memory");
        // SAFETY: new memory of this length.
        unsafe {
            let to = b.contents().cast::<T>().as_ptr();
            to.copy_from_nonoverlapping(what.as_ptr(), what.len());
        }
        b
    }

    fn run(
        &self,
        view: &[Row],
        lights: &[Row],
        shape: &[Vec<Row>],
        triangles: &[[u32; 3]; 4],
        projects: bool,
        cuts: &lit::Cuts,
    ) -> (Vec<[Row; 7]>, Vec<u32>) {
        let (view, lights) = (self.memory(view), self.memory(lights));
        let tables = self.memory(&[view.gpuAddress(), lights.gpuAddress()]);
        let ids = self.textures.each_ref().map(|t| t.gpuResourceID().to_raw());
        let sampler = self.sampler.gpuResourceID().to_raw();
        let resources = self.memory(&[ids[0], 0, ids[1], 0, sampler, sampler, 0]);
        let out = self.memory(&vec![[[0f32; 4]; 7]; triangles.len() * POINTS]);
        let parts = self.memory(&[0u32, 4, 0, 0, 0, 0, 0, 0]);
        let ours = [
            self.memory(&[
                triangles.len() as u32,
                projects.into(),
                if self.indirect { 3 } else { 1 },
            ]),
            self.memory(shape.concat().as_slice()),
            self.memory(triangles.as_flattened()),
            self.memory(&cuts.points),
            out.clone(),
            parts.clone(),
        ];
        let commands = self.queue.commandBuffer().expect("commands");
        let e = commands.computeCommandEncoder().expect("an encoder");
        e.setComputePipelineState(&self.state);
        let one_row = |width| MTLSize {
            width,
            height: 1,
            depth: 1,
        };
        // SAFETY: the places and sizes are those of `h2_lit_expand`, and all of it lives until the GPU is done.
        unsafe {
            for (i, b) in ours.iter().enumerate() {
                e.setBuffer_offset_atIndex(Some(b), if i == 5 { 16 } else { 0 }, i);
            }
            e.setBuffer_offset_atIndex(Some(&tables), 0, 29);
            e.setBuffer_offset_atIndex(Some(&resources), 0, 30);
        }
        for b in [&view, &lights] {
            e.useResource_usage(Obj::from_ref(&**b), MTLResourceUsage::Read);
        }
        for t in &self.textures {
            e.useResource_usage(Obj::from_ref(&**t), MTLResourceUsage::Read);
        }
        if self.indirect {
            e.dispatchThreads_threadsPerThreadgroup(one_row(triangles.len() * POINTS), one_row(64));
        } else {
            e.dispatchThreadgroups_threadsPerThreadgroup(one_row(triangles.len()), one_row(POINTS));
        }
        e.endEncoding();
        commands.commit();
        commands.waitUntilCompleted();
        assert_eq!(commands.status(), MTLCommandBufferStatus::Completed);
        // SAFETY: the GPU is done, and both have what is read.
        unsafe {
            let points = out.contents().cast().as_ptr();
            let points = std::slice::from_raw_parts(points, triangles.len() * POINTS).to_vec();
            let parts = std::slice::from_raw_parts(parts.contents().cast::<u32>().as_ptr(), 8);
            if self.indirect {
                let n = *parts[4..].iter().max().unwrap();
                let count = cuts.corners[(n as usize * CORNERS)..][..CORNERS]
                    .iter()
                    .filter(|&&i| i != u16::MAX)
                    .count();
                assert_eq!(&parts[..4], &[count as u32, 4, 0, 0]);
            }
            (points, parts[4..].to_vec())
        }
    }
}
