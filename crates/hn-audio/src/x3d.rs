//! `X3DAudioInitialize` and `X3DAudioCalculate`: from where a sound and a listener are, to a level for each speaker.
//!
//! Only sums; no voices. The structures are Microsoft's, packed. The shape of the sums (how a direction is shared
//! between two speakers, the cones, the inner radius) follows decanter's `host/xaudio.c` (d248e55, MIT, "Copyright (c)
//! 2026 the decanter contributors"). `tests/reference/x3daudio.py` compares the answers with those of the original file.
use crate::guest::{read, write};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

type Vec3 = [f32; 3];

pub const MATRIX: u32 = 0x1;
pub const DELAY: u32 = 0x2;
pub const LPF_DIRECT: u32 = 0x4;
pub const LPF_REVERB: u32 = 0x8;
pub const REVERB: u32 = 0x10;
pub const DOPPLER: u32 = 0x20;
pub const EMITTER_ANGLE: u32 = 0x40;
pub const ZERO_CENTRE: u32 = 0x1_0000;
pub const REDIRECT_TO_LFE: u32 = 0x2_0000;

const LFE: u32 = 0x8;
const CENTRE: u32 = 0x4;
/// The most channels a sound or an output may have here.
const MOST: usize = 32;

/// `X3DAUDIO_HANDLE`: 20 bytes the game keeps for us.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    mask: u32,
    speakers: u32,
    /// Place of the bass channel, or -1.
    lfe: i32,
    speed_of_sound: f32,
    /// The next smaller number.
    just_below: f32,
}
const _: () = assert!(size_of::<Handle>() == 20);

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Cone {
    inner_angle: f32,
    outer_angle: f32,
    volume: [f32; 2],
    lpf: [f32; 2],
    reverb: [f32; 2],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Listener {
    front: Vec3,
    top: Vec3,
    position: Vec3,
    velocity: Vec3,
    cone: u64,
}
const _: () = assert!(size_of::<Listener>() == 56);

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Emitter {
    cone: u64,
    front: Vec3,
    top: Vec3,
    position: Vec3,
    velocity: Vec3,
    inner_radius: f32,
    inner_radius_angle: f32,
    channels: u32,
    channel_radius: f32,
    azimuths: u64,
    volume_curve: u64,
    lfe_curve: u64,
    lpf_direct_curve: u64,
    lpf_reverb_curve: u64,
    reverb_curve: u64,
    distance_scale: f32,
    doppler_scale: f32,
}
const _: () = assert!(size_of::<Emitter>() == 128);

/// `X3DAUDIO_DSP_SETTINGS`.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Settings {
    matrix: u64,
    delays: u64,
    from: u32,
    to: u32,
    lpf_direct: f32,
    lpf_reverb: f32,
    reverb: f32,
    doppler: f32,
    angle: f32,
    distance: f32,
    emitter_velocity: f32,
    listener_velocity: f32,
}
const _: () = assert!(size_of::<Settings>() == 56);

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn minus(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn times(a: Vec3, by: f32) -> Vec3 {
    a.map(|v| v * by)
}
fn length(a: Vec3) -> f32 {
    a.iter()
        .map(|&v| f64::from(v) * f64::from(v))
        .sum::<f64>()
        .sqrt() as f32
}
fn around(angle: f32) -> f32 {
    angle.rem_euclid(TAU)
}

/// Clockwise from straight ahead.
fn speaker_angle(speaker: u32) -> f32 {
    match speaker {
        0x1 | 0x1000 => PI * 7.0 / 4.0,
        0x2 | 0x4000 => FRAC_PI_4,
        0x10 | 0x8000 => PI * 5.0 / 4.0,
        0x20 | 0x2_0000 => PI * 3.0 / 4.0,
        0x40 => PI * 15.0 / 8.0,
        0x80 => PI / 8.0,
        0x100 | 0x1_0000 => PI,
        0x200 => PI * 3.0 / 2.0,
        0x400 => FRAC_PI_2,
        _ => 0.0,
    }
}

/// The value of a curve at a distance. No curve: from `near` at 0 to `far` at 1.
///
/// # Safety
/// `at` is 0 or a valid `X3DAUDIO_DISTANCE_CURVE`.
unsafe fn curve(at: u64, distance: f32, near: f32, far: f32) -> f32 {
    // SAFETY: the caller's promise.
    let (points, count) = if at == 0 {
        (0, 0)
    } else {
        unsafe { (read::<u64>(at), read::<u32>(at + 8)) }
    };
    let point = |n: u32| -> [f32; 2] {
        match (count, n) {
            (0, 0) => [0.0, near],
            (0, _) => [1.0, far],
            // SAFETY: the curve has `count` points.
            _ => unsafe { read(points + 8 * u64::from(n)) },
        }
    };
    let count = if count == 0 { 2 } else { count };
    // The first point from the second on that is further away.
    let Some(n) = (1..count).find(|&n| point(n)[0] > distance) else {
        return point(count - 1)[1];
    };
    let (a, b) = (point(n - 1), point(n));
    if b[0] == a[0] {
        b[1]
    } else {
        (b[1] - a[1]) / (b[0] - a[0]) * (distance - a[0]) + a[1]
    }
}

/// Without a curve, sound gets quieter with distance as it does in the open.
///
/// # Safety
/// As for [`curve`].
unsafe fn falloff(at: u64, distance: f32) -> f32 {
    // SAFETY: the caller's promise.
    if at != 0 && unsafe { read::<u32>(at + 8) } != 0 {
        // SAFETY: the caller's promise.
        return unsafe { curve(at, distance, 0.0, 0.0) };
    }
    if distance > 1.0 { 1.0 / distance } else { 1.0 }
}

fn in_cone(cone: &Cone, distance: f32, angle: f32, [inner, outer]: [f32; 2]) -> f32 {
    let (near, far) = (cone.inner_angle / 2.0, cone.outer_angle / 2.0);
    if distance <= f32::EPSILON || angle <= near {
        inner
    } else if angle < far {
        inner + (near.cos() - angle.cos()) / (near.cos() - far.cos()) * (outer - inner)
    } else {
        outer
    }
}

/// Adds `level` at `angle` to the two speakers it lies between. `ring` has the angles in rising order.
fn share(ring: &[(f32, usize)], angle: f32, level: f32, levels: &mut [f32; MOST]) {
    if let [(_, only)] = ring {
        levels[*only] += level;
        return;
    }
    let angle = around(angle);
    for (n, &(from, a)) in ring.iter().enumerate() {
        let (to, b) = ring[(n + 1) % ring.len()];
        let (span, place) = (around(to - from), around(angle - from));
        if place <= span {
            let far = (1.0 + (FRAC_PI_2 * (place / span) - FRAC_PI_4).tan()) / 2.0;
            levels[b] += level * far;
            levels[a] += level * (1.0 - far);
            return;
        }
    }
}

fn has_a_layout(mask: u32) -> bool {
    matches!(
        mask,
        0x3 | 0xb | 0x107 | 0x33 | 0x3b | 0x3f | 0xff | 0x60f | 0x63f
    )
}

/// Null if the arguments are ones the original refuses.
pub fn handle(mask: u32, speed_of_sound: f32) -> Option<Handle> {
    (mask != 0 && speed_of_sound >= f32::MIN_POSITIVE).then(|| Handle {
        mask,
        speakers: mask.count_ones(),
        lfe: if mask & LFE != 0 {
            (mask & 7).count_ones() as i32
        } else {
            -1
        },
        speed_of_sound,
        just_below: f32::from_bits(speed_of_sound.to_bits() - 1),
    })
}

/// # Safety
/// The five addresses are what `X3DAudioCalculate` takes, with every array as long as the structures say.
pub unsafe fn calculate(handle: u64, listener: u64, emitter: u64, flags: u32, settings: u64) {
    // SAFETY: the caller's promise, here and below.
    let (h, l, e, mut s) = unsafe {
        (
            read::<Handle>(handle),
            read::<Listener>(listener),
            read::<Emitter>(emitter),
            read::<Settings>(settings),
        )
    };
    let to_listener = minus(l.position, e.position);
    let to_emitter = times(to_listener, -1.0);
    let distance = length(to_listener);
    s.distance = distance;
    let scaled = if e.distance_scale > 0.0 {
        distance / e.distance_scale
    } else {
        0.0
    };
    let facing = |front: Vec3, way: Vec3| {
        if distance > f32::EPSILON {
            (dot(front, way) / distance).clamp(-1.0, 1.0).acos()
        } else {
            FRAC_PI_2
        }
    };
    let cone = |at: u64, front: Vec3, way: Vec3| {
        // SAFETY: null or a cone.
        (at != 0).then(|| (unsafe { read::<Cone>(at) }, facing(front, way)))
    };
    let from_emitter = cone(
        if e.channels == 1 { e.cone } else { 0 },
        e.front,
        to_listener,
    );
    let at_listener = cone(l.cone, l.front, to_emitter);
    let cones = |pick: fn(&Cone) -> [f32; 2]| {
        [from_emitter, at_listener]
            .map(|c| c.map(|(cone, angle)| in_cone(&cone, distance, angle, pick(&cone))))
    };

    // SAFETY: the curves are null or valid.
    unsafe {
        for (flag, at, near, out) in [
            (LPF_DIRECT, e.lpf_direct_curve, 1.0, &raw mut s.lpf_direct),
            (LPF_REVERB, e.lpf_reverb_curve, 0.75, &raw mut s.lpf_reverb),
        ] {
            if flags & flag != 0 {
                let [emitter, listener] = cones(|c| c.lpf);
                let value = curve(at, scaled, near, 0.75) * emitter.unwrap_or(1.0);
                out.write_unaligned((value - listener.unwrap_or(0.0)).max(0.0));
            }
        }
        if flags & REVERB != 0 {
            let [emitter, listener] = cones(|c| c.reverb);
            s.reverb = curve(e.reverb_curve, scaled, 1.0, 0.0)
                * emitter.unwrap_or(1.0)
                * listener.unwrap_or(1.0);
        }
        if flags & MATRIX != 0 && s.matrix != 0 {
            let [emitter, listener] = cones(|c| c.volume);
            // The listener's cone does not reach the bass of a sound with several channels.
            let to_all = emitter.unwrap_or(1.0) * listener.unwrap_or(1.0);
            let to_bass = if e.channels > 1 { 1.0 } else { to_all };
            matrix(
                &h,
                flags,
                &l,
                &e,
                &s,
                to_emitter,
                [
                    to_all * falloff(e.volume_curve, scaled),
                    to_bass * falloff(e.lfe_curve, scaled),
                ],
            );
        }
    }
    if flags & EMITTER_ANGLE != 0 {
        s.angle = facing(e.front, to_listener);
    }
    if flags & DOPPLER != 0 {
        (s.doppler, s.emitter_velocity, s.listener_velocity) = (1.0, 0.0, 0.0);
        if distance > f32::EPSILON {
            s.listener_velocity = dot(to_listener, l.velocity) / distance;
            s.emitter_velocity = dot(to_listener, e.velocity) / distance;
            let (speed, below) = (h.speed_of_sound, h.just_below);
            let scaled = |velocity: f32| (e.doppler_scale * velocity).clamp(-below, below);
            s.doppler =
                (speed - scaled(s.listener_velocity)) / (speed - scaled(s.emitter_velocity));
        }
    }
    if flags & DELAY != 0 && s.delays != 0 && h.mask == 3 {
        let (right, ahead) = (
            dot(to_emitter, cross(l.top, l.front)),
            dot(to_emitter, l.front),
        );
        let flat = right.hypot(ahead);
        let side = if flat > 0.0 { right / flat } else { 0.0 };
        // SAFETY: a delay for each of the two speakers.
        unsafe { write(s.delays, [side.max(0.0), (-side).max(0.0)]) };
    }
    // SAFETY: the caller's promise.
    unsafe { write(settings, s) };
}

/// # Safety
/// `s.matrix` has `s.from * s.to` levels, and the emitter's list of angles one for each of its channels.
unsafe fn matrix(
    h: &Handle,
    flags: u32,
    l: &Listener,
    e: &Emitter,
    s: &Settings,
    to_emitter: Vec3,
    [level, lfe_level]: [f32; 2],
) {
    let (from, to) = (s.from as usize, s.to as usize);
    // SAFETY: the caller's promise.
    let set = |out: usize, input: usize, level: f32| unsafe {
        write(s.matrix + 4 * (out * from + input) as u64, level);
    };
    (0..to).for_each(|out| (0..from).for_each(|input| set(out, input, 0.0)));
    if !has_a_layout(h.mask) {
        (0..from).for_each(|input| set(0, input, level));
        return;
    }
    let stereo = h.mask & !LFE == 3;
    let mut ring = [(0.0f32, 0usize); MOST];
    let mut used = 0;
    for (place, speaker) in (0..32)
        .map(|n| 1 << n)
        .filter(|s| h.mask & s != 0)
        .take(to)
        .enumerate()
    {
        if speaker == LFE || speaker == CENTRE && flags & ZERO_CENTRE != 0 {
            continue;
        }
        let angle = match speaker {
            1 if stereo => PI * 3.0 / 2.0,
            2 if stereo => FRAC_PI_2,
            _ => speaker_angle(speaker),
        };
        ring[used] = (angle, place);
        used += 1;
    }
    let ring = &mut ring[..used];
    ring.sort_by(|a, b| a.0.total_cmp(&b.0));
    let lfe = usize::try_from(h.lfe).ok().filter(|&n| n < to);

    let right = cross(l.top, l.front);
    let up = cross(l.front, right);
    let emitter_right = cross(e.top, e.front);
    for input in 0..from.min(e.channels as usize) {
        let mut way = to_emitter;
        if e.channels > 1 {
            // SAFETY: the caller's promise.
            let angle: f32 = if e.azimuths == 0 {
                0.0
            } else {
                unsafe { read(e.azimuths + 4 * input as u64) }
            };
            if angle == TAU {
                if let Some(lfe) = lfe {
                    set(lfe, input, lfe_level);
                }
                continue;
            }
            let (ahead, side) = (
                times(e.front, angle.cos()),
                times(emitter_right, angle.sin()),
            );
            way = std::array::from_fn(|n| way[n] + (ahead[n] + side[n]) * e.channel_radius);
        }
        let (x, z) = (dot(way, right), dot(way, l.front));
        // Distance as seen from above. Height only widens the inner radius.
        let flat = (x * x + z * z).sqrt();
        let radius = e.inner_radius + e.inner_radius_angle.sin() * dot(way, up);
        let mut levels = [0.0; MOST];
        if flat > f32::EPSILON {
            let angle = x.atan2(z);
            if flat >= radius {
                share(ring, angle, 1.0, &mut levels);
            } else {
                // Inside the inner radius part of the sound comes from the far side.
                let far = ((radius - flat) * FRAC_PI_2 / (2.0 * radius)).tan();
                share(ring, angle, 1.0 / (1.0 + far), &mut levels);
                share(ring, angle + PI, far / (1.0 + far), &mut levels);
            }
        }
        // Closer still, it goes over to the same level everywhere.
        let close = (e.inner_radius / 2.0).max(3.0 * f32::EPSILON);
        let own = ((flat - f32::EPSILON).max(0.0) / close).min(1.0);
        for &(_, place) in ring.iter() {
            levels[place] = levels[place] * own + (1.0 - own) / ring.len() as f32;
        }
        for &(_, place) in ring.iter() {
            set(place, input, levels[place] * level);
        }
        if let (Some(lfe), true) = (lfe, flags & REDIRECT_TO_LFE != 0) {
            set(lfe, input, lfe_level / from as f32);
        }
    }
}

#[test]
fn degenerate_distances_and_absent_matrix_are_safe() {
    let points = [[0.5f32, 1.], [0.5, 0.25]];
    let desc = [points.as_ptr() as u64, 2];
    assert_eq!(unsafe { curve(desc.as_ptr() as u64, 0.0, 1.0, 0.0) }, 0.25);
    let h = handle(3, 343.).unwrap();
    // Packed POD fields only. Zero leaves the optional output pointers null.
    unsafe {
        let l: Listener = std::mem::zeroed();
        let e = Emitter {
            channels: 1,
            ..std::mem::zeroed()
        };
        let mut settings = Settings {
            from: 1,
            to: 2,
            ..std::mem::zeroed()
        };
        calculate(
            &raw const h as u64,
            &raw const l as u64,
            &raw const e as u64,
            MATRIX | REVERB,
            &raw mut settings as u64,
        );
        assert_eq!({ settings.reverb }, 1.);
    }
}
