//! What a layout's file says lies on the map.
use super::*;

pub(super) fn layout_facts(way: Way, file: &[u8]) -> Option<LayoutFacts> {
    if file.get(0x2f0..0x2f4)? != b"mvar" {
        return None;
    }
    let end = 0x2f0usize.checked_add(word_at(file, 0x2f4)? as usize)?;
    let mut b = Bits {
        bytes: file.get(0x318..end)?,
        at: 0,
    };
    // Its name and description stand in the header too. What follows them has fixed widths.
    let mut names = Vec::new();
    for at in [0xc0, 0x1c0] {
        for &[low, high] in file.get(at..at + 0x100)?.as_chunks().0 {
            names.extend([high, low]);
            if (low, high) == (0, 0) {
                break;
            }
        }
    }
    b.at = b.find(&names, 480)? + names.len() * 8;
    let version = b.take(8)?;
    b.skip(64)?;
    let kinds = b.take(9)? as usize;
    let map = b.take(32)? as i32;
    let (stock, second) = (b.flag()?, b.flag()?);
    let mut sides = [0f32; 6];
    for side in &mut sides {
        *side = f32::from_bits(b.take(32)?);
    }
    let budget = b.take(32)?;
    b.skip(32)?;
    let labels = layout_labels(&mut b)?;
    let named = match way {
        Reach => 0x20,
        Halo4 => 0x33,
        Groundhog => 0x35,
    };
    if version >= named {
        b.skip(128)?;
    }
    let place = place_bits(way, sides)?;
    let mut marks = BTreeSet::new();
    let mut counted = vec![0u32; 256];
    for _ in 0..651 {
        if !b.flag()? {
            continue;
        }
        let there = b.take(2)? & 1 != 0;
        if let Some(kind) = b.maybe(8)? {
            counted[kind as usize] += 1;
        }
        b.maybe(5)?;
        b.skip(place)?;
        b.maybe(20)?; // which way is up
        b.skip(14 + 10)?;
        let (carried, spot) = if way == Reach {
            reach_marks(&mut b)?
        } else {
            later_marks(way, &mut b)?
        };
        for label in carried.into_iter().flatten() {
            let label = labels.get(label as usize)?;
            if there {
                // The two later games read several names between commas.
                let each = label.split(|c| c == ',' && way != Reach);
                marks.extend(each.map(|label| Mark {
                    label: label.to_owned(),
                    place: spot,
                }));
            }
        }
    }
    // The file counts its objects itself, kind by kind. A wrong step above would not come out right here.
    let wide = if way == Groundhog { 10 } else { 8 };
    for count in counted.iter().take(kinds) {
        b.skip(2 * wide)?;
        if b.take(wide)? != *count && way != Reach {
            return None;
        }
    }
    if counted.iter().skip(kinds).any(|&n| n > 0) {
        return None;
    }
    if way == Reach
        && (b.at..b.end())
            .step_by(32)
            .any(|at| b.peek(at, 32.min(b.end() - at)) != Some(0))
    {
        return None;
    }
    Some(LayoutFacts {
        map,
        untouched: (stock || budget == 0) && !second,
        marks,
    })
}

/// The names of the labels, packed or not.
fn layout_labels(b: &mut Bits<'_>) -> Option<Vec<String>> {
    let count = b.take(9)?;
    let places: Vec<_> = (0..count)
        .map(|_| {
            Some(if b.flag()? {
                Some(b.take(12)? as usize)
            } else {
                None
            })
        })
        .collect::<Option<_>>()?;
    if count == 0 {
        return Some(vec![]);
    }
    let size = b.take(13)? as usize;
    let packed = b.flag()?;
    let stored = if packed { b.take(13)? as usize } else { size };
    let raw = b.bytes(b.at, stored)?;
    b.skip(8 * stored)?;
    let texts = if packed { unpacked(&raw, size)? } else { raw };
    places
        .into_iter()
        .map(|place| place.map_or(Some(String::new()), |at| text(&texts, at)))
        .collect()
}

/// How many bits a position takes: one, and for each axis as many as its length needs.
fn place_bits(way: Way, sides: [f32; 6]) -> Option<usize> {
    const STEP: f32 = 0.008_333_334 / 32.;
    let most = if way == Reach { 0x80_0000 } else { 0x40_0000 };
    let mut sum = 1;
    for axis in sides.as_chunks::<2>().0 {
        let steps = ((axis[1] - axis[0]) / (STEP + STEP)).ceil();
        // Also when it is no number.
        if steps.is_nan() || steps < 1. {
            return None;
        }
        let steps = (steps as u32).min(most);
        sum += (32 - (steps - 1).leading_zeros()).min(26) as usize;
    }
    Some(sum)
}

type Carried = [Option<u32>; 4];
/// Reach: one label for each object.
fn reach_marks(b: &mut Bits<'_>) -> Option<(Carried, Option<(i32, i32)>)> {
    let shape = b.take(2)? as usize;
    b.skip([0, 11, 33, 44][shape])?;
    let number = b.signed(8)?;
    b.skip(8)?;
    let kind = b.take(5)?;
    let label = b.maybe(8)?;
    let counts = b.take(8)? & 0x20 != 0;
    let team = b.take(4)? as i32 - 1;
    b.maybe(3)?; // colour
    b.skip(match kind {
        1 | 19 => 8,
        12..=14 => 10,
        _ => 0,
    })?;
    Some(([label, None, None, None], counts.then_some((team, number))))
}
/// Halo 4 and Halo 2: Anniversary: up to four.
fn later_marks(way: Way, b: &mut Bits<'_>) -> Option<(Carried, Option<(i32, i32)>)> {
    b.skip(6 + 1)?;
    let shape = b.take(2)? as usize;
    b.skip([0, 16, 48, 64][shape])?;
    let kind = b.take(6)?;
    let counts = b.take(if way == Halo4 { 10 } else { 11 })? & 0x20 != 0;
    let special = match kind {
        0x20 => 28,
        0x21 => 64,
        0x22 => 72,
        0x23 => 0,
        _ => {
            let team = b.take(4)? as i32 - 1;
            b.skip(8)?;
            b.maybe(3)?; // colour
            let number = b.signed(8)?;
            b.skip(if way == Halo4 { 8 } else { 16 })?;
            let mut labels = [None; 4];
            for label in &mut labels {
                *label = b.maybe(8)?;
            }
            b.skip(match kind {
                1 | 12 | 20 => 8,
                31 => 5,
                11 if way == Groundhog => 16,
                _ => 10,
            })?;
            return Some((labels, counts.then_some((team, number))));
        }
    };
    b.skip(special)?;
    Some(([None; 4], None))
}
