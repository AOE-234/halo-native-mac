//! Pages frequently opened from the sofa. One worker paints immutable pixels and the
//! hit map together. No mutable AppKit objects or window state cross this boundary.
use super::{
    Artwork, Board, BoardScale, Rect,
    bitmap::{Image, raster},
    draw::Canvas,
};
use crate::{Room, ScreenPage};
use objc2::rc::autoreleasepool;
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
};

#[derive(Copy, Clone, PartialEq, Eq)]
enum Sheet {
    Lobby,
    Grid,
    Still,
}
fn same_players(a: &Room, b: &Room) -> bool {
    a.names == b.names && a.cards.same_players(&b.cards)
}
struct Paper {
    state: Box<Room>,
    size: (usize, usize),
    board: Board,
    pixels: Image,
    dimmed: Option<Image>,
}
impl Paper {
    fn draw(art: &Artwork, room: Box<Room>, size: (usize, usize), what: Sheet) -> Option<Self> {
        let (w, h) = (size.0 as f64, size.1 as f64);
        let mut board = Board::default();
        let pixels = raster(Rect::new(0., 0., w, h), 1., || {
            board = art.frame(w, h, |a, s| {
                let mut c = Canvas::new(&room, a, s);
                if what == Sheet::Grid {
                    c.background();
                    c.hot = None;
                    c.map_grid(false);
                } else if what == Sheet::Still {
                    c.hot = None;
                    c.lobby();
                } else {
                    c.hot = None;
                    c.fixed_lobby();
                }
                c.board
            })
        })?;
        // The mode chooser has a full-screen translucent veil. Bake that
        // blend once alongside the undimmed transition background.
        let dimmed = if what == Sheet::Still {
            let frame = Rect::new(0., 0., w, h);
            raster(frame, 1., || {
                pixels.paint(frame);
                super::native::fill(frame, super::native::INK.alpha(0.70), 0.);
            })
        } else {
            None
        };
        Some(Self {
            dimmed,
            state: room,
            size,
            board,
            pixels,
        })
    }
    fn matches(&self, room: &Room, grid: bool) -> bool {
        let source = &self.state;
        if grid {
            if source.cursor / 12 != room.cursor / 12
                || source.page != room.page
                || source.shelf != room.shelf
                || source.keys != room.keys
                || source.live_pad().map(|p| p.kind()) != room.live_pad().map(|p| p.kind())
            {
                return false;
            }
        } else if source.game_films().next().is_some() != room.game_films().next().is_some() {
            return false;
        }
        source.plan == room.plan
    }
    fn paint(&self, scale: BoardScale) -> Option<Board> {
        self.pixels.paint(scale.frame);
        let mut b = self.board.clone();
        let ratio = scale.factor / BoardScale::new(self.size.0 as f64, self.size.1 as f64).factor;
        if (ratio - 1.).abs() > 1e-9 {
            for r in b
                .hits
                .iter_mut()
                .map(|h| &mut h.bounds)
                .chain(b.reading.iter_mut().map(|(r, _)| r))
            {
                *r = Rect::new(r.x * ratio, r.y * ratio, r.width * ratio, r.height * ratio);
            }
        }
        Some(b)
    }
}
type Request = (Box<Room>, (usize, usize));
pub(super) struct Sheets {
    queue: Sender<Request>,
    ready: Receiver<(Sheet, Paper)>,
    still: Option<Paper>,
    lobby: Option<Paper>,
    maps: Vec<Paper>,
    size: (usize, usize),
    last: Option<Box<Room>>,
    check: f64,
}
impl Sheets {
    pub(super) fn new(resources: PathBuf) -> Self {
        let (queue, work) = channel::<Request>();
        let (done, ready) = std::sync::mpsc::sync_channel(2);
        std::thread::spawn(move || {
            let Ok(art) = autoreleasepool(|_| Artwork::new(&resources)) else {
                return;
            };
            let mut next = None;
            while let Some(mut job) = next.take().or_else(|| work.recv().ok()) {
                while let Ok(newer) = work.try_recv() {
                    job = newer
                }
                let (mut room, size) = job;
                room.hover = None;
                if room.page == ScreenPage::Lobby
                    && let Some(p) =
                        autoreleasepool(|_| Paper::draw(&art, room.clone(), size, Sheet::Lobby))
                    && done.send((Sheet::Lobby, p)).is_err()
                {
                    break;
                }
                if room.page == ScreenPage::Lobby {
                    if let Ok(newer) = work.try_recv() {
                        next = Some(newer);
                        continue;
                    }
                    let mut still = room.clone();
                    still.cards.at_rest();
                    if let Some(p) =
                        autoreleasepool(|_| Paper::draw(&art, still, size, Sheet::Still))
                        && done.send((Sheet::Still, p)).is_err()
                    {
                        break;
                    }
                    room.open(ScreenPage::Chooser(room.plan.map_field()));
                }
                // Prepare the current grid and the two adjacent pages. The
                // arrows wrap. A newer selection supersedes speculative work.
                let per_page = crate::room::COLUMNS * crate::room::ROWS;
                let count = room.actions().len().div_ceil(per_page).max(1);
                let start = room.cursor / per_page;
                for page in [start, (start + 1) % count, (start + count - 1) % count]
                    .into_iter()
                    .take(count)
                {
                    if let Ok(newer) = work.try_recv() {
                        next = Some(newer);
                        break;
                    }
                    room.cursor = page * per_page;
                    if let Some(p) =
                        autoreleasepool(|_| Paper::draw(&art, room.clone(), size, Sheet::Grid))
                        && done.send((Sheet::Grid, p)).is_err()
                    {
                        return;
                    }
                }
            }
        });
        Self {
            queue,
            ready,
            lobby: None,
            still: None,
            maps: Vec::new(),
            size: (0, 0),
            last: None,
            check: 0.,
        }
    }
    pub(super) fn refresh(&mut self, room: &Room, w: usize, h: usize) {
        while let Ok((grid, p)) = self.ready.try_recv() {
            if p.size != self.size {
                continue;
            }
            if grid == Sheet::Still {
                self.still = Some(p);
            } else if grid == Sheet::Grid {
                self.maps
                    .retain(|m| m.size == p.size && !m.matches(&p.state, true));
                self.maps.insert(0, p);
                self.maps.truncate(3);
            } else {
                self.lobby = Some(p)
            }
        }
        if room.in_game
            || (room.page != ScreenPage::Lobby
                && !matches!(room.page,ScreenPage::Chooser(f) if room.is_grid(f)))
        {
            return;
        }
        // Throttle in-place changes, never the first request for a different
        // game, mode or shelf. A grid request alone does not paint the lobby.
        if (w, h) == self.size
            && room.now < self.check
            && self.last.as_ref().is_some_and(|s| {
                s.page == room.page
                    && s.plan.game_id == room.plan.game_id
                    && s.plan.mode_id == room.plan.mode_id
                    && s.shelf == room.shelf
            })
        {
            return;
        }
        self.check = room.now + 0.12;
        if self.size == (w, h)
            && room.page != ScreenPage::Lobby
            && self
                .maps
                .iter()
                .any(|p| p.size == (w, h) && p.matches(room, true))
        {
            return;
        }
        if self.size == (w, h)
            && self.last.as_ref().is_some_and(|s| {
                s.plan == room.plan
                    && same_players(s, room)
                    && s.keys == room.keys
                    && s.game_films().next().is_some() == room.game_films().next().is_some()
                    && s.live_pad().map(|d| d.kind()) == room.live_pad().map(|d| d.kind())
                    && (if room.page == ScreenPage::Lobby {
                        s.page == ScreenPage::Lobby
                            || self
                                .lobby
                                .as_ref()
                                .is_some_and(|p| p.size == self.size && p.matches(room, false))
                    } else {
                        s.page == room.page
                            && room.shelf == s.shelf
                            && room.cursor / 12 == s.cursor / 12
                    })
            })
        {
            return;
        }
        self.size = (w, h);
        let snapshot = Box::new(room.clone());
        let _ = self.queue.send((snapshot.clone(), self.size));
        self.last = Some(snapshot);
    }
    pub(super) fn still_room(&self, room: &Room, scale: BoardScale) -> bool {
        let Some(p) = &self.still else {
            return false;
        };
        if p.size != self.size
            || !same_players(&p.state, room)
            || !p.matches(room, false)
            || room.away
            || room.now < room.notice_until
            || p.state.now < p.state.notice_until
            || room.keys != p.state.keys
            || room.live_pad().map(|d| d.kind()) != p.state.live_pad().map(|d| d.kind())
            || p.state.connecting.bluetooth != room.connecting.bluetooth
        {
            return false;
        }
        if room.inspecting() {
            p.pixels.paint(scale.frame)
        } else if let Some(dim) = &p.dimmed {
            dim.paint(scale.frame)
        } else {
            return false;
        }
        true
    }
    pub(super) fn ready(&self, room: &Room) -> bool {
        self.lobby
            .as_ref()
            .is_some_and(|p| p.size == self.size && p.matches(room, false))
            && self
                .maps
                .iter()
                .any(|p| p.size == self.size && p.state.plan == room.plan)
    }
    pub(super) fn paint(&self, room: &Room, scale: BoardScale, grid: bool) -> Option<Board> {
        if grid
            && (room.away || room.in_game || room.hover.is_some() || room.now < room.notice_until)
        {
            return None;
        }
        let paper = if grid {
            self.maps.iter().find(|p| p.matches(room, true))?
        } else {
            self.lobby.as_ref()?
        };
        if paper.size != self.size || !paper.matches(room, grid) {
            return None;
        }
        paper.paint(scale)
    }
}
