//! Where things are on the 1536 by 900 board. Ported from Halo Couch's `lobby/src/board.rs`.
use crate::Zone;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn max_x(self) -> f64 {
        self.x + self.width
    }
    pub fn max_y(self) -> f64 {
        self.y + self.height
    }
    pub fn mid_x(self) -> f64 {
        self.x + self.width * 0.5
    }
    pub fn mid_y(self) -> f64 {
        self.y + self.height * 0.5
    }
    pub fn inset(self, d: f64) -> Self {
        self.inset_by(d, d)
    }
    pub fn inset_by(self, dx: f64, dy: f64) -> Self {
        Self::new(
            self.x + dx,
            self.y + dy,
            self.width - 2. * dx,
            self.height - 2. * dy,
        )
    }
    pub fn contains(self, x: f64, y: f64) -> bool {
        self.x <= x && x < self.max_x() && self.y <= y && y < self.max_y()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub label: String,
    pub bounds: Rect,
    pub zone: Zone,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    pub hits: Vec<Hit>,
    pub reading: Vec<(Rect, String)>,
    /// What is gold. The confirm button does this, so it has to be [`Room::current`](crate::Room::current).
    pub gold: Option<Zone>,
    /// The only part that moves by itself, where that is not the whole page.
    pub moving: Option<Rect>,
    /// The size of the smallest writing.
    pub smallest: f64,
    /// Writing that did not fit where it was put. For the tests.
    pub cut: Vec<String>,
}
impl Board {
    /// The most recently drawn item wins, including arrows over a row and
    /// the small remove button inside a player's controller tile.
    pub fn hit(&self, x: f64, y: f64) -> Option<Zone> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.bounds.contains(x, y))
            .map(|h| h.zone)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoardScale {
    pub factor: f64,
    pub left: f64,
    pub top: f64,
    pub frame: Rect,
}
impl BoardScale {
    pub const WIDTH: f64 = 1536.;
    pub const HEIGHT: f64 = 900.;
    pub fn new(width: f64, height: f64) -> Self {
        let factor = (width / Self::WIDTH).min(height / Self::HEIGHT).max(0.001);
        let left = (width - Self::WIDTH * factor) * 0.5;
        let top = (height - Self::HEIGHT * factor) * 0.5;
        let frame = Rect::new(
            -left / factor,
            -top / factor,
            width / factor,
            height / factor,
        );
        Self {
            factor,
            left,
            top,
            frame,
        }
    }
    pub fn rect(self, r: Rect) -> Rect {
        Rect::new(
            r.x * self.factor + self.left,
            r.y * self.factor + self.top,
            r.width * self.factor,
            r.height * self.factor,
        )
    }
}
