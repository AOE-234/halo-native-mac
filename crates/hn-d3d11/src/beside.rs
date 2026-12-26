//! Particles are moved in batches of 64: up to 80 dispatches one after the other, all into the same buffer, each of them
//! waiting until the one before has drained out of the GPU. They have no reason to: every thread reads and writes only the
//! particle with its own number. So as long as nothing else comes between them and no number comes twice, they go side by
//! side. Metal cannot know that, and neither can Direct3D: to both it is one buffer.
use super::*;
use quads::SPARED;
use std::ops::Range;

const BATCH: [u32; 3] = [64, 1, 1];

/// Dispatches that run side by side.
pub(super) struct Beside {
    /// Submission this chain belongs to.
    serial: u64,
    /// [`Gpu::recorded`] after the last of them: if it is another number, something came after.
    recorded: u64,
    shader: u32,
    writes: [u32; 8],
    done: Vec<Range<u32>>,
    /// Another compute dispatch ran since the last particle batch in this submission.
    interrupted: bool,
}

/// The numbers a dispatch takes on, `None` if they cannot be told.
fn particles(first: u32, end: u32, threads: u32) -> Option<Range<u32>> {
    const SIGN: u32 = 1 << 31;
    let last = first.checked_add(threads)?;
    (last < SIGN && end < SIGN).then_some(first..last.min(end).max(first))
}

fn apart(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.is_empty() || b.is_empty() || a.end <= b.start || b.end <= a.start
}

impl Core {
    /// The numbers of the particles that the bound shader will touch, if it is one of those above.
    fn own_particles(&self, ready: &Ready, groups: [u32; 3]) -> Res<Option<Range<u32>>> {
        if self.shortcuts.particles.is_empty() {
            return Ok(None);
        }
        let s = &self.state;
        let o = s.stages[CS].shader.as_ref().ok_or("no shader")?;
        let id = o.what.shader()?.id;
        let Some((_, slot)) = self.shortcuts.particles.iter().find(|(own, _)| *own == id) else {
            return Ok(None);
        };
        if ready.binding.first.threadgroup != BATCH || groups[1..] != [1, 1] {
            SPARED.wait_bad_batch.fetch_add(1, Relaxed);
            return Ok(None);
        }
        let Some([first, end]) = s.numbers_in(CS, *slot)? else {
            SPARED.wait_bad_range.fetch_add(1, Relaxed);
            return Ok(None);
        };
        let Some(range) = groups[0]
            .checked_mul(BATCH[0])
            .and_then(|t| particles(first, end, t))
        else {
            SPARED.wait_bad_range.fetch_add(1, Relaxed);
            return Ok(None);
        };
        Ok(Some(range))
    }

    /// The encoder for a dispatch: one that waits for everything before it, or, among particles, only for what came
    /// before the first of them. `true` for the latter: then what it writes needs no barrier of its own. What it reads is
    /// looked at as always. (The histories in `gpu.rs` are of whole resources, and all batches write into one.)
    pub(super) fn compute_beside(
        &mut self,
        ready: &Ready,
        groups: [u32; 3],
    ) -> Res<(ComputeEncoder, bool)> {
        let Some(mine) = self.own_particles(ready, groups)? else {
            if let Some(b) = &mut self.beside {
                if b.serial == self.gpu.serial {
                    b.interrupted = true;
                } else {
                    self.beside = None;
                }
            }
            return Ok((self.copies()?, false));
        };
        let ids = |o: &Slotted| o.as_ref().map_or(0, |o| o.id);
        let shader = ids(&self.state.stages[CS].shader);
        let writes = self.state.writable.each_ref().map(ids);
        // What waits comes first, and is then something in between.
        if self.clears.is_empty()
            && self.later.is_empty()
            && let Some(b) = &mut self.beside
            && !b.interrupted
            && (b.serial, b.recorded, b.shader, b.writes)
                == (self.gpu.serial, self.gpu.recorded, shader, writes)
            && b.done.iter().all(|d| apart(d, &mine))
            && let Pass::Compute(e) = &self.gpu.pass
        {
            b.done.push(mine);
            SPARED.waits.fetch_add(1, Relaxed);
            return Ok((e.clone(), true));
        }
        if let Some(b) = &self.beside
            && (b.serial, b.shader, b.writes) == (self.gpu.serial, shader, writes)
        {
            SPARED.wait_broken_chain.fetch_add(1, Relaxed);
        }
        let e = self.copies()?;
        self.beside = Some(Beside {
            serial: self.gpu.serial,
            recorded: self.gpu.recorded,
            shader,
            writes,
            done: vec![mine],
            interrupted: false,
        });
        Ok((e, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_touch_what_the_shader_lets_through() {
        assert_eq!(particles(0, 200, 64), Some(0..64));
        assert_eq!(particles(192, 200, 64), Some(192..200));
        assert_eq!(particles(300, 200, 64), Some(300..300));
        assert_eq!(particles(u32::MAX - 3, 200, 64), None);
        assert_eq!(particles(0, u32::MAX, 64), None);
    }

    #[test]
    fn neighbours_are_apart_and_a_shared_particle_is_not() {
        assert!(apart(&(0..64), &(64..128)) && apart(&(64..128), &(0..64)));
        assert!(!apart(&(0..64), &(63..64)) && !apart(&(10..20), &(0..64)));
        assert!(apart(&(5..5), &(0..64)));
    }
}
