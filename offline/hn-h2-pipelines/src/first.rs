//! The first lists of Halo CE and Halo 2, from before any draw was recorded. They guessed layouts, targets and depth, and
//! the lists by rule took their place. A pipeline too many costs only room, one too few ends a match. So nothing of a
//! first list goes without a reason: the app's look-up answers it with a pipeline that stays, or no draw can ask for it.
//! What is left goes on as a small part of its own. `hn-h1-pipelines` shares this file.
use crate::left_out::LeftOut;
use hn_abi::pipeline::{PipelineDesc, RenderDesc, ShaderId};
use hn_shaders::{dxbc::Dxbc, state::canonical};
use std::collections::{BTreeMap, BTreeSet};

/// Whether a pixel shader writes a depth of its own. One without code counts as if it did.
pub fn own_depth(code: &BTreeMap<ShaderId, Vec<u8>>, pixels: ShaderId) -> bool {
    let depth = |s: &str| s.to_ascii_uppercase().starts_with("SV_DEPTH");
    let shader = code.get(&pixels).and_then(|b| Dxbc::parse(b).ok());
    shader.is_none_or(|s| s.outputs.iter().any(|o| depth(&o.semantic)))
}

/// As `hn_metal::archive` looks one up: with any other depth buffer, and without one if the shader writes no depth.
fn any_depth(desc: &PipelineDesc) -> Option<(&RenderDesc, PipelineDesc)> {
    let PipelineDesc::Render(r) = desc else {
        return None;
    };
    let mut other = r.clone();
    other.dsv_format = 0;
    Some((r, PipelineDesc::Render(other)))
}

/// What is left of the first `list`. `stays`: the pipelines that stay, in canonical form. `own_depth`: see above. `never`: why no draw
/// can ask for a pipeline. If that names one that stays, the reason is wrong and nothing is judged.
pub fn left(
    list: impl Iterator<Item = (String, PipelineDesc)>,
    stays: &BTreeSet<&PipelineDesc>,
    own_depth: impl Fn(ShaderId) -> bool,
    never: impl Fn(&PipelineDesc) -> Option<&'static str>,
    kinds: &mut LeftOut,
) -> Result<BTreeMap<PipelineDesc, String>, String> {
    let mut bound = BTreeSet::new();
    for desc in stays {
        if let Some(why) = never(desc) {
            return Err(format!("{why}, and yet it is listed: {desc:?}"));
        }
        bound.extend(any_depth(desc).filter(|d| d.0.dsv_format != 0).map(|d| d.1));
    }
    let answered = |desc: &PipelineDesc| {
        stays.contains(desc)
            || any_depth(desc).is_some_and(|(r, other)| {
                (r.dsv_format != 0 || !r.ps.is_some_and(&own_depth)) && bound.contains(&other)
            })
    };
    let mut left = BTreeMap::new();
    for (name, desc) in list {
        let desc = canonical(&desc);
        let why = if answered(&desc) {
            "the look-up answers with another depth"
        } else if let Some(why) = never(&desc) {
            why
        } else if left.insert(desc, name).is_some() {
            "there twice"
        } else {
            continue;
        };
        *kinds.entry(format!("first list: {why}")).or_default() += 1;
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hn_abi::pipeline::*;

    fn draw(shader: u8, colors: u32, depth: u32) -> PipelineDesc {
        PipelineDesc::Render(Box::new(RenderDesc {
            vs: ShaderId([shader; 16]),
            ps: Some(ShaderId([shader; 16])),
            hs: None,
            ds: None,
            input_layout: vec![],
            topology: 4,
            rtv_formats: vec![colors],
            dsv_format: depth,
            sample_count: 1,
            sample_mask: u32::MAX,
            blend: Blend {
                alpha_to_coverage: false,
                independent: false,
                targets: vec![],
            },
            depth_output: DepthOutput::Metal,
        }))
    }

    #[test]
    fn nothing_of_a_first_list_goes_without_a_reason() {
        let stays = [draw(1, 28, 20), draw(2, 28, 0), draw(3, 28, 20)].map(|d| canonical(&d));
        let stays: BTreeSet<_> = stays.iter().collect();
        let never = |d: &PipelineDesc| match d {
            PipelineDesc::Render(r) if r.rtv_formats == [10] => Some("no such picture"),
            _ => None,
        };
        let judge = |desc: PipelineDesc| {
            let mut kinds = LeftOut::new();
            let list = [("one".to_owned(), desc)].into_iter();
            let writes = |id| id == ShaderId([3; 16]);
            let left = super::left(list, &stays, writes, never, &mut kinds).unwrap();
            assert_eq!(left.len() + kinds.len(), 1);
            kinds.into_keys().next()
        };
        let other = Some("first list: the look-up answers with another depth".to_owned());
        assert_eq!(judge(draw(1, 28, 45)), other);
        assert_eq!(judge(draw(1, 28, 0)), other);
        // The look-up never goes from "with" back to "without", nor to "without" if the shader writes a depth.
        assert_eq!(judge(draw(2, 28, 20)), None);
        assert_eq!(judge(draw(3, 28, 0)), None);
        // Other colors or another shader are another pipeline.
        assert_eq!(judge(draw(1, 87, 20)), None);
        assert_eq!(judge(draw(4, 28, 20)), None);
        let never_drawn = Some("first list: no such picture".to_owned());
        assert_eq!(judge(draw(4, 10, 20)), never_drawn);
    }

    #[test]
    fn a_reason_that_names_a_listed_draw_is_wrong() {
        let stays = canonical(&draw(1, 28, 20));
        let stays = BTreeSet::from([&stays]);
        let left = left(
            std::iter::empty(),
            &stays,
            |_| false,
            |_| Some("never"),
            &mut LeftOut::new(),
        );
        assert!(left.unwrap_err().contains("never, and yet it is listed"));
    }
}
