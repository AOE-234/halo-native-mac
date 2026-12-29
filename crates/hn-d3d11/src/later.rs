//! Halo 4 and Groundhog blur the picture for see-through parts of the HUD: from a quarter of the view to 120 x 67 pixels,
//! once across and once down, the same again at 32 x 32. They do so anew before every part that might want it, up to
//! five times for each view, and mostly no part does: about a hundred passes of a four-player picture that nobody looks at.
//!
//! Such a draw waits here instead. If later ones cover the same pixels before anything has read them, it was for nothing
//! and is never done. All others are done, in order, before anything that reads them, writes what they read, or copies,
//! computes or hands over.
//!
//! Most of these draws replace the colour but multiply the alpha that is there. So colour and alpha are followed one by
//! one: such a draw ends the life of an older colour, not of an older alpha. In Halo 4 a draw that replaces both follows
//! in the same view, and three of five blurs go. In Groundhog it comes before the others, and nothing goes: whether
//! anybody uses that alpha cannot be told from here.
use super::*;
use quads::{SPARED, Screen};

const REACH: f32 = 1.0;
/// Larger ones are for the whole picture and always looked at. This also bounds what a drain costs at once.
const WIDEST: usize = 128;

pub(super) struct Later {
    serial: u64,
    ready: Arc<Ready>,
    target: Arc<Object>,
    reads: Arc<Object>,
    port: Viewport,
    /// The alpha it leaves depends on the alpha that was there.
    multiplies: bool,
    start: u32,
    vertices: u64,
    first: [u64; 2],
    pixel: [u64; 2],
    /// All that the two shaders read, for the histories in `gpu.rs`.
    uses: Vec<(Arc<Object>, MTLStages)>,
}
impl Later {
    fn step(&self) -> Res<Step> {
        Ok(Step {
            target: self.target.what.view()?.of.id,
            reads: self.reads.what.view()?.of.id,
            multiplies: self.multiplies,
        })
    }
}

/// One of these passes, for the question whether it is needed. The textures are given by number.
#[derive(Clone, Copy, Debug)]
struct Step {
    target: u32,
    reads: u32,
    multiplies: bool,
}

/// Which of these passes anybody will ever see. After the last one, all textures may be looked at.
fn seen(steps: &[Step]) -> Vec<bool> {
    // The textures whose colour or alpha is replaced before anything looks at it.
    let (mut color, mut alpha): (Vec<u32>, Vec<u32>) = (vec![], vec![]);
    let mut seen = vec![false; steps.len()];
    for (seen, s) in seen.iter_mut().zip(steps).rev() {
        *seen = !(color.contains(&s.target) && alpha.contains(&s.target));
        if *seen {
            color.push(s.target);
            if !s.multiplies {
                alpha.push(s.target);
            }
            color.retain(|t| *t != s.reads);
            alpha.retain(|t| *t != s.reads);
        }
    }
    seen
}

/// Whether these blend values put the shader's colour there and nothing else, and its alpha either likewise or times
/// the alpha that was there. `Some(true)` for the latter. Only true of formats that hold 0 to 1.
fn multiplies(b: &TargetBlendDesc) -> Option<bool> {
    const ZERO: u32 = 1;
    const ONE: u32 = 2;
    const OLD_ALPHA: u32 = 7;
    const ADD: u32 = 1;
    if b.write_mask & 15 != 15 {
        return None;
    }
    if b.enable == 0 {
        return Some(false);
    }
    if [b.src, b.dst, b.op, b.dst_alpha, b.op_alpha] != [ONE, ZERO, ADD, ZERO, ADD] {
        return None;
    }
    match b.src_alpha {
        ONE => Some(false),
        OLD_ALPHA => Some(true),
        _ => None,
    }
}

impl Core {
    /// Whether the draw can wait. It then does, and nothing is left to do now.
    pub(super) fn postpone(&mut self, call: &Call, class: u32, screen: &Screen) -> Res<bool> {
        let s = &self.state;
        if !call.is_quad()
            || screen.size.0.max(screen.size.1) > WIDEST
            || !self.clears.is_empty()
            || !self.counting.is_empty()
            || !s.draws_with(self.shortcuts.blurs)
        {
            return Ok(false);
        }
        let (Some(target), Some(Some(reads))) = (&s.colors[0], s.stages[PS].views.first()) else {
            return Ok(false);
        };
        let none = |all: &[Slotted]| all.iter().all(Option::is_none);
        let alone = none(&s.colors[1..]) && s.depth.is_none() && none(&s.pixel_writable);
        let blend = match &s.blend {
            Some(b) => b.what.blend()?.desc,
            None => BlendDesc::default(),
        };
        let one_part = target.what.view()?.of.what.texture()?.shape.parts() == 1;
        let Some(multiplies) = multiplies(&blend.targets[0]) else {
            return Ok(false);
        };
        if !alone
            || !one_part
            || !matches!(target.what.view()?.format, 28 | 29)
            || !screen.is_whole()
            || blend.alpha_to_coverage != 0
            || s.sample_mask & 1 == 0
            || !matches!(reads.what.view()?.seen, Seen::Texture { .. })
            || !s.covers(call, REACH)?
        {
            return Ok(false);
        }
        let (target, reads) = (target.clone(), reads.clone());
        // One that was not built ahead does not wait: `draw_from` leaves it out.
        let Some(ready) = self.pipeline(class)? else {
            return Ok(false);
        };
        let (Some(pixel), [(slot, _)]) = (&ready.pixel, &ready.slots[..]) else {
            return Ok(false);
        };
        let v = &self.state.vertices[*slot];
        let corners = v.buffer.clone().ok_or("a quad without corners")?;
        let b = corners.what.buffer()?;
        let (offset, len) = (v.offset as usize, b.desc.bytes as usize);
        let from = offset + call.start as usize * v.stride as usize;
        let base = b.address(&mut self.gpu, from, from + 4 * v.stride as usize)?;
        let table = [
            base.wrapping_add(offset as u64),
            (len.saturating_sub(offset) as u64) << 32 | u64::from(v.stride),
        ];
        let vertices = put(&mut self.gpu, &table)?;
        let mut uses = vec![];
        self.read_by(VS, &ready.first, MTLStages::Vertex, &mut uses);
        self.read_by(PS, pixel, MTLStages::Fragment, &mut uses);
        let first = self.stage_tables(VS, &ready.first)?;
        let (Some(first), Some(pixel)) = (first, self.stage_tables(PS, pixel)?) else {
            return Ok(false);
        };
        uses.push((corners, MTLStages::Vertex));
        self.later.push(Later {
            serial: self.gpu.serial,
            ready,
            target,
            reads,
            port: screen.port,
            multiplies,
            start: call.start,
            vertices,
            first,
            pixel,
            uses,
        });
        Ok(true)
    }

    /// The buffers and textures that a stage reads now.
    fn read_by(
        &self,
        stage: usize,
        layout: &Layout,
        at: MTLStages,
        uses: &mut Vec<(Arc<Object>, MTLStages)>,
    ) {
        let s = &self.state.stages[stage];
        let constants = layout
            .constants
            .iter()
            .map(|a| s.constants.get(a.slot as usize));
        let others = layout.others.iter().filter(|a| a.kind == 2);
        let views = others.map(|a| s.views.get(a.slot as usize));
        let all = constants.chain(views).flatten().flatten();
        uses.extend(all.map(|o| (o.clone(), at)));
    }

    /// Whether what waits has to be done before a draw with what is bound now.
    fn is_awaited(&self) -> Res<bool> {
        let s = &self.state;
        // A pass over the geometry begins: thousands of draws that need not be asked one by one.
        if !self.clears.is_empty()
            || s.depth.is_some()
            || s.pixel_writable.iter().any(Option::is_some)
        {
            return Ok(true);
        }
        let mut waiting = vec![];
        for l in &self.later {
            waiting.push(l.step()?);
        }
        let meets = |o: &Arc<Object>, reads: bool| -> Res<bool> {
            let id = o.what.view()?.of.id;
            Ok(waiting
                .iter()
                .any(|w| w.target == id || reads && w.reads == id))
        };
        for o in s.colors.iter().flatten() {
            if meets(o, true)? {
                return Ok(true);
            }
        }
        for o in s.stages.iter().flat_map(|s| &s.views).flatten() {
            if meets(o, false)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// To be called before each draw that does not wait itself.
    pub(super) fn before_draw(&mut self) -> Res<()> {
        if !self.later.is_empty() && self.is_awaited()? {
            self.do_later()?;
        }
        Ok(())
    }

    /// To be called before a view is made: the first one in another format moves the texture (`Texture::allow_format`), and
    /// a draw that waits has to come before that.
    pub fn before_view(&mut self) -> Res<()> {
        self.do_later()
    }

    /// Does what waits, without what nobody will see.
    pub(super) fn do_later(&mut self) -> Res<()> {
        if self.later.is_empty() {
            return Ok(());
        }
        objc2::rc::autoreleasepool(|_| self.do_all())
    }
    fn do_all(&mut self) -> Res<()> {
        let all = std::mem::take(&mut self.later);
        let steps = all.iter().map(Later::step).collect::<Res<Vec<_>>>()?;
        for (l, seen) in all.iter().zip(seen(&steps)) {
            if !seen {
                SPARED.blurs.fetch_add(1, Relaxed);
                continue;
            }
            if l.serial != self.gpu.serial {
                return Err("a draw that waited longer than its memory".into());
            }
            let d = MTL4RenderPassDescriptor::new();
            let target = l.target.what.view()?;
            Self::attach(&mut self.gpu, &d, 0, target, None)?;
            self.gpu.begin_render(&d)?;
            // The same histories as for every other draw, so what comes before and after waits for it, and only for it.
            for (o, stage) in &l.uses {
                let hazard = match &o.what {
                    crate::com::What::Buffer(b) => &b.hazard,
                    what => what.view()?.hazard()?,
                };
                self.gpu.access(hazard, *stage, false);
            }
            self.gpu.access(target.hazard()?, MTLStages::Fragment, true);
            let e = self.gpu.render();
            // SAFETY: the archive keeps it alive, and this is a render pipeline: it was asked for with a `RenderDesc`.
            e.setRenderPipelineState(unsafe {
                l.ready
                    .pipeline
                    .0
                    .cast::<Obj<dyn MTLRenderPipelineState>>()
                    .as_ref()
            });
            e.setViewport(MTLViewport {
                originX: l.port.x.into(),
                originY: l.port.y.into(),
                width: l.port.width.into(),
                height: l.port.height.into(),
                znear: l.port.min_depth.into(),
                zfar: l.port.max_depth.into(),
            });
            self.set_table(VS, l.first);
            self.set_table(PS, l.pixel);
            let tables = &self.gpu.tables;
            // SAFETY: the place is below 31, all memory is this submission's, and the four corners were looked at.
            unsafe {
                tables[VS].setAddress_atIndex(l.vertices, AT_VERTICES);
                e.setArgumentTable_atStages(&tables[VS], MTLRenderStages::Vertex);
                e.setArgumentTable_atStages(&tables[PS], MTLRenderStages::Fragment);
                e.drawPrimitives_vertexStart_vertexCount(
                    MTLPrimitiveType::TriangleStrip,
                    l.start as usize,
                    4,
                );
            }
        }
        self.gpu.end_pass();
        // The tables now say what was drawn here.
        self.listed.clear();
        self.dirty |= dirty::ALL;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Textures: 1 is the picture, 2 and 3 are the first blur, 4 and 5 the second.
    fn blur(multiplies: bool) -> Vec<Step> {
        [(2, 1), (3, 2), (2, 3), (4, 2), (5, 4), (4, 5)]
            .map(|(target, reads)| Step {
                target,
                reads,
                multiplies,
            })
            .to_vec()
    }

    #[test]
    fn blurs_before_one_that_replaces_all_are_not_seen() {
        let halo4 = [false, true, true, false, true].map(blur).concat();
        assert_eq!(seen(&halo4), [[false; 18].as_slice(), &[true; 12]].concat());
        let groundhog = [false, true, true, true].map(blur).concat();
        assert_eq!(seen(&groundhog), [true; 24]);
        assert!(seen(&[]).is_empty());
    }

    /// Runs passes that leave numbers made of their own and of what they read, with and without the unseen ones.
    #[test]
    fn what_is_left_out_changes_no_texture() {
        let mut dice = 1u64;
        let mut roll = |n: u64| {
            dice = dice
                .wrapping_mul(0x5851_f42d_4c95_7f2d)
                .wrapping_add(0x1405_7b7e_f767_814f);
            (dice >> 33) % n
        };
        let mut left_out = 0;
        for _ in 0..50_000 {
            let steps: Vec<Step> = (0..roll(12))
                .map(|_| Step {
                    target: roll(4) as u32,
                    reads: roll(4) as u32,
                    multiplies: roll(2) == 1,
                })
                .filter(|s| s.target != s.reads)
                .collect();
            let run = |keep: &[bool]| {
                let mut textures = [[1u64, 2], [3, 4], [5, 6], [7, 8]];
                for (i, s) in steps.iter().enumerate().filter(|(i, _)| keep[*i]) {
                    let [color, alpha] = textures[s.reads as usize];
                    let mix = |v: u64| v.wrapping_mul(31).wrapping_add(i as u64 + 100);
                    let old = match s.multiplies {
                        true => textures[s.target as usize][1],
                        false => 0,
                    };
                    // More than the shaders do: here the colour depends on the alpha they read as well.
                    let made = mix(alpha).wrapping_add(mix(old).wrapping_mul(977));
                    textures[s.target as usize] = [mix(color ^ alpha.rotate_left(7)), made];
                }
                textures
            };
            let seen = seen(&steps);
            left_out += seen.iter().filter(|s| !**s).count();
            assert_eq!(run(&seen), run(&vec![true; steps.len()]), "{steps:?}");
        }
        assert!(left_out > 10_000, "{left_out}");
    }

    #[test]
    fn blending_is_told_apart() {
        let off = BlendDesc::default().targets[0];
        let on = TargetBlendDesc { enable: 1, ..off };
        let times = TargetBlendDesc { src_alpha: 7, ..on };
        assert_eq!(multiplies(&off), Some(false));
        assert_eq!(multiplies(&on), Some(false));
        assert_eq!(multiplies(&times), Some(true));
        let off = TargetBlendDesc { dst: 5, ..off };
        assert_eq!(multiplies(&off), Some(false), "switched off");
        for bad in [
            TargetBlendDesc { dst: 6, ..on },
            TargetBlendDesc { src: 5, ..on },
            TargetBlendDesc { dst_alpha: 2, ..on },
            TargetBlendDesc {
                op_alpha: 5,
                ..times
            },
            TargetBlendDesc { src_alpha: 5, ..on },
            TargetBlendDesc {
                write_mask: 7,
                ..on
            },
        ] {
            assert_eq!(multiplies(&bad), None, "{bad:?}");
        }
    }
}
