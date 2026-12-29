//! Couch lobby painting and its window, ported from Halo Couch's `lobby` crate with its theme and layout. Positions of
//! the pointer and of accessibility elements are in the flipped coordinates of the view, before backing scaling.
//!
//! [`Artwork`] reads `Assets/` and `Fonts/` from the app's Resources folder (Halo Couch's `work/build`; game art, never
//! in git). Without them the menu still draws, in system fonts and without pictures.

mod arrival;
mod board;
mod connect;
mod draw;
mod fit;
mod help;
mod known;
mod lobby;
mod match_pages;
mod native;
mod panels;
mod setup;
mod window;

pub use board::{Board, BoardScale, Hit, Rect};
pub use native::Artwork;
pub use window::{View, Window};

use crate::Desk;

impl Desk {
    /// Paints what the app shows now into the current flipped graphics context: getting ready, or the menu.
    pub fn draw(&self, art: &mut Artwork, width: f64, height: f64) -> Board {
        if self.ready() {
            art.draw(self.front.room(), width, height)
        } else {
            art.draw_prepare(self, width, height)
        }
    }
}
