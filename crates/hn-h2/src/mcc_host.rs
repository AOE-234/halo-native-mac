//! Halo 2 additions to the common version-70 host. The campaign uses both
//! renderers and waits for an exit notification after the first worker.
use crate::{
    callbacks::{detach, install, roster_count},
    particles,
    start::launch,
};
use hn_abi::{HostError, HostResult, ShaderArchive, pipeline::ShaderId, services::Pipeline};

#[path = "../../hn-h1/src/classic.rs"]
mod classic;
pub use classic::*;

const CE_MESSAGE: bool = false;
const BASE: u64 = crate::FILES[0].base;
const SEPARATE_CAMPAIGN: bool = true;
const TICK: fn() = || {};

impl LaunchSpec<'_> {
    /// Return the prebuilt Metal 4 kernel and View.domain for this draw.
    /// A non-particle pair is not ours. Never compile a missing kernel at runtime.
    pub fn lit_particle(
        &self,
        archive: &dyn ShaderArchive,
        hull: ShaderId,
        domain: ShaderId,
    ) -> HostResult<Option<(Pipeline, u32)>> {
        if self.options.mode != 1 || particles::variant(hull, domain).is_none() {
            return Ok(None);
        }
        let (desc, mode) = particles::archived(hull, domain);
        let pipeline = archive
            .find(&desc)
            .ok_or_else(|| HostError("missing prebuilt Halo 2 h2_particles kernel".into()))?;
        Ok(Some((pipeline, mode)))
    }
}
