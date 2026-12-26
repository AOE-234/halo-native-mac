//! The traits as the app holds them: through `dyn`, with the parts written outside this crate.
use hn_abi::{
    pipeline::{ComputeDesc, PipelineDesc, ShaderId},
    services::*,
};
use std::{
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Duration,
};

/// Every trait as an object. Does not compile if one of them cannot be.
#[allow(dead_code)]
struct App {
    turns: Box<dyn TurnScheduler>,
    images: Box<dyn ImageLoader>,
    windows: Box<dyn Win32Host>,
    archive: Box<dyn ShaderArchive>,
    graphics: Box<dyn D3D11Backend>,
    screen: Box<dyn Presenter>,
    sound: Box<dyn AudioHost>,
    controllers: Box<dyn InputHost>,
    game: Box<dyn MccHost>,
}

#[derive(Default)]
struct OneTurn(AtomicBool);
impl TurnScheduler for OneTurn {
    fn enter(&self) {
        assert!(!self.0.swap(true, Relaxed));
    }
    fn leave(&self) {
        assert!(self.0.swap(false, Relaxed));
    }
    fn holds_turn(&self) -> bool {
        self.0.load(Relaxed)
    }
    fn give_way(&self) {}
    fn spawn(&self, _: ThreadStart) -> HostResult<ThreadId> {
        Err("no threads here".to_string().into())
    }
    fn resume(&self, _: ThreadId) -> HostResult<()> {
        Ok(())
    }
    fn join(&self, _: ThreadId, _: Option<Duration>) -> Option<u32> {
        None
    }
    fn current_thread(&self) -> ThreadId {
        ThreadId(1)
    }
    fn set_priority(&self, _: ThreadId, _: i32) {}
    fn priority(&self, _: ThreadId) -> i32 {
        0
    }
    fn convert_thread_to_fiber(&self, _: u64) -> HostResult<FiberId> {
        Ok(FiberId(1))
    }
    fn convert_fiber_to_thread(&self) -> HostResult<()> {
        Ok(())
    }
    fn create_fiber(&self, _: ThreadStart) -> HostResult<FiberId> {
        Ok(FiberId(2))
    }
    fn switch_to_fiber(&self, _: FiberId) {}
    fn delete_fiber(&self, _: FiberId) {}
}

#[test]
fn blocking_work_runs_without_the_turn() {
    let turns = OneTurn::default();
    turns.enter();
    assert!(!blocking(&turns, || turns.holds_turn()));
    assert!(turns.holds_turn());
}

struct OnePipeline(PipelineDesc);
impl ShaderArchive for OnePipeline {
    fn find(&self, desc: &PipelineDesc) -> Option<Pipeline> {
        (*desc == self.0).then_some(Pipeline(NonNull::dangling()))
    }
    fn count(&self) -> usize {
        1
    }
}

#[test]
fn a_pipeline_is_found_by_its_whole_description() {
    let desc = |n| {
        PipelineDesc::Compute(ComputeDesc {
            cs: ShaderId([n; 16]),
        })
    };
    let archive: &dyn ShaderArchive = &OnePipeline(desc(1));
    assert_eq!(archive.require(&desc(1)), Pipeline(NonNull::dangling()));
    assert_eq!(archive.find(&desc(2)), None);
}
