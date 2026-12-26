//! What a source voice plays: its format, its queue of buffers in game memory, loops, pitch and sample rate.
use crate::guest::read;
use std::collections::VecDeque;

pub const END_OF_STREAM: u32 = 0x40;
pub const LOOP_FOREVER: u32 = 255;
pub const MOST_QUEUED: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Samples {
    Pcm8,
    Pcm16,
    Pcm24,
    Pcm32,
    Float,
    /// Microsoft ADPCM, with this many frames a block.
    Adpcm(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub samples: Samples,
    pub channels: usize,
    pub rate: u32,
    /// Bytes of a frame, or of a block of ADPCM.
    pub block: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BadFormat {
    /// XAudio2 refuses it too.
    Invalid,
    /// XAudio2 plays it and we do not: the tag.
    NoDecoder(u16),
}

/// The end of every `KSDATAFORMAT_SUBTYPE_*`; the first four bytes are the ordinary format tag.
pub const SUBTYPE_TAIL: [u8; 12] = [0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
/// The first two are the ones an ADPCM format has to name; Microsoft's seven are fixed.
const ADPCM_PAIRS: [(i32, i32); 7] = [
    (256, 0),
    (512, -256),
    (0, 0),
    (192, 64),
    (240, 0),
    (460, -208),
    (392, -232),
];

impl Format {
    /// Reads a `WAVEFORMATEX` and what follows it.
    ///
    /// # Safety
    /// `at` is the address of one.
    pub unsafe fn read(at: u64) -> Result<Self, BadFormat> {
        // SAFETY: the caller's promise; what lies behind the first 18 bytes is only read if `cbSize` covers it.
        let (mut tag, channels, rate, block, bits, extra) = unsafe {
            let tag: u16 = read(at);
            let extra: u16 = if tag == 1 { 0 } else { read(at + 16) };
            (
                tag,
                read::<u16>(at + 2),
                read::<u32>(at + 4),
                read::<u16>(at + 12),
                read::<u16>(at + 14),
                extra,
            )
        };
        if tag == 0xfffe {
            if extra < 22 {
                return Err(BadFormat::Invalid);
            }
            // SAFETY: as above.
            let (kind, tail) = unsafe { (read::<u32>(at + 24), read::<[u8; 12]>(at + 28)) };
            if tail != SUBTYPE_TAIL || kind > 0xffff {
                return Err(BadFormat::Invalid);
            }
            tag = kind as u16;
        }
        let good = (1..=8).contains(&channels) && (1000..=200_000).contains(&rate);
        let samples = match (tag, bits) {
            _ if !good => return Err(BadFormat::Invalid),
            (1, 8) => Samples::Pcm8,
            (1, 16) => Samples::Pcm16,
            (1, 24) => Samples::Pcm24,
            (1, 32) => Samples::Pcm32,
            (3, 32) => Samples::Float,
            (2, 4) if extra >= 32 && channels <= 2 => {
                // SAFETY: as above.
                let (frames, pairs) =
                    unsafe { (read::<u16>(at + 18), read::<[[i16; 2]; 7]>(at + 22)) };
                let usual = pairs
                    .iter()
                    .zip(ADPCM_PAIRS)
                    .all(|(p, q)| (p[0].into(), p[1].into()) == q);
                let bytes = 7 * u32::from(channels)
                    + u32::from(frames.saturating_sub(2)) * u32::from(channels) / 2;
                if !usual || frames < 2 || bytes != u32::from(block) {
                    return Err(BadFormat::Invalid);
                }
                Samples::Adpcm(frames.into())
            }
            (1..=3, _) => return Err(BadFormat::Invalid),
            _ => return Err(BadFormat::NoDecoder(tag)),
        };
        let format = Self {
            samples,
            channels: channels.into(),
            rate,
            block: block.into(),
        };
        match samples {
            Samples::Adpcm(_) => Ok(format),
            _ if block == channels * bits / 8 => Ok(format),
            _ => Err(BadFormat::Invalid),
        }
    }

    fn frames_in(&self, bytes: u32) -> u32 {
        match self.samples {
            Samples::Adpcm(frames) => bytes / self.block * frames,
            _ => bytes / self.block,
        }
    }
}

/// `XAUDIO2_BUFFER`, 44 bytes.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BufferDesc {
    pub flags: u32,
    pub bytes: u32,
    pub data: u64,
    pub play_begin: u32,
    pub play_length: u32,
    pub loop_begin: u32,
    pub loop_length: u32,
    pub loop_count: u32,
    pub context: u64,
}
const _: () = assert!(size_of::<BufferDesc>() == 44);

/// Places are frames from the start of the data.
#[derive(Debug)]
struct Buffer {
    data: u64,
    cursor: u32,
    end: u32,
    loop_begin: u32,
    loop_end: u32,
    loops_left: u32,
    ends_stream: bool,
    context: u64,
    begun: bool,
}

impl Buffer {
    fn new(desc: &BufferDesc, format: &Format) -> Option<Self> {
        let d = *desc;
        if d.data == 0 || d.bytes == 0 || !d.bytes.is_multiple_of(format.block) {
            return None;
        }
        let total = format.frames_in(d.bytes);
        let end = match d.play_length {
            0 => total,
            length => d.play_begin.checked_add(length)?,
        };
        let mut loop_end = end;
        if d.loop_count == 0 {
            if d.loop_begin != 0 || d.loop_length != 0 {
                return None;
            }
        } else if d.loop_length != 0 {
            loop_end = d.loop_begin.checked_add(d.loop_length)?;
        }
        let good = d.play_begin < end
            && end <= total
            && d.loop_count <= LOOP_FOREVER
            && d.loop_begin < loop_end
            && loop_end <= end
            && d.play_begin < loop_end;
        good.then_some(Self {
            data: d.data,
            cursor: d.play_begin,
            end,
            loop_begin: d.loop_begin,
            loop_end,
            loops_left: d.loop_count,
            ends_stream: d.flags & END_OF_STREAM != 0,
            context: d.context,
            begun: false,
        })
    }

    /// Frames this buffer still has to give, or `None` for no end.
    fn left(&self) -> Option<u64> {
        let loops = match self.loops_left {
            LOOP_FOREVER => return None,
            loops => u64::from(loops) * u64::from(self.loop_end - self.loop_begin),
        };
        Some(u64::from(self.end.saturating_sub(self.cursor)) + loops)
    }
}

/// Something the voice's callback object is told, with its place in the object's method table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    StreamEnd,
    BufferStart(u64),
    BufferEnd(u64),
    LoopEnd(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fetch {
    /// Everything asked for is there.
    Full,
    /// The queue is empty.
    Empty,
    /// Tell the game, then ask again: it may answer with another buffer.
    Tell(Event),
}

#[derive(Debug)]
pub struct Source {
    pub format: Format,
    queue: VecDeque<Buffer>,
    /// To be told before anything else is played.
    events: VecDeque<Event>,
    pub played: u64,
    /// Place between two frames, in 1/2^32.
    fraction: u32,
    /// Frames already taken from the queue that the next pass still needs. Never more than two.
    carry: Vec<f32>,
    /// The ADPCM block at hand: its address and its samples.
    block: (u64, Vec<f32>),
}

/// Frames of the source for one frame of the mix, in 1/2^32.
pub fn step(rate: u32, ratio: f32, out_rate: u32) -> u64 {
    (f64::from(rate) * f64::from(ratio) / f64::from(out_rate) * 4_294_967_296.0).round() as u64
}

impl Source {
    pub fn new(format: Format) -> Self {
        Self {
            format,
            queue: VecDeque::new(),
            events: VecDeque::new(),
            played: 0,
            fraction: 0,
            carry: Vec::new(),
            block: (0, Vec::new()),
        }
    }

    /// False if XAudio2 would refuse the buffer.
    pub fn submit(&mut self, desc: &BufferDesc) -> bool {
        if self.queue.len() >= MOST_QUEUED {
            return false;
        }
        Buffer::new(desc, &self.format)
            .map(|b| self.queue.push_back(b))
            .is_some()
    }

    /// Throws waiting buffers away and has the game told of each. The one that is playing stays if the voice runs.
    pub fn flush(&mut self, running: bool) {
        let keep = usize::from(running && self.queue.front().is_some_and(|b| b.begun));
        self.events.extend(
            self.queue
                .drain(keep..)
                .map(|b| Event::BufferEnd(b.context)),
        );
        if keep == 0 {
            self.carry.clear();
            self.fraction = 0;
        }
    }

    pub fn end_stream(&mut self) {
        if let Some(buffer) = self.queue.back_mut() {
            buffer.ends_stream = true;
        }
    }

    pub fn exit_loop(&mut self) {
        if let Some(buffer) = self.queue.front_mut() {
            buffer.loops_left = 0;
        }
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn current_context(&self) -> u64 {
        self.queue.front().map_or(0, |b| b.context)
    }

    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Frames that `out` frames of the mix take, those carried over included.
    pub fn needed(&self, step: u64, out: usize) -> usize {
        let fraction = u64::from(self.fraction);
        let last = fraction + (out as u64 - 1) * step;
        let touched = (last >> 32) + 1 + u64::from(last as u32 != 0);
        touched.max((fraction + out as u64 * step) >> 32) as usize
    }

    /// Bytes the game would have to add now for `frames` of sound.
    pub fn missing_bytes(&self, frames: usize) -> u32 {
        let mut have = (self.carry.len() / self.format.channels) as u64;
        for buffer in &self.queue {
            match buffer.left() {
                None => return 0,
                Some(left) => have += left,
            }
        }
        let missing = (frames as u64).saturating_sub(have) as u32;
        match self.format.samples {
            Samples::Adpcm(in_block) => missing.div_ceil(in_block) * self.format.block,
            _ => missing * self.format.block,
        }
    }

    /// Hands over the frames carried from the pass before. `fetch` adds to them.
    pub fn begin(&mut self, input: &mut Vec<f32>) {
        input.clear();
        input.append(&mut self.carry);
    }

    /// Adds frames to `input` until there are `need`, or until there is something to tell.
    ///
    /// # Safety
    /// The queued buffers are still in game memory, and the caller holds the turn.
    pub unsafe fn fetch(&mut self, input: &mut Vec<f32>, need: usize) -> Fetch {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Fetch::Tell(event);
            }
            let have = input.len() / self.format.channels;
            if have >= need {
                return Fetch::Full;
            }
            let Some(buffer) = self.queue.front_mut() else {
                return Fetch::Empty;
            };
            if !buffer.begun {
                buffer.begun = true;
                // The game may have put other sound at an address it used before.
                self.block.0 = 0;
                return Fetch::Tell(Event::BufferStart(buffer.context));
            }
            let looping = buffer.loops_left > 0;
            let limit = if looping { buffer.loop_end } else { buffer.end };
            let count = limit
                .saturating_sub(buffer.cursor)
                .min((need - have) as u32);
            let (data, from) = (buffer.data, buffer.cursor);
            buffer.cursor += count;
            self.played += u64::from(count);
            if buffer.cursor >= limit {
                if looping {
                    buffer.cursor = buffer.loop_begin;
                    if buffer.loops_left != LOOP_FOREVER {
                        buffer.loops_left -= 1;
                    }
                    self.events.push_back(Event::LoopEnd(buffer.context));
                } else if let Some(done) = self.queue.pop_front() {
                    self.events.push_back(Event::BufferEnd(done.context));
                    if done.ends_stream {
                        self.events.push_back(Event::StreamEnd);
                        self.played = 0;
                    }
                }
            }
            // SAFETY: the caller's promise; the places were checked against the buffer's size when it was submitted.
            unsafe { self.decode(data, from, count, input) };
        }
    }

    /// # Safety
    /// `data` has at least `from + count` frames.
    unsafe fn decode(&mut self, data: u64, from: u32, count: u32, into: &mut Vec<f32>) {
        let channels = self.format.channels;
        if let Samples::Adpcm(in_block) = self.format.samples {
            let (mut from, end) = (from, from + count);
            while from < end {
                let at = data + u64::from(from / in_block) * u64::from(self.format.block);
                let first = from % in_block;
                if self.block.0 != at {
                    self.block.0 = at;
                    // SAFETY: the caller's promise.
                    unsafe { adpcm_block(at, channels, in_block, &mut self.block.1) };
                }
                let take = (end - from).min(in_block - first);
                let range = first as usize * channels..(first + take) as usize * channels;
                into.extend_from_slice(&self.block.1[range]);
                from += take;
            }
            return;
        }
        let at = data + u64::from(from) * u64::from(self.format.block);
        let samples = count as usize * channels;
        /// # Safety
        /// There are `count` values at `at`.
        unsafe fn all<T: Copy>(at: u64, count: usize, into: &mut Vec<f32>, to: impl Fn(T) -> f32) {
            // SAFETY: the caller's promise.
            into.extend(
                (0..count).map(|i| to(unsafe { (at as *const T).add(i).read_unaligned() })),
            );
        }
        // SAFETY: the caller's promise.
        unsafe {
            match self.format.samples {
                Samples::Pcm8 => all(at, samples, into, |s: u8| (f32::from(s) - 128.0) / 128.0),
                Samples::Pcm16 => all(at, samples, into, |s: i16| f32::from(s) / 32768.0),
                Samples::Pcm24 => all(at, samples, into, |s: [u8; 3]| {
                    (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0
                }),
                Samples::Pcm32 => all(at, samples, into, |s: i32| s as f32 / 2_147_483_648.0),
                Samples::Float => all(at, samples, into, |s: f32| s),
                Samples::Adpcm(_) => {}
            }
        }
    }

    /// Makes `out` from what was fetched, a straight line between every two frames, and keeps what the next pass needs.
    /// Frames that are missing are silence.
    pub fn resample(&mut self, input: &[f32], step: u64, out: &mut [f32]) {
        let channels = self.format.channels;
        let have = input.len() / channels;
        let frames = out.len() / channels;
        if step == 1 << 32 && self.fraction == 0 {
            let count = input.len().min(out.len());
            out[..count].copy_from_slice(&input[..count]);
            out[count..].fill(0.0);
        } else {
            let mut place = u64::from(self.fraction);
            for to in out.chunks_exact_mut(channels) {
                let (whole, part) = (
                    (place >> 32) as usize,
                    place as u32 as f32 / 4_294_967_296.0,
                );
                for (channel, to) in to.iter_mut().enumerate() {
                    let at = |frame: usize| {
                        if frame < have {
                            input[frame * channels + channel]
                        } else {
                            0.0
                        }
                    };
                    let (a, b) = (at(whole), at(whole + 1));
                    *to = a + (b - a) * part;
                }
                place += step;
            }
        }
        let end = u64::from(self.fraction) + frames as u64 * step;
        let used = (end >> 32) as usize;
        self.fraction = if used < have { end as u32 } else { 0 };
        self.carry
            .extend_from_slice(&input[used.min(have) * channels..]);
    }
}

/// One block of Microsoft ADPCM: for each channel a pair number, a step size and the first two samples, then half a
/// byte for each sample.
///
/// # Safety
/// The whole block is at `at`.
unsafe fn adpcm_block(at: u64, channels: usize, frames: u32, out: &mut Vec<f32>) {
    const STEPS: [i32; 16] = [
        230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
    ];
    #[derive(Clone, Copy, Default)]
    struct State {
        pair: (i32, i32),
        delta: i32,
        newer: i32,
        older: i32,
    }
    let mut state = [State::default(); 2];
    let state = &mut state[..channels];
    // SAFETY: the caller's promise.
    let word = |n: usize| i32::from(unsafe { read::<i16>(at + (channels + 2 * n) as u64) });
    for (c, s) in state.iter_mut().enumerate() {
        // SAFETY: the caller's promise.
        let pair = unsafe { read::<u8>(at + c as u64) };
        s.pair = ADPCM_PAIRS
            .get(usize::from(pair))
            .copied()
            .unwrap_or((0, 0));
        (s.delta, s.newer, s.older) = (word(c), word(channels + c), word(2 * channels + c));
    }
    out.clear();
    out.extend(state.iter().map(|s| s.older as f32 / 32768.0));
    out.extend(state.iter().map(|s| s.newer as f32 / 32768.0));
    let data = at + 7 * channels as u64;
    for n in 0..(frames as usize - 2) * channels {
        // SAFETY: the caller's promise.
        let byte = unsafe { read::<u8>(data + n as u64 / 2) };
        let half = if n % 2 == 0 { byte >> 4 } else { byte & 15 };
        let signed = i32::from(half) - if half > 7 { 16 } else { 0 };
        let s = &mut state[n % channels];
        let guess = (s.newer * s.pair.0 + s.older * s.pair.1) >> 8;
        let sample = (guess + signed * s.delta).clamp(-32768, 32767);
        (s.older, s.newer) = (s.newer, sample);
        // The upper limit only keeps damaged sound from running out of the number's range.
        s.delta = ((STEPS[usize::from(half)] * s.delta) >> 8).clamp(16, i32::MAX / 768);
        out.push(sample as f32 / 32768.0);
    }
}
