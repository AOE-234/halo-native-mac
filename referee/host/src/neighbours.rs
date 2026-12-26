//! R1.5: are 120 frames a second 120 different pictures? Keeps every picture the
//! engine hands over between two game ticks, with the tick, the time and the
//! engine's own camera block. The engine's real clock and pacing stay as they are.
use crate::{game, now_ms, reference, screen::Display};
use std::{
    ffi::c_void,
    fs::File,
    io::{self, BufWriter, Write},
    sync::{Mutex, atomic::Ordering::Acquire},
};
use windows::{
    Win32::Graphics::Direct3D11::{
        D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, ID3D11Texture2D,
    },
    core::Result as WinResult,
};

/// Every fourth row of the green channel is kept; the hash covers every byte.
const EVERY: u32 = 4;
pub const CAMERA: usize = 4096;
const MOST: usize = 2600;
/// A picture is read this many frames after it was copied, so nothing waits for the GPU.
const RING: usize = 8;

#[derive(Default, Clone, Copy)]
struct Seen {
    frame: u32,
    tick: u32,
    ms: f64,
}
struct Picture {
    seen: Seen,
    hash: u64,
    green: Box<[u8]>,
    camera: Box<[u8]>,
}
/// A copied picture that is not read yet: what it is, and the camera block then.
type Waiting = (Seen, Box<[u8]>);
#[derive(Default)]
struct State {
    ring: Vec<(ID3D11Texture2D, Option<Waiting>)>,
    kept: Vec<Picture>,
    size: (u32, u32),
    turn: usize,
    lost: u32,
}
/// Game tick, real milliseconds, and the seconds the engine believes have passed since its last pass.
static STEPS: Mutex<Vec<(u32, f64, f32)>> = Mutex::new(Vec::new());
pub fn step(tick: u32, seconds: f32) {
    if game()
        .s
        .neighbours
        .is_some_and(|(a, b)| tick >= a && tick < b)
    {
        STEPS.lock().unwrap().push((tick, now_ms(), seconds));
    }
}
static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn frame(display: &Display, swap: *mut c_void, frame: u32) {
    let Some((from, to)) = game().s.neighbours else {
        return;
    };
    let tick = reference::TICK.load(Acquire);
    if tick < from {
        return;
    }
    let mut state = STATE.lock().unwrap();
    let state = state.get_or_insert_default();
    let seen = Seen {
        frame,
        tick,
        ms: now_ms(),
    };
    // After the last tick the ring is only emptied.
    let copy = tick < to && state.kept.len() + RING < MOST;
    if let Err(e) = state.step(display, swap, copy.then_some(seen)) {
        state.lost += 1;
        note!("Neighbour frame {frame} lost ({e})");
    }
}
impl State {
    fn step(&mut self, display: &Display, swap: *mut c_void, now: Option<Seen>) -> WinResult<()> {
        let (back, d) = display.back(swap)?;
        if self.ring.is_empty() {
            if now.is_none() {
                return Ok(());
            }
            for _ in 0..RING {
                self.ring.push((display.staging(d)?, None));
            }
            self.size = (d.Width, d.Height);
            self.kept.reserve(MOST);
        }
        let slot = self.turn % RING;
        self.turn += 1;
        if let Some((seen, camera)) = self.ring[slot].1.take() {
            let picture = read(display, &self.ring[slot].0, &d, seen, camera)?;
            self.kept.push(picture);
        }
        if let Some(seen) = now {
            unsafe { display.ctx.CopyResource(&self.ring[slot].0, &back) };
            self.ring[slot].1 = Some((seen, reference::camera()));
        }
        Ok(())
    }
}
fn read(
    display: &Display,
    from: &ID3D11Texture2D,
    d: &D3D11_TEXTURE2D_DESC,
    seen: Seen,
    camera: Box<[u8]>,
) -> WinResult<Picture> {
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    let width = d.Width as usize;
    let mut green = Vec::with_capacity(width * (d.Height / EVERY) as usize);
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    unsafe {
        display
            .ctx
            .Map(from, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        for y in 0..d.Height {
            let row = std::slice::from_raw_parts(
                map.pData.cast::<u8>().add((y * map.RowPitch) as usize),
                width * 4,
            );
            for eight in row.as_chunks::<8>().0 {
                hash = (hash ^ u64::from_le_bytes(*eight))
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .rotate_left(29);
            }
            if y.is_multiple_of(EVERY) {
                green.extend(row.as_chunks::<4>().0.iter().map(|p| p[1]));
            }
        }
        display.ctx.Unmap(from, 0);
    }
    Ok(Picture {
        seen,
        hash,
        green: green.into(),
        camera,
    })
}
/// `neighbours.csv` (one line per picture), `green.bin` and `camera.bin` (same order),
/// and `clock.csv` (one line per pass of the engine's main loop).
pub fn finish() {
    let Some(state) = STATE.lock().unwrap().take() else {
        return;
    };
    let save = || -> io::Result<()> {
        let open = |name: &str| File::create(format!(r"{}\{name}", reference::DIR));
        let mut list = BufWriter::new(open("neighbours.csv")?);
        let mut green = BufWriter::new(open("green.bin")?);
        let mut camera = BufWriter::new(open("camera.bin")?);
        let (width, height) = state.size;
        writeln!(
            list,
            "# width={width} rows={} lost={}",
            height / EVERY,
            state.lost
        )?;
        writeln!(list, "frame,tick,ms,hash")?;
        for p in &state.kept {
            let s = p.seen;
            writeln!(list, "{},{},{:.4},{:016x}", s.frame, s.tick, s.ms, p.hash)?;
            green.write_all(&p.green)?;
            camera.write_all(&p.camera)?;
        }
        let mut clock = BufWriter::new(open("clock.csv")?);
        writeln!(clock, "tick,ms,seconds")?;
        for (tick, ms, seconds) in STEPS.lock().unwrap().iter() {
            writeln!(clock, "{tick},{ms:.4},{seconds:.7}")?;
        }
        clock.flush()?;
        list.flush()?;
        green.flush()?;
        camera.flush()
    };
    match save() {
        Ok(()) => note!(
            "Neighbour pictures {}, lost {}",
            state.kept.len(),
            state.lost
        ),
        Err(e) => fail!(70, "Cannot save the neighbour pictures ({e})"),
    }
}
