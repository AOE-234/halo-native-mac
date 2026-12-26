//! Filters, level tables and the change of rate between voices.
use std::f32::consts::FRAC_1_SQRT_2;

/// Adds `from` to `to`. `gains` has a row for each channel of `to` with a value for each channel of `from`. Over the
/// piece the levels go in a straight line from `old` to `new`, so a change makes no click.
///
/// The mixer spends most of its time here, and has the turn meanwhile, so common channel layouts are
/// done a whole frame at a time.
pub fn mix(
    from: &[f32],
    from_channels: usize,
    to: &mut [f32],
    to_channels: usize,
    old: &[f32],
    new: &[f32],
) {
    match (from_channels, to_channels) {
        (1, 2) => mix_whole::<1, 2>(from, to, old, new),
        (2, 2) => mix_whole::<2, 2>(from, to, old, new),
        (1, 1) => mix_whole::<1, 1>(from, to, old, new),
        (1, 4) => mix_whole::<1, 4>(from, to, old, new),
        (2, 4) => mix_whole::<2, 4>(from, to, old, new),
        (1, 6) => mix_whole::<1, 6>(from, to, old, new),
        (2, 6) => mix_whole::<2, 6>(from, to, old, new),
        (6, 6) => mix_whole::<6, 6>(from, to, old, new),
        (6, 2) => mix_whole::<6, 2>(from, to, old, new),
        _ => mix_any(from, from_channels, to, to_channels, old, new),
    }
}

/// [`mix_any`] for channels that are known here: about eight times as fast, because the processor then does several
/// frames at once. Each sample goes through the same steps in the same order, so the bits are the same.
fn mix_whole<const FROM: usize, const TO: usize>(
    from: &[f32],
    to: &mut [f32],
    old: &[f32],
    new: &[f32],
) {
    let each = 1.0 / (from.len() / FROM) as f32;
    let level = |t: usize, f: usize| (old[t * FROM + f], new[t * FROM + f]);
    let table = |t| std::array::from_fn::<_, FROM, _>(|f| level(t, f));
    let levels: [[(f32, f32); FROM]; TO] = std::array::from_fn(table);
    // A level that stays 0 adds nothing, not even to a zero's sign.
    let heard = levels.map(|row| row.map(|(start, end)| start != end || end != 0.0));
    let still = old == new;
    let (from, to) = (from.as_chunks::<FROM>().0, to.as_chunks_mut::<TO>().0);
    for (n, (to, from)) in to.iter_mut().zip(from).enumerate() {
        let part = (n as i32 + 1) as f32 * each;
        for t in 0..TO {
            for f in 0..FROM {
                let (start, end) = levels[t][f];
                let gain = if still {
                    end
                } else {
                    start + (end - start) * part
                };
                let sum = to[t] + from[f] * gain;
                to[t] = if heard[t][f] { sum } else { to[t] };
            }
        }
    }
}

/// Any number of channels.
fn mix_any(
    from: &[f32],
    from_channels: usize,
    to: &mut [f32],
    to_channels: usize,
    old: &[f32],
    new: &[f32],
) {
    let frames = from.len() / from_channels;
    let each = 1.0 / frames as f32;
    for (place, (&start, &end)) in old.iter().zip(new).enumerate() {
        let (to_channel, from_channel) = (place / from_channels, place % from_channels);
        let from = from[from_channel..].iter().step_by(from_channels);
        let to = to[to_channel..].iter_mut().step_by(to_channels);
        if start == end {
            if end != 0.0 {
                to.zip(from).for_each(|(to, from)| *to += from * end);
            }
        } else {
            for (n, (to, from)) in to.zip(from).enumerate() {
                *to += from * (start + (end - start) * ((n + 1) as f32 * each));
            }
        }
    }
}

/// The levels a voice has until the game sets others: the same channel to the same channel; one channel to both fronts;
/// more channels to fewer as in [`crate::ring`], but with nothing cut.
pub fn default_levels(from: usize, to: usize) -> Vec<f32> {
    let mut levels = vec![0.0; from * to];
    let mut set = |out: usize, input: usize, level: f32| levels[out * from + input] = level;
    match (from, to) {
        (1, 2..) => {
            set(0, 0, 1.0);
            set(1, 0, 1.0);
        }
        (_, 1) => (0..from).for_each(|c| set(0, c, 1.0 / from as f32)),
        (4, 2) => (0..4).for_each(|c| set(c % 2, c, if c < 2 { 1.0 } else { FRAC_1_SQRT_2 })),
        (5.., 2) => {
            (0..2).for_each(|c| set(c, c, 1.0));
            (0..2).for_each(|out| set(out, 2, FRAC_1_SQRT_2));
            (4..from).for_each(|c| set(c % 2, c, FRAC_1_SQRT_2));
        }
        _ => (0..from.min(to)).for_each(|c| set(c, c, 1.0)),
    }
    levels
}

/// The usual speakers for a number of channels, as Windows' bit mask.
pub fn speaker_mask(channels: usize) -> u32 {
    match channels {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x33,
        5 => 0x37,
        6 => 0x3f,
        7 => 0x13f,
        8 => 0x63f,
        _ => 0,
    }
}

/// `XAUDIO2_FILTER_PARAMETERS`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilterDesc {
    /// 0 low pass, 1 band pass, 2 high pass, 3 notch, 4 and 5 low and high pass with one pole.
    pub kind: u32,
    pub frequency: f32,
    pub one_over_q: f32,
}

impl Default for FilterDesc {
    /// Lets everything through.
    fn default() -> Self {
        Self {
            kind: 0,
            frequency: 1.0,
            one_over_q: 1.0,
        }
    }
}

impl FilterDesc {
    pub fn is_valid(&self) -> bool {
        self.kind <= 5
            && (0.0..=1.0).contains(&self.frequency)
            && self.one_over_q > 0.0
            && self.one_over_q <= 1.5
    }
}

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub desc: FilterDesc,
    /// Low and band of the last frame, for each channel.
    memory: Vec<[f32; 2]>,
}

impl Filter {
    /// The formulas are the ones Microsoft documents for `XAUDIO2_FILTER_TYPE`.
    pub fn run(&mut self, sound: &mut [f32], channels: usize) {
        let FilterDesc {
            kind,
            frequency,
            one_over_q,
        } = self.desc;
        if self.desc == FilterDesc::default() {
            self.memory.clear();
            return;
        }
        self.memory.resize(channels, [0.0; 2]);
        for frame in sound.chunks_exact_mut(channels) {
            for (sample, [low, band]) in frame.iter_mut().zip(&mut self.memory) {
                if kind >= 4 {
                    *low += frequency * (*sample - *low);
                    *sample = if kind == 4 { *low } else { *sample - *low };
                    continue;
                }
                *low += frequency * *band;
                let high = *sample - *low - one_over_q * *band;
                *band += frequency * high;
                *sample = match kind {
                    0 => *low,
                    1 => *band,
                    2 => high,
                    _ => *low + high,
                };
            }
        }
    }
}

/// Changes the rate of a whole pass, a straight line between every two frames. Every pass has a hundredth of a second,
/// so both sides always meet at its end. One frame of the slower side late.
#[derive(Clone, Debug, Default)]
pub struct RateChange {
    last: Vec<f32>,
}

impl RateChange {
    pub fn run(&mut self, from: &[f32], channels: usize, to: &mut Vec<f32>, to_frames: usize) {
        self.last.resize(channels, 0.0);
        let from_frames = from.len() / channels;
        to.clear();
        if from_frames == 0 {
            return;
        }
        for n in 0..to_frames {
            let place = n * from_frames;
            let (whole, part) = (
                place / to_frames,
                (place % to_frames) as f32 / to_frames as f32,
            );
            for channel in 0..channels {
                let b = from[whole * channels + channel];
                let a = if whole == 0 {
                    self.last[channel]
                } else {
                    from[(whole - 1) * channels + channel]
                };
                to.push(a + (b - a) * part);
            }
        }
        self.last
            .copy_from_slice(&from[(from_frames - 1) * channels..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_gives_the_same_bits_as_sample_by_sample() {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        for frames in [1, 7, 63, 64, 65, 240, 441, 480] {
            for (from_channels, to_channels) in [
                (1, 2),
                (2, 2),
                (1, 1),
                (1, 4),
                (2, 4),
                (1, 6),
                (2, 6),
                (6, 6),
                (6, 2),
                (2, 1),
                (8, 8),
            ] {
                for round in 0..12 {
                    let from: Vec<f32> = (0..frames * from_channels).map(|_| next()).collect();
                    let start: Vec<f32> = (0..frames * to_channels)
                        .map(|_| if round == 0 { -0.0 } else { next() })
                        .collect();
                    let mut level = |_| match (next() * 4.0) as i32 {
                        0 => 0.0,
                        1 => 1.0,
                        _ => next(),
                    };
                    let old: Vec<f32> = (0..from_channels * to_channels).map(&mut level).collect();
                    // Some levels stay, some of them 0.
                    let new: Vec<f32> = old
                        .iter()
                        .enumerate()
                        .map(|(n, &l)| if n % 3 == round % 3 { level(n) } else { l })
                        .collect();
                    let (mut one, mut two) = (start.clone(), start);
                    mix(&from, from_channels, &mut one, to_channels, &old, &new);
                    mix_any(&from, from_channels, &mut two, to_channels, &old, &new);
                    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                    assert_eq!(
                        bits(&one),
                        bits(&two),
                        "{frames} {from_channels} {to_channels}"
                    );
                }
            }
        }
    }

    #[test]
    fn levels_change_in_a_straight_line() {
        let from = [1.0f32; 8];
        let mut to = [0.0f32; 8];
        mix(
            &from,
            2,
            &mut to,
            2,
            &[0.0, 0.0, 0.0, 1.0],
            &[1.0, 0.0, 0.0, 1.0],
        );
        assert_eq!(to, [0.25, 1.0, 0.5, 1.0, 0.75, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn a_whole_pass_at_another_rate_keeps_its_shape() {
        // 440 Hz at 22,050, 32,000 and 44,100 to 48,000 and back down, against the same tone made at the new rate, one frame
        // of the old rate late.
        for (rate, new) in [
            (22_050u32, 48_000u32),
            (44_100, 48_000),
            (32_000, 48_000),
            (48_000, 32_000),
        ] {
            let tone = |t: f64| (t * 440.0 * std::f64::consts::TAU).sin() as f32;
            let frames = rate as usize / 100;
            // 22,050 has no whole number of frames in a pass; XAudio2 refuses such a submix, so use 22,000 instead.
            let rate = frames as u32 * 100;
            let mut change = RateChange::default();
            let mut out = Vec::new();
            for pass in 0..20 {
                let from: Vec<f32> = (0..frames)
                    .map(|n| tone((pass * frames + n) as f64 / f64::from(rate)))
                    .collect();
                change.run(&from, 1, &mut out, new as usize / 100);
                for (n, &sample) in out.iter().enumerate().skip(if pass == 0 { 3 } else { 0 }) {
                    let t = f64::from(pass as u32) / 100.0 + n as f64 / f64::from(new)
                        - 1.0 / f64::from(rate);
                    assert!(
                        (sample - tone(t)).abs() < 3e-3,
                        "{rate} to {new}: {sample} {}",
                        tone(t)
                    );
                }
            }
        }
    }

    #[test]
    fn filters_pass_and_stop_what_their_names_say() {
        let level = |kind, hertz: f32| {
            let mut filter = Filter {
                desc: FilterDesc {
                    kind,
                    frequency: 0.13,
                    one_over_q: 1.0,
                }, // about 1 kHz at 48 kHz
                memory: Vec::new(),
            };
            let mut sound: Vec<f32> = (0..9600)
                .map(|n| (n as f32 * hertz * std::f32::consts::TAU / 48_000.0).sin())
                .collect();
            filter.run(&mut sound, 1);
            sound[4800..].iter().fold(0.0f32, |m, s| m.max(s.abs()))
        };
        for (kind, low, middle, high) in [
            (0, 1.0, 1.0, 0.0),
            (1, 0.05, 1.0, 0.1),
            (2, 0.0, 1.0, 1.0),
            (3, 1.0, 0.0, 1.0),
            (4, 1.0, 0.7, 0.1),
            (5, 0.05, 0.7, 1.0),
        ] {
            for (hertz, wanted) in [(50.0, low), (993.0, middle), (12_000.0, high)] {
                let got = level(kind, hertz);
                assert!(
                    (got - wanted).abs() < 0.13,
                    "filter {kind} at {hertz} Hz: {got}, not {wanted}"
                );
            }
        }
    }

    #[test]
    fn default_levels_are_whole() {
        assert_eq!(default_levels(2, 2), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(default_levels(1, 6), [1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
        let down = default_levels(6, 2);
        assert_eq!(
            down[..6],
            [1.0, 0.0, FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2, 0.0]
        );
        assert_eq!(
            down[6..],
            [0.0, 1.0, FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2]
        );
    }
}
