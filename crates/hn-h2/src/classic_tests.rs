use crate as title;
const CAMPAIGN: i32 = 31; // Cairo Station
const SLAYER: i32 = 44; // Lockout
const SLOT: u32 = 10;
include!("../../hn-h1/tests/support/compare.rs");

#[test]
fn archived_particle_selection() {
    use crate::particles::{HULL, PROJECTED, WORLD, archived};
    use hn_abi::{ShaderArchive, pipeline::PipelineDesc, services::Pipeline};
    struct Archive(Option<Pipeline>);
    impl ShaderArchive for Archive {
        fn find(&self, key: &PipelineDesc) -> Option<Pipeline> {
            assert_eq!(key, &archived(HULL, WORLD).0);
            self.0
        }
        fn count(&self) -> usize {
            usize::from(self.0.is_some())
        }
    }
    let (o, t) = preset(1, 2);
    let spec = launch_spec(&o, &t, 1).unwrap();
    let token = Pipeline(NonNull::dangling());
    let archive = Archive(Some(token));
    for (domain, mode) in [(PROJECTED, 0), (WORLD, 1)] {
        assert_eq!(
            spec.lit_particle(&archive, HULL, domain).unwrap(),
            Some((token, mode))
        );
        assert!(spec.lit_particle(&Archive(None), HULL, domain).is_err());
    }
    assert!(spec.lit_particle(&archive, WORLD, HULL).unwrap().is_none());
    let (mp, t) = preset(3, 4);
    assert!(
        launch_spec(&mp, &t, 1)
            .unwrap()
            .lit_particle(&archive, HULL, WORLD)
            .unwrap()
            .is_none()
    );
}
