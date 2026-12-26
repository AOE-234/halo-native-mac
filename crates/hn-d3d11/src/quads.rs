//! What the shortcuts in `stamps.rs`, `beside.rs` and `later.rs` have to know about a draw before they may touch it. All
//! of it is looked up on our side; what cannot be seen from here counts as "no".
use super::*;
use hn_abi::pipeline::ShaderId;
use std::sync::atomic::AtomicU64;

/// What was left out because nobody could have told. For tests, and for the line after a match.
pub struct Spared {
    /// Draws that became part of a clear.
    pub stamps: AtomicU64,
    /// Waits between two dispatches.
    pub waits: AtomicU64,
    /// Blurs that nothing read.
    pub blurs: AtomicU64,
    /// Stamp shader quad draws refused before joining a clear, by reason.
    pub stamp_query_active: AtomicU64,
    pub stamp_no_clear_waiting: AtomicU64,
    pub stamp_partial_screen: AtomicU64,
    pub stamp_state_mismatch: AtomicU64,
    pub stamp_const_mismatch: AtomicU64,
    pub stamp_no_matching_clear: AtomicU64,
    /// Particle compute dispatches refused from running beside the prior batch, by reason.
    pub wait_bad_batch: AtomicU64,
    pub wait_bad_range: AtomicU64,
    pub wait_broken_chain: AtomicU64,
}
pub static SPARED: Spared = Spared {
    stamps: AtomicU64::new(0),
    waits: AtomicU64::new(0),
    blurs: AtomicU64::new(0),
    stamp_query_active: AtomicU64::new(0),
    stamp_no_clear_waiting: AtomicU64::new(0),
    stamp_partial_screen: AtomicU64::new(0),
    stamp_state_mismatch: AtomicU64::new(0),
    stamp_const_mismatch: AtomicU64::new(0),
    stamp_no_matching_clear: AtomicU64::new(0),
    wait_bad_batch: AtomicU64::new(0),
    wait_bad_range: AtomicU64::new(0),
    wait_broken_chain: AtomicU64::new(0),
};

/// Where a draw ends up.
pub(super) struct Screen {
    /// The smallest target.
    pub size: (usize, usize),
    pub port: Viewport,
    pub cut: MTLScissorRect,
}
impl Screen {
    /// Neither viewport nor scissors leave anything out.
    pub fn is_whole(&self) -> bool {
        let (width, height) = self.size;
        let (p, c) = (&self.port, &self.cut);
        (p.x, p.y, p.width, p.height) == (0.0, 0.0, width as f32, height as f32)
            && (c.x, c.y, c.width, c.height) == (0, 0, width, height)
    }
}

impl Call {
    /// One strip of four corners. The caller looks at the topology.
    pub(super) fn is_quad(&self) -> bool {
        self.count == 4 && self.instances == 1 && !self.indexed && self.indirect.is_none()
    }
}

/// Whether a strip with these corners is an upright rectangle that reaches at least from -`reach` to `reach` both ways.
fn reaches(p: [[f32; 2]; 4], reach: f32) -> bool {
    let [a, b, c, d] = p;
    let (one, other) = ([a[0], d[1]], [d[0], a[1]]);
    let upright = [b, c] == [one, other] || [b, c] == [other, one];
    upright && (0..2).all(|i| a[i].min(d[i]) <= -reach && a[i].max(d[i]) >= reach)
}

/// The numbers from byte `at` on.
fn numbers<const N: usize>(bytes: &[u8], at: usize) -> Option<[u32; N]> {
    let all = bytes.get(at..at.checked_add(4 * N)?)?.as_chunks::<4>().0;
    Some(std::array::from_fn(|i| u32::from_le_bytes(all[i])))
}

impl State {
    /// Whether exactly these are bound: one of the pairs of a vertex and a pixel shader, and nothing between them.
    pub(super) fn draws_with(&self, pairs: &[(ShaderId, ShaderId)]) -> bool {
        let id = |stage: usize| {
            let o = self.stages[stage].shader.as_ref()?;
            Some(o.what.shader().ok()?.id)
        };
        let (Some(vertex), Some(pixel)) = (id(VS), id(PS)) else {
            return false;
        };
        let alone = |stage: usize| self.stages[stage].shader.is_none();
        pairs.contains(&(vertex, pixel)) && alone(HS) && alone(DS)
    }

    /// Whether the quad lies over every pixel, for a vertex shader that hands on x and y of `POSITION` as they are, with
    /// a w for which the screen's edge is at `reach`.
    pub(super) fn covers(&self, call: &Call, reach: f32) -> Res<bool> {
        const NO_CULLING: u32 = 1;
        const SOLID: u32 = 3;
        const STRIP: u32 = 5;
        const TWO_FLOATS: u32 = 16;
        let raster = self.raster();
        let Some(layout) = &self.layout else {
            return Ok(false);
        };
        if raster.cull != NO_CULLING || raster.fill != SOLID || self.topology != STRIP {
            return Ok(false);
        }
        let mut next = [0; 32];
        for e in &layout.what.input_layout()?.elements {
            let at = place(e.slot, e.offset, e.format, &mut next) as usize;
            if e.index != 0 || !e.semantic.eq_ignore_ascii_case("POSITION") {
                continue;
            }
            let v = &self.vertices[e.slot as usize];
            let Some(b) = &v.buffer else { break };
            let b = b.what.buffer()?;
            if e.format != TWO_FLOATS || e.per_instance || !matches!(b.store, Store::Game) {
                break;
            }
            let live = b.live.borrow();
            // SAFETY: the game is in this call, so it does not write now.
            let bytes = unsafe { live.bytes()? };
            let mut corners = [[f32::NAN; 2]; 4];
            for (corner, i) in corners.iter_mut().zip(call.start as usize..) {
                let from = v.offset as usize + at + i * v.stride as usize;
                let Some(n) = numbers::<2>(bytes, from) else {
                    return Ok(false);
                };
                *corner = n.map(f32::from_bits);
            }
            return Ok(reaches(corners, reach));
        }
        Ok(false)
    }

    /// The first numbers of one of a stage's constant buffers, as the next draw or dispatch sees them.
    pub(super) fn numbers_in<const N: usize>(
        &self,
        stage: usize,
        slot: usize,
    ) -> Res<Option<[u32; N]>> {
        let Some(b) = &self.stages[stage].constants[slot] else {
            return Ok(None);
        };
        let b = b.what.buffer()?;
        let live = b.live.borrow();
        let Store::Game = b.store else {
            return Ok(None);
        };
        // SAFETY: the game is in this call, so it does not write now.
        Ok(numbers(unsafe { live.bytes()? }, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_upright_rectangles_reach() {
        let z = [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0], [1.0, -1.0]];
        assert!(reaches(z, 1.0) && reaches(z, 0.5) && !reaches(z, 1.001));
        let n = [z[0], z[2], z[1], z[3]];
        assert!(reaches(n, 1.0), "the other way round");
        assert!(!reaches([z[0], z[1], z[3], z[2]], 1.0), "a bow tie");
        for corner in 0..4 {
            for nudge in [0.01, -0.01, f32::NAN] {
                let mut bent = z;
                bent[corner][0] += nudge;
                assert!(!reaches(bent, 0.5), "{corner} {nudge}");
            }
        }
        let beyond = z.map(|c| c.map(|v| v * 3.0));
        assert!(reaches(beyond, 1.0));
        assert!(!reaches([[0.0; 2]; 4], 1.0));
    }

    #[test]
    fn numbers_past_the_end_are_none() {
        let b: Vec<u8> = (0..16).collect();
        assert_eq!(numbers::<2>(&b, 8), Some([0x0b0a_0908, 0x0f0e_0d0c]));
        assert!(numbers::<2>(&b, 9).is_none() && numbers::<1>(&b, usize::MAX).is_none());
    }
}
