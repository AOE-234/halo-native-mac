//! What a rule's file says it needs.
use super::*;

pub(super) fn rule_facts(way: Way, file: &[u8]) -> Option<RuleFacts> {
    // Behind a header with a name, or in the older wrapping without one.
    let (start, length): (usize, u32) = if file.get(0x2f0..0x2f4)? == b"mpvr" {
        (0x318, word_at(file, 0x314)?)
    } else if file.get(0x80..0x84)? == b"gvar" {
        (0x8c, word_at(file, 0x84)?.checked_sub(12)?)
    } else {
        return None;
    };
    let bits = Bits {
        bytes: file.get(start..start.checked_add(length as usize)?)?,
        at: 0,
    };
    // Kind 2 has a script. Forge and Firefight ask for nothing.
    if bits.peek(0, 4)? != 2 {
        return None;
    }
    let (labels, types) = labels_of(way, bits, bits.peek(4, 32)?)?;
    let needs = if labels.iter().any(|l| l.least > 0) {
        let texts = script_texts(way, bits)?;
        let needed = labels
            .into_iter()
            .filter(|l| l.least > 0 && l.name.is_some());
        needed
            .map(|l| {
                Some(Need {
                    label: texts.get(l.name? as usize)?.clone()?,
                    team: l.team,
                    number: l.number,
                })
            })
            .collect::<Option<_>>()?
    } else {
        vec![]
    };
    let (maps, only_these) = maps_of(bits)?;
    Some(RuleFacts {
        maps,
        only_these,
        needs,
        types,
    })
}

struct RuleLabel {
    name: Option<u32>,
    team: Option<i32>,
    number: Option<i32>,
    least: u32,
    typed: bool,
}
/// The labels are the last part of the script, behind 2,048 bits for the types of objects it uses. What comes before is
/// a program of any length, so they are looked for from the end: the one place from which everything fits up to the last
/// bit, with names that count upwards.
fn labels_of(way: Way, bits: Bits<'_>, version: u32) -> Option<(Vec<RuleLabel>, Types)> {
    let end = bits.end();
    let mut found = None;
    let mut next = end.saturating_sub(5);
    while next >= 2048 && next + 20_000 > end {
        let at = next;
        next -= 1;
        // The highest type of the three games is below 512, so the last 1,536 bits are empty.
        let before = |i: usize| bits.peek(at - 2048 + 32 * i, 32);
        let word = |i| Some((i, before(i).filter(|word| *word != 0)?));
        if let Some((i, word)) = (16..64).rev().find_map(word) {
            // Nor can it be anywhere between here and that bit.
            next = at - 2048 + 32 * i + 31 - word.trailing_zeros() as usize;
            continue;
        }
        let mut b = Bits { at, ..bits };
        let Some(labels) = labels_at(way, &mut b) else {
            continue;
        };
        if behind_labels(way, b, version).is_none() {
            continue;
        }
        let names: Vec<_> = labels.iter().filter_map(|l| l.name).collect();
        if labels.is_empty()
            || !names.is_sorted_by(|a, b| a < b)
            || labels.iter().any(|l| l.name.is_none() && !l.typed)
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let mut types = [0; 64];
        for (i, word) in types.iter_mut().enumerate() {
            *word = before(i)?;
        }
        found = Some((labels, types));
    }
    found
}
fn labels_at(way: Way, b: &mut Bits<'_>) -> Option<Vec<RuleLabel>> {
    let count = b.take(5)?;
    if count > 16 {
        return None;
    }
    (0..count)
        .map(|_| {
            let name = b.take(if way == Reach { 7 } else { 8 })?.checked_sub(1);
            let asks = b.take(3)?;
            if asks & 1 != 0 {
                b.maybe(11)?;
            }
            let team = if asks & 2 != 0 {
                Some(b.take(4)? as i32 - 1)
            } else {
                None
            };
            let number = if asks & 4 != 0 {
                Some(b.signed(16)?)
            } else {
                None
            };
            Some(RuleLabel {
                name,
                team,
                number,
                least: b.take(7)?,
                typed: asks & 1 != 0,
            })
        })
        .collect()
}
/// Reads what follows the labels. `None` if it does not end with the file.
fn behind_labels(way: Way, mut b: Bits<'_>, version: u32) -> Option<()> {
    let over = |b: &Bits<'_>| {
        let left = b.end() - b.at;
        (left < 8 && b.peek(b.at, left) == Some(0)).then_some(())
    };
    if way == Reach {
        // The title update's seven numbers.
        b.skip(if version > 0x6a { 88 } else { 0 })?;
        return over(&b);
    }
    let count = b.take(3)?;
    if b.take(3)? != count {
        return None;
    }
    b.skip(33 * count as usize)?;
    if over(&b).is_some() {
        return Some(());
    }
    // Changed weapons and vehicles: which numbers there are, and those.
    let (first, second) = if way == Halo4 { (45, 39) } else { (43, 37) };
    for n in 0..first + second {
        let there = u64::from(b.take(32)?) << 32 | u64::from(b.take(32)?);
        let kinds = if n < first { 27 } else { 14 };
        if there >> kinds != 0 {
            return None;
        }
        for kind in (0..kinds).filter(|k| there >> k & 1 != 0) {
            b.skip(match (n < first, kind) {
                (true, 4 | 5) => 7,
                (true, 0..=10 | 17 | 18 | 25 | 26) => 16,
                _ => 20,
            })?;
        }
    }
    over(&b)
}

/// The script's own texts in English: the first and by far the largest packed table.
fn script_texts(way: Way, bits: Bits<'_>) -> Option<Vec<Option<String>>> {
    let (wide, languages, count_bits) = if way == Reach {
        (15, 12, 7)
    } else {
        (16, 17, 8)
    };
    let mut best: Option<(usize, usize, usize)> = None;
    for at in 40..bits.end().saturating_sub(48) {
        // Size, "packed", packed size; then the size again and zlib's first byte. The size is below 65,536: most places
        // are ruled out by one byte that would be empty.
        if bits.bytes[at / 8 + 1] != 0 {
            continue;
        }
        let size = bits.peek(at, 32)? as usize;
        if size == 0
            || size >= 1 << wide
            || bits.peek(at + 32, 8) != Some(0x78)
            || at < 2 * wide + 1
            || bits.peek(at - wide - 1, 1) != Some(1)
            || bits.peek(at - 2 * wide - 1, wide)? as usize != size
        {
            continue;
        }
        if best.is_none_or(|(most, ..)| size > most) {
            best = Some((size, at, bits.peek(at - wide, wide)? as usize));
        }
    }
    let (size, at, packed) = best?;
    let texts = unpacked(&bits.bytes(at, packed)?, size)?;
    // Before it, for each text and language, where it begins. The first begins at 0.
    let end = at - 2 * wide - 1;
    let longest = (languages * (1 + wide)) << count_bits;
    let mut found = None;
    for start in end.saturating_sub(longest)..end.saturating_sub(count_bits) {
        if bits.peek(start + count_bits, 1 + wide) != Some(1 << wide) {
            continue;
        }
        let count = bits.peek(start, count_bits)? as usize;
        let mut b = Bits {
            at: start + count_bits,
            ..bits
        };
        let mut row = Vec::with_capacity(count);
        for n in 0..count * languages {
            let place = if b.flag()? {
                Some(b.take(wide)? as usize)
            } else {
                None
            };
            if b.at > end || place.is_some_and(|p| p >= size) {
                break;
            }
            if n % languages == 0 {
                row.push(place);
            }
        }
        if count > 0 && b.at == end && row.len() == count {
            if found.is_some() {
                return None;
            }
            found = Some(row);
        }
    }
    found?
        .into_iter()
        .map(|place| match place {
            None => Some(None),
            Some(at) => text(&texts, at).map(Some),
        })
        .collect()
}

/// The list of maps stands before fifteen numbers for the players' rating, of which this release has three sets.
fn maps_of(bits: Bits<'_>) -> Option<(Vec<i32>, bool)> {
    const RATINGS: [[f32; 9]; 3] = [
        [1., 1., 0.5, 1., 0.5, 1., 1000., 1000., 1.],
        [1., 1., 1., 1., 0.33, 1., 1000., 1000., 0.96],
        [1., 1., 1., 1., 0.5, 1., 1000., 1000., 0.96],
    ];
    // Every set begins with two ones, and six empty numbers follow it.
    let one = Some(1f32.to_bits());
    let stands = |at: usize, set: &[f32; 9]| {
        let number = |i| bits.peek(at + 32 * i, 32);
        (0..9).all(|i| number(i) == Some(set[i].to_bits())) && (9..15).all(|i| number(i) == Some(0))
    };
    let mut places = (7..bits.end().saturating_sub(479)).filter(
        |&at| // The byte that lies in the empty part of the first one is the quickest to look at.
        bits.bytes[at / 8 + 3] == 0
            && bits.peek(at, 32) == one
            && RATINGS.iter().any(|set| stands(at, set)),
    );
    let at = places.next()?;
    if places.next().is_some() {
        return None;
    }
    let forbidden = bits.peek(at - 1, 1)? != 0;
    for count in 0..=32 {
        let start = (at - 1).checked_sub(16 * count + 6)?;
        let maps: Vec<_> = (0..count)
            .map(|i| Some(bits.peek(start + 6 + 16 * i, 16)? as i32))
            .collect::<Option<_>>()?;
        // The maps of these games have numbers from 1,000 to 15,110.
        if maps.iter().any(|n| !(1000..20_000).contains(n)) {
            return None;
        }
        if bits.peek(start, 6)? as usize == count {
            return Some((maps, !forbidden));
        }
    }
    None
}
