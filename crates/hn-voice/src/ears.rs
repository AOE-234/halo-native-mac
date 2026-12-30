//! How loud it is, and whether that is somebody speaking or only the room.

/// Loudness is looked at in pieces of this many seconds.
const PIECE: f64 = 0.02;
/// This much louder than the room is a voice (about 9 dB).
const ABOVE_ROOM: f32 = 2.8;
/// Quieter than this is never a voice (-54 dB): from a sofa it is about ten decibels more.
const FAINTEST: f32 = 0.002;
/// This part of how loud the voice was is still the voice (8 dB less).
const STILL_THEM: f32 = 0.4;
/// The room is never taken for quieter or, at the start, for louder than this.
const ROOM: (f32, f32) = (0.0004, 0.006);
/// A press on a button or a cup on the table is shorter.
const A_WORD: f64 = 0.12;

#[derive(Default)]
pub(crate) struct Ears {
    room: Option<f32>,
    /// 0 to 1, for the picture.
    pub level: f32,
    /// Seconds of voice so far.
    voice: f64,
    /// How loud the voice is, about.
    speaker: f32,
    /// Anything but exact zeros: a microphone that is switched off by the lid gives only those.
    pub alive: bool,
    /// The piece that is not full yet: samples, sum, sum of squares.
    piece: (u32, f64, f64),
}
impl Ears {
    /// Whether there was a voice in this.
    pub fn hear(&mut self, sound: &[f32], rate: f64) -> bool {
        let full = (rate * PIECE).max(1.0) as u32;
        let mut voice = false;
        for &s in sound {
            let s = if s.is_finite() { f64::from(s) } else { 0.0 };
            self.alive |= s != 0.0;
            let (n, sum, squares) = &mut self.piece;
            (*n, *sum, *squares) = (*n + 1, *sum + s, *squares + s * s);
            if *n >= full {
                let n = f64::from(*n);
                // Without the constant part, which nobody can hear.
                let loud = (*squares / n - (*sum / n).powi(2)).max(0.0).sqrt() as f32;
                self.piece = Default::default();
                voice |= self.piece_of(loud);
            }
        }
        voice
    }
    fn piece_of(&mut self, loud: f32) -> bool {
        let room = self.room.unwrap_or(loud.min(ROOM.1));
        let above = loud > room * ABOVE_ROOM;
        // Somebody who speaks without a pause must not become the room: it is over when it gets much softer than they were.
        let goes_on = self.spoke() && loud > self.speaker * STILL_THEM;
        let voice = loud > FAINTEST && (above || goes_on);
        // Down at once, up by 4 dB a second: a word does not become the room, a fan does.
        let next = if loud < room {
            (room + loud) / 2.0
        } else {
            loud.min(room * 1.01)
        };
        self.room = Some(next.max(ROOM.0));
        if voice {
            self.voice += PIECE;
            let part = if self.speaker == 0.0 { 1.0 } else { 0.1 };
            self.speaker += part * (loud - self.speaker);
        }
        // -55 dB is nothing, -15 dB is all of it.
        let shown = ((20.0 * loud.max(1e-6).log10() + 55.0) / 40.0).clamp(0.0, 1.0);
        self.level = shown.max(self.level * 0.85);
        voice
    }
    /// Somebody has said something.
    pub fn spoke(&self) -> bool {
        self.voice >= A_WORD
    }
}
