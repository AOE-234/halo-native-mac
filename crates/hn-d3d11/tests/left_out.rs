//! A match goes on when a drawing cannot be made: that one is left out, written down once, and the others are right. The
//! archive is Step 0's without one pipeline, and nothing is shown.
mod game;
#[path = "../../hn-h3/tests/names/mod.rs"]
mod names;

use game::{Game, archive_dir, at, buffer, ctx, dev, dynamic, open_archive, room, texture};
use hn_abi::{
    ShaderArchive,
    pipeline::{PipelineDesc, ShaderId},
    services::Pipeline,
};
use hn_d3d11::{
    PATCH_SHADERS,
    abi::*,
    archive::{Bindings, PipelineBinding, Prebuilt},
};
use hn_h3::shortcuts::SHORTCUTS;
use hn_shaders::lit_particles::{self as lit, HULL, PAIRS, WORLD};
use std::{
    process::Command,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

const SIZE: (u32, u32) = (96, 40);
/// The stencil before anything is drawn.
const CLEAR: u8 = 0x40;
const LIST: u32 = 4;
const STRIP: u32 = 5;
const PATCHES: u32 = 35;

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the layer has said was left out.
static TOLD: Mutex<Vec<String>> = Mutex::new(vec![]);
fn told() -> Vec<String> {
    std::mem::take(&mut lock(&TOLD))
}

/// Says of these pipelines that it has them too. A drawing that is left out must not get as far as using one: it is
/// another one's.
static MORE: Mutex<Vec<PipelineDesc>> = Mutex::new(vec![]);
/// What it did not have.
static ASKED: Mutex<Vec<PipelineDesc>> = Mutex::new(vec![]);

struct Archive {
    real: Prebuilt,
    /// One of the real ones of each kind.
    compute: PipelineDesc,
    render: PipelineDesc,
}
impl Archive {
    /// Without the pattern draw that adds to the colour. The one that leaves the colour alone stays.
    fn new() -> Self {
        let mut real = open_archive(&archive_dir()).expect("Step 0's archive");
        let all: Vec<_> = real.descriptions().cloned().collect();
        let pattern = |d: &&PipelineDesc, mask| {
            matches!(d, PipelineDesc::Render(r) if (r.vs, r.ps) == pair()
                && r.blend.targets[0].write_mask == mask)
        };
        let gone = all.iter().find(|d| pattern(d, 15)).expect("it is listed");
        assert!(real.forget(gone));
        let kept = all.iter().find(|d| pattern(d, 0)).expect("it is listed");
        let compute = all.iter().find(|d| matches!(d, PipelineDesc::Compute(_)));
        Self {
            real,
            compute: compute.expect("a compute step").clone(),
            render: kept.clone(),
        }
    }
    fn other<'a>(&'a self, desc: &'a PipelineDesc) -> &'a PipelineDesc {
        match desc {
            _ if !lock(&MORE).contains(desc) => desc,
            PipelineDesc::Compute(_) => &self.compute,
            PipelineDesc::Render(_) => &self.render,
        }
    }
}
impl ShaderArchive for Archive {
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        let found = self.real.find(self.other(desc));
        if found.is_none() {
            lock(&ASKED).push(desc.clone());
        }
        found
    }
    fn count(&self) -> usize {
        self.real.count()
    }
}
impl Bindings for Archive {
    fn bindings(&self, desc: &PipelineDesc) -> Option<PipelineBinding> {
        self.real.bindings(self.other(desc))
    }
}

fn pair() -> (ShaderId, Option<ShaderId>) {
    (SHORTCUTS.stamps[0].0, Some(SHORTCUTS.stamps[0].1))
}

fn start(goes_on: bool) -> Game {
    let g = Game::start(Archive::new(), (64, 32), |_| [0; 4]).expect("Direct3D");
    if goes_on {
        g.layer.leave_out(|what| lock(&TOLD).push(what.into()));
    }
    g
}
fn playing() -> MutexGuard<'static, Game> {
    static GAME: OnceLock<Mutex<Game>> = OnceLock::new();
    let g = lock(GAME.get_or_init(|| Mutex::new(start(true))));
    told();
    g
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}
fn shader(g: &mut Game, method: usize, id: ShaderId) -> (u64, Vec<u8>) {
    let file = archive_dir().join(format!("dxbc/{id}.dxbc"));
    let code = std::fs::read(file).expect("the shader");
    let made = g.create(method, &[at(&code[..]), code.len() as u64, 0]);
    (made, code)
}
/// A shader that has a name and does nothing: enough for a drawing that is never made.
fn nameless(kind: u32, id: ShaderId) -> Vec<u8> {
    let head = [1u32, 52, 1, 36].map(u32::to_le_bytes).concat();
    let code = [8u32, kind << 16 | 0x50, 2].map(u32::to_le_bytes).concat();
    [&b"DXBC"[..], &id.0, &head, b"SHEX", &code].concat()
}

/// A picture with a stencil, and Halo 3's quad that writes a chequered pattern into the stencil, once as the archive has it
/// (`listed`) and once as it does not.
struct Scene {
    vs: u64,
    ps: u64,
    layout: u64,
    listed: u64,
    missing: u64,
    color: u64,
    color_view: u64,
    depth: u64,
    depth_view: u64,
    vertices: u64,
    made: Vec<u64>,
}

impl Scene {
    fn new(g: &mut Game) -> Self {
        let (vs, code) = shader(g, dev::VERTEX_SHADER, SHORTCUTS.stamps[0].0);
        let (ps, _) = shader(g, dev::PIXEL_SHADER, SHORTCUTS.stamps[0].1);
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
        let args = [at(&elements[..]), 3, at(&code[..]), code.len() as u64];
        let layout = g.create(dev::INPUT_LAYOUT, &args);
        let mut blend = BlendDesc {
            independent: 1,
            ..BlendDesc::default()
        };
        blend.targets[0].enable = 1;
        blend.targets[0].write_mask = 0;
        let listed = g.create(dev::BLEND, &[at(&blend)]);
        (blend.independent, blend.targets[0].write_mask) = (0, 15);
        (blend.targets[0].dst, blend.targets[0].dst_alpha) = (2, 2);
        let missing = g.create(dev::BLEND, &[at(&blend)]);
        let raster = RasterizerDesc {
            cull: 1,
            ..RasterizerDesc::default()
        };
        let raster = g.create(dev::RASTERIZER, &[at(&raster)]);
        let desc = texture(SIZE.0, SIZE.1, 27, BIND_TARGET);
        let color = g.create(dev::TEXTURE_2D, &[at(&desc), 0]);
        let view = RtvDesc {
            format: 29,
            dimension: 4,
            union: [0; 3],
        };
        let color_view = g.create(dev::TARGET_VIEW, &[color, at(&view)]);
        let desc = texture(SIZE.0, SIZE.1, 19, BIND_DEPTH);
        let depth = g.create(dev::TEXTURE_2D, &[at(&desc), 0]);
        let view = DsvDesc {
            format: 20,
            dimension: 3,
            flags: 0,
            union: [0; 3],
        };
        let depth_view = g.create(dev::DEPTH_VIEW, &[depth, at(&view)]);
        let corners = [(-1f32, 1f32), (1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)];
        let corners: Vec<u32> = corners
            .iter()
            .flat_map(|(x, y)| [x.to_bits(), y.to_bits(), 0, 0, u32::MAX])
            .collect();
        let vertices = g.buffer(dynamic(80, 1), None);
        g.write(vertices, MAP_WRITE_DISCARD, 0, &bytes(&corners));
        // One pixel wide, and chequered.
        let constants = g.buffer(dynamic(32, BIND_CONSTANT), None);
        let numbers = [1f32.to_bits(), 0, 0, 0, 1, 0, 0, 0];
        g.write(constants, MAP_WRITE_DISCARD, 0, &bytes(&numbers));
        let s = Self {
            vs,
            ps,
            layout,
            listed,
            missing,
            color,
            color_view,
            depth,
            depth_view,
            vertices,
            made: vec![raster, constants],
        };
        g.context(ctx::CLEAR_TARGET, &[color_view, at(&[0f32; 4])]);
        let (context, both) = (g.context, (CLEAR_DEPTH | CLEAR_STENCIL).into());
        let args = [depth_view, both, 0, CLEAR.into()];
        g.call(context, ctx::CLEAR_DEPTH, &args, Some((3, 0.25)));
        g.context(ctx::RASTERIZER, &[raster]);
        g.context(ctx::PS_CONSTANTS, &[0, 1, at(&constants)]);
        s.bind(g);
        s
    }

    /// All that the listed quad needs, whatever was bound before.
    fn bind(&self, g: &mut Game) {
        let port = Viewport {
            x: 0.0,
            y: 0.0,
            width: SIZE.0 as f32,
            height: SIZE.1 as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        g.context(ctx::VS_SHADER, &[self.vs, 0, 0]);
        g.context(ctx::HS_SHADER, &[0, 0, 0]);
        g.context(ctx::DS_SHADER, &[0, 0, 0]);
        g.context(ctx::PS_SHADER, &[self.ps, 0, 0]);
        g.context(ctx::INPUT_LAYOUT, &[self.layout]);
        let (stride, offset) = (20u32, 0u32);
        let args = [0, 1, at(&self.vertices), at(&stride), at(&offset)];
        g.context(ctx::VERTEX_BUFFERS, &args);
        g.context(ctx::TOPOLOGY, &[STRIP.into()]);
        g.context(ctx::VIEWPORTS, &[1, at(&port)]);
        g.context(ctx::TARGETS, &[1, at(&self.color_view), self.depth_view]);
        self.blend(g, self.listed);
    }
    fn blend(&self, g: &mut Game, state: u64) {
        g.context(ctx::BLEND, &[state, at(&[1f32; 4]), 0xffff_ffff]);
    }

    /// The quads from here on set this bit of the stencil.
    fn bit(&mut self, g: &mut Game, bit: u8) {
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
        self.made.push(state);
    }

    /// How many pixels each value of the stencil has. Nothing may have touched the colour.
    fn end(self, g: &mut Game) -> Vec<(u8, usize)> {
        let (row, lines) = (8 * SIZE.0 as usize, SIZE.1 as usize);
        let desc = texture(SIZE.0, SIZE.1, 19, BIND_DEPTH);
        let depths = g.read_texture(self.depth, desc, 0, row, lines);
        let desc = texture(SIZE.0, SIZE.1, 27, BIND_TARGET);
        let colors = g.read_texture(self.color, desc, 0, row / 2, lines);
        assert!(colors.iter().all(|c| *c == 0));
        let mut seen = std::collections::BTreeMap::new();
        for p in depths.as_chunks::<8>().0 {
            *seen.entry(p[4]).or_default() += 1;
        }
        g.context(ctx::CLEAR_STATE, &[]);
        let own = [
            self.vs,
            self.ps,
            self.layout,
            self.listed,
            self.missing,
            self.color_view,
            self.color,
            self.depth_view,
            self.depth,
            self.vertices,
        ];
        for o in own.into_iter().chain(self.made) {
            g.release(o);
        }
        seen.into_iter().collect()
    }
}

const PIXELS: usize = (SIZE.0 * SIZE.1) as usize;
/// A chequered pattern in the lowest bit and nothing else.
fn chequered() -> Vec<(u8, usize)> {
    vec![(CLEAR, PIXELS / 2), (CLEAR | 1, PIXELS / 2)]
}

fn count(g: &mut Game, query: u64) -> u64 {
    let mut got = u64::MAX;
    while g.context(ctx::GET_DATA, &[query, room(&mut got), 8, 0]) as u32 == S_FALSE {}
    got
}

#[test]
fn a_missing_drawing_is_left_out_and_counts_nothing() {
    let mut g = playing();
    let desc = QueryDesc {
        kind: QUERY_OCCLUSION,
        misc: 0,
    };
    let [both, alone] = [(); 2].map(|()| g.create(dev::QUERY, &[at(&desc)]));
    let mut s = Scene::new(&mut g);
    g.context(ctx::BEGIN, &[both]);
    // More of them than a pass has places to count into.
    s.bit(&mut g, 2);
    s.blend(&mut g, s.missing);
    for _ in 0..5000 {
        g.context(ctx::DRAW, &[4, 0]);
    }
    s.bit(&mut g, 1);
    s.blend(&mut g, s.listed);
    g.context(ctx::DRAW, &[4, 0]);
    s.bit(&mut g, 4);
    s.blend(&mut g, s.missing);
    g.context(ctx::DRAW, &[4, 0]);
    g.context(ctx::END, &[both]);
    g.context(ctx::BEGIN, &[alone]);
    g.context(ctx::DRAW, &[4, 0]);
    g.context(ctx::END, &[alone]);
    assert_eq!(count(&mut g, both), PIXELS as u64 / 2);
    assert_eq!(count(&mut g, alone), 0, "as if it were hidden");
    // Other objects that say the same are the same gap.
    let mut again = Scene::new(&mut g);
    again.bit(&mut g, 2);
    again.blend(&mut g, again.missing);
    g.context(ctx::DRAW, &[4, 0]);
    assert_eq!(again.end(&mut g), [(CLEAR, PIXELS)]);
    s.bind(&mut g);
    assert_eq!(s.end(&mut g), chequered());
    g.release(both);
    g.release(alone);

    let told = told();
    assert_eq!(told.len(), 1, "{told:#?}");
    let (vs, ps) = pair();
    assert!(told[0].starts_with("pipeline not built ahead: Render("));
    for part in [vs.to_string(), ps.expect("one").to_string()] {
        assert!(told[0].contains(&part), "{part}: {}", told[0]);
    }
    for part in [
        "input_layout",
        "rtv_formats: [29]",
        "dsv_format: 20",
        "blend",
    ] {
        assert!(told[0].contains(part), "{part}: {}", told[0]);
    }
}

#[test]
fn what_stays_bound_from_another_drawing_costs_only_that_one() {
    let mut g = playing();
    let mut s = Scene::new(&mut g);
    // Every quad in between would leave this bit.
    s.bit(&mut g, 2);
    let (list, whole) = (LIST.into(), [4, 0]);

    g.context(ctx::TOPOLOGY, &[0]);
    g.context(ctx::DRAW, &whole);
    g.context(ctx::TOPOLOGY, &[PATCHES.into()]);
    g.context(ctx::DRAW, &whole);
    s.bind(&mut g);
    g.context(ctx::VS_SHADER, &[0, 0, 0]);
    g.context(ctx::DRAW, &whole);
    s.bind(&mut g);
    g.context(ctx::INDEX_BUFFER, &[0, 57, 0]);
    g.context(ctx::DRAW_INDEXED, &[4, 0, 0]);

    // A buffer of numbers where the pixel shader reads a picture.
    let (copy, _) = shader(&mut g, dev::PIXEL_SHADER, names::COPY);
    let (vs, _) = shader(&mut g, dev::VERTEX_SHADER, names::COPY_VERTEX);
    let numbers = g.buffer(buffer(256, BIND_SHADER), Some(&[0; 256]));
    let view = SrvDesc {
        format: 28,
        dimension: 1,
        union: [0, 64, 0, 0],
    };
    let wrong = g.create(dev::SHADER_VIEW, &[numbers, at(&view)]);
    g.context(ctx::VS_SHADER, &[vs, 0, 0]);
    g.context(ctx::PS_SHADER, &[copy, 0, 0]);
    g.context(ctx::PS_VIEWS, &[0, 1, at(&wrong)]);
    s.blend(&mut g, s.missing);
    g.context(ctx::TARGETS, &[1, at(&s.color_view), 0]);
    let desc = QueryDesc {
        kind: QUERY_OCCLUSION,
        misc: 0,
    };
    let query = g.create(dev::QUERY, &[at(&desc)]);
    g.context(ctx::BEGIN, &[query]);
    for _ in 0..10 {
        g.context(ctx::DRAW, &whole);
    }

    s.bind(&mut g);
    s.bit(&mut g, 1);
    g.context(ctx::DRAW, &whole);
    g.context(ctx::END, &[query]);
    assert_eq!(count(&mut g, query), PIXELS as u64 / 2);
    g.context(ctx::TOPOLOGY, &[list]);
    s.made.extend([query, wrong, numbers, vs, copy]);
    assert_eq!(s.end(&mut g), chequered());

    let told = told();
    let says = [
        "TOPOLOGY 0",
        "topology 35 with hull shader false",
        "without a vertex shader",
        "without an index buffer",
        "t0: a buffer where the shader reads a texture",
    ];
    assert_eq!(told.len(), says.len(), "{told:#?}");
    for (line, says) in told.iter().zip(says) {
        assert!(line.contains(says), "{says}: {line}");
    }
    assert!(told[4].contains(&names::COPY.to_string()), "{}", told[4]);
}

#[test]
fn lit_smoke_goes_as_a_whole() {
    let mut g = playing();
    let mut s = Scene::new(&mut g);
    s.bit(&mut g, 2);
    let (vs, ps) = PAIRS[0];
    let patch = |g: &mut Game, name: &str, code: &[u8]| {
        let (_, create) = PATCH_SHADERS.iter().find(|(n, _)| *n == name).expect(name);
        let mut out = 0u64;
        let args = [g.device, at(code), code.len() as u64, 0, room(&mut out)];
        assert_eq!(g.call_function(*create, &args) as u32, S_OK);
        out
    };
    let numbers = bytes(&[0x0001_0000, 2]);
    let indices = g.buffer(buffer(8, 2), Some(&numbers));
    s.made.push(indices);
    let (mut named, mut steps) = (vec![], vec![]);
    lock(&ASKED).clear();
    // Nobody has any of them, then all but one of them each time.
    for missing in [None, Some(0), Some(1), Some(2)] {
        let codes = [(1, vs), (0, ps), (3, HULL), (4, WORLD)].map(|(k, id)| nameless(k, id));
        let whole = |c: &[u8]| [at(c), c.len() as u64, 0];
        let made = [
            g.create(dev::VERTEX_SHADER, &whole(&codes[0])),
            g.create(dev::PIXEL_SHADER, &whole(&codes[1])),
            patch(&mut g, "ID3D11Device::CreateHullShader", &codes[2]),
            patch(&mut g, "ID3D11Device::CreateDomainShader", &codes[3]),
        ];
        for (method, shader) in [
            ctx::VS_SHADER,
            ctx::PS_SHADER,
            ctx::HS_SHADER,
            ctx::DS_SHADER,
        ]
        .into_iter()
        .zip(made)
        {
            g.context(method, &[shader, 0, 0]);
        }
        s.made.extend(made);
        g.context(ctx::TOPOLOGY, &[PATCHES.into()]);
        g.context(ctx::INDEX_BUFFER, &[indices, 57, 0]);
        if let Some(n) = missing {
            let mut there: Vec<PipelineDesc> = steps.clone();
            there.remove(n);
            *lock(&MORE) = there;
        }
        for _ in 0..3 {
            g.context(ctx::DRAW_INDEXED, &[3, 0, 0]);
        }
        if missing.is_none() {
            (named, steps) = (told(), std::mem::take(&mut *lock(&ASKED)));
            assert_eq!((named.len(), steps.len()), (3, 3), "{named:#?}");
            assert_eq!(steps[1], lit::expand());
        }
    }
    lock(&MORE).clear();
    assert_eq!(told(), [""; 0], "each step is named once");
    // Two of the steps have names of ours. Whoever adds them needs the game's own draw.
    for line in &named {
        assert!(line.starts_with("pipeline not built ahead: "), "{line}");
        for id in [vs, ps, HULL, WORLD] {
            assert!(line.contains(&id.to_string()), "{id}: {line}");
        }
    }
    s.bind(&mut g);
    s.bit(&mut g, 1);
    g.context(ctx::DRAW, &[4, 0]);
    assert_eq!(s.end(&mut g), chequered());
}
/// What still ends the match: all of it in a strict run, and a compute step always.
#[test]
fn a_strict_run_and_a_compute_step_still_stop() {
    const WHICH: &str = "HN_STOPS";
    if let Ok(which) = std::env::var(WHICH) {
        let mut g = start(which == "compute");
        let mut s = Scene::new(&mut g);
        s.bit(&mut g, 1);
        match which.as_str() {
            "drawing" => s.blend(&mut g, s.missing),
            "leftover" => drop(g.context(ctx::TOPOLOGY, &[0])),
            _ => {
                let code = nameless(5, ShaderId([0xab; 16]));
                let args = [at(&code[..]), code.len() as u64, 0];
                let step = g.create(dev::COMPUTE_SHADER, &args);
                g.context(ctx::CS_SHADER, &[step, 0, 0]);
                g.context(ctx::DISPATCH, &[1, 1, 1]);
            }
        }
        g.context(ctx::DRAW, &[4, 0]);
        std::process::exit(0); // it went on: the parent sees the 0
    }
    let (vs, _) = pair();
    for (which, code, says) in [
        ("drawing", 71, vs.to_string()),
        ("leftover", 70, "TOPOLOGY 0".into()),
        ("compute", 71, ShaderId([0xab; 16]).to_string()),
    ] {
        let run = Command::new(std::env::current_exe().expect("this program"))
            .args([
                "--exact",
                "a_strict_run_and_a_compute_step_still_stop",
                "--nocapture",
            ])
            .env(WHICH, which)
            .output()
            .expect("it starts");
        let text = String::from_utf8_lossy(&run.stderr);
        assert_eq!(run.status.code(), Some(code), "{which}: {text}");
        let line = format!("stop {code}: ");
        assert!(text.contains(&line) && text.contains(&says), "{text}");
    }
}

/// Everything that would reach the picture was left out: after three seconds of play the app hears of it, until something
/// reaches it again.
#[test]
fn a_picture_that_nothing_reaches_is_told() {
    const TEXTURE2D: Guid = Guid {
        a: 0x6f15_aaf2,
        b: 0xd208,
        c: 0x4e89,
        d: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
    };
    // In a program of its own: the layer names a gap once, and the others here wait to hear of this one.
    const OWN: &str = "HN_BLIND";
    if std::env::var_os(OWN).is_none() {
        let mut run = Command::new(std::env::current_exe().expect("this program"));
        run.args(["--exact", "a_picture_that_nothing_reaches_is_told"]);
        let run = run.env(OWN, "1").output().expect("it starts");
        assert!(run.status.success(), "{run:?}");
        return;
    }
    let mut g = start(true);
    let mut s = Scene::new(&mut g);
    s.bit(&mut g, 1);
    let (chain, mut back) = (g.chain, 0u64);
    g.call(chain, 9, &[0, at(&TEXTURE2D), room(&mut back)], None);
    let view = RtvDesc {
        format: 29,
        dimension: 4,
        union: [0; 3],
    };
    let shown = g.create(dev::TARGET_VIEW, &[back, at(&view)]);
    // The same size as the picture, which it is copied into.
    let copied = g.create(dev::TEXTURE_2D, &[at(&texture(64, 32, 28, BIND_TARGET)), 0]);
    let copied_view = g.create(dev::TARGET_VIEW, &[copied, at(&view)]);
    let pictures = |g: &mut Game, state, target: u64, n: u32| {
        s.blend(g, state);
        g.context(ctx::TARGETS, &[1, at(&target), s.depth_view]);
        for _ in 0..n {
            g.context(ctx::DRAW, &[4, 0]);
            if target == copied_view {
                g.context(ctx::COPY, &[back, copied]);
            }
            g.call(chain, 8, &[0, 0], None);
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        g.layer.is_blind()
    };
    let (missing, listed, other) = (s.missing, s.listed, s.color_view);
    assert!(!pictures(&mut g, listed, shown, 1));
    // Nothing goes into the picture, but nothing that should have was left out either.
    assert!(!pictures(&mut g, missing, other, 2));
    assert!(!pictures(&mut g, missing, shown, 25));
    // A copy of a picture that has nothing brings nothing either.
    assert!(pictures(&mut g, missing, copied_view, 7));
    assert!(!pictures(&mut g, listed, copied_view, 1));
    assert!(!pictures(&mut g, missing, copied_view, 25));
    assert!(pictures(&mut g, missing, shown, 7));
    assert!(!pictures(&mut g, listed, shown, 1));
    assert!(!pictures(&mut g, missing, shown, 2));
    s.bind(&mut g);
    g.context(ctx::CLEAR_STATE, &[]);
    for object in [copied_view, copied, shown, back] {
        g.release(object);
    }
}
