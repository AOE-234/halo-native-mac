//! What a list leaves out, by kind and how often. The other list builders share this file. `checks/left-out.py` compares
//! what it writes with what somebody has looked at and accepted, so that nothing new is left out without a word.
use hn_abi::pipeline::{PipelineDesc, ShaderId};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// Kind and how often.
pub type LeftOut = BTreeMap<String, u64>;

/// A draw for [`bare_shapes`]: its vertex shader, whether it has a pixel shader, its colour formats and its depth format.
pub type Bound<'a, S> = (S, bool, &'a [u32], u32);

/// The draws of a list as [`bare_shapes`] looks at them.
#[allow(
    dead_code,
    reason = "Halo 4's and Groundhog's list has draws of its own form"
)]
pub fn bound<'a>(
    list: impl Iterator<Item = &'a PipelineDesc>,
) -> impl Iterator<Item = Bound<'a, ShaderId>> {
    list.filter_map(|desc| match desc {
        PipelineDesc::Render(r) => Some((r.vs, r.ps.is_some(), &r.rtv_formats[..], r.dsv_format)),
        PipelineDesc::Compute(_) => None,
    })
}

/// Shapes without a pixel shader, that only leave a depth or a mark, and the targets they are not listed for although the
/// game draws there with the same depth buffer. Metal wants the colour formats to match even if nothing is written, and
/// an engine often leaves the scene's colours attached. That ended a match with Promethean Vision in Halo 4 and one in ODST.
pub fn bare_shapes<'a, S: Ord>(draws: impl Iterator<Item = Bound<'a, S>>, kinds: &mut LeftOut) {
    let mut places = BTreeSet::new();
    let mut shapes = BTreeMap::<S, BTreeSet<_>>::new();
    for (shape, pixels, colors, depth) in draws.filter(|d| d.3 != 0) {
        places.insert((colors, depth));
        if !pixels {
            shapes.entry(shape).or_default().insert((colors, depth));
        }
    }
    for had in shapes.values() {
        let depths: BTreeSet<_> = had.iter().map(|(_, depth)| depth).collect();
        let lacks = places.iter().filter(|p| depths.contains(&p.1));
        for (colors, depth) in lacks.filter(|p| !had.contains(*p)) {
            let kind = format!(
                "a shape without a pixel shader, on the colour formats {colors:?} with depth {depth}"
            );
            *kinds.entry(kind).or_default() += 1;
        }
    }
}

/// One line for each kind: how often, a tab, the kind.
pub fn write(path: &Path, kinds: &LeftOut) -> Result<(), String> {
    let mut text = String::new();
    for (kind, n) in kinds.iter().filter(|(_, n)| **n > 0) {
        if kind.contains(['\t', '\n']) {
            return Err(format!("{kind:?} does not fit on one line"));
        }
        text += &format!("{n}\t{kind}\n");
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[test]
fn a_shape_is_missed_where_only_its_depth_buffer_is_listed() {
    let (scene, none): (&[u32], &[u32]) = (&[26], &[]);
    let kinds = |draws: &[Bound<'_, u8>]| {
        let mut kinds = LeftOut::new();
        bare_shapes(draws.iter().copied(), &mut kinds);
        kinds.into_values().collect::<Vec<_>>()
    };
    // Promethean Vision: two shapes for the depth alone, while the scene is drawn with the same depth buffer.
    let lit = (9, true, scene, 20);
    let vision = [(1, false, none, 20), (2, false, none, 20), lit];
    assert_eq!(kinds(&vision), [2]);
    let one = (1, false, scene, 20);
    assert_eq!(kinds(&[&vision[..], &[one]].concat()), [1]);
    // Another depth buffer, or none, is another matter.
    let other = [(1, false, none, 45), lit, (9, true, scene, 0)];
    assert!(kinds(&other).is_empty());
}
