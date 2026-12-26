//! Replacement for the only 3-point HS/DS pairings in the campaign.
//! Build the nine integer-partition templates once. One GPU thread shades
//! one expanded vertex. Consecutive triples are clockwise in domain space.
use hn_abi::{loud_stop, pipeline::ShaderId};

include!("lit_names.rs");
pub const STRIDE: usize = 363;
pub fn variant(hs: ShaderId, ds: ShaderId) -> Option<u32> {
    match (hs, ds) {
        (HULL, PROJECTED) => Some(0),
        (HULL, WORLD) => Some(1),
        _ => None,
    }
}
pub fn select(hs: ShaderId, ds: ShaderId) -> u32 {
    variant(hs, ds)
        .unwrap_or_else(|| loud_stop(&format!("unsupported Halo 2 hull {hs}, domain {ds}")))
}
pub fn factor(x: f32) -> usize {
    if x > 0. { x.ceil().min(9.) as usize } else { 0 }
}
/// Uniform integer triangle tessellation. Each concentric ring loses two
/// segments per edge. Join adjacent rings in order of their edge midpoints.
pub fn vertices(n: usize) -> Vec<[f32; 4]> {
    let mut out = vec![];
    if !(1..=9).contains(&n) {
        return out;
    }
    let point = |side: usize, s: usize, i: usize| {
        let inset = (n - s) as f32 / (3 * n) as f32;
        let mut p = [inset, inset, inset, 0.];
        p[side] += (s - i) as f32 / n as f32;
        p[(side + 1) % 3] += i as f32 / n as f32;
        p
    };
    let mut s = n;
    while s >= 2 {
        for side in 0..3 {
            let (mut i, mut j) = (0, 0);
            while i < s || j < s - 2 {
                let outer = point(side, s, i);
                let inner = point(side, s - 2, j);
                if j == s - 2 || (i < s && (2 * i + 1) * (s - 2) <= (2 * j + 1) * s) {
                    i += 1;
                    out.extend([outer, inner, point(side, s, i)]);
                } else {
                    j += 1;
                    out.extend([outer, inner, point(side, s - 2, j)]);
                }
            }
        }
        s -= 2;
    }
    if s == 1 {
        out.extend([point(0, 1, 0), point(2, 1, 0), point(1, 1, 0)]);
    }
    out
}
/// Buffer 1 of the offline-compiled Metal kernel. Row zero is fully culled.
pub fn templates() -> Vec<[f32; 4]> {
    let mut v = vec![[0.; 4]; 10 * STRIDE];
    for n in 1..=9 {
        let row = vertices(n);
        v[n * STRIDE..][..row.len()].copy_from_slice(&row)
    }
    v
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry() {
        assert_eq!(
            [
                factor(f32::NAN),
                factor(-1.),
                factor(0.),
                factor(1.1),
                factor(13.)
            ],
            [0, 0, 0, 2, 9]
        );
        for (n, count) in [0, 1, 6, 13, 24, 37, 54, 73, 96, 121]
            .into_iter()
            .enumerate()
        {
            let v = vertices(n);
            assert_eq!(v.len(), count * 3);
            let mut area = 0.;
            for tri in v.as_chunks::<3>().0 {
                for p in tri {
                    assert!(p.iter().all(|&x| x >= 0.));
                    assert!((p.iter().sum::<f32>() - 1.).abs() < 1e-6)
                }
                let (a, b, c) = (tri[0], tri[1], tri[2]);
                let det = (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]);
                assert!(det < 0.);
                area -= det;
            }
            if n > 0 {
                assert!((area - 1.).abs() < 0.00001)
            }
        }
        assert_eq!(templates().len(), 3630);
    }
    #[test]
    fn dispatch() {
        assert_eq!(select(HULL, PROJECTED), 0);
        assert_eq!(select(HULL, WORLD), 1);
        assert_eq!(variant(WORLD, HULL), None);
        if let Some(b) = std::env::var_os("HN_TESS") {
            let map: std::collections::BTreeMap<String, u8> =
                serde_json::from_slice(&std::fs::read(b).unwrap()).unwrap();
            let mut rejected = [0; 2];
            for (k, t) in map {
                let id = ShaderId::try_from(k).unwrap();
                match t {
                    3 => rejected[0] += usize::from(variant(id, WORLD).is_none()),
                    4 => rejected[1] += usize::from(variant(HULL, id).is_none()),
                    _ => panic!("unexpected stage"),
                }
            }
            assert_eq!(rejected, [69, 51]);
        }
    }
}

/// The native kernel's stable key is the first 16 bytes of the versioned
/// hull/world/projected tuple's SHA-256, as computed by the offline builder.
/// Both modes use the same function with a different View.domain.
pub fn archived(hs: ShaderId, ds: ShaderId) -> (hn_abi::pipeline::PipelineDesc, u32) {
    use hn_abi::pipeline::{ComputeDesc, PipelineDesc};
    let mode = select(hs, ds);
    let cs = ShaderId(0xf50c10a9423cb7bb177e2051e07130acu128.to_be_bytes());
    (PipelineDesc::Compute(ComputeDesc { cs }), mode)
}
#[test]
#[ignore = "needs HN_H2_ARCHIVE and HN_PARTICLES, made by H2.zsh"]
fn archived_domains() {
    let dir = std::env::var_os("HN_H2_ARCHIVE").expect("HN_H2_ARCHIVE");
    let root = std::path::Path::new(&dir);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
    // The particle descriptor is last in the source list. The archive
    // verifier independently checks its uniqueness and the exact ordering.
    let shards = manifest["shards"].as_array().unwrap();
    let part = shards.last().unwrap();
    let path = root
        .join(format!("shard-{:03}", shards.len() - 1))
        .join("halo2.package");
    let digest =
        hn_shaders::sha256::Digest::parse(part["package_sha256"].as_str().unwrap()).unwrap();
    let pkg = hn_shaders::package::Package::read(
        &hn_shaders::sha256::read_confirmed(&path, digest).unwrap(),
    )
    .unwrap();
    for (domain, expected) in [(PROJECTED, 0), (WORLD, 1)] {
        let (desc, mode) = archived(HULL, domain);
        assert_eq!(mode, expected);
        let entry = pkg.entries.iter().find(|e| e.desc == desc).unwrap();
        let hn_shaders::package::Recipe::Compute { function } = entry.recipe else {
            panic!("particle pipeline is not compute")
        };
        let f = &pkg.functions[function as usize];
        assert_eq!(f.name, "h2_particles");
        assert_eq!(
            f.library,
            std::fs::read(std::env::var_os("HN_PARTICLES").unwrap()).unwrap()
        );
    }
}
