//! Where ODST's engine shaders are, against Halo 3's list, and what ODST does without.

/// `rasg` in every ODST map.
pub const ENGINE_SHADERS: usize = 107;
/// ODST has no half-size particle target.
pub const HALF_SIZE_PARTICLES: bool = false;

/// The rules call ODST's own shaders by this plus their place in ODST's list. Below it, the numbers are Halo 3's.
pub const OWN: usize = 200;
/// The places of the shaders that Halo 3 does not have.
const NEW: [usize; 7] = [90, 91, 92, 93, 94, 95, 106];

/// Every number the rules know: Halo 3's, then ODST's own.
pub fn numbers() -> impl Iterator<Item = usize> {
    (0..102).chain(NEW.map(|i| OWN + i))
}

/// Where a shader is in ODST's list. ODST puts six new ones at 90, has nothing where Halo 3 has ambient occlusion, light
/// shafts and radial blur (95 to 98), and has one other shader in place of the last two.
pub fn place(number: usize) -> Option<usize> {
    match number {
        0..90 => Some(number),
        90..95 | 99 => Some(number + 6),
        OWN.. => NEW.contains(&(number - OWN)).then(|| number - OWN),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_engine_shader_has_exactly_one_number() {
        let places: Vec<usize> = numbers().filter_map(place).collect();
        let different: BTreeSet<usize> = places.iter().copied().collect();
        assert_eq!(places.len(), different.len());
        let unknown: Vec<usize> = (0..ENGINE_SHADERS)
            .filter(|i| !different.contains(i))
            .collect();
        assert_eq!(unknown, [101, 102, 103, 104], "empty in every map");
        assert_eq!(
            (place(89), place(90), place(95)),
            (Some(89), Some(96), None)
        );
    }
}
