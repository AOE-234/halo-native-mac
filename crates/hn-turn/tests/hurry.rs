//! While a match loads, whoever comes back with work gets the turn at once. A program of its own: it measures time.
use hn_abi::TurnScheduler;
use hn_turn::{Turns, adopt_thread};
use std::{
    sync::atomic::{AtomicBool, AtomicU32, Ordering::*},
    time::{Duration, Instant},
};

unsafe extern "C" {
    static solo_wanted: AtomicU32;
}

/// How long one waits for the turn, the middle of many times, while another draws and hands over only when it is asked.
fn wait_for_the_drawing_thread() -> Duration {
    let (turns, over) = (Turns::new(), AtomicBool::new(false));
    std::thread::scope(|s| {
        s.spawn(|| {
            adopt_thread();
            turns.enter();
            while !over.load(Acquire) {
                // SAFETY: a word of hn-turn's, of this layout, that only atomics touch; then the call that converted code
                // makes in its loops, on a thread that has the turn.
                unsafe {
                    if solo_wanted.load(Relaxed) != 0 {
                        hn_turn::solo_give_way();
                    }
                }
                std::hint::spin_loop();
            }
            turns.leave();
        });
        adopt_thread();
        let mut waits: Vec<_> = (0..301)
            .map(|_| {
                // Something is read, without the turn. The other one begins a new turn meanwhile.
                std::thread::sleep(Duration::from_micros(20));
                let asked = Instant::now();
                turns.enter();
                let waited = asked.elapsed();
                turns.leave();
                waited
            })
            .collect();
        over.store(true, Release);
        waits.sort();
        waits[150]
    })
}

#[test]
fn reading_does_not_wait_for_the_loading_page() {
    /// The turn of the drawing thread is over after this long in play.
    const TURN: Duration = Duration::from_micros(100);
    let waited = |loads| {
        hn_abi::loading::set(loads);
        wait_for_the_drawing_thread()
    };
    // The drawing thread goes on where it was, so in play its turn is partly over when the other one comes back.
    let (play, loading) = (waited(false), waited(true));
    let back = waited(false);
    println!("in play {play:?} and {back:?}, while a match loads {loading:?}");
    assert!(loading < TURN / 4, "{loading:?}");
    assert!(
        loading * 2 < play.min(back),
        "{play:?}, {loading:?}, {back:?}"
    );
}
