//! Shows what the controllers on this Mac report. `cargo run --example pads -- SECONDS [rumble] [keyboard]`
//!
//! Every reader is on: Apple's framework, HID, and USB. Bluetooth for Switch 2 controllers needs a real app.
//! With `rumble`, the left trigger drives the heavy motor and the right trigger the light one.
//! With `keyboard`, player 1 also has the keyboard and mouse; macOS sends those only to an app that is in front.
use hn_abi::InputHost;
use hn_input::{Input, Native, Options, PLAYERS};
use objc2_foundation::{NSDate, NSRunLoop};
use std::{sync::Arc, time::Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(30.);
    let words: Vec<String> = args.collect();
    let asked = |word: &str| words.iter().any(|w| w == word);
    let rumble = asked("rumble");
    let input = Arc::new(Input::new());
    let native = Native::start(
        input.clone(),
        Options {
            keyboard_player: asked("keyboard").then_some(0),
            background: true,
        },
    );
    let start = Instant::now();
    let mut last = [None; PLAYERS];
    let mut there = vec![];
    while start.elapsed().as_secs_f64() < seconds {
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.01));
        let now = native.hub().devices();
        let lines: Vec<String> = now
            .iter()
            .map(|d| {
                let player = d
                    .player
                    .map_or("waits".into(), |p| format!("player {}", p + 1));
                let battery = d.battery.map_or(String::new(), |b| {
                    format!(
                        ", battery {:.0} %{}",
                        b.level * 100.,
                        if b.charging { " charging" } else { "" }
                    )
                });
                format!(
                    "{player}: {} ({:?}, {:?}{battery})",
                    d.name, d.kind, d.transport
                )
            })
            .collect();
        if lines != there {
            println!("controllers: {lines:#?}");
            there = lines;
        }
        for (player, last) in last.iter_mut().enumerate() {
            let pad = input.pad(player);
            if pad != *last {
                println!("player {}: {pad:?}", player + 1);
                if let (Some(pad), true) = (pad, rumble) {
                    input.rumble(
                        player,
                        u16::from(pad.left_trigger) * 257,
                        u16::from(pad.right_trigger) * 257,
                    );
                }
                *last = pad;
            }
        }
    }
    drop(native);
    println!(
        "done: {} controllers at the end",
        last.iter().flatten().count()
    );
}
