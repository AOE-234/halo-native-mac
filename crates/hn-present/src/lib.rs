//! The window, handing finished pictures to the screen, and the frame log. Step 0's screen test
//! (`tools/step0-screen`, report 04) as a library.
//!
//! * [`Mode`]: how pictures reach the screen. The default missed 0 of 1,199 refreshes (report 108).
//! * [`Screen`] and [`GameWindow`]: main thread only.
//! * [`MetalPresenter`]: `hn-abi`'s [`Presenter`](hn_abi::Presenter), for one thread at a time, usually the encoder's.
//!   [`MetalPresenter::on_screen`] shows pictures, [`MetalPresenter::off_screen`] gives each one to a function instead
//!   and opens nothing.
//! * [`framelog`]: what macOS says happened to each picture. [`analyze`]: Step 0's repaired judge of such a log.
//!
//! Order at start: find the screen, make the presenter, open the window with the presenter's layer, then play.
//! Or, to load meanwhile: close the presenter's curtain, start the game, open the window, open the
//! curtain ([`MetalPresenter::close_curtain`]).
//! Everything Metal builds is built by the time the presenter exists, so make it before the menu.
pub mod analyze;
pub mod framelog;
mod keeper;
mod mode;
mod present;
mod screen;
pub mod screens;
mod window;

pub use framelog::{Counts, FrameLog};
pub use mode::{Mode, minimum_duration};
pub use present::{
    CommandBuffer, Drawable, FrameInfo, MetalPresenter, NextDrawable, Picture, Queue, Setup,
    Texture, convert_descriptor,
};
pub use screen::Screen;
pub use window::{GameWindow, pump};

/// Seconds since start-up: the clock of `presentedTime` and of the graphics times.
pub fn now() -> f64 {
    objc2_quartz_core::CACurrentMediaTime()
}
