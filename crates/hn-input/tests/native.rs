//! Apple's own controller objects, made without hardware, sent through the real announcements. What this cannot show
//! is a physical controller's reports and motors.
use hn_abi::InputHost;
use hn_input::{Input, Kind, Native, Options, RawPad, Readers, button, read_gamepad};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSNotificationCenter, NSString, ns_string};
use objc2_game_controller::*;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Announcements and controllers belong to the whole process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
const OPTIONS: Options = Options {
    keyboard_player: None,
    background: false,
};

fn controller() -> (Retained<GCController>, Retained<GCExtendedGamepad>) {
    // SAFETY: Apple's way to make a controller whose values the app sets.
    unsafe {
        let controller = GCController::controllerWithExtendedGamepad();
        let gamepad = controller.extendedGamepad().unwrap();
        (controller, gamepad)
    }
}
fn announce(name: &NSString, object: &AnyObject) {
    // SAFETY: the object has the class this announcement promises.
    unsafe { NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(object)) }
}
/// Reports are read on a queue of their own.
fn soon(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "never happened: {what}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn every_control_of_apples_gamepad_has_its_place() {
    let (_controller, pad) = controller();
    assert_eq!(read_gamepad(&pad), RawPad::default());
    // SAFETY: plain getters and setters.
    unsafe {
        let dpad = pad.dpad();
        for (bit, button) in [
            (button::A, Some(pad.buttonA())),
            (button::B, Some(pad.buttonB())),
            (button::X, Some(pad.buttonX())),
            (button::Y, Some(pad.buttonY())),
            (button::LEFT_SHOULDER, Some(pad.leftShoulder())),
            (button::RIGHT_SHOULDER, Some(pad.rightShoulder())),
            (button::LEFT_THUMB, pad.leftThumbstickButton()),
            (button::RIGHT_THUMB, pad.rightThumbstickButton()),
            (button::START, Some(pad.buttonMenu())),
            (button::BACK, pad.buttonOptions()),
        ] {
            let button = button.unwrap_or_else(|| panic!("no button for {bit:#x}"));
            button.setValue(1.);
            assert_eq!(read_gamepad(&pad).buttons, bit);
            button.setValue(0.);
        }
        for (x, y, bits) in [
            (0., 1., button::UP),
            (0., -1., button::DOWN),
            (-1., 0., button::LEFT),
            (1., 0., button::RIGHT),
        ] {
            dpad.setValueForXAxis_yAxis(x, y);
            assert_eq!(read_gamepad(&pad).buttons, bits);
        }
        dpad.setValueForXAxis_yAxis(0., 0.);
        pad.leftThumbstick().setValueForXAxis_yAxis(0.25, 0.5);
        pad.rightThumbstick().setValueForXAxis_yAxis(-0.5, -1.);
        pad.leftTrigger().setValue(0.25);
        pad.rightTrigger().setValue(0.75);
    }
    assert_eq!(
        read_gamepad(&pad),
        RawPad {
            buttons: 0,
            left: [0.25, 0.5],
            right: [-0.5, -1.],
            left_trigger: 0.25,
            right_trigger: 0.75,
        }
    );
}

#[test]
fn announced_controllers_join_play_and_leave() {
    let _one = ONE_AT_A_TIME.lock().unwrap();
    let input = Arc::new(Input::new());
    let native = Native::start_with(input.clone(), OPTIONS, Readers::NONE);
    // Someone may have real controllers connected.
    let real = (0..4).filter(|&p| input.pad(p).is_some()).count();
    let pads: Vec<_> = (real..4).map(|_| controller()).collect();
    // SAFETY: the framework's constants, and plain setters.
    unsafe {
        for (n, (controller, pad)) in pads.iter().enumerate() {
            let player = real + n;
            // Held before it came: it counts as soon as the controller is there.
            pad.buttonX().setValue(1.);
            pad.leftThumbstick()
                .setValueForXAxis_yAxis(0., player as f32 / 4.);
            announce(GCControllerDidConnectNotification, controller);
            announce(GCControllerDidConnectNotification, controller); // twice is once
            soon("its first state", || {
                input.pad(player).is_some_and(|p| p.buttons == button::X)
            });
            assert_eq!(
                input.pad(player).unwrap().left_y,
                (player as f32 / 4. * 32767.).round() as i16
            );
            assert_eq!(controller.playerIndex().0, player as isize);
            assert!(player == 3 || input.pad(player + 1).is_none());
        }
        // Another app comes to the front, and we come back.
        announce(
            ns_string!("NSApplicationDidResignActiveNotification"),
            &pads[0].0,
        );
        assert_eq!(input.pad(3).unwrap().buttons, 0);
        pads[pads.len() - 1].1.buttonX().setValue(0.);
        pads[pads.len() - 1].1.buttonB().setValue(1.);
        announce(
            ns_string!("NSApplicationDidBecomeActiveNotification"),
            &pads[0].0,
        );
        soon("the state after coming back", || {
            input.pad(3).unwrap().buttons == button::B
        });

        // While a controller is being connected in the Mac's settings, those that are there go on working.
        announce(
            ns_string!("NSApplicationDidResignActiveNotification"),
            &pads[0].0,
        );
        assert!(!native.is_in_front() && input.pad(3).unwrap().buttons == 0);
        native.set_background(true);
        soon("the state behind another app", || {
            input.pad(3).unwrap().buttons == button::B
        });
        native.set_background(false);
        assert_eq!(input.pad(3).unwrap().buttons, 0);
        announce(
            ns_string!("NSApplicationDidBecomeActiveNotification"),
            &pads[0].0,
        );
        soon("the state in front again", || {
            native.is_in_front() && input.pad(3).unwrap().buttons == button::B
        });

        let first = &pads[0].0;
        announce(GCControllerDidDisconnectNotification, first);
        assert_eq!(input.pad(real), None);
        assert_eq!(first.playerIndex(), GCControllerPlayerIndex::IndexUnset);
        announce(GCControllerDidConnectNotification, first);
        soon("its old place", || {
            input.pad(real).is_some_and(|p| p.buttons == button::X)
        });
    }
    drop(native);
    assert!((0..4).all(|p| input.pad(p).is_none()));
    // SAFETY: as above. Nobody listens any more.
    unsafe { announce(GCControllerDidConnectNotification, &pads[0].0) };
    assert!((0..4).all(|p| input.pad(p).is_none()));
}

#[test]
fn starting_and_stopping_again_and_again() {
    let _one = ONE_AT_A_TIME.lock().unwrap();
    for _ in 0..20 {
        drop(Native::start_with(
            Arc::new(Input::new()),
            OPTIONS,
            Readers::NONE,
        ));
    }
}

/// The threads that look for controllers on USB and Bluetooth start, find what there is, and end.
#[test]
fn every_reader_starts_and_ends() {
    let _one = ONE_AT_A_TIME.lock().unwrap();
    for wait in [0, 0, 300] {
        let input = Arc::new(Input::new());
        let native = Native::start(input.clone(), OPTIONS);
        std::thread::sleep(Duration::from_millis(wait));
        for device in native.hub().devices() {
            assert!(!device.name.is_empty());
        }
        let start = Instant::now();
        drop(native);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!((0..4).all(|p| input.pad(p).is_none()));
    }
}

#[test]
fn a_lobby_sees_what_is_there() {
    let _one = ONE_AT_A_TIME.lock().unwrap();
    let input = Arc::new(Input::new());
    let native = Native::start_with(input.clone(), OPTIONS, Readers::NONE);
    let before = native.hub().devices().len();
    let (controller, pad) = controller();
    // SAFETY: the framework's constant, and plain setters.
    unsafe {
        // Before it comes, and not after: a value that an app sets itself is never reported, only read when the controller
        // comes. A real controller's reports go another way, which needs one.
        pad.buttonA().setValue(1.);
        announce(GCControllerDidConnectNotification, &controller);
        let new = native.hub().devices().pop().unwrap();
        assert_eq!(
            (native.hub().devices().len(), new.kind),
            (before + 1, Kind::Generic)
        );
        soon("the press", || {
            let device = native
                .hub()
                .devices()
                .into_iter()
                .find(|d| d.id == new.id)
                .unwrap();
            device.held && device.presses == 1
        });
        announce(GCControllerDidDisconnectNotification, &controller);
    }
    assert_eq!(native.hub().devices().len(), before);
}
