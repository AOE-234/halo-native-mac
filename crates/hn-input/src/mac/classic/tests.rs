use super::*;
use objc2::{ClassType, runtime::Sel, sel};

/// This program has no Info.plist, so macOS would end it at the first word to Bluetooth.
#[test]
fn without_a_yes_nothing_is_touched() {
    let mut classic = Classic::new();
    classic.search(true);
    classic.pair(Spot::new(1));
    classic.call();
    for joined in [false, true] {
        assert_eq!(classic.look(joined), Default::default());
    }
    classic.stop();
    assert!(classic.delegate.is_none());
}

/// `give_up` can be called from inside one of its own calls.
#[test]
fn what_pairs_is_never_freed() {
    let pair = NSObject::new();
    let there = objc2::rc::Weak::from_retained(&pair);
    {
        let _given_up = Kept::new(pair);
    }
    assert!(there.load().is_some());
}

#[test]
fn a_search_that_never_says_that_it_has_stopped_is_not_waited_for() {
    let start = Instant::now();
    let mut s = State::default();
    assert!(!s.is_stuck(start + LAST_WORD * 9), "nobody has stopped it");
    s.stopping = Some(start);
    assert!(!s.is_stuck(start + LAST_WORD / 2));
    assert!(s.is_stuck(start + LAST_WORD));
}

#[test]
fn macos_has_every_method_we_call() {
    let device: &[Sel] = &[
        sel!(addressString),
        sel!(name),
        sel!(classOfDevice),
        sel!(isPaired),
        sel!(isConnected),
        sel!(openConnection:),
    ];
    let inquiry: &[Sel] = &[
        sel!(initWithDelegate:),
        sel!(setDelegate:),
        sel!(setInquiryLength:),
        sel!(setUpdateNewDeviceNames:),
        sel!(start),
        sel!(stop),
    ];
    let pair: &[Sel] = &[
        sel!(setDelegate:),
        sel!(start),
        sel!(stop),
        sel!(device),
        sel!(replyUserConfirmation:),
        sel!(replyPINCode:PINCode:),
    ];
    for (class, all) in [
        (IOBluetoothDevice::class(), device),
        (IOBluetoothDeviceInquiry::class(), inquiry),
        (IOBluetoothDevicePair::class(), pair),
    ] {
        for s in all {
            assert!(class.instance_method(*s).is_some(), "{class} {s}");
        }
    }
    for (class, s) in [
        (IOBluetoothDevice::class(), sel!(pairedDevices)),
        (IOBluetoothDevicePair::class(), sel!(pairWithDevice:)),
    ] {
        assert!(class.class_method(s).is_some(), "{class} {s}");
    }
    for (s, arguments) in [
        (sel!(deviceInquiryDeviceFound:device:), 4),
        (sel!(deviceInquiryComplete:error:aborted:), 5),
        (sel!(devicePairingFinished:error:), 4),
        (sel!(devicePairingPINCodeRequest:), 3),
        (sel!(devicePairingUserPasskeyNotification:passkey:), 4),
    ] {
        let method = Delegate::class().instance_method(s).unwrap();
        assert_eq!(method.arguments_count(), arguments);
    }
}

/// What would unpair, replace or hang up is not even written down here as a call.
#[test]
fn no_call_that_could_lose_a_controller() {
    let ours = [
        include_str!("../classic.rs"),
        include_str!("../ble.rs"),
        include_str!("../../native.rs"),
        include_str!("tests.rs"),
    ];
    for call in [
        "remove",
        "closeConnection",
        "openConnection",
        "requestAuthentication",
        "removeFromFavorites",
    ] {
        let sent = ["device", "d", "&d", "&device"].map(|who| format!("msg_send![{who}, {call}"));
        assert!(
            ours.iter()
                .all(|text| sent.iter().all(|s| !text.contains(s))),
            "{call}"
        );
    }
    // One call that opens a link, and only to the one that was paired this moment.
    let opened = ours
        .iter()
        .map(|t| t.matches(concat!("openConn", "ection: ")).count());
    assert_eq!(opened.sum::<usize>(), 1);
    assert!(ours[0].contains(concat!("msg_send![&just_paired, openConn", "ection: self]")));
    for name in ["SetControllerPowerState", "SetPowerState", "PairingAgent"] {
        let text: Vec<_> = ours
            .iter()
            .filter(|t| t.matches(name).count() > 0)
            .collect();
        // Only this list itself.
        assert!(text.len() <= 1, "{name}");
    }
}
