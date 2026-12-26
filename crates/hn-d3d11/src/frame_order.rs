//! Per-texture Metal events, shared by the producer and the screen presenter.
//! Frame's public contract is unchanged. The first delivery is synchronous.
//! Only a presenter that signals Copied opts into GPU ordering on subsequent uses.
//! The association retains each event for the texture's lifetime, including resize.
//! No process-wide table of raw texture pointers or lifetime-sensitive callbacks.
use objc2::{
    ffi,
    rc::Retained,
    runtime::{ProtocolObject, Sel},
};
use objc2_metal::{MTLSharedEvent, MTLTexture};
type Texture = ProtocolObject<dyn MTLTexture>;
type Event = ProtocolObject<dyn MTLSharedEvent>;

#[derive(Clone, Copy)]
pub enum Signal {
    Ready,
    Copied,
}

impl Signal {
    fn key(self) -> *const std::ffi::c_void {
        // Selector names have process lifetime and are interned across crate boundaries.
        let name = match self {
            Self::Ready => c"hnNativeFrameReadyV1",
            Self::Copied => c"hnNativeFrameCopiedV1",
        };
        Sel::register(name).name().as_ptr().cast()
    }

    pub fn get(self, texture: &Texture) -> Option<Retained<Event>> {
        // SAFETY: only attach() writes these private keys. The slot has one
        // CPU owner at a time and the association is never removed or replaced.
        unsafe {
            let value =
                ffi::objc_getAssociatedObject(std::ptr::from_ref(texture).cast(), self.key());
            Retained::retain(value.cast_mut().cast::<Event>())
        }
    }
    pub fn attach(self, texture: &Texture, event: &Event) {
        // SAFETY: both are live Objective-C objects. The association keeps a
        // strong reference. Neither event holds a reference back to the texture.
        unsafe {
            ffi::objc_setAssociatedObject(
                std::ptr::from_ref(texture).cast_mut().cast(),
                self.key(),
                std::ptr::from_ref(event).cast_mut().cast(),
                ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
    }
}
