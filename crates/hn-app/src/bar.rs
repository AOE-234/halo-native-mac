//! The lobby's menu bar, and what it asks for. The lobby's own loop does it, in order. A match hears "Quit" here too.
use hn_abi::{HostError, HostResult};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSEventModifierFlags,
    NSMenu, NSMenuItem,
};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSObject, NSObjectProtocol, ns_string,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Default)]
struct Asked {
    quit: Rc<Cell<bool>>,
    next_screen: Rc<Cell<bool>>,
}

define_class!(
    // SAFETY: NSObject has no conditions for subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = (Asked, Box<dyn Fn()>)]
    struct AppDelegate;
    unsafe impl NSObjectProtocol for AppDelegate {}
    unsafe impl NSApplicationDelegate for AppDelegate {
        // AppKit would end the program right here, and leave the helpers behind. The loop does it in order.
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            let (asked, at_once) = self.ivars();
            asked.quit.set(true);
            // To macOS "not now" means that nobody wants to restart. The loop does not get another turn then.
            if logs_out(quit_reason()) {
                at_once();
                return NSApplicationTerminateReply::TerminateNow;
            }
            NSApplicationTerminateReply::TerminateCancel
        }
    }
    impl AppDelegate {
        #[unsafe(method(nextScreen:))]
        fn next_screen(&self, _sender: Option<&AnyObject>) {
            self.ivars().0.next_screen.set(true);
        }
    }
);

const fn word(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}
/// Why macOS asks this app to quit, as `AERegistry.h` names it. `None`: it is only about this app.
fn quit_reason() -> Option<u32> {
    let event = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent()?;
    let why = word(b"why?");
    // SAFETY: both take a four-letter word and give a descriptor or nothing.
    let told: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&event, attributeDescriptorForKeyword: why] };
    // SAFETY: as above.
    let told = told.or_else(|| unsafe { msg_send![&event, paramDescriptorForKeyword: why] })?;
    Some(told.typeCodeValue())
}
/// The Mac is shut down or restarted, or somebody logs out.
fn logs_out(reason: Option<u32>) -> bool {
    [b"shut", b"rest", b"rlgo", b"quia"]
        .map(|w| Some(word(w)))
        .contains(&reason)
}

/// Hears "Quit", from the app's own menu, from the Dock and from macOS, and "Move to the Next Screen".
#[derive(Default)]
pub struct Quit {
    asked: Asked,
    /// The app does not hold it.
    _delegate: Option<Retained<AppDelegate>>,
}
impl Quit {
    /// `at_once` is all that is still done when the Mac is shut down. Everything else ends in order, by [`is_asked`].
    ///
    /// [`is_asked`]: Self::is_asked
    pub fn listen(at_once: impl Fn() + 'static) -> HostResult<Self> {
        let main =
            MainThreadMarker::new().ok_or_else(|| HostError("not the main thread".into()))?;
        let asked = Asked::default();
        let ivars: (_, Box<dyn Fn()>) = (asked.clone(), Box::new(at_once));
        let this = AppDelegate::alloc(main).set_ivars(ivars);
        // SAFETY: NSObject's initialiser.
        let delegate: Retained<AppDelegate> = unsafe { msg_send![super(this), init] };
        NSApplication::sharedApplication(main)
            .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Ok(Self {
            asked,
            _delegate: Some(delegate),
        })
    }
    /// As macOS asks it.
    #[cfg(test)]
    pub fn ask(&self) {
        self.asked.quit.set(true);
    }
    pub fn is_asked(&self) -> bool {
        self.asked.quit.get()
    }
    /// Somebody opened Halo again before it was gone.
    pub fn forget(&self) {
        self.asked.quit.set(false);
    }
    /// The player wants the lobby on the next screen. Said once.
    pub fn takes_next_screen(&self) -> bool {
        self.asked.next_screen.take()
    }
}

/// "Quit Halo", and the way to another screen. The keys for that are Magnet's and Hotbar's, so whichever of them is there
/// comes first. Everything else is in the window.
pub fn menu_bar(app: &NSApplication, main: MainThreadMarker) {
    let (bar, holder, menu) = (NSMenu::new(main), NSMenuItem::new(main), NSMenu::new(main));
    let command = NSEventModifierFlags::Command;
    let all = command | NSEventModifierFlags::Control | NSEventModifierFlags::Option;
    // `NSRightArrowFunctionKey`
    let right = ns_string!("\u{f703}");
    let items = [
        (
            ns_string!("Move to the Next Screen"),
            sel!(nextScreen:),
            right,
            all,
        ),
        (
            ns_string!("Quit Halo"),
            sel!(terminate:),
            ns_string!("q"),
            command,
        ),
    ];
    for (name, action, key, with) in items {
        // SAFETY: an action of `AppDelegate` and one of NSApplication, sent to whoever has it.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main),
                name,
                Some(action),
                key,
            )
        };
        item.setKeyEquivalentModifierMask(with);
        menu.addItem(&item);
    }
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    app.setMainMenu(Some(&bar));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_log_out_ends_the_app_at_once() {
        // `kAEShutDown`, `kAERestart`, `kAEReallyLogOut` and `kAEQuitAll` of AERegistry.h.
        for reason in [0x7368_7574, 0x7265_7374, 0x726c_676f, 0x7175_6961] {
            assert!(logs_out(Some(reason)), "{reason:x}");
        }
        assert!(!logs_out(None), "Command-Q, or Quit in the Dock");
    }
}
