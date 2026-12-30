//! One current request, one completed snapshot. Never queue a history of
//! thumb positions behind an expensive page. Input and commands stay on Desk.
use super::{Accents, Glide};
use crate::{
    Desk, Room, ScreenPage, Zone,
    ui::{
        Artwork, Board, BoardScale, Rect,
        bitmap::{Texture, layer_raster},
        draw::Canvas,
        live::layers::{Baker, Display, Pictures, assign},
        setup::Early,
    },
};
use objc2::rc::{Retained, autoreleasepool};
use objc2_quartz_core::{CALayer, CATransaction};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{SyncSender, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
pub struct Surface {
    pub width: f64,
    pub height: f64,
    pub ratio: f64,
}
impl Surface {
    fn area(self) -> Rect {
        Rect::new(0., 0., self.width, self.height)
    }
}
#[derive(PartialEq)]
struct Target {
    surface: Surface,
    ready: bool,
    page: ScreenPage,
    live: bool,
    slot: usize,
    game: usize,
    mode: usize,
    cursor: usize,
    focus: Zone,
    seats: usize,
    show_menu: bool,
    in_game: bool,
    away: bool,
    stopping: bool,
}
impl Target {
    fn new(d: &Desk, surface: Surface) -> Self {
        let r = d.front.room();
        Self {
            surface,
            ready: d.ready(),
            page: r.page,
            live: r.inspecting(),
            slot: r.seat,
            game: r.plan.game_id,
            mode: r.plan.mode_id,
            cursor: r.cursor,
            focus: r.focus,
            seats: r.party.seats.len(),
            show_menu: r.show_menu,
            in_game: r.in_game,
            away: r.away,
            stopping: r.stopping,
        }
    }
}
struct Job {
    generation: u64,
    base: u64,
    room: Box<Room>,
    early: Option<Early>,
    surface: Surface,
}
#[derive(Clone)]
struct Page {
    pixels: Texture,
    board: Board,
    base: u64,
    layered: bool,
}
struct Frame {
    job: Job,
    page: Page,
    pictures: Pictures,
}
#[derive(Default)]
struct Mailbox {
    pending: Option<Job>,
    ready: Option<Frame>,
    generation: u64,
    closed: bool,
}
impl Mailbox {
    fn replace(&mut self, job: Job) {
        if self.generation != job.generation {
            self.ready = None;
        }
        self.generation = job.generation;
        self.pending = Some(job);
    }
    fn accepts(&self, generation: u64) -> bool {
        !self.closed && self.generation == generation
    }
}
#[derive(Default)]
struct Painter {
    baker: Baker,
    base: Option<Page>,
}
impl Painter {
    fn draw(&mut self, art: &mut Artwork, job: Job) -> Option<Frame> {
        let Surface {
            width,
            height,
            ratio,
        } = job.surface;
        let room = &job.room;
        let w = (width * ratio).round() as usize;
        let h = (height * ratio).round() as usize;
        art.prefetch(room, w, h);
        art.loading_bar = true;
        let pictures = if job.early.is_none() {
            self.baker.prepare(art, room, (width, height, ratio))
        } else {
            self.baker = Baker::default();
            Pictures::Blank
        };
        art.layered = pictures.active();
        if self
            .base
            .as_ref()
            .is_none_or(|p| p.base != job.base || p.layered != art.layered)
            || !art.layered
        {
            let mut board = Board::default();
            let pixels = layer_raster(job.surface.area(), ratio, || {
                board = if let Some(early) = &job.early {
                    art.frame(width, height, |art, scale| {
                        Canvas::new(room, art, scale).preparing(early)
                    })
                } else {
                    art.draw(room, width, height)
                };
            })?;
            self.base = Some(Page {
                base: job.base,
                layered: art.layered,
                pixels,
                board,
            });
        }
        Some(Frame {
            job,
            page: self.base.clone()?,
            pictures,
        })
    }
}
struct Worker {
    box_: Arc<Mutex<Mailbox>>,
    wake: SyncSender<()>,
    thread: Option<JoinHandle<()>>,
    resources: PathBuf,
    retry_after: Instant,
}
impl Worker {
    fn new(resources: PathBuf) -> Self {
        let box_ = Arc::new(Mutex::new(Mailbox::default()));
        let shared = box_.clone();
        let (wake, rx) = sync_channel(1);
        let directory = resources.clone();
        let thread = std::thread::Builder::new()
            .spawn(move || {
                let mut painter = Painter::default();
                let mut art = match autoreleasepool(|_| Artwork::new(&directory)) {
                    Ok(art) => art,
                    Err(err) => {
                        eprintln!("menu artwork: {err}");
                        return;
                    }
                };
                while rx.recv().is_ok() {
                    let Some(job) = shared.lock().unwrap().pending.take() else {
                        continue;
                    };
                    let Some(frame) = autoreleasepool(|_| painter.draw(&mut art, job)) else {
                        // Both storage paths failed. Release the caches and retry
                        // the latest state through the same path as any other exit.
                        eprintln!("menu bitmap allocation failed");
                        return;
                    };
                    let retired = {
                        let mut queue = shared.lock().unwrap();
                        if queue.accepts(frame.job.generation) {
                            queue.ready.replace(frame)
                        } else {
                            Some(frame)
                        }
                    };
                    drop(retired);
                }
            })
            .map_err(|e| eprintln!("menu worker: {e}"))
            .ok();
        Self {
            box_,
            wake,
            resources,
            thread,
            retry_after: Instant::now() + Duration::from_millis(250),
        }
    }

    // Called even on idle turns. A persistent artwork or allocation error
    // must not create a new thread on every display refresh.
    fn restart_if_ended(&mut self) -> bool {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished())
            || Instant::now() < self.retry_after
        {
            return false;
        }
        *self = Self::new(self.resources.clone());
        true
    }
    fn request(&self, job: Job) {
        self.box_.lock().unwrap().replace(job);
        let _ = self.wake.try_send(());
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let mut state = self.box_.lock().unwrap();
        state.closed = true;
        state.pending = None;
        state.ready = None;
    }
}
/// The same presenter drives the window and the offscreen measurement.
pub struct Stage {
    worker: Worker,
    target: Option<Target>,
    generation: u64,
    base: u64,
    current: Option<Frame>,
    canvas: Option<Retained<CALayer>>,
    background: Option<Retained<CALayer>>,
    display: Display,
    glide: Glide,
    accents: Accents,
    swapped: bool,
    moving: bool,
    flash: Option<(Rect, f64)>,
    last_echo: bool,
}
impl Stage {
    pub fn new(art: &Artwork) -> Self {
        Self {
            worker: Worker::new(art.directory.parent().unwrap_or(&art.directory).to_owned()),
            target: None,
            generation: 0,
            base: 0,
            current: None,
            background: None,
            canvas: None,
            display: Display::default(),
            swapped: false,
            glide: Glide::default(),
            accents: Accents::default(),
            moving: false,
            flash: None,
            last_echo: false,
        }
    }
    pub fn swapped(&self) -> bool {
        self.swapped
    }
    pub fn pending(&self) -> bool {
        self.current
            .as_ref()
            .is_none_or(|f| f.job.generation != self.generation)
    }
    pub fn board(&self) -> Option<&Board> {
        self.current.as_ref().map(|f| &f.page.board)
    }
    pub fn clear(&mut self) {
        if let Some(layer) = self.canvas.take() {
            layer.removeFromSuperlayer();
        }
        if let Some(layer) = self.background.take() {
            // SAFETY: drop the old texture even if a transaction retains the layer.
            unsafe { layer.setContents(None) };
            layer.removeFromSuperlayer();
        }
        self.display.clear();
        self.accents.clear();
        self.target = None;
        self.current = None;
        self.flash = None;
        self.glide = Glide::default();
        self.generation += 1;
        let mut q = self.worker.box_.lock().unwrap();
        q.pending = None;
        q.ready = None;
        q.generation = self.generation;
    }
    /// A structural change invalidates older pages. Animation samples share
    /// their page generation so constant input can never starve presentation.
    pub fn tick(
        &mut self,
        parent: &CALayer,
        desk: &mut Desk,
        surface: Surface,
        force: bool,
        pressed: bool,
    ) -> bool {
        self.swapped = false;
        let echo = desk.take_card_changes();
        let changed = desk.take_changed();
        if surface.width <= 0. || surface.height <= 0. || surface.ratio <= 0. {
            self.clear();
            return false;
        }
        let now = desk.now();
        let r = desk.front.room();
        let target = Target::new(desk, surface);
        let transition = self.target.as_ref() != Some(&target);
        let hard = transition || force || pressed;
        let moving = if !desk.ready() {
            desk.quit_fraction() > 0.
        } else if r.in_game && !r.show_menu {
            r.cancel_fraction() > 0.
        } else {
            r.is_moving()
        };
        let animated = moving || self.moving;
        self.moving = moving;
        if hard {
            self.generation += 1;
            if let Some(b) = self.board() {
                let zone = if !transition || self.target.as_ref().is_some_and(|t| t.page == r.page)
                {
                    r.current()
                } else {
                    None
                };
                let hit = |z| b.hits.iter().find(|h| Some(h.zone) == z).map(|h| h.bounds);
                self.flash = hit(zone).or_else(|| hit(b.gold)).map(|rect| (rect, now));
            }
        }
        self.target = Some(target);
        let footer = echo && r.cards.bumper_active();
        let repaint = self.worker.restart_if_ended()
            || hard
            || changed
            || animated
            || footer
            || self.last_echo;
        self.last_echo = footer;
        if repaint || echo {
            if repaint {
                self.base += 1;
            }
            self.worker.request(Job {
                generation: self.generation,
                base: self.base,
                room: Box::new(r.clone()),
                early: (!desk.ready()).then(|| Early::new(desk)),
                surface,
            });
        }
        let ready = self.worker.box_.lock().unwrap().ready.take();
        let swapped = ready.is_some();
        self.swapped = swapped;
        if let Some(frame) = ready {
            debug_assert_eq!(frame.job.generation, self.generation);
            self.glide.track(&frame.page.board, now);
            self.current = Some(frame);
        }
        let Some(frame) = self.current.as_ref() else {
            return false;
        };
        let saved = &frame.job.room;
        let old = frame.job.surface;
        let bar = if frame.job.early.as_ref().is_some_and(Early::moving) {
            Some((328., 520., 680., 200., 14.))
        } else if frame.job.early.is_none() && saved.in_game && !saved.show_menu && !saved.stopping
        {
            Some((48., 806., 1190., 250., 6.))
        } else {
            None
        };
        let flash = self
            .flash
            .filter(|(_, at)| now - *at < 0.10 && self.pending())
            .map(|f| f.0);
        if flash.is_none() {
            self.flash = None;
        }
        let focus = flash.or_else(|| self.glide.at(now)).map(|b| b.inset(-6.));
        if !(echo
            || swapped
            || animated
            || bar.is_some()
            || focus.is_some()
            || self.accents.focus.is_some()
            || hard)
        {
            return false;
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        // Keep every piece of the previous frame together through a resize.
        // Only the host transform changes until the new pixel density is ready.
        let canvas = self.canvas.get_or_insert_with(|| {
            let layer = CALayer::layer();
            parent.addSublayer(&layer);
            layer
        });
        if hard || swapped {
            canvas.setGeometryFlipped(!parent.isGeometryFlipped());
            canvas.setBounds(old.area().ns());
            canvas.setPosition(objc2_foundation::NSPoint::new(
                surface.width * 0.5,
                surface.height * 0.5,
            ));
            let k = (surface.width / old.width).min(surface.height / old.height);
            canvas.setAffineTransform(objc2_core_foundation::CGAffineTransform {
                a: k,
                b: 0.,
                c: 0.,
                d: k,
                tx: 0.,
                ty: 0.,
            });
        }
        let parent = &**canvas;
        if swapped {
            let bg = self.background.get_or_insert_with(|| {
                let l = CALayer::layer();
                parent.addSublayer(&l);
                l
            });
            bg.setFrame(old.area().ns());
            bg.setContentsScale(old.ratio);
            assign(bg, &frame.page.pixels);
        }
        // The common canvas already uses top-down coordinates.
        self.display
            .begin(parent, (old.width, old.height, old.ratio), false);
        // While waiting, track the sticks of the people still on the old page.
        // Never position a new player's picture using a previous seat.
        let pose = if saved.cards.same_players(&r.cards)
            && saved.inspecting() == r.inspecting()
            && saved.seat == r.seat
        {
            r
        } else {
            saved
        };
        frame.pictures.show(pose, &mut self.display);
        let scale = BoardScale::new(old.width, old.height);
        let bar = bar.map(|(x, y, span, w, h)| {
            scale.rect(Rect::new(
                x + (1. + (now * 2.2).sin()) * 0.5 * span,
                y,
                w,
                h,
            ))
        });
        Accents::place(&mut self.accents.focus, parent, focus, true);
        Accents::place(&mut self.accents.bar, parent, bar, false);
        CATransaction::commit();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_painter_requests_a_fresh_page_even_at_rest() {
        // A regular file cannot contain the art directory. The worker
        // exits normally during setup, without a panic or any AppKit calls.
        let mut worker = Worker::new(std::env::current_exe().unwrap());
        let old = worker.box_.clone();
        worker.thread.take().unwrap().join().unwrap();
        worker.retry_after = Instant::now() + Duration::from_secs(60);
        assert!(!worker.restart_if_ended());
        worker.retry_after = Instant::now();
        assert!(worker.restart_if_ended());
        assert!(!Arc::ptr_eq(&old, &worker.box_));
        assert!(old.lock().unwrap().closed);
        worker.thread.take().unwrap().join().unwrap();
    }
}
