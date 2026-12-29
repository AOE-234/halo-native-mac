//! Halo 2's lit smoke: the first two of the three steps in `hn_shaders::lit_particles`. The third is an ordinary draw,
//! which `Core::draw` goes on with.
use super::*;
use hn_shaders::lit_particles::{self, AT_CAPTURED, CORNERS, POINTS, SHAPE, VERTEX};

/// Direct3D's list of patches with three corners.
const THREE_CORNERS: u32 = 35;
/// Where our own two shaders look.
const AT_ARGS: usize = 0;
const AT_CORNERS: usize = 1;
const AT_INDICES: usize = 2;
const AT_POINTS: usize = 3;
const AT_OUT: usize = 4;
const AT_PARTS: usize = 5;

/// The pipelines of the first two steps.
pub(super) struct Lit {
    /// With the vertex buffers it reads.
    capture: Ready,
    expand: Ready,
    projects: bool,
    indirect: bool,
}

/// The two look-up tables, made at the first lit draw.
pub(super) struct Cuts {
    points: MetalBuffer,
    corners: MetalBuffer,
}

fn size(width: usize, height: usize) -> MTLSize {
    MTLSize {
        width,
        height,
        depth: 1,
    }
}

fn words(gpu: &mut Gpu, words: &[u32]) -> Res<u64> {
    let s = gpu.slice(4 * words.len())?;
    // SAFETY: whole numbers may be read as bytes.
    s.fill(0, unsafe {
        std::slice::from_raw_parts(words.as_ptr().cast(), 4 * words.len())
    });
    Ok(s.gpu)
}

impl Core {
    /// The third step's description in place of a draw with a hull or domain shader, and the pipelines of the first two.
    /// Without the latter if one of them was not built ahead. Refuses all that are not lit smoke, by name.
    pub(super) fn lit(&self, desc: &PipelineDesc) -> Res<Option<(PipelineDesc, Option<Lit>)>> {
        let PipelineDesc::Render(r) = desc else {
            return Ok(None);
        };
        if r.hs.is_none() && r.ds.is_none() {
            return Ok(None);
        }
        let projects = lit_particles::projects(r)?;
        if r.topology != THREE_CORNERS {
            return Err(format!("lit smoke with topology {}", r.topology));
        }
        let layout = self
            .state
            .layout
            .as_ref()
            .ok_or("lit smoke without an input layout")?
            .what
            .input_layout()?;
        let step = |one| -> Res<Option<Ready>> {
            let Some((pipeline, binding)) = self.find(&one, desc)? else {
                return Ok(None);
            };
            let slots = (0..32)
                .filter(|n| binding.first.vertex_slots >> n & 1 == 1)
                .map(|n| (n as usize, layout.slot(n)))
                .collect();
            Ok(Some(Ready {
                pipeline,
                first: Arc::new(Layout::new(&binding.first)),
                pixel: None,
                binding,
                slots,
                lit: None,
            }))
        };
        let steps = (
            step(lit_particles::capture(r))?,
            step(lit_particles::expand())?,
        );
        let lit = match steps {
            (Some(capture), Some(expand)) => Some(Lit {
                capture,
                expand,
                projects,
                indirect: self.bindings.lit_indirect(),
            }),
            _ => None,
        };
        Ok(Some((lit_particles::draw(r), lit)))
    }

    fn cuts(&mut self) -> Res<[u64; 2]> {
        if self.cuts.is_none() {
            let made = lit_particles::cuts();
            let (points, corners) = (made.points.as_flattened(), &made.corners[..]);
            let buffers = Cuts {
                points: self.gpu.buffer(size_of_val(points))?,
                corners: self.gpu.buffer(size_of_val(corners))?,
            };
            // SAFETY: both are new and as long as what goes in.
            unsafe {
                let to = buffers.points.contents().cast::<f32>().as_ptr();
                to.copy_from_nonoverlapping(points.as_ptr(), points.len());
                let to = buffers.corners.contents().cast::<u16>().as_ptr();
                to.copy_from_nonoverlapping(corners.as_ptr(), corners.len());
            }
            self.cuts = Some(buffers);
        }
        let c = self.cuts.as_ref().ok_or("no cuts")?;
        Ok([c.points.gpuAddress(), c.corners.gpuAddress()])
    }

    fn set_addresses(&self, table: usize, all: &[(usize, u64)]) {
        for &(at, address) in all {
            // SAFETY: all places are below 31, and the memory is in the residency set.
            unsafe { self.gpu.tables[table].setAddress_atIndex(address, at) };
        }
    }

    /// An encoder that is ready for one of the kernels, with what the game bound for `stage` and with `ours`. `None` if
    /// something else is bound there and the smoke is left out.
    fn kernel(
        &mut self,
        stage: usize,
        step: &Ready,
        ours: &[(usize, u64)],
    ) -> Res<Option<ComputeEncoder>> {
        let e = self.gpu.compute()?;
        self.use_views(stage, &step.first, MTLStages::Dispatch, false)?;
        if stage == VS {
            self.use_vertices(step, MTLStages::Dispatch)?;
        } else if let Some((o, ..)) = &self.state.indices {
            self.gpu
                .access(&o.what.buffer()?.hazard, MTLStages::Dispatch, false);
        }
        let Some(tables) = self.stage_tables(stage, &step.first)? else {
            return Ok(None);
        };
        // SAFETY: the archive keeps it alive, and this is a compute pipeline: it was asked for with a `ComputeDesc`.
        e.setComputePipelineState(unsafe {
            step.pipeline
                .0
                .cast::<Obj<dyn MTLComputePipelineState>>()
                .as_ref()
        });
        self.set_table(CS, tables);
        self.set_addresses(CS, ours);
        e.setArgumentTable(Some(&self.gpu.tables[CS]));
        Ok(Some(e))
    }

    /// Steps 1 and 2 of `call`. Gives step 3's numbers: one copy for each of the game's triangles, or none if the smoke is
    /// left out.
    pub(super) fn expand(&mut self, call: Call) -> Res<Call> {
        let ready = self.ready.clone().ok_or("patches without a pipeline")?;
        let lit = ready.lit.as_ref().ok_or("patches that are no lit smoke")?;
        if !call.indexed || call.indirect.is_some() {
            return Err("lit smoke without an index buffer".into());
        }
        let per_copy = call.count as usize / 3;
        let patches = per_copy
            .checked_mul(call.instances as usize)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("too much lit smoke")?;
        let mut next = Call {
            count: CORNERS as u32,
            instances: patches,
            start: 0,
            base: 0,
            first_instance: 0,
            indexed: false,
            indirect: None,
        };
        let nothing = Call {
            instances: 0,
            ..next
        };
        if patches == 0 {
            return Ok(nothing);
        }
        // The numbers may be known to the GPU alone, so the kernel reads them.
        let (indices, wide) = {
            let Some((o, format, offset)) = &self.state.indices else {
                self.not_drawn("an indexed draw without an index buffer".into())?;
                return Ok(nothing);
            };
            let b = o.what.buffer()?;
            let (_, each) = index_kind(*format)?;
            let from = *offset as usize + call.start as usize * each;
            let to = from + 3 * per_copy * each;
            if to > b.desc.bytes as usize {
                return Err(format!("indices to {to} of {} bytes", b.desc.bytes));
            }
            let base = b.address(&mut self.gpu, from, to)?;
            (base.wrapping_add(from as u64), u32::from(each == 4))
        };
        // Its shaders may read what a clear still has to reach.
        self.flush_clears()?;

        let copies = call.instances as usize;
        let captured = self.gpu.slice(copies * SHAPE * VERTEX)?;
        self.dirty = dirty::ALL;
        self.vertex_table(&lit.capture, &call, false)?;
        let vertices = put(&mut self.gpu, &self.listed)?;
        let args = words(&mut self.gpu, &[call.first_instance])?;
        let capture = self.kernel(
            VS,
            &lit.capture,
            &[
                (AT_ARGS, args),
                (AT_VERTICES, vertices),
                (AT_CAPTURED, captured.gpu),
            ],
        )?;
        let Some(capture) = capture else {
            return Ok(nothing);
        };
        let input = Hazard::default();
        self.gpu.access(&input, MTLStages::Dispatch, true);
        capture.dispatchThreads_threadsPerThreadgroup(size(SHAPE, copies), size(SHAPE, 4));

        let [points, table] = self.cuts()?;
        let out = self.gpu.slice(patches as usize * POINTS * VERTEX)?;
        let parts = self.gpu.slice(16 + 4 * patches as usize)?;
        let address = parts.gpu + 16;
        if lit.indirect {
            parts.fill(0, &[0; 16]);
            parts.fill(4, &patches.to_le_bytes());
            next.indirect = Some(parts.gpu);
        }
        let args = [
            per_copy as u32,
            lit.projects.into(),
            if lit.indirect { wide | 2 } else { wide },
        ];
        let args = words(&mut self.gpu, &args)?;
        let expand = self.kernel(
            DS,
            &lit.expand,
            &[
                (AT_ARGS, args),
                (AT_CORNERS, captured.gpu),
                (AT_INDICES, indices),
                (AT_POINTS, points),
                (AT_OUT, out.gpu),
                (AT_PARTS, address),
            ],
        )?;
        // Step 1 wrote into fresh memory that nobody reads then.
        let Some(expand) = expand else {
            return Ok(nothing);
        };
        self.gpu.access(&input, MTLStages::Dispatch, false);
        self.smoke = Hazard::default();
        self.gpu.access(&self.smoke, MTLStages::Dispatch, true);
        if lit.indirect {
            expand.dispatchThreads_threadsPerThreadgroup(
                size(patches as usize * POINTS, 1),
                size(64, 1),
            );
        } else {
            expand.dispatchThreadgroups_threadsPerThreadgroup(
                size(patches as usize, 1),
                size(POINTS, 1),
            );
        }

        // `h2_lit_draw`'s three.
        self.set_addresses(VS, &[(0, out.gpu), (1, address), (2, table)]);
        self.dirty = dirty::ALL;
        Ok(next)
    }
}
