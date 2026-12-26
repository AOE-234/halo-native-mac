//! Plays an input script and prints what `XInputGetState` gives the game, one row for each change.
//! `cargo run --example play-script -- FILE PLAYERS TICKS`
//!
//! For a script without `off`, that is the script again, without rows that change nothing.
use hn_input::{Input, PLAYERS, Playback, Script, xinput};
use std::{error::Error, sync::Arc};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut next = || args.next().ok_or("usage: play-script FILE PLAYERS TICKS");
    let script: Script = std::fs::read_to_string(next()?)?.parse()?;
    let (players, ticks) = (next()?.parse()?, next()?.parse()?);
    let input = Arc::new(Input::new());
    let mut playback = Playback::new(input.clone(), script, players);
    let mut last = [None; PLAYERS];
    for tick in 0..=ticks {
        playback.set_tick(tick);
        for (seat, last) in last.iter_mut().enumerate() {
            let mut state = xinput::State::default();
            let there = xinput::get_state(&input, seat as u32, &mut state) == xinput::SUCCESS;
            let now = there.then_some(state);
            if now == *last {
                continue;
            }
            let g = state.gamepad;
            match now {
                None => println!("{tick},{seat},off"),
                Some(_) => println!(
                    "{tick},{seat},{},{},{},{},{},{},{}",
                    g.buttons,
                    g.left_trigger,
                    g.right_trigger,
                    g.left_x,
                    g.left_y,
                    g.right_x,
                    g.right_y
                ),
            }
            *last = now;
        }
    }
    Ok(())
}
