//! The third-generation engines start every view with four to six draws over the whole screen that change no colour. Each
//! writes one bit into the stencil plane, in a checkerboard its pixel shader cuts out; later draws fade in and out with
//! them. On this GPU that is a pass over all pixels which loads and stores a colour picture for nothing. They always
//! follow a clear of the same plane, so what they leave behind is known beforehand: they become part of that clear, and
//! one draw of our own writes all bits at once.
use super::*;
use crate::say;
use objc2::rc::Retained;
use quads::{SPARED, Screen};

/// The vertex shader gives x, y, 1/2, 1/2, so this is how far a quad over the whole screen has to reach.
const REACH: f32 = 0.5;
const MOST: usize = 8;

/// One of the draws. Laid out as in `stamps.metal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    shift: u32,
    checkers: u32,
    bits: u32,
    value: u32,
}

/// Made with the device; the warm-up before the menu has done it once ([`own_pipelines`]).
pub(super) struct Press {
    pipeline: Retained<Obj<dyn MTLRenderPipelineState>>,
    depth: Retained<Obj<dyn MTLDepthStencilState>>,
}

const FORMAT: MTLPixelFormat = MTLPixelFormat::Depth32Float_Stencil8;

impl Press {
    pub fn new(gpu: &Gpu) -> Res<Self> {
        let code = include_bytes!(concat!(env!("OUT_DIR"), "/stamps.metallib"));
        let library = gpu
            .device
            .newLibraryWithData_error(&dispatch2::DispatchData::from_static_bytes(code))
            .map_err(|e| say(&e))?;
        let function = |name: &str| {
            library
                .newFunctionWithName(&objc2_foundation::NSString::from_str(name))
                .ok_or_else(|| format!("no {name} in stamps.metallib"))
        };
        let d = MTLRenderPipelineDescriptor::new();
        d.setVertexFunction(Some(&*function("stamps_vertex")?));
        d.setFragmentFunction(Some(&*function("stamps_pixel")?));
        d.setDepthAttachmentPixelFormat(FORMAT);
        d.setStencilAttachmentPixelFormat(FORMAT);
        let pipeline = gpu.device.newRenderPipelineStateWithDescriptor_error(&d);
        let s = MTLStencilDescriptor::new();
        s.setDepthStencilPassOperation(MTLStencilOperation::Replace);
        let d = MTLDepthStencilDescriptor::new();
        d.setFrontFaceStencil(Some(&s));
        d.setBackFaceStencil(Some(&s));
        let depth = gpu.device.newDepthStencilStateWithDescriptor(&d);
        Ok(Self {
            pipeline: pipeline.map_err(|e| say(&e))?,
            depth: depth.ok_or("no depth state for stamps")?,
        })
    }
}

/// What the pixel shader's two numbers say, if they are of the kind it is always given. It takes half the pixel's place
/// over the first number, twice the fraction of that rounded down, and compares x with y or looks at y alone.
fn pattern(size: f32, checkers: u32) -> Option<(u32, u32)> {
    let whole = size as u32;
    (size == whole as f32 && whole.is_power_of_two() && whole <= 1 << 12)
        .then(|| (whole.trailing_zeros(), u32::from(checkers != 0)))
}

/// Whether these blend values leave a colour as it is if the shader's is 0 0 0 0, which it is here.
fn keeps_color(b: &TargetBlendDesc) -> bool {
    const ONE: u32 = 2;
    const ADD: u32 = 1;
    let adds =
        [b.src, b.dst, b.src_alpha, b.dst_alpha] == [ONE; 4] && [b.op, b.op_alpha] == [ADD; 2];
    b.write_mask == 0 || b.enable != 0 && adds
}

impl Core {
    /// Whether the draw is such a stamp. It is then part of the clear that waits, and nothing is left to do.
    pub(super) fn stamp(&mut self, call: &Call, screen: &Screen) -> Res<bool> {
        if !call.is_quad() {
            return Ok(false);
        }
        let s = &self.state;
        if self.shortcuts.stamps.is_empty() || !s.draws_with(self.shortcuts.stamps) {
            return Ok(false);
        }
        if !self.counting.is_empty() {
            SPARED.stamp_query_active.fetch_add(1, Relaxed);
            return Ok(false);
        }
        if self.clears.is_empty() {
            SPARED.stamp_no_clear_waiting.fetch_add(1, Relaxed);
            return Ok(false);
        }
        if !screen.is_whole() {
            SPARED.stamp_partial_screen.fetch_add(1, Relaxed);
            return Ok(false);
        }
        let (Some(depth), Some(state)) = (&s.depth, &s.depth_state) else {
            SPARED.stamp_state_mismatch.fetch_add(1, Relaxed);
            return Ok(false);
        };
        let state = state.what.depth_stencil()?.desc;
        const ALWAYS: u32 = 8;
        const REPLACE: u32 = 3;
        let one_color = s.colors[1..].iter().all(Option::is_none);
        let writes = |f: &FaceDesc| f.func == ALWAYS && f.pass == REPLACE;
        // Eight bits without a sign: adding nothing to those changes nothing.
        let plain = match &s.colors[0] {
            Some(c) => matches!(c.what.view()?.format, 28 | 29),
            None => true,
        };
        let color = match &s.blend {
            Some(b) => b.what.blend()?.desc,
            None => BlendDesc::default(),
        };
        if depth.what.view()?.flags != 0
            || state.depth_enable != 0
            || state.stencil_enable == 0
            || !(writes(&state.front) && writes(&state.back))
            || !(one_color && plain && keeps_color(&color.targets[0]))
            || color.alpha_to_coverage != 0
            || s.sample_mask & 1 == 0
            || formats::view_format(depth.what.view()?.format)?.metal != FORMAT
            || !s.covers(call, REACH)?
        {
            SPARED.stamp_state_mismatch.fetch_add(1, Relaxed);
            return Ok(false);
        }
        let Some(numbers) = s.numbers_in::<8>(PS, 0)? else {
            SPARED.stamp_const_mismatch.fetch_add(1, Relaxed);
            return Ok(false);
        };
        let Some((shift, checkers)) = pattern(f32::from_bits(numbers[0]), numbers[4]) else {
            SPARED.stamp_const_mismatch.fetch_add(1, Relaxed);
            return Ok(false);
        };
        let stamp = Stamp {
            shift,
            checkers,
            bits: state.write_mask.into(),
            value: s.stencil_ref & 0xff,
        };
        let key = target_key(depth)?;
        let mut waiting = self.clears.iter_mut();
        let clear = waiting.find(|c| c.key == key && c.stencil.is_some() && c.stamps.len() < MOST);
        let Some(clear) = clear else {
            SPARED.stamp_no_matching_clear.fetch_add(1, Relaxed);
            return Ok(false);
        };
        clear.stamps.push(stamp);
        SPARED.stamps.fetch_add(1, Relaxed);
        Ok(true)
    }

    /// Draws them, at the start of the pass that clears.
    pub(super) fn press(&mut self, c: &Clear) -> Res<()> {
        let mut words = vec![c.stencil.unwrap_or(0).into(), c.stamps.len() as u32];
        words.extend(
            c.stamps
                .iter()
                .flat_map(|s| [s.shift, s.checkers, s.bits, s.value]),
        );
        words.resize(2 + 4 * MOST, 0);
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let s = self.gpu.slice(bytes.len())?;
        s.fill(0, &bytes);
        let e = self.gpu.render();
        e.setRenderPipelineState(&self.press.pipeline);
        e.setDepthStencilState(Some(&self.press.depth));
        // No table of the game's starts at place 0 (`AT_CONSTANTS`, `AT_RESOURCES`), so none has to be set again.
        // SAFETY: the place is below 31, the memory is in the residency set, and three corners need no buffer.
        unsafe {
            self.gpu.tables[PS].setAddress_atIndex(s.gpu, 0);
            e.setArgumentTable_atStages(&self.gpu.tables[PS], MTLRenderStages::Fragment);
            e.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 3);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pixel shader's own arithmetic, `ps_8787cd96…` line by line.
    fn game(size: f32, checkers: u32, x: u32, y: u32) -> bool {
        let q = [x, y].map(|v| {
            let part = ((v as f32 + 0.5) * 0.5 / size).fract();
            (part + part).floor()
        });
        let r = if checkers == 0 {
            q[1]
        } else {
            (q[0] - q[1]).abs()
        };
        r - 0.5 >= 0.0
    }

    #[test]
    fn whole_numbers_say_the_same_as_the_shader() {
        for size in [1.0f32, 2.0, 4.0, 8.0, 64.0] {
            for checkers in [0, 1, 0x3f80_0000] {
                let (shift, ours) = pattern(size, checkers).expect("a size it takes");
                for (x, y) in (0..300).flat_map(|x| (0..300).map(move |y| (x, y))) {
                    let odd = [x, y].map(|v| v >> shift & 1);
                    let hit = if ours != 0 {
                        odd[0] != odd[1]
                    } else {
                        odd[1] != 0
                    };
                    assert_eq!(hit, game(size, checkers, x, y), "{size} {checkers} {x} {y}");
                }
            }
        }
        for bad in [0.0, -1.0, 0.5, 3.0, 1e9, f32::NAN, f32::INFINITY] {
            assert_eq!(pattern(bad, 0), None);
        }
    }

    #[test]
    fn only_colors_that_stay_are_left_out() {
        let default = BlendDesc::default().targets[0];
        assert!(!keeps_color(&default));
        assert!(keeps_color(&TargetBlendDesc {
            write_mask: 0,
            ..default
        }));
        let adds = TargetBlendDesc {
            enable: 1,
            dst: 2,
            dst_alpha: 2,
            ..default
        };
        assert!(keeps_color(&adds));
        assert!(!keeps_color(&TargetBlendDesc {
            dst_alpha: 1,
            ..adds
        }));
        assert!(!keeps_color(&TargetBlendDesc { op: 2, ..adds }));
    }
}
